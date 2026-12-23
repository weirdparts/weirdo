//! Physical package I/O and MCU-edge features (`features/physical_io.py`, `io_emit.py`,
//! `features/mcu_gpio.py`, `features/mcu_ahb.py`).

pub mod io_emit;
pub mod mcu_ahb;
pub mod mcu_gpio;
pub mod physical_io;

use anyhow::{Result, bail};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub use crate::cells::Bit;

/// `(x, y, family, index)` as returned by `parse_wire` / `exact_wire`.
pub type Wire = (i32, i32, String, i32);
/// `source + destination`: the 8-tuple pip key used by every exact table.
pub type PipKey = (Wire, Wire);

static PARSE_WIRE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_([A-Za-z]+)(\d+)").unwrap());
static EXACT_WIRE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_([A-Za-z_]+?)0*(\d+)$").unwrap());

fn int32(text: &str) -> Result<i32> {
    Ok(i32::try_from(crate::py::int(text)?)?)
}

/// `physical_io.parse_wire`: a prefix match, `None` when the text is not a tile wire.
pub fn parse_wire(wire: &str) -> Option<Wire> {
    let c = PARSE_WIRE.captures(wire)?;
    Some((
        c[1].parse().ok()?,
        c[2].parse().ok()?,
        c[3].to_string(),
        c[4].parse().ok()?,
    ))
}

/// `mcu_ahb.exact_wire`.
pub fn exact_wire(text: &str) -> Result<Wire> {
    let Some(c) = EXACT_WIRE.captures(text) else {
        bail!("bad exact MCU corridor wire: {text}")
    };
    Ok((
        int32(&c[1])?,
        int32(&c[2])?,
        c[3].to_string(),
        int32(&c[4])?,
    ))
}

/// `(byte, mask)` from integer fields.
fn bit(byte: i64, mask: i64) -> Result<Bit> {
    Ok((usize::try_from(byte)?, u8::try_from(mask)?))
}

/// `tuple(int(item) for item in text.split(sep) if item)`.
fn int_list(text: &str, sep: char) -> Result<Vec<i32>> {
    text.split(sep)
        .filter(|item| !item.is_empty())
        .map(int32)
        .collect()
}

/// Python truthiness of a JSON value.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// `module.get("cells", {}).values()`.
fn cells(module: &Value) -> impl Iterator<Item = &Value> {
    module
        .get("cells")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|cells| cells.values())
}

fn cell_type(cell: &Value) -> Option<&str> {
    cell.get("type").and_then(Value::as_str)
}
