//! `engine/qin_pack.py`: the pre-nextpnr JSON pass for registered feedback,
//! characterized pad inputs and BRAM terminals.

use super::Report;
#[cfg(not(feature = "ordered"))]
use super::ShiftRemove as _;
use super::pyjson::{self, K4, Row, conn, is_int, read_csv, s};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

/// The environment `qin_pack.py` reads (each `None` when unset).
#[derive(Clone, Debug, Default)]
pub struct QinEnv {
    /// `AGRV2K_NATIVE_ENABLE_LOCAL_QIN`.
    pub native_enable_local_qin: Option<String>,
    /// `AGRV2K_SHARED_CONTROL_ENABLE`.
    pub shared_control_enable: Option<String>,
    /// `AGRV2K_SHARED_CONTROL_ASYNC_CLEAR` (only presence matters).
    pub shared_control_async_clear: Option<String>,
    /// `AGRV2K_NO_BRAM_NARROW_WRITE`.
    pub no_bram_narrow_write: Option<String>,
    /// `AGRV2K_PCF_JSON`.
    pub pcf_json: Option<String>,
    /// `AGRV2K_DATA`.
    pub data: Option<PathBuf>,
    /// `AGRV2K_BRAM_BYTEEN`.
    pub bram_byteen: Option<String>,
}

fn truthy(v: &Option<String>) -> bool {
    v.as_deref().is_some_and(|s| !s.is_empty())
}

fn flag(name: &str, value: &Option<String>) -> Result<bool> {
    match value.as_deref().unwrap_or("0") {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => bail!("{name} must be 0 or 1"),
    }
}

/// Address-selected narrow-write windows per PORTA_WIDTH code:
/// (logical width, physical lane bases).
pub const NARROW_WRITE_WINDOWS: [(i128, usize, &[usize]); 4] = [
    (0b01000, 9, &[0, 9]),
    (0b01100, 4, &[0, 4, 9, 13]),
    (0b01110, 2, &[0, 2, 4, 6, 9, 11, 13, 15]),
    (
        0b01111,
        1,
        &[0, 1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 15, 16],
    ),
];

/// x2 is exempt from DataIn replication (board-proven without it).
pub const REPLICATION_EXEMPT_WIDTH: i128 = 0b01110;

/// `qin_pack._bram_width_code`: a PORTA/PORTB_WIDTH parameter as an integer.
pub fn bram_width_code(value: Option<&Value>) -> i128 {
    match value {
        Some(v) if is_int(v) => v.as_i64().map(i128::from).unwrap_or(-1),
        Some(Value::Bool(b)) => *b as i128,
        Some(Value::String(t)) if !t.is_empty() && t.chars().all(|c| c == '0' || c == '1') => {
            let digits = t.trim_start_matches('0');
            if digits.len() > 120 {
                i128::MAX
            } else {
                i128::from_str_radix(if digits.is_empty() { "0" } else { digits }, 2).unwrap()
            }
        }
        _ => -1,
    }
}

/// The narrow-write window spec for a width code, if replication applies.
pub fn narrow_write_spec(width: i128) -> Option<(usize, &'static [usize])> {
    NARROW_WRITE_WINDOWS
        .iter()
        .find(|w| w.0 == width)
        .map(|w| (w.1, w.2))
}

fn swapbits(i: usize, p: usize, q: usize) -> usize {
    if (i >> p) & 1 == (i >> q) & 1 {
        i
    } else {
        i ^ ((1 << p) | (1 << q))
    }
}

/// `qin_pack._perm_init`: swap LUT input positions `p` and `q` in an
/// MSB-first INIT bit string.
pub fn perm_init(init: &Value, p: usize, q: usize) -> Result<Value> {
    let text = init
        .as_str()
        .ok_or_else(|| anyhow!("LUT INIT is not a string"))?;
    let chars: Vec<char> = text.chars().collect();
    if let Some(c) = chars.iter().find(|c| !c.is_ascii_digit()) {
        bail!("invalid literal for int() with base 10: '{c}'");
    }
    let n = chars.len();
    let old: Vec<char> = (0..n).map(|i| chars[n - 1 - i]).collect();
    let new: Vec<char> = (0..n)
        .map(|i| {
            old.get(swapbits(i, p, q))
                .copied()
                .ok_or_else(|| anyhow!("list index out of range"))
        })
        .collect::<Result<_>>()?;
    Ok(Value::String((0..n).rev().map(|i| new[i]).collect()))
}

fn module_names(d: &Value) -> Vec<String> {
    d.get("modules")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

fn module_mut<'a>(d: &'a mut Value, name: &str) -> &'a mut Value {
    d.get_mut("modules").and_then(|m| m.get_mut(name)).unwrap()
}

/// `module.get("cells", {})`, or `None` when absent.
fn cells_of(module: &mut Value) -> Option<&mut Map<String, Value>> {
    module.get_mut("cells").and_then(Value::as_object_mut)
}

/// `cell["connections"]` (a `KeyError` in Python when absent).
fn connections(cell: &Value) -> Result<&Map<String, Value>> {
    cell.get("connections")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("KeyError: 'connections'"))
}

fn conns_mut(cell: &mut Value) -> Result<&mut Map<String, Value>> {
    cell.get_mut("connections")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| anyhow!("KeyError: 'connections'"))
}

