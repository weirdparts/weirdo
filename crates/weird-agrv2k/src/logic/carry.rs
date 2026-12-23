//! Dedicated-carry slice selectors and emission (`carry.py`).

use super::pyval::{attrs, cell_type, connections, obj, params, py_str, truthy};
use super::register_input::init_depends_on;
use crate::canvas::Canvas;
use crate::cells::CellMap;
use crate::data::Data;
use crate::options::Options;
use crate::ownership::Writer;
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

/// `slice_cfg.csv`: `(x, y, feature) -> (byte, mask)`.
pub type SliceConfig = HashMap<(i64, i64, String), (usize, u8)>;

#[derive(Clone, Debug, Default)]
pub struct CarryState {
    pub sets: Vec<(usize, u8)>,
    pub clears: Vec<(usize, u8)>,
    pub default_high_fields: Vec<(usize, u8)>,
    pub ordinary_cin_fields: Vec<(usize, u8)>,
}

/// `CarryFeature.load_slice_config(chipdb_root)`.
pub fn load_slice_config(data: &Data) -> Result<SliceConfig> {
    let path = data.chipdb_path("slice_cfg.csv");
    if !path.exists() {
        bail!(
            "carry requires chipdb/slice_cfg.csv; refusing to continue without release slice selectors"
        );
    }
    let table = data.table(&path)?;
    let mut fields = HashMap::new();
    for row in table.rows() {
        let key = (
            crate::py::int(row.req("x")?)?,
            crate::py::int(row.req("y")?)?,
            row.req("feature")?.to_string(),
        );
        fields.insert(
            key,
            (
                crate::py::int(row.req("byte")?)? as usize,
                crate::py::int(row.req("mask")?)? as u8,
            ),
        );
    }
    Ok(fields)
}

/// `CarryFeature.load_qualified_sites(chipdb_root)`.
pub fn load_qualified_sites(data: &Data) -> Result<HashSet<(i64, i64)>> {
    let path = data.chipdb_path("carry_qualified_sites.csv");
    if !path.exists() {
        return Ok(HashSet::new());
    }
    let table = data.table(&path)?;
    let mut sites = HashSet::new();
    for row in table.rows() {
        sites.insert((
            crate::py::int(row.req("x")?)?,
            crate::py::int(row.req("y")?)?,
        ));
    }
    Ok(sites)
}

pub fn require(fields: &SliceConfig, x: i64, y: i64, z: i64, feature: &str) -> Result<(usize, u8)> {
    match fields.get(&(x, y, feature.to_string())) {
        Some(&bit) => Ok(bit),
        None => bail!(
            "carry: slice_cfg.csv has no {feature} cell at X{x}Y{y} slice{z}; refusing to emit a slice whose input controls would be left at their base-image value"
        ),
    }
}

static SLICE_BEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_(?:DUAL_)?SLICE(\d+)").unwrap());

fn binary(value: &Value) -> Result<i128> {
    let text = py_str(value);
    super::pyval::int_base(&text, 2)
        .ok_or_else(|| anyhow::anyhow!("invalid literal for int() with base 2: '{text}'"))
}

