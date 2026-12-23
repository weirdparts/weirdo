//! Physical package-I/O selector loading, preparation and emission (`features/physical_io.py`).

use super::io_emit::{self, IoCells};
use super::mcu_ahb::{ExactFields, exact_field};
use super::{Bit, PipKey, Wire, cell_type, cells, int_list, int32, parse_wire, truthy};
use crate::canvas::Canvas;
use crate::cells::CellMap;
use crate::csv::Table;
use crate::data::Data;
use crate::options::Options;
use crate::ownership::Writer;
use anyhow::{Result, bail};
use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

pub const CORRIDOR_FILES: [&str; 2] = [
    "pad_oe_L48_left_corridors.csv",
    "pad_input_L48_left_corridors.csv",
];

/// `(pad_x, pad_y, inputmux, dst_x, dst_y, dst_rmux)`.
pub type PadInputKey = (i32, i32, i32, i32, i32, i32);
/// `(cfg, selections, set cells, clear cells)`.
pub type PadInputEdge = (String, Vec<i32>, Vec<Bit>, Vec<Bit>);
/// `(padtile_x, padtile_y, padfeed_rmux, src_x, src_y, src family, src index)`.
pub type PadfeedKey = (i32, i32, i32, i32, i32, String, i32);
/// `(dst family, dx, dy, di, sx, sy, src family, si)`.
pub type VendorKey = (String, i32, i32, i32, i32, i32, String, i32);
/// `(pad_x, pad_y, z, feeder_R, Some((src_res, src_x, src_y)))`.
pub type IomuxHopKey = (i32, i32, i32, i32, Option<(String, i32, i32)>);

/// `physical_oe_pip` value: `(cfg_x, cfg_y, oe_cfg, oe_sels, clear_scope)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OeCodeword {
    pub cfg_x: i32,
    pub cfg_y: i32,
    pub oe_cfg: String,
    pub oe_sels: Vec<i32>,
    pub clear_scope: String,
}

/// `q32_pads` tables physical_io consumes on `AGRV2KQ32`.
#[derive(Clone, Debug, Default)]
pub struct Q32PadTables {
    /// `q32_pads.input_edges()` in order.
    pub input_edges: Vec<(PadInputKey, PadInputEdge)>,
    /// `q32_pads.feed_hop_codewords(selector_cells)` in order.
    pub feed_hop_codewords: IndexMap<PadfeedKey, Vec<Bit>>,
    /// `q32_pads.vendor_hop_codewords(selector_cells)` in order.
    pub vendor_hop_codewords: IndexMap<VendorKey, Vec<Bit>>,
    /// `q32_pads.FIXED_HOPS`: `(source wire, destination wire)`.
    pub fixed_hops: Vec<(String, String)>,
    /// `q32_pads.pad_terminals()`.
    pub pad_terminals: HashSet<(i32, i32, i32)>,
}

#[derive(Clone, Debug, Default)]
pub struct PhysicalIoState {
    pub sets: Vec<Bit>,
    pub clears: Vec<Bit>,
    /// Routed pip names `SRC.DST`; sorted, where Python iterates a hash-ordered set.
    pub pips: BTreeSet<String>,
    pub physical_oe_pip: IndexMap<PipKey, OeCodeword>,
    pub physical_oe_companion: IndexMap<PipKey, (Vec<Bit>, Vec<Bit>)>,
    pub physical_fixed_pip: HashSet<PipKey>,
    pub iomux_hop: IndexMap<IomuxHopKey, (Vec<Bit>, Vec<Bit>)>,
    pub padfeed_exact: IndexMap<PadfeedKey, Vec<Bit>>,
    pub vendor_exact: IndexMap<VendorKey, Vec<Bit>>,
    pub padfeed_unowned: IndexSet<PadfeedKey>,
    pub padfeed_slots: IndexMap<PadfeedKey, Vec<(i32, i32, i32, i32)>>,
    pub left_pad_companion: IndexMap<i32, Vec<(String, i32)>>,
    pub pad_input_edge: IndexMap<PadInputKey, PadInputEdge>,
    pub io_pad_hops: HashSet<(i32, i32, i32)>,
    pub io_cells: IoCells,
    pub pad_input_used: BTreeSet<(PadInputKey, Vec<Bit>, Vec<Bit>)>,
    /// `(pin, field, byte, mask)`.
    pub electrical_used: Vec<(String, String, usize, u8)>,
}

fn resource(resource: &str) -> Result<(String, i32)> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z]+)(\d+)$").unwrap());
    let Some(c) = RE.captures(resource) else {
        bail!("bad resource {resource:?}")
    };
    Ok((c[1].to_string(), int32(&c[2])?))
}

