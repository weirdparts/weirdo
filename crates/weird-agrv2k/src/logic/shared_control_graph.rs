//! Tile shared-control routing and native clock-enable emission (`shared_control_graph.py`).

use super::control_encode as ce;
use super::physmap::Site;
use super::pyval::{as_int, attrs, cell_type, obj, params, py_str, repr_str, truthy};
use crate::canvas::Canvas;
use crate::cells::CellMap;
use crate::data::Data;
use crate::options::Options;
use crate::ownership::Writer;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

static WIRE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_([A-Za-z]+)(\d+)$").unwrap());
static CLKEN_BEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_CLKEN(\d+)$").unwrap());
static SLICE_BEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap());

/// `(x, y, family, line)`.
pub type TileLine = (i64, i64, String, i64);

#[derive(Clone, Debug, Default)]
pub struct SharedControlState {
    pub sets: Vec<(usize, u8)>,
    pub clears: Vec<(usize, u8)>,
    /// `(x, y, family, line) -> source`, in first-driven order.
    pub tile_lines: IndexMap<TileLine, String>,
    pub slice_lines: HashMap<Site, i64>,
    pub ordinary_slices: HashSet<Site>,
    pub routes: usize,
    pub sources: usize,
}

/// `logic_tiles()`: the 132 LogicTile coordinates of the packaged `slice_cfg.csv`.
pub fn logic_tiles(data: &Data) -> Result<HashSet<(i64, i64)>> {
    let table = data.table(&data.package_chipdb.join("slice_cfg.csv"))?;
    let mut tiles = HashSet::new();
    for row in table.rows() {
        tiles.insert((
            crate::py::int(row.req("x")?)?,
            crate::py::int(row.req("y")?)?,
        ));
    }
    Ok(tiles)
}

fn parse(wire: &str) -> Result<(i64, i64, String, i64)> {
    let Some(c) = WIRE.captures(wire) else {
        bail!("unparseable control wire {}", repr_str(wire))
    };
    let n = |i: usize| c[i].parse::<i64>().unwrap_or(i64::MAX);
    Ok((n(1), n(2), c[3].to_string(), n(4)))
}

fn binary_switch(options: &Options, name: &str) -> Result<bool> {
    let value = options.env_or(name, "0");
    if value != "0" && value != "1" {
        if name == "AGRV2K_DUAL_NATIVE_CONTROL" {
            bail!("{name} must be 0 or 1 (got {})", repr_str(value));
        }
        bail!("{name} must be 0 or 1");
    }
    Ok(value == "1")
}

fn ff_used(cell: &Value) -> Result<bool> {
    match params(cell).get("FF_USED") {
        None => Ok(false),
        Some(Value::String(s)) => super::pyval::int_base(s, 2).map(|v| v != 0).ok_or_else(|| {
            anyhow::anyhow!("invalid literal for int() with base 2: {}", repr_str(s))
        }),
        Some(other) => match as_int(other) {
            Some(v) => Ok(v != 0),
            None => match other {
                Value::Bool(b) => Ok(*b),
                Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0).trunc() != 0.0),
                _ => bail!(
                    "int() argument must be a string or a number, not {}",
                    py_str(other)
                ),
            },
        },
    }
}

fn caps3(re: &Regex, text: &str) -> Option<Site> {
    let c = re.captures(text)?;
    let n = |i: usize| c[i].parse::<i64>().unwrap_or(i64::MAX);
    Some((n(1), n(2), n(3)))
}