/// `CarryFeature.prepare(module, fields, cell_map, chipdb_root)`.
pub fn prepare(
    module: &Value,
    fields: &SliceConfig,
    cell_map: &CellMap,
    data: &Data,
    options: &Options,
) -> Result<CarryState> {
    let wide_sites = load_qualified_sites(data)?;
    let wide_enabled = options.env_or("AGRV2K_CARRY_WIDE_CORRIDOR", "1") != "0";
    let wide_cap = if wide_enabled && !wide_sites.is_empty() {
        16
    } else {
        9
    };
    super::carry_validate::validate_routed_carry(module, &wide_sites, wide_cap, options)?;
    let mut state = CarryState::default();
    for cell in obj(module, "cells").values() {
        let ty = cell_type(cell);
        if !matches!(ty, Some("GENERIC_SLICE" | "AGRV2K_DUAL_LUT_CONST")) {
            continue;
        }
        let bel = attrs(cell)
            .get("NEXTPNR_BEL")
            .and_then(Value::as_str)
            .unwrap_or("");
        let Some(caps) = SLICE_BEL.captures(bel) else {
            bail!("carry: cell has no slice NEXTPNR_BEL {bel:?}")
        };
        let n = |i: usize| caps[i].parse::<i64>().unwrap_or(i64::MAX);
        let (x, y, z) = (n(1), n(2), n(3));
        let conns = connections(cell);
        let has_cin = truthy(conns.get("CIN"));
        let has_cout = truthy(conns.get("COUT"));
        if !has_cin && !has_cout && ty == Some("GENERIC_SLICE") {
            let init = params(cell).get("INIT").map(binary).transpose()?;
            let Some(init) = init else {
                bail!("carry: GENERIC_SLICE has no INIT parameter")
            };
            if init_depends_on(init, 2) {
                let bit = require(fields, x, y, z, &format!("CFG_LUTCMUX[{}]", 2 * z + 1))?;
                state.clears.push(bit);
                state.ordinary_cin_fields.push(bit);
            }
        }
        if attrs(cell).contains_key("AGRV2K_CARRY_D_DEFAULT_HIGH") {
            let selectors: Vec<Option<(usize, u8)>> = (36..48)
                .map(|s| cell_map.get(x as i32, y as i32, &format!("CFG_IMUX{z}"), s))
                .collect();
            let distinct: HashSet<_> = selectors.iter().collect();
            let bad = selectors.iter().any(Option::is_none)
                || distinct.len() != 12
                || selectors
                    .iter()
                    .flatten()
                    .any(|&(_, mask)| mask == 0 || mask & (mask - 1) != 0);
            if bad {
                bail!(
                    "carry local inputs lack twelve distinct D-selector bits at X{x}Y{y}_SLICE{z}"
                );
            }
            state
                .default_high_fields
                .extend(selectors.into_iter().flatten());
        }
        if let Some(crl) = attrs(cell).get("AGRV2K_CARRY_CRL")
            && binary(crl)? != 0
        {
            if has_cin || has_cout {
                bail!("AGRV2K_CARRY_CRL is only valid on a plain non-carry slice");
            }
            let Some(&bit) = fields.get(&(x, y, format!("CFG_CARRY_CRL[{z}]"))) else {
                bail!("missing CFG_CARRY_CRL[{z}] at X{x}Y{y}");
            };
            state.sets.push(bit);
        }
        if has_cin || has_cout {
            for feature in [
                format!("CFG_LUTCMUX[{}]", 2 * z),
                format!("CFG_LUTCMUX[{}]", 2 * z + 1),
                format!("CFG_BYPASSEN[{z}]"),
                format!("CFG_CARRY_CRL[{z}]"),
            ] {
                state.clears.push(require(fields, x, y, z, &feature)?);
            }
            state.sets.push(require(
                fields,
                x,
                y,
                z,
                &format!("CFG_LUTCMUX[{}]", 2 * z + 1),
            )?);
        }
        if has_cin
            && let Some(bypass) = params(cell).get("BYPASSEN")
            && binary(bypass)? != 0
        {
            state
                .sets
                .push(require(fields, x, y, z, &format!("CFG_BYPASSEN[{z}]"))?);
        }
    }
    Ok(state)
}

pub fn clear_bitstream(canvas: &mut Canvas, writer: &Writer, state: &CarryState) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.default_high_fields {
        if byte >= canvas.image.len() {
            bail!("carry D-selector field lies outside the image");
        }
        canvas.clear(writer, byte, mask, "CARRY_D_DEFAULT")?;
        count += 1;
    }
    for &(byte, mask) in &state.clears {
        if byte < canvas.image.len() {
            canvas.clear(writer, byte, mask, "LUT")?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn writable_bits(state: &CarryState) -> Vec<(usize, u8)> {
    let set: BTreeSet<(usize, u8)> = state
        .clears
        .iter()
        .chain(&state.sets)
        .chain(&state.default_high_fields)
        .copied()
        .collect();
    set.into_iter().collect()
}

/// `CarryFeature.audit_bitstream`.
pub fn audit_bitstream(image: &[u8], state: &CarryState) -> Result<()> {
    for &(byte, mask) in &state.ordinary_cin_fields {
        if byte >= image.len() || image[byte] & mask != 0 {
            bail!("ordinary slice still selects dedicated carry input in the final image");
        }
    }
    for &(byte, mask) in &state.default_high_fields {
        if byte >= image.len() || image[byte] & mask != 0 {
            bail!("carry local-input D selector is not unselected in the final image");
        }
    }
    Ok(())
}

pub fn emit_bitstream(canvas: &mut Canvas, writer: &Writer, state: &CarryState) -> Result<usize> {
    audit_bitstream(&canvas.image, state)?;
    let mut count = 0;
    for &(byte, mask) in &state.default_high_fields {
        canvas
            .ownership
            .touch_feature(writer, byte, mask, "CARRY_D_DEFAULT")?;
        count += 1;
    }
    for &(byte, mask) in &state.sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "LUT")?;
            count += 1;
        }
    }
    Ok(count)
}