/// `_cells`: `"byte:mask;..."`.
fn cell_list(text: Option<&str>) -> Result<Vec<Bit>> {
    let mut out = Vec::new();
    for part in text
        .unwrap_or("")
        .split(';')
        .filter(|part| !part.is_empty())
    {
        let mut fields = part.split(':');
        let byte = crate::py::int(fields.next().unwrap_or(""))?;
        let Some(mask) = fields.next() else {
            bail!("bad cell {part:?}")
        };
        out.push(super::bit(byte, crate::py::int(mask)?)?);
    }
    Ok(out)
}

/// `_selector_cells`: `CFG_NAME:selection;...` resolved against `io_emit.CELLS`.
fn resolve_selector_cells(
    text: Option<&str>,
    x: i32,
    y: i32,
    cells: &IoCells,
    what: &str,
) -> Result<Vec<Bit>> {
    let mut resolved = Vec::new();
    for part in text.unwrap_or("").split(';') {
        if part.is_empty() {
            continue;
        }
        let Some((cfg, selection)) = part.split_once(':') else {
            bail!("{what}: bad selector {part:?}")
        };
        let selection = int32(selection)?;
        let Some(&bit) = cells
            .get(&(x, y, cfg.to_string()))
            .and_then(|m| m.get(&selection))
        else {
            bail!("{what} names missing {cfg} sel {selection} cell at ({x},{y})");
        };
        resolved.push(bit);
    }
    Ok(resolved)
}

fn require(data: &Data, filename: &str, message: String) -> Result<std::rc::Rc<Table>> {
    let path = data.chipdb_path(filename);
    if !path.exists() {
        bail!(message);
    }
    data.table(&path)
}

fn q32(options: &Options) -> bool {
    options.env("AGRV2K_DEVICE") == Some("AGRV2KQ32")
}

/// `PhysicalIoFeature.load_exact_pip_fields`: the four-link corridor codewords.
pub fn load_exact_pip_fields(data: &Data) -> Result<ExactFields> {
    let mut fields = ExactFields::new();
    for filename in CORRIDOR_FILES {
        let table = require(
            data,
            filename,
            format!("physical_io node pinout requires chipdb/{filename}"),
        )?;
        for row in table.rows() {
            if row.get("cell_table").unwrap_or("").is_empty() {
                continue;
            }
            let (key, value) = exact_field(&row)?;
            if fields.get(&key).is_some_and(|known| *known != value) {
                bail!("conflicting exact package-I/O corridor codeword for {key:?}");
            }
            fields.insert(key, value);
        }
    }
    Ok(fields)
}

