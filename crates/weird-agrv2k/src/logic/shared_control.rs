//! Typed, fail-closed protocol for slice-shared register controls (`shared_control.py`).

use super::pyval::{attrs, cell_type, connections, obj, params, py_str, repr_str};
use crate::options::Options;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use serde_json::Value;

const MODE_TOKENS: [&str; 5] = [
    "NONE",
    "ASYNC_CLEAR_POS_ZERO",
    "CLOCK_ENABLE_POS",
    "UNKNOWN",
    "MALFORMED",
];
const PORT_TOKENS: [&str; 10] = [
    "ARST", "R", "ASET", "SET", "CE", "EN", "SRST", "SCLR", "SLOAD", "ALOAD",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedControlRequirement {
    pub mode: String,
    pub legacy_derived: bool,
    pub enable_net: Option<String>,
    pub async_clear_net: Option<String>,
}

impl SharedControlRequirement {
    /// A physical shared control this flow refuses.
    pub fn active(&self, options: &Options) -> bool {
        self.mode == "ASYNC_CLEAR_POS_ZERO"
            && options.env("AGRV2K_SHARED_CONTROL_ASYNC_CLEAR").is_none()
    }
}

fn ff_used(cell: &Value) -> Result<i128> {
    let parsed = cell
        .get("parameters")
        .filter(|p| p.is_object())
        .and_then(|_| params(cell).get("FF_USED"))
        .and_then(|raw| super::pyval::int_base(&py_str(raw), 2));
    match parsed {
        Some(value) => Ok(value),
        None => bail!("shared control: missing or malformed FF_USED parameter"),
    }
}

fn reject(cell_name: &str, mode: &str, reason: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "shared control: cell {} mode {} is malformed: {}",
        repr_str(cell_name),
        mode,
        reason
    )
}

pub fn requirement_for_cell(cell_name: &str, cell: &Value) -> Result<SharedControlRequirement> {
    let attrs = attrs(cell);
    let conns = connections(cell);
    let explicit = attrs.get("AGRV2K_SHARED_CONTROL_MODE");
    let legacy = explicit.is_none();
    let mode = explicit.map(py_str).unwrap_or_else(|| "NONE".into());
    if !MODE_TOKENS.contains(&mode.as_str()) {
        return Err(reject(
            cell_name,
            "UNKNOWN",
            &format!("unknown protocol token {}", repr_str(&mode)),
        ));
    }
    if mode == "UNKNOWN" || mode == "MALFORMED" {
        return Err(reject(
            cell_name,
            &mode,
            "explicit fail-closed protocol state",
        ));
    }
    let present: Vec<&str> = PORT_TOKENS
        .iter()
        .copied()
        .filter(|p| conns.contains_key(*p))
        .collect();
    let net = |attribute: &str| -> Option<String> {
        attrs
            .get(attribute)
            .filter(|v| super::pyval::truthy(Some(v)))
            .map(py_str)
    };
    match mode.as_str() {
        "CLOCK_ENABLE_POS" => {
            if !present.is_empty() {
                return Err(reject(
                    cell_name,
                    &mode,
                    &format!(
                        "a packed clock-enable slice must carry no control port, found: {}",
                        present.join(", ")
                    ),
                ));
            }
            if ff_used(cell)? != 1 {
                return Err(reject(cell_name, &mode, "requires FF_USED=1"));
            }
            let Some(enable) = net("AGRV2K_CLOCK_ENABLE_NET") else {
                return Err(reject(
                    cell_name,
                    &mode,
                    "requires a AGRV2K_CLOCK_ENABLE_NET attribute naming the enable net",
                ));
            };
            Ok(SharedControlRequirement {
                mode,
                legacy_derived: legacy,
                enable_net: Some(enable),
                async_clear_net: None,
            })
        }
        "ASYNC_CLEAR_POS_ZERO" => {
            if !present.is_empty() {
                return Err(reject(
                    cell_name,
                    &mode,
                    &format!(
                        "a packed async-clear slice must carry no control port, found: {}",
                        present.join(", ")
                    ),
                ));
            }
            if ff_used(cell)? != 1 {
                return Err(reject(cell_name, &mode, "requires FF_USED=1"));
            }
            let Some(net) = net("AGRV2K_ASYNC_CLEAR_NET") else {
                return Err(reject(
                    cell_name,
                    &mode,
                    "requires a AGRV2K_ASYNC_CLEAR_NET attribute naming the async-clear net",
                ));
            };
            Ok(SharedControlRequirement {
                mode,
                legacy_derived: legacy,
                enable_net: None,
                async_clear_net: Some(net),
            })
        }
        _ => {
            if !present.is_empty() {
                return Err(reject(
                    cell_name,
                    &mode,
                    &format!(
                        "inactive attribute disagrees with present control port(s): {}",
                        present.join(", ")
                    ),
                ));
            }
            Ok(SharedControlRequirement {
                mode: "NONE".into(),
                legacy_derived: legacy,
                enable_net: None,
                async_clear_net: None,
            })
        }
    }
}

/// `validate_module_shared_controls(module)`.
pub fn validate_module_shared_controls(
    module: &Value,
) -> Result<IndexMap<String, SharedControlRequirement>> {
    let mut requirements = IndexMap::new();
    for (name, cell) in obj(module, "cells") {
        if cell_type(cell) != Some("GENERIC_SLICE") {
            continue;
        }
        requirements.insert(name.clone(), requirement_for_cell(name, cell)?);
    }
    Ok(requirements)
}
