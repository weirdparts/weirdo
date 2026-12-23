//! Strict routed-netlist protocol for register input paths (`register_input.py`).

use super::pyval::{
    BitKey, attrs, cell_type, connections, list, list_of, obj, params, py_str, repr_opt, repr_str,
};
use anyhow::{Result, bail};
use indexmap::IndexMap;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};

const MODE_TOKENS: [&str; 9] = [
    "NONE",
    "LUT_COMPUTE_TO_FF",
    "LUT_FEEDTHROUGH_I0",
    "REGISTERED_PAD_I3",
    "DIRECT_D_I3",
    "LOCAL_QIN_I2",
    "CARRY_SUM_TO_FF",
    "UNKNOWN",
    "MALFORMED",
];
const POOL_ATTRIBUTE: &str = "AGRV2K_NATIVE_DIRECT_D_POOL";
const COUNT_ATTRIBUTE: &str = "AGRV2K_NATIVE_DIRECT_D_COUNT";
const POOL_TOKEN: &str = "X14Y11_SLICE4_7_V1";
const POOL_BELS: [&str; 4] = [
    "X14Y11_SLICE4",
    "X14Y11_SLICE5",
    "X14Y11_SLICE6",
    "X14Y11_SLICE7",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterInputRequirement {
    pub mode: String,
    pub legacy_derived: bool,
}

fn parse_binary_parameter(cell: &Value, name: &str) -> Result<i128> {
    match params(cell)
        .get(name)
        .and_then(|raw| super::pyval::int_base(&py_str(raw), 2))
    {
        Some(value) if cell.get("parameters").is_some_and(Value::is_object) => Ok(value),
        _ => bail!("register input: missing or malformed {name} parameter"),
    }
}

/// `_all_connection_bits`: named bits plus bits occurring more than once on cell pins.
pub fn all_connection_bits(module: &Value) -> HashSet<i64> {
    let mut counts: HashMap<i64, usize> = HashMap::new();
    for cell in obj(module, "cells").values() {
        for bits in connections(cell).values() {
            if let Some(bits) = bits.as_array() {
                for bit in bits {
                    if let Some(b) = int_bit(bit) {
                        *counts.entry(b).or_default() += 1;
                    }
                }
            }
        }
    }
    let mut named = HashSet::new();
    for net in obj(module, "netnames").values() {
        named.extend(list(net, "bits").iter().filter_map(int_bit));
    }
    for port in obj(module, "ports").values() {
        named.extend(list(port, "bits").iter().filter_map(int_bit));
    }
    named.extend(counts.into_iter().filter(|&(_, c)| c > 1).map(|(b, _)| b));
    named
}

/// `isinstance(bit, int)` (bools included, as in Python).
fn int_bit(value: &Value) -> Option<i64> {
    match value {
        Value::Bool(b) => Some(*b as i64),
        other => super::pyval::as_int(other),
    }
}

/// `_port_bit`: `"0"`/`"1"`, a live integer bit, or `None`.
pub fn port_bit(cell: &Value, port: &str, live_bits: &HashSet<i64>) -> Option<BitKey> {
    let conns = connections(cell);
    let bit = if let Some(index) = port.strip_prefix("I[").and_then(|p| p.strip_suffix(']')) {
        let index: usize = index.parse().unwrap_or(usize::MAX);
        if let Some(bits) = conns.get(port) {
            list_of(Some(bits)).first()
        } else {
            list_of(conns.get("I")).get(index)
        }
    } else {
        list_of(conns.get(port)).first()
    }?;
    match bit {
        Value::String(s) if s == "0" || s == "1" => Some(BitKey::Str(s.clone())),
        other => int_bit(other)
            .filter(|b| live_bits.contains(b))
            .map(BitKey::Int),
    }
}

/// `_init_depends_on(init, input_index)`.
pub fn init_depends_on(init: i128, input_index: u32) -> bool {
    for row in 0..16u32 {
        if row & (1 << input_index) != 0 {
            continue;
        }
        if (init >> row) & 1 != (init >> (row | (1 << input_index))) & 1 {
            return true;
        }
    }
    false
}

fn reject(cell_name: &str, mode: &str, reason: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "register input: cell {} mode {} is malformed: {}",
        repr_str(cell_name),
        mode,
        reason
    )
}