/// `PhysicalIoFeature.uses_node_pinout`.
pub fn uses_node_pinout(module: &Value) -> bool {
    static LEFT_IPAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X0Y4_IPAD[0-3]$").unwrap());
    for cell in cells(module) {
        if cell_type(cell) != Some("GENERIC_IOB") {
            continue;
        }
        if truthy(cell.get("connections").and_then(|c| c.get("EN"))) {
            return true;
        }
        let bel = cell
            .get("attributes")
            .and_then(|a| a.get("NEXTPNR_BEL"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if LEFT_IPAD.is_match(bel) {
            return true;
        }
    }
    false
}

fn mark_unowned_padfeeds(state: &mut PhysicalIoState) {
    let mut owned_slots: HashSet<(i32, i32, i32, i32)> = state
        .iomux_hop
        .iter()
        .filter(|(_, (sets, _))| !sets.is_empty())
        .map(|(key, _)| (key.0, key.1, key.2, key.3))
        .collect();
    owned_slots.extend(
        state
            .physical_oe_pip
            .keys()
            .map(|(source, destination)| (destination.0, destination.1, destination.3, source.3)),
    );
    for (key, slots) in &state.padfeed_slots {
        if state
            .padfeed_exact
            .get(key)
            .is_some_and(|codeword| !codeword.is_empty())
        {
            continue;
        }
        if slots.iter().any(|slot| {
            owned_slots.contains(slot)
                || ((slot.0, slot.1) == (0, 4) && state.left_pad_companion.contains_key(&slot.2))
        }) {
            continue;
        }
        state.padfeed_unowned.insert(key.clone());
    }
}

/// `PhysicalIoFeature.prepare`. `selector_cells` is the logic-tile cell map; `archival_legacy`
/// is `routing_tables.archival_legacy`; `q32_tables` must be given on `AGRV2KQ32`.
pub fn prepare(
    data: &Data,
    module: &Value,
    selector_cells: &CellMap,
    archival_legacy: bool,
    options: &Options,
    q32_tables: Option<&Q32PadTables>,
) -> Result<PhysicalIoState> {
    let mut state = PhysicalIoState {
        io_cells: io_emit::load_io_cells(data)?,
        ..Default::default()
    };
    prepare_electrical(&mut state, data, options)?;

    for filename in ["padfeed_L48_top.csv", "padfeed_L48_left.csv"] {
        let table = require(
            data,
            filename,
            format!(
                "physical_io requires chipdb/{filename}; refusing to continue without package pad-feed metadata"
            ),
        )?;
        for row in table.rows() {
            let source = row.req("src_res")?;
            let (family, index) = crate::py::family_index(source)?;
            let bytes = int_list(row.req("codeword_bytes")?, ',')?;
            let masks = int_list(row.req("codeword_masks")?, ',')?;
            if bytes.len() != masks.len() {
                bail!(
                    "{}: pad-feed codeword for RMUX{}@({},{}) has {} byte(s) and {} mask(s); zip() would \
                     silently truncate it to a partial codeword",
                    filename,
                    row.req("padfeed_rmux")?,
                    row.req("padtile_x")?,
                    row.req("padtile_y")?,
                    bytes.len(),
                    masks.len()
                );
            }
            let padtile_x = int32(row.req("padtile_x")?)?;
            let padtile_y = int32(row.req("padtile_y")?)?;
            let padfeed_rmux = int32(row.req("padfeed_rmux")?)?;
            let key: PadfeedKey = (
                padtile_x,
                padtile_y,
                padfeed_rmux,
                int32(row.req("src_x")?)?,
                int32(row.req("src_y")?)?,
                family.to_string(),
                i32::try_from(index)?,
            );
            let codeword = bytes
                .iter()
                .zip(&masks)
                .map(|(&b, &m)| super::bit(b.into(), m.into()))
                .collect::<Result<Vec<Bit>>>()?;
            state.padfeed_slots.entry(key.clone()).or_default().push((
                padtile_x,
                padtile_y,
                int32(row.req("iomux_z")?)?,
                padfeed_rmux,
            ));
            let previous = state.padfeed_exact.get(&key);
            let previous_set = previous.is_some_and(|p| !p.is_empty());
            if let Some(previous) = previous
                && !previous.is_empty()
                && !codeword.is_empty()
                && *previous != codeword
            {
                bail!(
                    "{}: conflicting pad-feed codewords for the same hop {:?} (pad tile x={}, feeder RMUX{} <- {}{}@({},{})): {:?} vs {:?}",
                    filename,
                    key,
                    row.req("padtile_x")?,
                    row.req("padfeed_rmux")?,
                    family,
                    index,
                    row.req("src_x")?,
                    row.req("src_y")?,
                    previous,
                    codeword
                );
            }
            if !(previous_set && codeword.is_empty()) {
                state.padfeed_exact.insert(key, codeword);
            }
            if filename == "padfeed_L48_left.csv"
                && let Some(companion) = row.get("companion_cfg").filter(|c| !c.is_empty())
            {
                let selections = row
                    .get("companion_sels")
                    .unwrap_or("")
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(|s| Ok((companion.to_string(), int32(s)?)))
                    .collect::<Result<Vec<_>>>()?;
                state
                    .left_pad_companion
                    .insert(int32(row.req("iomux_z")?)?, selections);
            }
        }
    }

    for filename in [
        "physical_iob_L48.csv",
        "physical_oepad_L48.csv",
        "physical_i2c1_oe_L48.csv",
        "physical_uart1_oe_L48.csv",
        "physical_uart2_oe_L48.csv",
    ] {
        let table = require(
            data,
            filename,
            format!("physical_io requires chipdb/{filename}"),
        )?;
        for row in table.rows() {
            let x = int32(row.req("x")?)?;
            let y = int32(row.req("y")?)?;
            let key: PipKey = (
                (x, y, "RMUX".to_string(), int32(row.req("oe_rmux")?)?),
                (x, y, "IOMUX".to_string(), int32(row.req("oe_iomux")?)?),
            );
            let clear_scope = row
                .get("clear_scope")
                .filter(|s| !s.is_empty())
                .unwrap_or("full_field");
            if clear_scope != "full_field" && clear_scope != "selector_group" {
                bail!(
                    "{} {} has invalid clear_scope {:?}",
                    filename,
                    row.req("pin")?,
                    clear_scope
                );
            }
            let value = OeCodeword {
                cfg_x: int32(row.req("cfg_x")?)?,
                cfg_y: int32(row.req("cfg_y")?)?,
                oe_cfg: row.req("oe_cfg")?.to_string(),
                oe_sels: int_list(row.req("oe_sels")?, ';')?,
                clear_scope: clear_scope.to_string(),
            };
            if state
                .physical_oe_pip
                .get(&key)
                .is_some_and(|previous| *previous != value)
            {
                bail!("conflicting physical output-enable codeword for {key:?}");
            }
            let pin = row.req("pin")?;
            let companion = (
                resolve_selector_cells(
                    row.get("companion_sets"),
                    value.cfg_x,
                    value.cfg_y,
                    &state.io_cells,
                    &format!("{filename} {pin} companion_sets"),
                )?,
                resolve_selector_cells(
                    row.get("companion_clears"),
                    value.cfg_x,
                    value.cfg_y,
                    &state.io_cells,
                    &format!("{filename} {pin} companion_clears"),
                )?,
            );
            state.physical_oe_pip.insert(key.clone(), value);
            if state
                .physical_oe_companion
                .get(&key)
                .is_some_and(|prior| *prior != companion)
            {
                bail!("conflicting physical output-enable companion codeword for {key:?}");
            }
            state.physical_oe_companion.insert(key, companion);
        }
    }

    let table = require(
        data,
        "physical_iob_edges_L48.csv",
        "physical_io requires chipdb/physical_iob_edges_L48.csv".to_string(),
    )?;
    for row in table.rows() {
        if !row.get("cfg").unwrap_or("").is_empty() {
            continue;
        }
        let (sf, si) = resource(row.req("src_res")?)?;
        let (df, di) = resource(row.req("dst_res")?)?;
        state.physical_fixed_pip.insert((
            (int32(row.req("src_x")?)?, int32(row.req("src_y")?)?, sf, si),
            (int32(row.req("dst_x")?)?, int32(row.req("dst_y")?)?, df, di),
        ));
    }

    let path = data.chipdb_path("iomux_hop_vendor.csv");
    if !path.exists() {
        bail!("physical_io requires chipdb/iomux_hop_vendor.csv");
    }
    let text = data.text(&path)?;
    let filtered: String = text
        .split_inclusive('\n')
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    for row in Table::parse(&filtered).rows() {
        let source = match row.get("src_res").filter(|s| !s.is_empty()) {
            Some(res) => Some((
                res.to_string(),
                int32(row.req("src_x")?)?,
                int32(row.req("src_y")?)?,
            )),
            None => None,
        };
        state.iomux_hop.insert(
            (
                int32(row.req("pad_x")?)?,
                int32(row.req("pad_y")?)?,
                int32(row.req("z")?)?,
                int32(row.req("feeder_R")?)?,
                source,
            ),
            (
                cell_list(row.get("set_cells"))?,
                cell_list(row.get("clear_cells"))?,
            ),
        );
    }

    let large = crate::emit::device::uses_large_package_pads(options.env_or("AGRV2K_DEVICE", ""));
    if large {
        // L48 companion bits and fixed hops use a different pad profile.
        state.physical_oe_pip.clear();
        state.physical_oe_companion.clear();
        state.physical_fixed_pip.clear();
        for pad in crate::emit::device::top_outputs(options.env_or("AGRV2K_DEVICE", "")).values() {
            let key = (
                pad.x,
                13,
                pad.feeder,
                pad.x,
                pad.row,
                "RMUX".to_string(),
                pad.source,
            );
            // X14 is adjacent to the RAM column. Its selector cells are absent
            // from pips_full.csv. The single and paired Supra controls isolate both.
            let codeword = match (pad.x, pad.z) {
                (14, 0) => vec![(547, 8), (547, 16)],
                (14, 2) => vec![(2519, 16), (2519, 32)],
                _ => {
                    let bank = format!("CFG_RMUX{}", pad.feeder / 8);
                    pad.selects
                        .into_iter()
                        .map(|sel| {
                            selector_cells
                                .get(pad.x - 1, 13, &bank, sel)
                                .ok_or_else(|| {
                                    anyhow::anyhow!(
                                        "missing X{}Y13 {bank}[{sel}] pad feeder",
                                        pad.x - 1
                                    )
                                })
                        })
                        .collect::<Result<Vec<_>>>()?
                }
            };
            state.padfeed_exact.insert(key, codeword);
        }
    }
    mark_unowned_padfeeds(&mut state);

    if let Some(netnames) = module.get("netnames").and_then(Value::as_object) {
        for net in netnames.values() {
            let routing = net
                .get("attributes")
                .and_then(|a| a.get("ROUTING"))
                .and_then(Value::as_str)
                .unwrap_or("");
            for token in routing.split(';') {
                if token.contains('.') && !token.contains("GCLK") {
                    state.pips.insert(token.to_string());
                }
            }
        }
    }

    let parsed: Vec<(&String, Option<Wire>, Option<Wire>)> = state
        .pips
        .iter()
        .map(|token| {
            let (source, destination) = token.split_once('.').unwrap();
            (token, parse_wire(source), parse_wire(destination))
        })
        .collect();

    let mut sets = Vec::new();
    let mut clears = Vec::new();
    for (_, source, destination) in &parsed {
        let (Some(source), Some(destination)) = (source, destination) else {
            continue;
        };
        if let Some((set_bits, clear_bits)) = state
            .physical_oe_companion
            .get(&(source.clone(), destination.clone()))
        {
            sets.extend(set_bits.iter().copied());
            clears.extend(clear_bits.iter().copied());
        }
    }

    if large {
        for pad in
            crate::emit::enables::package_enables(options.env_or("AGRV2K_DEVICE", "")).values()
        {
            let [source, local, terminal] = pad.wires();
            if !state.pips.contains(&format!("{local}.{terminal}")) {
                continue;
            }
            anyhow::ensure!(
                state.pips.contains(&format!("{source}.{local}")),
                "missing enable feeder for {terminal}"
            );
            // The X14 top tile next to RAM has no CSV entry. Its fields
            // follow X15 at a 36-bit displacement in MSB-first order.
            let shifted = (pad.x, pad.y) == (14, 13);
            let (cx, cy, offset) = if shifted {
                (14, 13, 0)
            } else {
                crate::emit::device::pad_config(pad.x, pad.y)
            };
            let position = |(byte, mask): Bit| {
                if shifted {
                    (byte + 4 + usize::from(mask < 16), mask.rotate_right(4))
                } else {
                    (byte + offset, mask)
                }
            };
            let bank = format!("CFG_RMUX{}", pad.feeder / 8);
            let mut codeword = Vec::new();
            for sel in pad.selects {
                let bit = selector_cells
                    .get(cx, cy, &bank, sel)
                    .ok_or_else(|| anyhow::anyhow!("missing {local} {bank}[{sel}]"))?;
                codeword.push(position(bit));
            }
            let key = (
                pad.x,
                pad.y,
                pad.feeder,
                pad.sx,
                pad.sy,
                "RMUX".into(),
                pad.source,
            );
            state.padfeed_unowned.shift_remove(&key);
            state.padfeed_exact.insert(key, codeword);
            let group = pad.z + pad.slots();
            let choice = pad.feeder / pad.slots();
            let bank = format!("CFG_IOMUX{}", group / 6);
            for pick in [choice % 4, 4 + choice / 4] {
                let sel = 7 * (group % 6) + pick;
                let bit = state
                    .io_cells
                    .get(&(cx, cy, bank.clone()))
                    .and_then(|m| m.get(&sel))
                    .ok_or_else(|| anyhow::anyhow!("missing {terminal} {bank}[{sel}]"))?;
                sets.push(position(*bit));
            }
            state.io_pad_hops.insert((pad.x, pad.y, group));
        }
        for pad in crate::emit::device::ring_outputs(options.env_or("AGRV2K_DEVICE", "")).values() {
            let [source, local, terminal] = pad.wires();
            if !state.pips.contains(&format!("{local}.{terminal}")) {
                continue;
            }
            anyhow::ensure!(
                state.pips.contains(&format!("{source}.{local}")),
                "missing feeder for {terminal}"
            );
            let (cx, cy, offset) = pad.config();
            let bank = format!("CFG_RMUX{}", pad.feeder / 8);
            let mut codeword = Vec::new();
            for sel in pad.selects {
                let (byte, mask) = selector_cells
                    .get(cx, cy, &bank, sel)
                    .ok_or_else(|| anyhow::anyhow!("missing {local} {bank}[{sel}]"))?;
                codeword.push((byte + offset, mask));
            }
            state.padfeed_exact.insert(
                (
                    pad.x,
                    pad.y,
                    pad.feeder,
                    pad.sx,
                    pad.sy,
                    "RMUX".into(),
                    pad.source,
                ),
                codeword,
            );
            let cell = |group: i32, choice: i32| -> Result<Bit> {
                let bank = format!("CFG_IOMUX{}", group / 6);
                let sel = 7 * (group % 6) + choice;
                let &(byte, mask) = state
                    .io_cells
                    .get(&(cx, cy, bank.clone()))
                    .and_then(|m| m.get(&sel))
                    .ok_or_else(|| anyhow::anyhow!("missing {terminal} {bank}[{sel}]"))?;
                Ok((byte + offset, mask))
            };
            let slots = if pad.y == 0 { 4 } else { 6 };
            let choice = pad.feeder / slots;
            sets.push(cell(pad.z, choice % 4)?);
            sets.push(cell(pad.z, 4 + choice / 4)?);
            for k in 0..4 {
                clears.push(cell(pad.z + k * slots, 6)?);
            }
            state.io_pad_hops.insert((pad.x, pad.y, pad.z));
        }
    }

    let left_selectors: [((i32, i32), (i32, i32)); 5] = [
        ((0, 30), (1, 5)),
        ((1, 6), (8, 11)),
        ((2, 18), (17, 18)),
        ((3, 0), (21, 25)),
        ((4, 0), (28, 32)),
    ];
    let mut left_outputs = Vec::new();
    for (_, source, destination) in &parsed {
        if let (Some(source), Some(destination)) = (source, destination)
            && state
                .physical_oe_pip
                .contains_key(&(source.clone(), destination.clone()))
        {
            continue;
        }
        if let (Some(source), Some(destination)) = (source, destination)
            && destination.2 == "IOMUX"
            && (destination.0, destination.1) == (0, 4)
            && (!large || destination.3 < 4)
            && source.2 == "RMUX"
        {
            left_outputs.push((destination.3, source.3));
            state.io_pad_hops.insert((0, 4, destination.3));
        }
    }
    let left_cell = |cells: &IoCells, cfg: &str, selection: i32, what: &str| -> Result<Bit> {
        match cells
            .get(&(0, 4, cfg.to_string()))
            .and_then(|m| m.get(&selection))
        {
            Some(&bit) => Ok(bit),
            None => bail!(
                "left-edge pad (0,4): pips_io.csv has no {cfg} sel {selection} cell ({what}); refusing to emit \
                 a partial ring-pad configuration"
            ),
        }
    };
    for &(z, feeder) in &left_outputs {
        let selections = left_selectors
            .iter()
            .find(|(key, _)| *key == (z, feeder))
            .map(|(_, s)| *s);
        let Some(selections) = selections else {
            if q32(options) {
                continue;
            }
            let known: Vec<(i32, i32)> = left_selectors
                .iter()
                .map(|(key, _)| *key)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            bail!(
                "left-edge pad (0,4) slot z{z} is driven by pad-tile RMUX{feeder}, which has no source-select \
                 codeword in the LEFT_IOMUX0_SEL table; only {known:?} are characterized. Emitting nothing gives a \
                 config-accepted image with a STATIC pin, so this fails closed instead."
            );
        };
        for selection in [selections.0, selections.1] {
            sets.push(left_cell(
                &state.io_cells,
                "CFG_IOMUX0",
                selection,
                &format!("z{z} source-select"),
            )?);
        }
        for bank in 0..4 {
            clears.push(left_cell(
                &state.io_cells,
                &format!("CFG_IOMUX{bank}"),
                7 * z + 6,
                &format!("z{z} park/unpark"),
            )?);
        }
        if !archival_legacy {
            for (cfg, selection) in state
                .left_pad_companion
                .get(&z)
                .map(Vec::as_slice)
                .unwrap_or(&[])
            {
                let Some(bit) = selector_cells.get(0, 4, cfg, *selection) else {
                    bail!(
                        "left-edge pad (0,4) z{z}: no config cell for companion field {cfg} sel {selection} named \
                         by padfeed_L48_left.csv; refusing to emit an incomplete pad chain"
                    );
                };
                sets.push(bit);
            }
        }
    }

    let mut top_row: IndexMap<(i32, i32), Vec<(i32, i32)>> = IndexMap::new();
    let mut pad_feed_source: HashMap<(i32, i32, i32), (String, i32, i32)> = HashMap::new();
    for (_, source, destination) in &parsed {
        let (Some(source), Some(destination)) = (source, destination) else {
            continue;
        };
        if destination.2 == "RMUX" && destination.1 == 13 && source.2 == "RMUX" {
            pad_feed_source.insert(
                (destination.0, destination.1, destination.3),
                (format!("{}{:02}", source.2, source.3), source.0, source.1),
            );
        }
        if state
            .physical_oe_pip
            .contains_key(&(source.clone(), destination.clone()))
        {
            continue;
        }
        if destination.2 == "IOMUX"
            && destination.1 == 13
            && source.2 == "RMUX"
            && (!large || destination.3 < 4)
        {
            top_row
                .entry((destination.0, destination.1))
                .or_default()
                .push((destination.3, source.3));
        }
    }
    for (&(pad_x, pad_y), outputs) in &top_row {
        if large && pad_x == 14 {
            for &(z, feeder) in outputs {
                // Raw payload offsets, verified separately with either pin parked.
                let (select, park) = match (z, feeder) {
                    (0, 8) => ([(429, 1), (429, 2)], [545, 546, 1009, 1010]),
                    (2, 12) => ([(2517, 1), (2633, 2)], [2169, 2170, 2633, 2634]),
                    _ => bail!("unknown X14Y13 output slot {z} feeder {feeder}"),
                };
                sets.extend(select);
                clears.extend(park.into_iter().zip([64, 128, 64, 128]));
                state.io_pad_hops.insert((pad_x, pad_y, z));
            }
            continue;
        }
        let (set_bits, clear_bits) =
            io_emit::slot_config_bits(&state.io_cells, pad_x - 1, pad_y, outputs)?;
        sets.extend(set_bits);
        clears.extend(clear_bits);
        for &(z, feeder) in outputs {
            // The larger packages start with all four muxes parked for this pad.
            // slot_config_bits clears the first two. Supra's single-output
            // controls also clear these companion muxes on the same tile.
            if large {
                for index in [z + 8, z + 12] {
                    let bank = index / 6;
                    let sel = 7 * (index % 6) + 6;
                    let bit = state
                        .io_cells
                        .get(&(pad_x - 1, pad_y, format!("CFG_IOMUX{bank}")))
                        .and_then(|cells| cells.get(&sel))
                        .ok_or_else(|| {
                            anyhow::anyhow!("missing top-edge companion mux {bank}[{sel}]")
                        })?;
                    clears.push(*bit);
                }
                state.io_pad_hops.insert((pad_x, pad_y, z));
                continue;
            }
            let routed_source = pad_feed_source.get(&(pad_x, pad_y, feeder)).cloned();
            let (hop_sets, hop_clears) =
                match state
                    .iomux_hop
                    .get(&(pad_x, pad_y, z, feeder, routed_source.clone()))
                {
                    Some(found) => found.clone(),
                    None => {
                        let source_keyed = state.iomux_hop.keys().any(|key| {
                            (key.0, key.1, key.2, key.3) == (pad_x, pad_y, z, feeder)
                                && key.4.is_some()
                        });
                        if source_keyed && routed_source.is_some() {
                            (Vec::new(), Vec::new())
                        } else {
                            state
                                .iomux_hop
                                .get(&(pad_x, pad_y, z, feeder, None))
                                .cloned()
                                .unwrap_or_default()
                        }
                    }
                };
            if !q32(options) {
                sets.extend(hop_sets);
                clears.extend(hop_clears);
            }
            state.io_pad_hops.insert((pad_x, pad_y, z));
        }
    }
    state.sets.extend(sets);
    state.clears.extend(clears);

    let table = require(
        data,
        "pad_input_L48.csv",
        "physical_io requires chipdb/pad_input_L48.csv".to_string(),
    )?;
    static PAD_CFG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(CFG_[A-Z0-9]+)\[([0-9, ]+)\]$").unwrap());
    for row in table.rows() {
        let cfg = row.req("cfg")?;
        let Some(c) = PAD_CFG.captures(cfg) else {
            bail!("bad pad_input_L48.csv cfg: {cfg:?}")
        };
        let key: PadInputKey = (
            int32(row.req("pad_x")?)?,
            int32(row.req("pad_y")?)?,
            int32(row.req("inputmux")?)?,
            int32(row.req("dst_x")?)?,
            int32(row.req("dst_y")?)?,
            int32(row.req("dst_rmux")?)?,
        );
        let sets = if row.get("set_cells").unwrap_or("").trim() == "-" {
            Vec::new()
        } else {
            let cells = cell_list(row.get("set_cells"))?;
            if cells.is_empty() {
                vec![super::bit(
                    crate::py::int(row.req("enable_byte")?)?,
                    crate::py::int(row.req("enable_mask")?)?,
                )?]
            } else {
                cells
            }
        };
        let selections = c[2].split(',').map(int32).collect::<Result<Vec<_>>>()?;
        state.pad_input_edge.insert(
            key,
            (
                c[1].to_string(),
                selections,
                sets,
                cell_list(row.get("clear_cells"))?,
            ),
        );
    }

    if large {
        // L48 input data includes package-specific companion fields. Only
        // the receive enable and two companion park bits change here.
        state.pad_input_edge.clear();
        for pad in crate::emit::inputs::package_inputs(options.env_or("AGRV2K_DEVICE", "")).values()
        {
            let [src, dst] = pad.wires();
            if !state.pips.contains(&format!("{src}.{dst}")) {
                continue;
            }
            let clears = match (pad.x, pad.y, pad.z) {
                (14, 13, 0) => vec![(545, 64), (1009, 64)],
                (14, 13, 2) => vec![(2169, 64), (2633, 64)],
                _ => {
                    let (cx, cy, offset) = crate::emit::device::pad_config(pad.x, pad.y);
                    let width = if matches!(pad.y, 0 | 13) { 4 } else { 6 };
                    let mut bits = Vec::new();
                    for index in [pad.z + 2 * width, pad.z + 3 * width] {
                        let bank = format!("CFG_IOMUX{}", index / 6);
                        let sel = 7 * (index % 6) + 6;
                        let &(byte, mask) = state
                            .io_cells
                            .get(&(cx, cy, bank))
                            .and_then(|map| map.get(&sel))
                            .ok_or_else(|| anyhow::anyhow!("missing input park cell for {src}"))?;
                        bits.push((byte + offset, mask));
                    }
                    bits
                }
            };
            let selectors = pad.selects.map(|s| 10 * (pad.rmux % 6) + s).to_vec();
            state.pad_input_edge.insert(
                (pad.x, pad.y, pad.mux, pad.dx, pad.dy, pad.rmux),
                (
                    format!("CFG_RMUX{}", pad.rmux / 6),
                    selectors,
                    vec![pad.enable],
                    clears,
                ),
            );
        }
    }

    if q32(options) {
        let Some(q32) = q32_tables else {
            bail!("AGRV2KQ32 physical_io needs the q32_pads tables")
        };
        for (key, value) in &q32.input_edges {
            state.pad_input_edge.insert(*key, value.clone());
        }
        for (key, value) in &q32.feed_hop_codewords {
            state.padfeed_exact.insert(key.clone(), value.clone());
        }
        for (key, value) in &q32.vendor_hop_codewords {
            state.vendor_exact.insert(key.clone(), value.clone());
        }
        for key in q32.feed_hop_codewords.keys() {
            state.padfeed_unowned.shift_remove(key);
        }
        for (dx, dy, di, sx, sy, family, si) in q32.feed_hop_codewords.keys() {
            state.physical_fixed_pip.remove(&(
                (*sx, *sy, family.clone(), *si),
                (*dx, *dy, "RMUX".to_string(), *di),
            ));
        }
        for (source, destination) in &q32.fixed_hops {
            let (Some(source), Some(destination)) = (parse_wire(source), parse_wire(destination))
            else {
                bail!("q32_pads fixed hop {source}.{destination} is not a tile wire");
            };
            state.physical_fixed_pip.insert((source, destination));
        }
        for token in &state.pips {
            let destination = parse_wire(token.split_once('.').unwrap().1);
            if let Some(destination) = destination
                && destination.2 == "IOMUX"
                && q32
                    .pad_terminals
                    .contains(&(destination.0, destination.1, destination.3))
            {
                state
                    .io_pad_hops
                    .insert((destination.0, destination.1, destination.3));
            }
        }
    }
    Ok(state)
}

pub fn prepare_electrical(
    state: &mut PhysicalIoState,
    data: &Data,
    options: &Options,
) -> Result<()> {
    let pins = |value: Option<&str>| -> Vec<String> {
        value
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|pin| !pin.is_empty())
            .map(str::to_uppercase)
            .collect()
    };
    let mut requests: Vec<(String, &str)> = pins(options.raw("AGRV2K_IO_PULLUP"))
        .into_iter()
        .map(|pin| (pin, "CFG_PULL_UP"))
        .collect();
    requests.extend(
        pins(options.raw("AGRV2K_IO_OPEN_DRAIN"))
            .into_iter()
            .map(|pin| (pin, "CFG_OPEN_DRAIN")),
    );
    if requests.is_empty() {
        return Ok(());
    }
    let mut table: HashMap<(String, String), (usize, u8)> = HashMap::new();
    for row in data.chipdb_table("io_pad_electrical_L48.csv")?.rows() {
        let byte = usize::try_from(crate::py::int(row.req("raw_byte")?)?)?;
        let mask = u8::try_from(1i64 << crate::py::int(row.req("bit")?)?)?;
        table.insert(
            (row.req("pin")?.to_string(), row.req("field")?.to_string()),
            (byte, mask),
        );
    }
    for (pin, field) in requests {
        let Some(&(byte, mask)) = table.get(&(pin.clone(), field.to_string())) else {
            bail!(
                "io electrical: {pin} has no measured {field} cell in io_pad_electrical_L48.csv (fail closed; the \
                 special-function pad sites accept no such config)"
            );
        };
        state
            .electrical_used
            .push((pin, field.to_string(), byte, mask));
    }
    Ok(())
}

/// Clear-phase writes; pass the feature writer's `clearing()` form.
pub fn clear_bitstream(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &PhysicalIoState,
) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.clears {
        if byte < canvas.image.len() {
            canvas.clear(writer, byte, mask, "IO")?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn writable_bits(state: &PhysicalIoState) -> BTreeSet<Bit> {
    let mut bits: BTreeSet<Bit> = state.clears.iter().chain(&state.sets).copied().collect();
    for (_key, set_bits, clear_bits) in &state.pad_input_used {
        bits.extend(set_bits);
        bits.extend(clear_bits);
    }
    for (_pin, _field, byte, mask) in &state.electrical_used {
        bits.insert((*byte, *mask));
    }
    bits
}

pub fn emit_bitstream(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &PhysicalIoState,
) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "IO")?;
            count += 1;
        }
    }
    Ok(count)
}