fn list<'a>(map: &'a Map<String, Value>, port: &str) -> &'a [Value] {
    map.get(port)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn key(v: &Value) -> String {
    v.to_string()
}

fn max_int_bit(cells: &Map<String, Value>, floor: i64) -> i64 {
    cells
        .values()
        .flat_map(|c| {
            pyjson::sub(c, "connections")
                .into_iter()
                .flat_map(|m| m.values())
        })
        .flat_map(|bits| bits.as_array().into_iter().flatten())
        .filter_map(Value::as_i64)
        .fold(floor, i64::max)
}

fn identity_lut(attributes: Value, input: Value, output: i64) -> Value {
    json!({
        "type": "LUT",
        "parameters": {"INIT": "1010101010101010", "K": K4},
        "attributes": attributes,
        "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": [input, "0", "0", "0"], "Q": [output]},
    })
}

/// Fill every `x` of a uniformly initialized narrow BRAM's INIT_VAL with its
/// sole known value. Returns bits filled.
pub fn expand_uniform_bram_init(d: &mut Value) -> Result<(usize, bool)> {
    let mut changed = 0;
    for m in module_names(d) {
        let Some(cells) = cells_of(module_mut(d, &m)) else {
            continue;
        };
        for cell in cells.values_mut() {
            if pyjson::cell_type(cell) != Some("ALTA_BRAM9K") {
                continue;
            }
            let Some(params) = cell.get_mut("parameters").and_then(Value::as_object_mut) else {
                continue;
            };
            let Some(init) = params.get("INIT_VAL").and_then(Value::as_str) else {
                continue;
            };
            let lower = init.to_lowercase();
            if !lower.contains('x') {
                continue;
            }
            let known: HashSet<char> = lower.chars().filter(|c| *c == '0' || *c == '1').collect();
            if known.len() != 1 {
                continue;
            }
            let value = *known.iter().next().unwrap();
            let count = lower.matches('x').count();
            let filled: String = init
                .chars()
                .map(|c| if c.to_lowercase().eq(['x']) { value } else { c })
                .collect();
            params.insert("INIT_VAL".into(), Value::String(filled));
            changed += count;
        }
    }
    Ok((changed, changed > 0))
}

/// Give independently source-qualified BRAM terminals sharing one driver
/// distinct identity-LUT drivers.
pub fn split_shared_qualified_bram_inputs(d: &mut Value) -> Result<(usize, bool)> {
    let mut changed = 0;
    for m in module_names(d) {
        let Some(cells) = cells_of(module_mut(d, &m)) else {
            continue;
        };
        let max_bit = max_int_bit(cells, 1);
        let mut uses: BTreeMap<i64, Vec<(String, String, usize)>> = BTreeMap::new();
        let mut names: Vec<&String> = cells.keys().collect();
        names.sort();
        let constrained: Vec<(&str, usize)> = (3..11)
            .map(|i| ("AddressA", i))
            .chain((0..13).map(|i| ("AddressB", i)))
            .chain((0..2).map(|i| ("DataInA", i)))
            .chain([("WeA", 0), ("ClkEn1", 0)])
            .collect();
        for name in names {
            let cell = &cells[name];
            if pyjson::cell_type(cell) != Some("ALTA_BRAM9K") {
                continue;
            }
            for &(port, index) in &constrained {
                if let Some(bit) = conn(cell, port).get(index).and_then(Value::as_i64) {
                    uses.entry(bit)
                        .or_default()
                        .push((name.clone(), port.to_string(), index));
                }
            }
        }
        let mut additions: Vec<(String, Value)> = Vec::new();
        let mut next_bit = max_bit + 1;
        for (source_bit, terminals) in uses {
            for (cell_name, port, index) in terminals.into_iter().skip(1) {
                let output_bit = next_bit;
                next_bit += 1;
                let name = format!("$agrv2k$bram_terminal_buffer${changed}");
                let lut = identity_lut(
                    json!({
                        "agrv2k_bram_terminal_buffer": "1",
                        "agrv2k_bram_terminal": format!("{cell_name}.{port}[{index}]"),
                    }),
                    Value::from(source_bit),
                    output_bit,
                );
                additions.push((name, lut));
                conns_mut(cells.get_mut(&cell_name).unwrap())?
                    .get_mut(&port)
                    .unwrap()[index] = Value::from(output_bit);
                changed += 1;
            }
        }
        for (name, cell) in additions {
            cells.insert(name, cell);
        }
    }
    Ok((changed, changed > 0))
}

/// Fan a narrow Port-A write's logical DataInA across every address-selected
/// physical write window.
pub fn replicate_narrow_bram_write_datain(d: &mut Value, env: &QinEnv) -> Result<(usize, bool)> {
    if truthy(&env.no_bram_narrow_write) {
        return Ok((0, false));
    }
    let mut changed = 0;
    for m in module_names(d) {
        let Some(cells) = cells_of(module_mut(d, &m)) else {
            continue;
        };
        for cell in cells.values_mut() {
            if pyjson::cell_type(cell) != Some("ALTA_BRAM9K") {
                continue;
            }
            let width = bram_width_code(cell.get("parameters").and_then(|p| p.get("PORTA_WIDTH")));
            let Some((w, windows)) = narrow_write_spec(width) else {
                continue;
            };
            if width == REPLICATION_EXEMPT_WIDTH {
                continue;
            }
            if !conn(cell, "WeA").iter().any(is_int) {
                continue;
            }
            let Some(datain) = cell
                .get_mut("connections")
                .and_then(|c| c.get_mut("DataInA"))
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            if datain.len() < 18 {
                continue;
            }
            for j in 0..w {
                let src = datain[j].clone();
                if !is_int(&src) {
                    continue;
                }
                for base in windows {
                    let lane = base + j;
                    if lane < datain.len() && datain[lane] != src {
                        datain[lane] = src.clone();
                        changed += 1;
                    }
                }
            }
        }
    }
    Ok((changed, changed > 0))
}