/// `slice_lines_from_module(module)`: `{(x, y, z): line}` for slices consuming a shared line.
pub fn slice_lines_from_module(module: &Value, options: &Options) -> Result<HashMap<Site, i64>> {
    let cells = obj(module, "cells");
    let dual_native = binary_switch(options, "AGRV2K_DUAL_NATIVE_CONTROL")?;
    let mixed_native = binary_switch(options, "AGRV2K_MIXED_NATIVE_CONTROL")?;
    let mut control_sites: IndexMap<(i64, i64, i64), String> = IndexMap::new();
    let mut control_enable_lines: HashMap<(i64, i64, String), i64> = HashMap::new();
    let mut control_tiles: HashSet<(i64, i64)> = HashSet::new();
    for (name, cell) in cells {
        if cell_type(cell) != Some("AGRV2K_TILE_CONTROL") {
            continue;
        }
        let a = attrs(cell);
        if a.get("AGRV2K_SHARED_CONTROL_MODE").and_then(Value::as_str)
            == Some("ASYNC_CLEAR_POS_ZERO")
        {
            continue;
        }
        let bel = a.get("NEXTPNR_BEL");
        if !truthy(bel) {
            bail!("tile control cell {} is unplaced", repr_str(name));
        }
        let bel_text = bel.map(py_str).unwrap_or_default();
        let Some((x, y, line)) = caps3(&CLKEN_BEL, &bel_text) else {
            bail!(
                "tile control cell {} is bound to {}, which is not a tile clock-enable bel",
                repr_str(name),
                repr_str(&bel_text)
            );
        };
        if line != 0 && line != 1 {
            bail!(
                "tile control cell {} took invalid line {} at X{}Y{}",
                repr_str(name),
                line,
                x,
                y
            );
        }
        if line == 1 && !dual_native {
            bail!(
                "tile control cell {} took line 1 at X{}Y{}; AGRV2K_DUAL_NATIVE_CONTROL=1 is required for the dual-native composition",
                repr_str(name),
                x,
                y
            );
        }
        let enable = a.get("AGRV2K_CLOCK_ENABLE_NET");
        if !truthy(enable) {
            bail!("tile control cell {} names no enable net", repr_str(name));
        }
        let enable = py_str(enable.unwrap());
        if control_sites.contains_key(&(x, y, line)) {
            bail!("tile X{x}Y{y} line {line} has more than one native control root");
        }
        if control_enable_lines.contains_key(&(x, y, enable.clone())) {
            bail!(
                "enable {} has more than one control line at X{}Y{}",
                repr_str(&enable),
                x,
                y
            );
        }
        control_sites.insert((x, y, line), enable.clone());
        control_enable_lines.insert((x, y, enable), line);
        control_tiles.insert((x, y));
    }
    let mut slice_lines = HashMap::new();
    for (name, cell) in cells {
        if cell_type(cell) != Some("GENERIC_SLICE") {
            continue;
        }
        let a = attrs(cell);
        let enable = a.get("AGRV2K_CLOCK_ENABLE_NET");
        if !truthy(enable) {
            if ff_used(cell)? {
                let ordinary_bel = a.get("NEXTPNR_BEL").map(py_str).unwrap_or_default();
                if let Some((x, y, z)) = caps3(&SLICE_BEL, &ordinary_bel)
                    && control_tiles.contains(&(x, y))
                {
                    let used: BTreeSet<i64> = control_sites
                        .keys()
                        .filter(|(cx, cy, _)| (*cx, *cy) == (x, y))
                        .map(|k| k.2)
                        .collect();
                    if !mixed_native || used.len() != 1 {
                        bail!(
                            "ordinary register {} shares an enabled tile at {}; mixed sequential control requires an enabled experiment and one idle local clock line",
                            repr_str(name),
                            ordinary_bel
                        );
                    }
                    slice_lines.insert((x, y, z), 1 - used.into_iter().next().unwrap());
                }
            }
            continue;
        }
        let enable = py_str(enable.unwrap());
        let bel = a.get("NEXTPNR_BEL").map(py_str).unwrap_or_default();
        let Some((x, y, z)) = caps3(&SLICE_BEL, &bel) else {
            bail!(
                "clock-enabled slice {} is bound to {}",
                repr_str(name),
                repr_str(&bel)
            );
        };
        let Some(&line) = control_enable_lines.get(&(x, y, enable)) else {
            bail!(
                "clock-enabled slice {} at X{}Y{} has no tile control cell; its register would be clocked unconditionally",
                repr_str(name),
                x,
                y
            );
        };
        slice_lines.insert((x, y, z), line);
    }
    Ok(slice_lines)
}

/// `ordinary_slice_sites_from_module(module)`.
pub fn ordinary_slice_sites_from_module(module: &Value) -> Result<HashSet<Site>> {
    let mut sites = HashSet::new();
    for cell in obj(module, "cells").values() {
        if cell_type(cell) != Some("GENERIC_SLICE")
            || truthy(attrs(cell).get("AGRV2K_CLOCK_ENABLE_NET"))
        {
            continue;
        }
        if !ff_used(cell)? {
            continue;
        }
        let bel = attrs(cell)
            .get("NEXTPNR_BEL")
            .map(py_str)
            .unwrap_or_default();
        if let Some(s) = caps3(&SLICE_BEL, &bel) {
            sites.insert(s);
        }
    }
    Ok(sites)
}

