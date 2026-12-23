//! Per-tile shared-control selector bits (`control_encode.py`).

use crate::data::Data;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;

const BRAM_COLUMN_X: i64 = 13;
const LEFT_COLUMN_BIT_SHIFT: i64 = 18 * 8;

fn family_row(family: &str, line: i64) -> Option<i64> {
    match (family, line) {
        ("clock_enable", 1) => Some(32),
        ("clock_enable", 0) => Some(35),
        ("sync" | "async_clear", 1) => Some(33),
        ("sync" | "async_clear", 0) => Some(34),
        _ => None,
    }
}

fn known_family(family: &str) -> bool {
    matches!(family, "clock_enable" | "sync" | "async_clear")
}

fn source_column(family: &str, source: &str) -> Option<i64> {
    if family == "async_clear" {
        return (source == "ctrl_a").then_some(29);
    }
    match source {
        "ctrl_a" => Some(33),
        "ctrl_b" => Some(32),
        "constant" => Some(31),
        _ => None,
    }
}

pub fn tile_bit_base(x: i64, y: i64) -> i64 {
    let base = 779736 - y * 63104 - x * 36;
    if x < BRAM_COLUMN_X {
        base + LEFT_COLUMN_BIT_SHIFT
    } else {
        base
    }
}

pub fn bit_position(x: i64, y: i64, row: i64, column: i64) -> Result<(usize, u8)> {
    let index = tile_bit_base(x, y) + row * 928 - (column - 31);
    if index < 0 {
        bail!("tile ({x},{y}) row {row} column {column} is before the image");
    }
    Ok(((index / 8) as usize, 0x80u8 >> (index % 8)))
}

/// `ControlAssignment(x, y, family, line, source).bit()`.
pub fn assignment_bit(
    x: i64,
    y: i64,
    family: &str,
    line: i64,
    source: &str,
) -> Result<(usize, u8)> {
    if !known_family(family) {
        bail!("unknown control family '{family}'");
    }
    let Some(row) = family_row(family, line) else {
        bail!("family {family} has no line {line}")
    };
    let Some(column) = source_column(family, source) else {
        bail!("unknown source position '{source}'")
    };
    bit_position(x, y, row, column)
}

fn zblock(z: i64) -> i64 {
    if z < 8 { z } else { z + 1 }
}

pub fn slice_line_bit(x: i64, y: i64, z: i64, family: &str) -> Result<(usize, u8)> {
    let offset = match family {
        "clock_enable" => 1,
        "sync" => 0,
        _ => bail!("unknown control family '{family}'"),
    };
    if !(0..16).contains(&z) {
        bail!("slice z={z} is outside 0..15");
    }
    bit_position(x, y, 4 * zblock(z) + offset, 32)
}

pub fn slice_bypass_bit(x: i64, y: i64, z: i64) -> Result<(usize, u8)> {
    if !(0..16).contains(&z) {
        bail!("slice z={z} is outside 0..15");
    }
    bit_position(x, y, 4 * zblock(z) + 3, 32)
}

pub fn slice_line_confidence(family: &str) -> &'static str {
    if family == "clock_enable" {
        "exact"
    } else {
        "undetermined"
    }
}

/// `ctrlmux_source_sel.csv`: `{(instance, source_res): (lo, hi)}`.
pub fn source_table(data: &Data) -> Result<HashMap<(i64, String), (i64, i64)>> {
    let table = data.table(&data.engine.join("ctrlmux_source_sel.csv"))?;
    let mut out = HashMap::new();
    for row in table.rows() {
        let key = (
            crate::py::int(row.req("ctrl_instance")?)?,
            row.req("source_res")?.to_string(),
        );
        out.insert(
            key,
            (
                crate::py::int(row.req("sel_lo")?)?,
                crate::py::int(row.req("sel_hi")?)?,
            ),
        );
    }
    Ok(out)
}

pub fn ctrlmux_source_sels(
    table: &HashMap<(i64, String), (i64, i64)>,
    instance: i64,
    source_res: &str,
) -> Result<(i64, i64)> {
    table
        .get(&(instance, source_res.to_string()))
        .copied()
        .with_context(|| format!("no recorded CtrlMUX{instance} position for source {source_res}"))
}