/// Insert identity LUTs before DFF inputs fed by physical pads or carry
/// COUT, and mark/make explicit the two-flop pad synchronizer stages.
pub fn wrap_pad_dff_inputs(d: &mut Value) -> Result<(usize, bool)> {
    let mut changed = 0;
    for m in module_names(d) {
        let Some(cells) = cells_of(module_mut(d, &m)) else {
            continue;
        };
        let mut pad_nets: HashSet<i64> = HashSet::new();
        let mut wrapped: HashSet<i64> = HashSet::new();
        let max_bit = max_int_bit(cells, 1);
        for c in cells.values() {
            match pyjson::cell_type(c) {
                Some("GENERIC_IOB") => {
                    pad_nets.extend(conn(c, "O").iter().filter_map(Value::as_i64))
                }
                Some("AG32_FA") => wrapped.extend(conn(c, "COUT").iter().filter_map(Value::as_i64)),
                _ => {}
            }
        }
        wrapped.extend(pad_nets.iter().copied());
        let mut dffs_by_d: HashMap<String, Vec<String>> = HashMap::new();
        for (name, c) in cells.iter() {
            if pyjson::cell_type(c) == Some("DFF")
                && let Some(dn) = conn(c, "D").first()
            {
                dffs_by_d.entry(key(dn)).or_default().push(name.clone());
            }
        }
        let mut next_bit = max_bit + 1;
        let mut additions: Map<String, Value> = Map::new();
        let names: Vec<String> = cells.keys().cloned().collect();
        for lut_name in &names {
            let lut = &cells[lut_name];
            if pyjson::cell_type(lut) != Some("LUT") {
                continue;
            }
            let pads: Vec<i64> = conn(lut, "I")
                .iter()
                .filter_map(Value::as_i64)
                .filter(|n| pad_nets.contains(n))
                .collect();
            let qn = conn(lut, "Q");
            let first: Vec<String> = if pads.len() == 1 && !qn.is_empty() {
                dffs_by_d.get(&key(&qn[0])).cloned().unwrap_or_default()
            } else {
                Vec::new()
            };
            if first.len() != 1 {
                continue;
            }
            let group = format!("pad_{}", pads[0]);
            let attrs = pyjson::setdefault_obj(cells.get_mut(lut_name).unwrap(), "attributes")?;
            attrs.insert("agrv2k_pad_sync_stage".into(), s("stage1"));
            attrs.insert("agrv2k_pad_sync_group".into(), s(&group));
            let first_q = conn(&cells[&first[0]], "Q").to_vec();
            let followers = first_q
                .first()
                .and_then(|q| dffs_by_d.get(&key(q)))
                .cloned()
                .unwrap_or_default();
            if followers.len() != 1 {
                continue;
            }
            let follower = &followers[0];
            let out = next_bit;
            next_bit += 1;
            additions.insert(
                format!("$agrv2k$pad_sync_lut${follower}"),
                json!({
                    "type": "LUT",
                    "parameters": {"INIT": "1010101010101010", "K": K4},
                    "attributes": {"agrv2k_pad_sync_stage": "stage2", "agrv2k_pad_sync_group": group},
                    "port_directions": {"I": "input", "Q": "output"},
                    "connections": {"I": [first_q[0].clone(), "0", "0", "0"], "Q": [out]},
                }),
            );
            conns_mut(cells.get_mut(follower).unwrap())?.insert("D".into(), json!([out]));
            changed += 1;
        }
        for name in &names {
            let c = &cells[name];
            if pyjson::cell_type(c) != Some("DFF") {
                continue;
            }
            let Some(dn) = conn(c, "D").first().cloned() else {
                continue;
            };
            if !dn.as_i64().is_some_and(|b| wrapped.contains(&b)) {
                continue;
            }
            let out = next_bit;
            next_bit += 1;
            additions.insert(
                format!("$agrv2k$pad_dff_lut${name}"),
                identity_lut(json!({"agrv2k_registered_pad_input": "1"}), dn, out),
            );
            conns_mut(cells.get_mut(name).unwrap())?.insert("D".into(), json!([out]));
            changed += 1;
        }
        for (name, cell) in additions {
            cells.insert(name, cell);
        }
    }
    Ok((changed, changed > 0))
}

fn scalar_int(conns: &Map<String, Value>, port: &str) -> Option<i64> {
    match list(conns, port) {
        [bit] => bit.as_i64(),
        _ => None,
    }
}

