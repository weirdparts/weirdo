//! Native clock-enable group stamping and selective lowering
//! (`synth/selective_enable.py`) and `cli._native_enable_qin_safe`.

#[cfg(not(feature = "ordered"))]
use super::ShiftRemove as _;
use super::pyjson::{self, is_int};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The attribute carrying a DFFE's stable enable-group identifier.
pub const ENABLE_GROUP_ATTRIBUTE: &str = "AGRV2K_ENABLE_GROUP_ID";
const NATIVE_ENABLE_ATTRIBUTES: [&str; 3] = [
    ENABLE_GROUP_ATTRIBUTE,
    "AGRV2K_SHARED_CONTROL_MODE",
    "AGRV2K_CLOCK_ENABLE_NET",
];

fn scalar_int(name: &str, cell: &Value, port: &str) -> Result<i64> {
    match pyjson::conn(cell, port) {
        [b] if is_int(b) => Ok(b.as_i64().unwrap()),
        _ => bail!("DFFE '{name}' requires exactly one integer bit on {port}"),
    }
}

fn scalar_data(name: &str, cell: &Value, port: &str) -> Result<Value> {
    match pyjson::conn(cell, port) {
        [b] if is_int(b) || b == "0" || b == "1" => Ok(b.clone()),
        _ => bail!("DFFE '{name}' requires exactly one integer bit or constant on {port}"),
    }
}

/// Stable group ID for one module and one exact synthesized enable bit.
pub fn enable_group_id(module: &str, enable_bit: i64) -> String {
    let digest = Sha256::digest(format!("{module}\0{enable_bit}").as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn modules(document: &mut Value) -> Result<&mut Map<String, Value>> {
    document
        .get_mut("modules")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| anyhow!("JSON document has no modules object"))
}

fn sorted_keys(map: &Map<String, Value>) -> Vec<String> {
    let mut k: Vec<String> = map.keys().cloned().collect();
    k.sort();
    k
}

/// `stamp_enable_groups`: stamp every non-constant-EN DFFE with its group
/// ID in place; returns group ID -> DFFE count.
pub fn stamp_enable_groups(document: &mut Value) -> Result<BTreeMap<String, usize>> {
    let modules = modules(document)?;
    let mut counts = BTreeMap::new();
    for module_name in sorted_keys(modules) {
        let cells = modules[&module_name]
            .get_mut("cells")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| anyhow!("module '{module_name}' has no cells object"))?;
        for cell_name in sorted_keys(cells) {
            let cell = cells.get_mut(&cell_name).unwrap();
            if pyjson::cell_type(cell) != Some("DFFE") {
                continue;
            }
            let en = pyjson::conn(cell, "EN");
            if en == [json!("0")] || en == [json!("1")] {
                continue;
            }
            let enable_bit = scalar_int(&cell_name, cell, "EN")?;
            scalar_int(&cell_name, cell, "CLK")?;
            scalar_data(&cell_name, cell, "D")?;
            scalar_int(&cell_name, cell, "Q")?;
            let group_id = enable_group_id(&module_name, enable_bit);
            let attrs = pyjson::setdefault_obj(cell, "attributes")
                .map_err(|_| anyhow!("DFFE '{cell_name}' has non-object attributes"))?;
            if let Some(previous) = attrs.get(ENABLE_GROUP_ATTRIBUTE)
                && !previous.is_null()
                && pyjson::py_str(previous) != group_id
            {
                bail!("DFFE '{cell_name}' has conflicting {ENABLE_GROUP_ATTRIBUTE}");
            }
            attrs.insert(
                ENABLE_GROUP_ATTRIBUTE.into(),
                Value::String(group_id.clone()),
            );
            *counts.entry(group_id).or_insert(0) += 1;
        }
    }
    Ok(counts)
}

fn used_max(module: &Value) -> i64 {
    let mut bits = Vec::new();
    for cell in pyjson::sub(module, "cells")
        .into_iter()
        .flat_map(|c| c.values())
    {
        for b in pyjson::sub(cell, "connections")
            .into_iter()
            .flat_map(|c| c.values())
        {
            bits.extend(b.as_array().into_iter().flatten().filter_map(Value::as_i64));
        }
    }
    for group in ["netnames", "ports"] {
        for item in pyjson::sub(module, group)
            .into_iter()
            .flat_map(|g| g.values())
        {
            bits.extend(
                item.get("bits")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64),
            );
        }
    }
    bits.into_iter().max().unwrap_or(0)
}