pub fn requirement_for_cell(
    cell_name: &str,
    cell: &Value,
    live_bits: &HashSet<i64>,
) -> Result<RegisterInputRequirement> {
    let ff_used = parse_binary_parameter(cell, "FF_USED")?;
    if ff_used != 0 && ff_used != 1 {
        return Err(reject(cell_name, "MALFORMED", "FF_USED is neither 0 nor 1"));
    }
    let init = parse_binary_parameter(cell, "INIT")? & 0xFFFF;
    let attrs = attrs(cell);
    let tagged_pad = attrs.contains_key("agrv2k_registered_pad_input");
    let tagged_direct = attrs.contains_key("agrv2k_direct_d_feedback");
    let conns = connections(cell);
    let tagged_qin = attrs.contains_key("agrv2k_local_qin_feedback");
    let carry_shape = conns.contains_key("CIN") || conns.contains_key("COUT");
    if [tagged_pad, tagged_direct, tagged_qin, carry_shape]
        .iter()
        .filter(|&&b| b)
        .count()
        > 1
    {
        return Err(reject(
            cell_name,
            "MALFORMED",
            "conflicting registered-pad, direct-D, and carry shapes",
        ));
    }
    let explicit = attrs.get("AGRV2K_REGISTER_INPUT_MODE");
    let legacy = explicit.is_none();
    let mode: String = if let Some(explicit) = explicit {
        let mode = py_str(explicit);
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
        mode
    } else if ff_used == 0 {
        "NONE".into()
    } else if tagged_pad {
        "REGISTERED_PAD_I3".into()
    } else if tagged_direct {
        "DIRECT_D_I3".into()
    } else if tagged_qin {
        "LOCAL_QIN_I2".into()
    } else if carry_shape {
        "CARRY_SUM_TO_FF".into()
    } else {
        let i: Vec<_> = (0..4)
            .map(|k| port_bit(cell, &format!("I[{k}]"), live_bits))
            .collect();
        if init == 0xAAAA && i[0].is_some() && i[1..].iter().all(Option::is_none) {
            "LUT_FEEDTHROUGH_I0".into()
        } else {
            "LUT_COMPUTE_TO_FF".into()
        }
    };
    let m = mode.as_str();
    let clk = port_bit(cell, "CLK", live_bits);
    let q = port_bit(cell, "Q", live_bits);
    let f = port_bit(cell, "F", live_bits);
    let inputs: Vec<_> = (0..4)
        .map(|k| port_bit(cell, &format!("I[{k}]"), live_bits))
        .collect();
    let d_default = attrs.get("AGRV2K_CARRY_D_DEFAULT_HIGH");
    if let Some(d) = d_default
        && (d.as_str() != Some("IMUX_UNSELECTED_HIGH_V1")
            || !carry_shape
            || !conns.contains_key("CIN")
            || ff_used != 1
            || inputs[3].is_some())
    {
        return Err(reject(cell_name, m, "malformed carry D default"));
    }
    let depends_unconnected = |init: i128| -> Option<usize> {
        (0..4).find(|&k| init_depends_on(init, k as u32) && inputs[k].is_none())
    };

    if m == "NONE" {
        if ff_used != 0 {
            return Err(reject(cell_name, m, "requires FF_USED=0"));
        }
        if tagged_pad || tagged_direct || tagged_qin {
            return Err(reject(
                cell_name,
                m,
                "special registered tag requires an active FF mode",
            ));
        }
        let cout_only = carry_shape
            && port_bit(cell, "COUT", live_bits).is_some()
            && f.is_none()
            && q.is_none();
        let required = if cout_only {
            (init & 0xff) * 0x101
        } else {
            init
        };
        for (index, input) in inputs.iter().enumerate().take(4) {
            let dedicated_cin =
                index == 2 && carry_shape && port_bit(cell, "CIN", live_bits).is_some();
            if init_depends_on(required, index as u32) && input.is_none() && !dedicated_cin {
                return Err(reject(
                    cell_name,
                    m,
                    &format!("INIT depends on unconnected I[{index}]"),
                ));
            }
        }
        return Ok(RegisterInputRequirement {
            mode,
            legacy_derived: legacy,
        });
    }
    if ff_used != 1 {
        return Err(reject(cell_name, m, "requires FF_USED=1"));
    }
    if clk.is_none() || q.is_none() {
        return Err(reject(cell_name, m, "requires connected CLK/Q"));
    }
    if f.is_some() && m != "DIRECT_D_I3" && m != "LUT_COMPUTE_TO_FF" {
        return Err(reject(cell_name, m, "requires unused F"));
    }
    match m {
        "LUT_FEEDTHROUGH_I0" => {
            if init != 0xAAAA {
                return Err(reject(cell_name, m, "requires INIT=0xAAAA"));
            }
            if inputs[0].is_none() || inputs[1..].iter().any(Option::is_some) {
                return Err(reject(cell_name, m, "requires the data net on I[0] only"));
            }
            if tagged_pad || tagged_direct || tagged_qin || carry_shape {
                return Err(reject(
                    cell_name,
                    m,
                    "cannot inherit I3, direct-D, or carry support",
                ));
            }
        }
        "REGISTERED_PAD_I3" => {
            if !tagged_pad || tagged_direct || tagged_qin || carry_shape {
                return Err(reject(
                    cell_name,
                    m,
                    "requires only the existing agrv2k_registered_pad_input tag",
                ));
            }
            if init != 0xFF00 {
                return Err(reject(
                    cell_name,
                    m,
                    "requires the qualified I[3] identity INIT=0xFF00",
                ));
            }
            if inputs[3].is_none() || inputs[..3].iter().any(Option::is_some) {
                return Err(reject(
                    cell_name,
                    m,
                    "requires the registered pad data net on I[3] only",
                ));
            }
        }
        "DIRECT_D_I3" => {
            if (!tagged_direct && legacy) || tagged_pad || tagged_qin || carry_shape {
                return Err(reject(
                    cell_name,
                    m,
                    "requires an explicit DIRECT_D_I3 mode or the existing direct-D tag",
                ));
            }
            if inputs[3].is_none() || inputs[3] != q {
                return Err(reject(cell_name, m, "requires own-Q feedback on I[3]"));
            }
            if !init_depends_on(init, 3) {
                return Err(reject(cell_name, m, "INIT does not depend on tagged I[3]"));
            }
        }
        "LOCAL_QIN_I2" => {
            if !tagged_qin || tagged_pad || tagged_direct || carry_shape {
                return Err(reject(
                    cell_name,
                    m,
                    "requires only the local Qin feedback tag",
                ));
            }
            if inputs[2].is_none() || inputs[2] != q {
                return Err(reject(cell_name, m, "requires own-Q feedback on I[2]"));
            }
            if !init_depends_on(init, 2) {
                return Err(reject(
                    cell_name,
                    m,
                    "INIT does not depend on internal C feedback",
                ));
            }
            if let Some(index) = depends_unconnected(init) {
                return Err(reject(
                    cell_name,
                    m,
                    &format!("INIT depends on unconnected I[{index}]"),
                ));
            }
        }
        "CARRY_SUM_TO_FF" => {
            if !carry_shape || tagged_pad || tagged_direct || tagged_qin {
                return Err(reject(
                    cell_name,
                    m,
                    "requires only the dedicated carry resource shape",
                ));
            }
            if inputs[3].is_none() && d_default.is_none() {
                return Err(reject(cell_name, m, "requires the carry I[3] sum selector"));
            }
        }
        "LUT_COMPUTE_TO_FF" => {
            if tagged_pad || tagged_direct || tagged_qin || carry_shape {
                return Err(reject(
                    cell_name,
                    m,
                    "cannot inherit I3, direct-D, or carry support",
                ));
            }
            if let Some(index) = depends_unconnected(init) {
                return Err(reject(
                    cell_name,
                    m,
                    &format!("INIT depends on unconnected I[{index}]"),
                ));
            }
        }
        _ => return Err(reject(cell_name, m, "unsupported protocol state")),
    }
    Ok(RegisterInputRequirement {
        mode,
        legacy_derived: legacy,
    })
}