/// Lower own-Q feedback onto the internal Qin path at LUT input C (`I[2]`),
/// keeping F observers on a combinational copy.
pub fn lower_local_qin_feedback(d: &mut Value, env: &QinEnv) -> Result<(usize, bool)> {
    let mut count = 0;
    for m in module_names(d) {
        let module = module_mut(d, &m);
        let mut occupied: Option<i64> = pyjson::sub(module, "cells")
            .map(|c| max_int_bit(c, i64::MIN))
            .filter(|b| *b != i64::MIN);
        for group in ["netnames", "ports"] {
            for item in pyjson::sub(module, group)
                .into_iter()
                .flat_map(|g| g.values())
            {
                for b in item
                    .get("bits")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                {
                    occupied = Some(occupied.map_or(b, |o| o.max(b)));
                }
            }
        }
        let mut next_bit = occupied.unwrap_or(0) + 1;
        let ports: Vec<Value> = pyjson::sub(module, "ports")
            .map(|p| p.values().cloned().collect())
            .unwrap_or_default();
        let mut additions: Map<String, Value> = Map::new();
        let admit_dffe = flag(
            "AGRV2K_NATIVE_ENABLE_LOCAL_QIN",
            &env.native_enable_local_qin,
        )? && flag("AGRV2K_SHARED_CONTROL_ENABLE", &env.shared_control_enable)?;
        let Some(cells) = cells_of(module) else {
            continue;
        };
        let mut by_d: HashMap<String, Vec<String>> = HashMap::new();
        for (name, cell) in cells.iter() {
            let ordinary = pyjson::cell_type(cell) == Some("DFF");
            let async_clear = pyjson::cell_type(cell) == Some("$_DFF_PP0_")
                && env.shared_control_async_clear.is_some();
            if async_clear {
                let c = pyjson::sub(cell, "connections");
                let ok = c.is_some_and(|c| {
                    c.len() == 4
                        && ["C", "R", "D", "Q"]
                            .iter()
                            .all(|p| c.contains_key(*p) && scalar_int(c, p).is_some())
                });
                if !ok {
                    bail!("async-clear local Qin requires scalar C/R/D/Q nets");
                }
            }
            if (ordinary || async_clear)
                && let Some(dn) = list(connections(cell)?, "D").first()
            {
                by_d.entry(key(dn)).or_default().push(name.clone());
            }
        }
        if admit_dffe {
            let mut dffe_by_d: HashMap<i64, Vec<(&String, i64)>> = HashMap::new();
            for (name, c) in cells.iter() {
                if pyjson::cell_type(c) != Some("DFFE") {
                    continue;
                }
                let conns = pyjson::sub(c, "connections");
                if let (Some(dd), Some(q)) = (
                    conns.and_then(|c| scalar_int(c, "D")),
                    conns.and_then(|c| scalar_int(c, "Q")),
                ) {
                    dffe_by_d.entry(dd).or_default().push((name, q));
                }
            }
            let mut candidates: HashSet<&String> = HashSet::new();
            for lut in cells.values() {
                if pyjson::cell_type(lut) != Some("LUT") {
                    continue;
                }
                let Some(out) = pyjson::sub(lut, "connections").and_then(|c| scalar_int(c, "Q"))
                else {
                    continue;
                };
                let inputs = conn(lut, "I");
                for (name, q) in dffe_by_d.get(&out).into_iter().flatten() {
                    if inputs.iter().any(|b| b.as_i64() == Some(*q)) {
                        candidates.insert(name);
                    }
                }
            }
            for (name, cell) in cells.iter() {
                if pyjson::cell_type(cell) != Some("DFFE") || !candidates.contains(name) {
                    continue;
                }
                let c = pyjson::sub(cell, "connections")
                    .cloned()
                    .unwrap_or_default();
                if c.keys()
                    .any(|k| !["CLK", "EN", "D", "Q"].contains(&k.as_str()))
                {
                    bail!("native-enable local Qin rejects DFFE with reset/control port(s)");
                }
                for port in ["CLK", "EN", "D", "Q"] {
                    if scalar_int(&c, port).is_none() {
                        bail!("native-enable local Qin requires scalar integer DFFE.{port}");
                    }
                }
                by_d.entry(key(&c["D"][0])).or_default().push(name.clone());
            }
        }
        let names: Vec<String> = cells.keys().cloned().collect();
        for name in &names {
            let cell = cells.get_mut(name).unwrap();
            if pyjson::cell_type(cell) != Some("LUT") {
                continue;
            }
            if pyjson::setdefault_obj(cell, "attributes")?.contains_key("agrv2k_direct_d_feedback")
            {
                continue;
            }
            let output = list(connections(cell)?, "Q").to_vec();
            let attached = output
                .first()
                .and_then(|o| by_d.get(&key(o)))
                .cloned()
                .unwrap_or_default();
            if attached.len() != 1 {
                continue;
            }
            let state = attached[0].clone();
            let feedback = list(connections(&cells[&state])?, "Q").first().cloned();
            let cell = cells.get_mut(name).unwrap();
            let inputs = list(connections(cell)?, "I").to_vec();
            let Some(feedback) = feedback.filter(|f| inputs.contains(f)) else {
                continue;
            };
            if inputs.len() != 4 {
                bail!("local Qin feedback requires a four-input mapped LUT");
            }
            let old = inputs.iter().position(|b| *b == feedback).unwrap();
            if old != 2 {
                let i = conns_mut(cell)?
                    .get_mut("I")
                    .unwrap()
                    .as_array_mut()
                    .unwrap();
                i.swap(old, 2);
                let params = cell
                    .get_mut("parameters")
                    .ok_or_else(|| anyhow!("KeyError: 'parameters'"))?;
                let init = perm_init(
                    params
                        .get("INIT")
                        .ok_or_else(|| anyhow!("KeyError: 'INIT'"))?,
                    old,
                    2,
                )?;
                params["INIT"] = init;
            }
            pyjson::setdefault_obj(cell, "attributes")?
                .insert("agrv2k_local_qin_feedback".into(), s("1"));
            let out = &output[0];
            let observed = cells.iter().any(|(other_name, other)| {
                pyjson::sub(other, "connections")
                    .into_iter()
                    .flatten()
                    .any(|(port, bits)| {
                        pyjson::direction(other, port) == Some("input")
                            && bits.as_array().is_some_and(|b| b.contains(out))
                            && (*other_name != state || port != "D")
                    })
            }) || ports.iter().any(|p| {
                p.get("bits")
                    .and_then(Value::as_array)
                    .is_some_and(|b| b.contains(out))
                    && matches!(
                        p.get("direction").and_then(Value::as_str),
                        Some("output" | "inout")
                    )
            });
            if observed {
                let mut obs = format!("$local_qin_observer${next_bit}");
                let mut suffix = 0;
                while cells.contains_key(&obs) || additions.contains_key(&obs) {
                    suffix += 1;
                    obs = format!("$local_qin_observer${next_bit}${suffix}");
                }
                let cell = &cells[name];
                let src = cell["attributes"]
                    .get("src")
                    .cloned()
                    .unwrap_or_else(|| s(""));
                let inputs = list(connections(cell)?, "I").to_vec();
                additions.insert(
                    obs,
                    json!({
                        "type": "LUT", "hide_name": 1,
                        "parameters": cell["parameters"].clone(),
                        "attributes": {"agrv2k_local_qin_observer": "1", "src": src},
                        "port_directions": {"I": "input", "Q": "output"},
                        "connections": {"I": inputs, "Q": output.clone()},
                    }),
                );
                conns_mut(cells.get_mut(name).unwrap())?.insert("Q".into(), json!([next_bit]));
                conns_mut(cells.get_mut(&state).unwrap())?.insert("D".into(), json!([next_bit]));
                next_bit += 1;
            }
            count += 1;
        }
        for (n, c) in additions {
            cells.insert(n, c);
        }
    }
    Ok((count, count > 0))
}