/// `SharedControlGraphFeature.prepare(pips, selector_cells, slice_lines, options, ordinary_slices)`.
/// `pips` are the `SRC.DST` control pip names routing hands over.
pub fn prepare<'a>(
    pips: impl IntoIterator<Item = &'a str>,
    cells: &CellMap,
    data: &Data,
    slice_lines: &HashMap<Site, i64>,
    ordinary_slices: &HashSet<Site>,
) -> Result<SharedControlState> {
    let mut state = SharedControlState {
        slice_lines: slice_lines.clone(),
        ..Default::default()
    };
    state.ordinary_slices = ordinary_slices
        .iter()
        .filter(|s| slice_lines.contains_key(s))
        .copied()
        .collect();
    let tiles = logic_tiles(data)?;
    let mut source_table = None;
    for pip in pips {
        let Some((source_text, destination_text)) = pip.split_once('.') else {
            bail!("not enough values to unpack (expected 2, got 1)");
        };
        let (_sx, _sy, source_family, source_index) = parse(source_text)?;
        let (dx, dy, destination_family, destination_index) = parse(destination_text)?;
        let family = match destination_family.as_str() {
            "TileClkEnMUX" => Some("clock_enable"),
            "TileSyncMUX" => Some("sync"),
            "TileAsyncMUX" => Some("async_clear"),
            _ => None,
        };
        if let Some(family) = family {
            if source_family != "CtrlMUX" {
                bail!(
                    "{destination_text} is driven by {source_text}, but a tile control line takes only a CtrlMUX"
                );
            }
            let line_of = |i: i64| -> Option<i64> {
                if family == "async_clear" {
                    (i == 0).then_some(1)
                } else {
                    match i {
                        0 | 1 => Some(1),
                        2 | 3 => Some(0),
                        _ => None,
                    }
                }
            };
            let line = line_of(source_index);
            if line != Some(destination_index) {
                let shown = line.map(|l| l.to_string()).unwrap_or_else(|| "None".into());
                bail!(
                    "CtrlMUX{source_index} drives line {shown}, not the line {destination_index} named by {destination_text}"
                );
            }
            if !tiles.contains(&(dx, dy)) {
                bail!(
                    "X{dx}Y{dy} is not a LogicTile; the tile control-line selector map does not cover it (edge {pip})"
                );
            }
            let source = if family == "async_clear" || source_index % 2 == 0 {
                "ctrl_a"
            } else {
                "ctrl_b"
            };
            let key = (dx, dy, family.to_string(), destination_index);
            if state.tile_lines.get(&key).is_some_and(|s| s != source) {
                bail!("tile ({dx},{dy}) {family} line {destination_index} is driven twice");
            }
            state.tile_lines.insert(key, source.to_string());
            state.sets.push(ce::assignment_bit(
                dx,
                dy,
                family,
                destination_index,
                source,
            )?);
            state.routes += 1;
        } else if destination_family == "CtrlMUX" {
            if source_table.is_none() {
                source_table = Some(ce::source_table(data)?);
            }
            let (low, high) = ce::ctrlmux_source_sels(
                source_table.as_ref().unwrap(),
                destination_index,
                &format!("{source_family}{source_index:02}"),
            )?;
            for selection in [low, high] {
                let entry = [
                    format!("CFG_CTRLMUX{destination_index}"),
                    "CFG_CTRLMUX".to_string(),
                ]
                .iter()
                .find_map(|name| cells.get(dx as i32, dy as i32, name, selection as i32));
                let Some(entry) = entry else {
                    bail!(
                        "tile ({dx},{dy}) has no CFG_CTRLMUX bit for sel {selection} (edge {pip})"
                    );
                };
                state.sets.push(entry);
            }
            state.sources += 1;
        } else {
            bail!("{destination_text} is not a control destination");
        }
    }
    let mut lines: Vec<(Site, i64)> = state.slice_lines.iter().map(|(s, l)| (*s, *l)).collect();
    lines.sort();
    for ((x, y, z), line) in lines {
        if state.ordinary_slices.contains(&(x, y, z))
            && state
                .tile_lines
                .contains_key(&(x, y, "clock_enable".to_string(), line))
        {
            bail!("ordinary register X{x}Y{y}_SLICE{z} selects driven clock-enable line {line}");
        }
        if ce::slice_line_confidence("clock_enable") != "exact" {
            bail!("per-slice line selection for clock_enable is not established");
        }
        if line != 0 && line != 1 {
            bail!("slice X{x}Y{y}_SLICE{z} asks for line {line}");
        }
        if !state.ordinary_slices.contains(&(x, y, z)) {
            state.clears.push(ce::slice_bypass_bit(x, y, z)?);
        }
        if line == 1 {
            state
                .sets
                .push(ce::slice_line_bit(x, y, z, "clock_enable")?);
        }
    }
    Ok(state)
}

pub fn writable_bits(state: &SharedControlState) -> Vec<(usize, u8)> {
    let set: BTreeSet<(usize, u8)> = state.sets.iter().chain(&state.clears).copied().collect();
    set.into_iter().collect()
}

pub fn emit_bitstream(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &SharedControlState,
) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.clears {
        if byte >= canvas.image.len() {
            bail!("slice bypass bit is outside the image");
        }
        canvas.clear(writer, byte, mask, "shared_control")?;
        count += 1;
    }
    for &(byte, mask) in &state.sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "shared_control")?;
            count += 1;
        }
    }
    Ok(count)
}