fn check(canvas: &Canvas, byte: usize) -> Result<()> {
    if byte >= canvas.image.len() {
        bail!("bytearray index out of range");
    }
    Ok(())
}

/// Apply measured per-pad electrical bits after preamble regeneration.
pub fn emit_pad_electrical(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &PhysicalIoState,
) -> Result<usize> {
    for &(_, _, byte, mask) in &state.electrical_used {
        check(canvas, byte)?;
        canvas.set(writer, byte, mask, "IO")?;
    }
    Ok(state.electrical_used.len())
}

pub fn emit_pad_inputs(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &PhysicalIoState,
) -> Result<usize> {
    if state.pad_input_used.is_empty() {
        return Ok(0);
    }
    let sets: BTreeSet<Bit> = state
        .pad_input_used
        .iter()
        .flat_map(|(_, set_bits, _)| set_bits.iter().copied())
        .collect();
    let clears: BTreeSet<Bit> = state
        .pad_input_used
        .iter()
        .flat_map(|(_, _, clear_bits)| clear_bits.iter().copied())
        .collect();
    for &(byte, mask) in &clears {
        check(canvas, byte)?;
        canvas.clear(writer, byte, mask, "IO")?;
    }
    for &(byte, mask) in &sets {
        check(canvas, byte)?;
        canvas.set(writer, byte, mask, "IO")?;
    }
    Ok(sets.len() + clears.len())
}