/// DFF D-net -> Q-net (last DFF wins), keyed by the D bit.
fn dff_q_by_d(cells: &Map<String, Value>) -> Result<HashMap<String, Value>> {
    let mut map = HashMap::new();
    for c in cells.values() {
        if pyjson::cell_type(c) != Some("DFF") {
            continue;
        }
        let conns = connections(c)?;
        if let (Some(dn), Some(qn)) = (list(conns, "D").first(), list(conns, "Q").first()) {
            map.insert(key(dn), qn.clone());
        }
    }
    Ok(map)
}

/// Move registered self-feedback to direct `D/I[3]` and tag the native
/// direct-D pool membership of one- to three-cell compositions.
pub fn permute_selffb_to_input_d(d: &mut Value) -> Result<(usize, bool)> {
    const PIN: usize = 3;
    let mut changed = 0;
    let mut dirty = false;
    for m in module_names(d) {
        let module = module_mut(d, &m);
        let Some(cells) = cells_of(module) else {
            continue;
        };
        let q_by_d = dff_q_by_d(cells)?;
        let mut feedback_luts: Vec<(String, Value, Value, bool)> = Vec::new();
        let names: Vec<String> = cells.keys().cloned().collect();
        for name in &names {
            let c = cells.get_mut(name).unwrap();
            if pyjson::cell_type(c) != Some("LUT") {
                continue;
            }
            let conns = connections(c)?;
            let Some(q) = list(conns, "Q").first().cloned() else {
                continue;
            };
            let Some(fb) = q_by_d.get(&key(&q)).cloned() else {
                continue;
            };
            let ks: Vec<usize> = list(conns, "I")
                .iter()
                .enumerate()
                .filter(|(_, n)| **n == fb)
                .map(|(k, _)| k)
                .collect();
            if ks.is_empty() {
                continue;
            }
            let attrs = pyjson::setdefault_obj(c, "attributes")?;
            if attrs.contains_key("agrv2k_local_qin_feedback") {
                continue;
            }
            let had_inferred = attrs.get("agrv2k_direct_d_origin").and_then(Value::as_str)
                == Some("qin-pack-inferred-own-q");
            feedback_luts.push((name.clone(), q.clone(), fb.clone(), had_inferred));
            if attrs
                .get("agrv2k_direct_d_feedback")
                .and_then(Value::as_str)
                != Some("1")
            {
                attrs.insert("agrv2k_direct_d_feedback".into(), s("1"));
                attrs
                    .entry("agrv2k_direct_d_origin")
                    .or_insert_with(|| s("qin-pack-inferred-own-q"));
                dirty = true;
            }
            if !ks.contains(&PIN) {
                let k = ks[0];
                let i = conns_mut(c)?.get_mut("I").unwrap().as_array_mut().unwrap();
                if PIN >= i.len() {
                    bail!("list index out of range");
                }
                i.swap(k, PIN);
                let params = c
                    .get_mut("parameters")
                    .ok_or_else(|| anyhow!("KeyError: 'parameters'"))?;
                params["INIT"] = perm_init(
                    params
                        .get("INIT")
                        .ok_or_else(|| anyhow!("KeyError: 'INIT'"))?,
                    k,
                    PIN,
                )?;
                changed += 1;
                dirty = true;
            }
        }
        if (1..=3).contains(&feedback_luts.len()) {
            let count = feedback_luts.len().to_string();
            for (lut_name, next_state, registered_q, had_inferred) in &feedback_luts {
                let cells = cells_of(module_mut(d, &m)).unwrap();
                let attrs = pyjson::setdefault_obj(cells.get_mut(lut_name).unwrap(), "attributes")?;
                if *had_inferred
                    && attrs.get("BEL").and_then(Value::as_str) == Some("X14Y11_SLICE7")
                {
                    attrs.shift_remove("BEL");
                    dirty = true;
                }
                if !attrs.contains_key("BEL")
                    && attrs.get("agrv2k_direct_d_origin").and_then(Value::as_str)
                        == Some("qin-pack-inferred-own-q")
                {
                    for (k, v) in [
                        ("AGRV2K_NATIVE_DIRECT_D_POOL", "X14Y11_SLICE4_7_V1"),
                        ("AGRV2K_NATIVE_DIRECT_D_COUNT", count.as_str()),
                    ] {
                        if attrs.get(k).and_then(Value::as_str) != Some(v) {
                            attrs.insert(k.into(), s(v));
                            dirty = true;
                        }
                    }
                }
                let mut rewired = 0;
                for (other_name, other) in cells.iter_mut() {
                    if other_name == lut_name {
                        continue;
                    }
                    let inputs: HashSet<String> = pyjson::sub(other, "port_directions")
                        .into_iter()
                        .flatten()
                        .filter(|(_, v)| v.as_str() == Some("input"))
                        .map(|(k, _)| k.clone())
                        .collect();
                    if let Some(conns) = other.get_mut("connections").and_then(Value::as_object_mut)
                    {
                        for (port, nets) in conns.iter_mut() {
                            if !inputs.contains(port) {
                                continue;
                            }
                            for net in nets.as_array_mut().into_iter().flatten() {
                                if net == registered_q {
                                    *net = next_state.clone();
                                    rewired += 1;
                                }
                            }
                        }
                    }
                }
                let module = module_mut(d, &m);
                if let Some(ports) = module.get_mut("ports").and_then(Value::as_object_mut) {
                    for port in ports.values_mut() {
                        if !matches!(
                            port.get("direction").and_then(Value::as_str),
                            Some("output" | "inout")
                        ) {
                            continue;
                        }
                        for net in port
                            .get_mut("bits")
                            .and_then(Value::as_array_mut)
                            .into_iter()
                            .flatten()
                        {
                            if net == registered_q {
                                *net = next_state.clone();
                                rewired += 1;
                            }
                        }
                    }
                }
                let attrs = pyjson::setdefault_obj(
                    cells_of(module).unwrap().get_mut(lut_name).unwrap(),
                    "attributes",
                )?;
                if rewired > 0
                    && attrs
                        .get("agrv2k_direct_d_observe_f")
                        .and_then(Value::as_str)
                        != Some("1")
                {
                    attrs.insert("agrv2k_direct_d_observe_f".into(), s("1"));
                    dirty = true;
                }
            }
        } else {
            let cells = cells_of(module_mut(d, &m)).unwrap();
            for (lut_name, ..) in &feedback_luts {
                let attrs = pyjson::setdefault_obj(cells.get_mut(lut_name).unwrap(), "attributes")?;
                for k in [
                    "AGRV2K_NATIVE_DIRECT_D_POOL",
                    "AGRV2K_NATIVE_DIRECT_D_COUNT",
                ] {
                    if attrs.shift_remove(k).is_some() {
                        dirty = true;
                    }
                }
            }
        }
    }
    Ok((changed, dirty))
}