/// `lower_selected_enable_groups`: lower the DFFEs of the selected
/// `{module: {enable bits}}` to a plain DFF fed by an `EN ? D : Q` LUT.
pub fn lower_selected_enable_groups(
    document: &mut Value,
    selected: &BTreeMap<String, BTreeSet<i64>>,
) -> Result<BTreeMap<String, usize>> {
    let modules = modules(document)?;
    let unknown: Vec<&String> = selected
        .keys()
        .filter(|m| !modules.contains_key(*m))
        .collect();
    if !unknown.is_empty() {
        bail!(
            "reset_enable_mapping names missing modules: {}",
            unknown
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let mut result = BTreeMap::new();
    for (module_name, wanted) in selected {
        if wanted.is_empty() {
            continue;
        }
        let module = modules.get_mut(module_name).unwrap();
        let mut next_bit = used_max(module) + 1;
        let cells = module
            .get_mut("cells")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| anyhow!("module '{module_name}' has no cells object"))?;
        let mut matches: BTreeMap<i64, Vec<String>> =
            wanted.iter().map(|b| (*b, Vec::new())).collect();
        for cell_name in sorted_keys(cells) {
            let cell = &cells[&cell_name];
            if pyjson::cell_type(cell) != Some("DFFE") {
                continue;
            }
            let Some(en) = cell
                .get("connections")
                .and_then(|c| c.get("EN"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            if en.len() == 1 && en[0].as_i64().is_some_and(|b| wanted.contains(&b)) {
                let enable_bit = scalar_int(&cell_name, cell, "EN")?;
                scalar_int(&cell_name, cell, "CLK")?;
                scalar_data(&cell_name, cell, "D")?;
                scalar_int(&cell_name, cell, "Q")?;
                matches.get_mut(&enable_bit).unwrap().push(cell_name);
            } else if en
                .iter()
                .any(|b| b.as_i64().is_some_and(|b| wanted.contains(&b)))
            {
                bail!("selected DFFE '{cell_name}' has ambiguous EN width");
            }
        }
        let missing: Vec<String> = matches
            .iter()
            .filter(|(_, n)| n.is_empty())
            .map(|(b, _)| b.to_string())
            .collect();
        if !missing.is_empty() {
            bail!(
                "reset_enable_mapping['{module_name}'] did not match DFFE.EN bit(s): {}",
                missing.join(", ")
            );
        }
        for (enable_bit, names) in matches {
            let group_id = enable_group_id(module_name, enable_bit);
            for cell_name in names {
                let cell = &cells[&cell_name];
                let old_d = scalar_data(&cell_name, cell, "D")?;
                let clk = scalar_int(&cell_name, cell, "CLK")?;
                let q = scalar_int(&cell_name, cell, "Q")?;
                let hold_d = next_bit;
                next_bit += 1;
                let mut attrs = cell.get("attributes").cloned().unwrap_or_else(|| json!({}));
                if let Some(a) = attrs.as_object_mut() {
                    for k in NATIVE_ENABLE_ATTRIBUTES {
                        a.shift_remove(k);
                    }
                }
                let src = attrs.get("src").cloned();
                let cell = cells.get_mut(&cell_name).unwrap();
                cell["type"] = json!("DFF");
                cell["attributes"] = attrs;
                cell["connections"] = json!({"CLK": [clk], "D": [hold_d], "Q": [q]});
                cell["port_directions"] = json!({"CLK": "input", "D": "input", "Q": "output"});
                let stem = format!("{cell_name}$enable_hold");
                let (mut lut_name, mut index) = (stem.clone(), 0);
                while cells.contains_key(&lut_name) {
                    index += 1;
                    lut_name = format!("{stem}${index}");
                }
                let mut lut_attrs = Map::new();
                if let Some(src) = src {
                    lut_attrs.insert("src".into(), src);
                }
                cells.insert(
                    lut_name,
                    json!({
                        "type": "LUT",
                        "parameters": {"K": pyjson::K4, "INIT": "1100101011001010"},
                        "attributes": lut_attrs,
                        "connections": {"I": [q, old_d, enable_bit, "0"], "Q": [hold_d]},
                        "port_directions": {"I": "input", "Q": "output"},
                    }),
                );
                *result.entry(group_id.clone()).or_insert(0) += 1;
            }
        }
    }
    Ok(result)
}

/// `lower_enable_group_ids`: lower the groups named by stamped IDs.
pub fn lower_enable_group_ids(
    document: &mut Value,
    group_ids: &[String],
) -> Result<BTreeMap<String, usize>> {
    let wanted: BTreeSet<&String> = group_ids.iter().collect();
    if wanted.is_empty() {
        bail!("group_ids must not be empty");
    }
    for g in &wanted {
        if g.len() != 16 || !g.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
            bail!("invalid enable group ID {}", super::pcf::py_repr(g));
        }
    }
    let modules = modules(document)?;
    let mut selected: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    let mut found: HashSet<String> = HashSet::new();
    for module_name in sorted_keys(modules) {
        let cells = modules[&module_name]
            .get("cells")
            .and_then(Value::as_object)
            .ok_or_else(|| anyhow!("module '{module_name}' has no cells object"))?;
        for cell_name in sorted_keys(cells) {
            let cell = &cells[&cell_name];
            if pyjson::cell_type(cell) != Some("DFFE") {
                continue;
            }
            let Some(Value::String(group_id)) = cell
                .get("attributes")
                .and_then(|a| a.get(ENABLE_GROUP_ATTRIBUTE))
            else {
                continue;
            };
            if !wanted.contains(group_id) {
                continue;
            }
            let enable_bit = scalar_int(&cell_name, cell, "EN")?;
            if *group_id != enable_group_id(&module_name, enable_bit) {
                bail!("DFFE '{cell_name}' has stale or conflicting {ENABLE_GROUP_ATTRIBUTE}");
            }
            selected
                .entry(module_name.clone())
                .or_default()
                .insert(enable_bit);
            found.insert(group_id.clone());
        }
    }
    let missing: Vec<&str> = wanted
        .iter()
        .filter(|g| !found.contains(**g))
        .map(|g| g.as_str())
        .collect();
    if !missing.is_empty() {
        bail!(
            "requested enable group(s) not found in archived DFFE snapshot: {}",
            missing.join(", ")
        );
    }
    for (module_name, bits) in &selected {
        for (cell_name, cell) in modules[module_name]["cells"].as_object().unwrap() {
            if pyjson::cell_type(cell) != Some("DFFE") {
                continue;
            }
            let Some(en) = cell
                .get("connections")
                .and_then(|c| c.get("EN"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            let [bit] = en.as_slice() else { continue };
            let Some(bit) = bit.as_i64().filter(|b| bits.contains(b)) else {
                continue;
            };
            let expected = enable_group_id(module_name, bit);
            if cell
                .get("attributes")
                .and_then(|a| a.get(ENABLE_GROUP_ATTRIBUTE))
                .and_then(Value::as_str)
                != Some(expected.as_str())
            {
                bail!(
                    "DFFE '{cell_name}' is missing or has stale {ENABLE_GROUP_ATTRIBUTE} for selected EN bit {bit}"
                );
            }
        }
    }
    lower_selected_enable_groups(document, &selected)
}

/// `cli._native_enable_qin_safe`: false when a DFFE's own-Q loop would run
/// over general routing (local Qin disabled).
pub fn native_enable_qin_safe(snapshot: Option<&Value>, local_qin: bool) -> bool {
    if local_qin {
        return true;
    }
    let Some(data) = snapshot else { return true };
    for module in pyjson::sub(data, "modules")
        .into_iter()
        .flat_map(|m| m.values())
    {
        let cells = pyjson::sub(module, "cells");
        let mut enabled_by_d: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
        for cell in cells.into_iter().flat_map(|c| c.values()) {
            if pyjson::cell_type(cell) != Some("DFFE") {
                continue;
            }
            if let ([d], [q]) = (pyjson::conn(cell, "D"), pyjson::conn(cell, "Q"))
                && let (Some(d), Some(q)) = (d.as_i64(), q.as_i64())
            {
                enabled_by_d.entry(d).or_default().push(q);
            }
        }
        for cell in cells.into_iter().flat_map(|c| c.values()) {
            if pyjson::cell_type(cell) != Some("LUT") {
                continue;
            }
            let Some(out) = (match pyjson::conn(cell, "Q") {
                [o] => o.as_i64(),
                _ => None,
            }) else {
                continue;
            };
            let inputs = pyjson::conn(cell, "I");
            if enabled_by_d
                .get(&out)
                .into_iter()
                .flatten()
                .any(|q| inputs.contains(&json!(q)))
            {
                return false;
            }
        }
    }
    true
}