/// `validate_module_register_inputs(module)`.
pub fn validate_module_register_inputs(
    module: &Value,
) -> Result<IndexMap<String, RegisterInputRequirement>> {
    let live_bits = all_connection_bits(module);
    let cells = obj(module, "cells");
    let mut requirements = IndexMap::new();
    for (name, cell) in cells {
        if cell_type(cell) != Some("GENERIC_SLICE") {
            continue;
        }
        requirements.insert(name.clone(), requirement_for_cell(name, cell, &live_bits)?);
    }
    for (name, requirement) in &requirements {
        if requirement.mode != "DIRECT_D_I3" {
            continue;
        }
        let cell = &cells[name];
        let q = port_bit(cell, "Q", &live_bits);
        let mut references: Vec<(String, String)> = Vec::new();
        for (user_name, user) in cells {
            for (port, bits) in connections(user) {
                for (index, bit) in list_of(Some(bits)).iter().enumerate() {
                    if Some(BitKey::of(bit)) != q {
                        continue;
                    }
                    let logical = if port == "I" {
                        format!("I[{index}]")
                    } else {
                        port.clone()
                    };
                    references.push((user_name.clone(), logical));
                }
            }
        }
        for (port_name, port) in obj(module, "ports") {
            for (index, bit) in list(port, "bits").iter().enumerate() {
                if Some(BitKey::of(bit)) == q {
                    let direction = port
                        .get("direction")
                        .map(py_str)
                        .unwrap_or_else(|| "unknown".into());
                    references.push((
                        format!("$port:{port_name}"),
                        format!("{direction}[{index}]"),
                    ));
                }
            }
        }
        references.sort();
        let mut expected = vec![
            (name.clone(), "Q".to_string()),
            (name.clone(), "I[3]".to_string()),
        ];
        expected.sort();
        if references != expected {
            return Err(reject(
                name,
                &requirement.mode,
                "requires registered Q to be local-only on the same cell's I[3]",
            ));
        }
    }
    let mut native = 0usize;
    let mut direct: Vec<(&String, &Value)> = Vec::new();
    let mut expected: BTreeSet<i64> = BTreeSet::new();
    for (name, requirement) in &requirements {
        let cell = &cells[name];
        let attrs = attrs(cell);
        if requirement.mode == "DIRECT_D_I3" {
            direct.push((name, cell));
        }
        if !attrs.contains_key(POOL_ATTRIBUTE) && !attrs.contains_key(COUNT_ATTRIBUTE) {
            continue;
        }
        native += 1;
        if requirement.mode != "DIRECT_D_I3" {
            bail!(
                "register input: native direct-D pool member {} is not DIRECT_D_I3",
                repr_str(name)
            );
        }
        if attrs.get(POOL_ATTRIBUTE).and_then(Value::as_str) != Some(POOL_TOKEN) {
            bail!(
                "register input: native direct-D pool member {} has unknown capability {}",
                repr_str(name),
                repr_opt(attrs.get(POOL_ATTRIBUTE))
            );
        }
        let count = attrs.get(COUNT_ATTRIBUTE).map(py_str).unwrap_or_default();
        if !matches!(count.as_str(), "1" | "2" | "3") {
            bail!(
                "register input: native direct-D pool member {} has malformed count {}",
                repr_str(name),
                repr_str(&count)
            );
        }
        expected.insert(count.parse().unwrap());
        if attrs.get("agrv2k_direct_d_origin").and_then(Value::as_str)
            != Some("qin-pack-inferred-own-q")
        {
            bail!(
                "register input: native direct-D pool member {} lacks inferred own-Q provenance",
                repr_str(name)
            );
        }
    }
    if native > 0 {
        let single: BTreeSet<i64> = [direct.len() as i64].into();
        if expected != single || !(1..=3).contains(&direct.len()) {
            let declared = if expected.is_empty() {
                "no count".to_string()
            } else {
                expected
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            bail!(
                "register input: native direct-D composition declares {} but contains {} DIRECT_D_I3 cell(s); only exact 1..3-cell compositions are qualified",
                declared,
                direct.len()
            );
        }
        let mut occupied: Vec<String> = Vec::new();
        for (name, cell) in &direct {
            let bel = attrs(cell)
                .get("NEXTPNR_BEL")
                .map(py_str)
                .unwrap_or_default();
            if !POOL_BELS.contains(&bel.as_str()) {
                let shown = if bel.is_empty() {
                    "unbound".to_string()
                } else {
                    bel.clone()
                };
                bail!(
                    "register input: native direct-D cell {} at {} is outside X14Y11_SLICE4..7",
                    repr_str(name),
                    repr_str(&shown)
                );
            }
            occupied.push(bel);
        }
        let duplicates: BTreeSet<&String> = occupied
            .iter()
            .filter(|b| occupied.iter().filter(|o| o == b).count() > 1)
            .collect();
        if !duplicates.is_empty() {
            bail!(
                "register input: native direct-D composition duplicates site(s) {}",
                duplicates
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
    }
    Ok(requirements)
}