/// Move a LUT's single cell-to-cell read onto input `D/I[3]`.
pub fn permute_reads_to_input_d(d: &mut Value) -> Result<(usize, bool)> {
    const PIN: usize = 3;
    let mut changed = 0;
    for m in module_names(d) {
        let Some(cells) = cells_of(module_mut(d, &m)) else {
            continue;
        };
        let mut outnet: HashSet<String> = HashSet::new();
        for c in cells.values() {
            let conns = connections(c)?;
            for port in ["Q", "SUM", "COUT"] {
                if let Some(n) = list(conns, port).first() {
                    outnet.insert(key(n));
                }
            }
        }
        let q_by_d = dff_q_by_d(cells)?;
        for c in cells.values_mut() {
            if pyjson::cell_type(c) != Some("LUT") {
                continue;
            }
            let conns = connections(c)?;
            let inputs = list(conns, "I");
            let selfnet = list(conns, "Q").first().and_then(|q| q_by_d.get(&key(q)));
            let local = c
                .get("attributes")
                .and_then(|a| a.get("agrv2k_local_qin_feedback"))
                .and_then(Value::as_str)
                == Some("1");
            if local || selfnet.is_some_and(|sn| inputs.contains(sn)) {
                continue;
            }
            let reads: Vec<usize> = inputs
                .iter()
                .enumerate()
                .filter(|(_, n)| is_int(n) && Some(*n) != selfnet && outnet.contains(&key(n)))
                .map(|(k, _)| k)
                .collect();
            if reads.len() == 1 && reads[0] != PIN && PIN < inputs.len() {
                let k = reads[0];
                conns_mut(c)?
                    .get_mut("I")
                    .unwrap()
                    .as_array_mut()
                    .unwrap()
                    .swap(k, PIN);
                let params = c
                    .get_mut("parameters")
                    .ok_or_else(|| anyhow!("KeyError: 'parameters'"))?;
                params["INIT"] = perm_init(
                    params
                        .get("INIT")
                        .ok_or_else(|| anyhow!("KeyError: 'INIT'"))?,
                    k,
                    PIN,
                )?;
                changed += 1;
            }
        }
    }
    Ok((changed, changed > 0))
}

/// `pcf_ports.alias_map`: port names yosys may emit -> PCF key.
pub fn alias_map(keys: &[String]) -> HashMap<String, String> {
    let mut mapping = HashMap::new();
    for k in keys {
        if let Some((base, index)) = super::pcf::indexed(k)
            && !k[base.len() + 1..k.len() - 1].starts_with('-')
        {
            let alias = if index == 0 {
                base.to_string()
            } else {
                format!("{base}_{index}")
            };
            mapping.entry(alias).or_insert_with(|| k.clone());
        }
    }
    for k in keys {
        mapping.insert(k.clone(), k.clone());
    }
    mapping
}

fn int_field(row: &Row, name: &str) -> Result<i64> {
    let v = row.get(name).ok_or_else(|| anyhow!("KeyError: '{name}'"))?;
    v.trim()
        .parse()
        .with_context(|| format!("invalid literal for int(): {v:?}"))
}

/// Pack LUT inputs driven by top-level IOBs onto the highest physical pins,
/// honoring exact recorded corridor target pins.
pub fn permute_pad_inputs_high(d: &mut Value, env: &QinEnv) -> Result<(usize, bool)> {
    let mut changed = 0;
    let mut exact_by_net: HashMap<i64, i64> = HashMap::new();
    let pcf: Map<String, Value> = match &env.pcf_json {
        Some(text) => serde_json::from_str(text).context("AGRV2K_PCF_JSON")?,
        None => Map::new(),
    };
    let data = env.data.as_ref().filter(|p| !p.as_os_str().is_empty());
    if !pcf.is_empty()
        && let Some(data) = data
    {
        let mut exact_targets: HashMap<String, i64> = HashMap::new();
        let path = data.join("pad_input_L48_left_corridors.csv");
        if path.exists() {
            for row in read_csv(&path)? {
                if row.get("cell_table").is_none_or(|v| v.is_empty()) {
                    exact_targets.insert(
                        row.get("pin")
                            .cloned()
                            .ok_or_else(|| anyhow!("KeyError: 'pin'"))?,
                        int_field(&row, "target_pin")?,
                    );
                }
            }
        }
        let path = data.join("pad_input_L48.csv");
        if path.exists() {
            for row in read_csv(&path)? {
                if row.get("target_pin").is_some_and(|v| !v.trim().is_empty()) {
                    exact_targets.insert(
                        row.get("verified_pin")
                            .cloned()
                            .ok_or_else(|| anyhow!("KeyError: 'verified_pin'"))?,
                        int_field(&row, "target_pin")?,
                    );
                }
            }
        }
        let keys: Vec<String> = pcf.keys().cloned().collect();
        let aliases = alias_map(&keys);
        for m in module_names(d) {
            let Some(cells) = cells_of(module_mut(d, &m)) else {
                continue;
            };
            for (name, cell) in cells.iter() {
                if pyjson::cell_type(cell) != Some("GENERIC_IOB") {
                    continue;
                }
                let port = name
                    .split_once("$iopadmap$top.")
                    .map_or(name.as_str(), |(_, p)| p);
                let pin = aliases
                    .get(port)
                    .and_then(|k| pcf.get(k))
                    .and_then(Value::as_str);
                let target = pin.and_then(|p| exact_targets.get(p));
                if let (Some(t), [net]) = (target, conn(cell, "O"))
                    && let Some(n) = net.as_i64()
                {
                    exact_by_net.insert(n, *t);
                }
            }
        }
    }
    for m in module_names(d) {
        let Some(cells) = cells_of(module_mut(d, &m)) else {
            continue;
        };
        let mut pad_nets: HashSet<i64> = HashSet::new();
        let mut q_by_d: HashMap<String, Value> = HashMap::new();
        for c in cells.values() {
            match pyjson::cell_type(c) {
                Some("GENERIC_IOB") => {
                    pad_nets.extend(conn(c, "O").iter().filter_map(Value::as_i64))
                }
                Some("DFF") => {
                    if let (Some(dn), Some(qn)) = (conn(c, "D").first(), conn(c, "Q").first()) {
                        q_by_d.insert(key(dn), qn.clone());
                    }
                }
                _ => {}
            }
        }
        for c in cells.values_mut() {
            if pyjson::cell_type(c) != Some("LUT") {
                continue;
            }
            let mut inputs = conn(c, "I").to_vec();
            let original: Vec<i64> = inputs
                .iter()
                .filter_map(Value::as_i64)
                .filter(|n| pad_nets.contains(n))
                .collect();
            if original.is_empty() {
                continue;
            }
            let selfnet = conn(c, "Q").first().and_then(|q| q_by_d.get(&key(q)));
            let mut reserved: HashSet<usize> = HashSet::new();
            if let Some(sn) = selfnet
                && let Some(i) = inputs.iter().position(|n| n == sn)
            {
                reserved.insert(i);
            }
            if c.get("attributes")
                .and_then(|a| a.get("agrv2k_local_qin_feedback"))
                .and_then(Value::as_str)
                == Some("1")
            {
                reserved.insert(2);
            }
            let exact: Vec<(i64, i64)> = original
                .iter()
                .filter_map(|n| exact_by_net.get(n).map(|t| (*n, *t)))
                .collect();
            if original.len() >= inputs.len() && exact.is_empty() {
                continue;
            }
            if exact.iter().any(|(_, t)| {
                *t < 0 || *t as usize >= inputs.len() || reserved.contains(&(*t as usize))
            }) {
                bail!("exact pad input target pin conflicts with this LUT");
            }
            if exact.iter().map(|(_, t)| *t).collect::<HashSet<_>>().len() != exact.len() {
                bail!("two exact pad inputs require the same LUT target pin");
            }
            let remaining: Vec<i64> = original
                .iter()
                .copied()
                .filter(|n| !exact_by_net.contains_key(n))
                .collect();
            let unavailable: HashSet<usize> = reserved
                .iter()
                .copied()
                .chain(exact.iter().map(|(_, t)| *t as usize))
                .collect();
            let targets: Vec<usize> = (0..inputs.len())
                .rev()
                .filter(|k| !unavailable.contains(k))
                .collect();
            let mut chosen: Vec<usize> = targets.into_iter().take(remaining.len()).collect();
            chosen.sort();
            let assignments: Vec<(i64, usize)> = exact
                .iter()
                .map(|(n, t)| (*n, *t as usize))
                .chain(remaining.into_iter().zip(chosen))
                .collect();
            let mut moved = false;
            for (net, target) in assignments {
                let current = inputs.iter().position(|b| b.as_i64() == Some(net)).unwrap();
                if current == target {
                    continue;
                }
                inputs.swap(current, target);
                let params = c
                    .get_mut("parameters")
                    .ok_or_else(|| anyhow!("KeyError: 'parameters'"))?;
                params["INIT"] = perm_init(
                    params
                        .get("INIT")
                        .ok_or_else(|| anyhow!("KeyError: 'INIT'"))?,
                    current,
                    target,
                )?;
                changed += 1;
                moved = true;
            }
            if moved {
                conns_mut(c)?.insert("I".into(), Value::Array(inputs));
            }
        }
    }
    Ok((changed, changed > 0))
}

/// Record grounded Port-A byte lanes as `AGM_BYTEEN_A_MASK` (opt-in).
fn stamp_byteen_mask(d: &mut Value, env: &QinEnv) -> Result<(usize, bool)> {
    if !truthy(&env.bram_byteen) {
        return Ok((0, false));
    }
    let mut n = 0;
    for m in module_names(d) {
        let Some(cells) = cells_of(module_mut(d, &m)) else {
            continue;
        };
        for cell in cells.values_mut() {
            if pyjson::cell_type(cell) != Some("ALTA_BRAM9K") {
                continue;
            }
            let be = conn(cell, "ByteEnA");
            let grounded =
                |b: Option<&Value>| b.is_some_and(|b| !is_int(b) && pyjson::py_str(b) == "0");
            let marker = match (grounded(be.first()), grounded(be.get(1))) {
                (true, true) => "BOTH",
                (true, false) => "LOW",
                (false, true) => "HIGH",
                _ => continue,
            };
            pyjson::setdefault_obj(cell, "parameters")?
                .insert("AGM_BYTEEN_A_MASK".into(), s(marker));
            n += 1;
        }
    }
    Ok((n, n > 0))
}

/// Run one sub-pass on `d`, discarding its in-place edits when the Python
/// step would not have rewritten the file. Returns its count.
fn step(
    d: &mut Value,
    written: &mut bool,
    f: impl FnOnce(&mut Value) -> Result<(usize, bool)>,
) -> Result<usize> {
    let backup = d.clone();
    let (count, write) = f(d)?;
    if write {
        *written = true;
    } else {
        *d = backup;
    }
    Ok(count)
}

/// `qin_pack.py <json>`: run every production sub-pass in order.
pub fn qin_pack(d: &mut Value, env: &QinEnv) -> Result<Report> {
    let mut w = false;
    let i = step(d, &mut w, expand_uniform_bram_init)?;
    let b = step(d, &mut w, split_shared_qualified_bram_inputs)?;
    let r = step(d, &mut w, |d| replicate_narrow_bram_write_datain(d, env))?;
    let wr = step(d, &mut w, wrap_pad_dff_inputs)?;
    let e = step(d, &mut w, |d| lower_local_qin_feedback(d, env))?;
    let n = step(d, &mut w, permute_selffb_to_input_d)?;
    let m = step(d, &mut w, permute_reads_to_input_d)?;
    let p = step(d, &mut w, |d| permute_pad_inputs_high(d, env))?;
    step(d, &mut w, |d| stamp_byteen_mask(d, env))?;
    Ok(Report {
        written: w,
        stdout: vec![format!(
            "qin_pack: filled {i} uniform narrow-BRAM INIT bit(s), replicated {r} narrow-write DataInA lane(s), \
             split {b} shared qualified BRAM terminal(s), wrapped {wr} registered pad input(s), lowered {e} \
             internal Qin-to-C feedback loop(s), permuted {n} self-feedback -> I[3], {m} cell-to-cell reads -> I[3], \
             {p} direct-pad input move(s) -> high pins"
        )],
        stderr: Vec::new(),
    })
}
