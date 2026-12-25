//! PCF handling: `cli._read_pcf`, `engine/pcf_bind_json.py`, and the
//! pre-placement PCF refusals `cli.py` applies to the synthesized netlist.

use super::Report;
#[cfg(not(feature = "ordered"))]
use super::ShiftRemove as _;
use super::pyjson::{self, Row, conn, direction, is_int, py_str, read_csv, s};
use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

/// `set_io` constraints in file order: port -> `PIN_<n>`.
pub type Pcf = IndexMap<String, String>;

/// `cli._read_pcf`: the `set_io <port> PIN_<n>` subset of IceStorm PCF.
pub fn read_pcf(path: &Path) -> Result<Pcf> {
    let text = std::fs::read_to_string(path)?;
    let shown = path.display();
    let mut pins = Pcf::new();
    for (i, raw) in text.split_inclusive('\n').enumerate() {
        let lineno = i + 1;
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let tok: Vec<&str> = line.split_whitespace().collect();
        if tok.len() != 3 || tok[0] != "set_io" {
            bail!("{shown}:{lineno}: expected `set_io <port> PIN_<n>`");
        }
        let port = tok[1];
        let mut pin = tok[2].to_uppercase();
        if !pin.is_empty() && pin.chars().all(|c| c.is_ascii_digit()) {
            pin = format!("PIN_{pin}");
        }
        if pin != "PIN_HSE" && !is_pin_name(&pin) {
            bail!(
                "{shown}:{lineno}: invalid package pin {}; use a decimal physical lead \
                 such as PIN_10 or 10 (hex forms such as 0x10 are invalid)",
                py_repr(tok[2])
            );
        }
        if pins.contains_key(port) {
            bail!("{shown}:{lineno}: port {port} is assigned twice");
        }
        if let Some((taken, _)) = pins.iter().find(|(_, q)| **q == pin) {
            bail!(
                "{shown}:{lineno}: {pin} is assigned to both {taken} and {port}; one package pin \
                 carries one port"
            );
        }
        pins.insert(port.to_string(), pin);
    }
    Ok(pins)
}

fn is_pin_name(pin: &str) -> bool {
    let Some(n) = pin.strip_prefix("PIN_") else {
        return false;
    };
    n.starts_with(|c: char| ('1'..='9').contains(&c)) && n.chars().all(|c| c.is_ascii_digit())
}

/// Python `repr()` of a plain string.
pub(crate) fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `json.dumps(pcf, sort_keys=True)`: the `AGRV2K_PCF_JSON` text.
pub fn pcf_json(pcf: &Pcf) -> String {
    let mut map = Map::new();
    let mut sorted: Vec<_> = pcf.iter().collect();
    sorted.sort();
    for (k, v) in sorted {
        map.insert(k.clone(), s(v));
    }
    pyjson::dumps(&Value::Object(map), pyjson::Style::Default)
}

/// A hashable identity for a JSON bit (Python distinguishes `5` from `"5"`).
pub(crate) fn key(v: &Value) -> String {
    v.to_string()
}

const PACKAGES: [(&str, &str, bool); 4] = [
    ("AGRV2KL100", "bondmap_L100.csv", false),
    ("AGRV2KL64", "bondmap_L64.csv", false),
    ("AGRV2KL48", "bondmap_L48.csv", true),
    ("AGRV2KQ32", "bondmap_Q32.csv", false),
];

/// `(pad_x, pad_y, z)` of every Q32 pad with an output enable
/// (`q32_pads.enabled_bels()`).
const Q32_ENABLED_SITES: [(i64, i64, i64); 19] = [
    (22, 2, 3),
    (19, 13, 3),
    (19, 13, 2),
    (19, 13, 1),
    (19, 13, 0),
    (18, 13, 3),
    (0, 4, 2),
    (0, 4, 4),
    (0, 2, 5),
    (0, 1, 0),
    (1, 0, 1),
    (17, 0, 0),
    (17, 0, 1),
    (17, 0, 2),
    (19, 0, 3),
    (22, 3, 1),
    (20, 13, 1),
    (20, 13, 2),
    (20, 13, 3),
];

type Xyz = (i64, i64, i64);

fn read_sites(path: &Path) -> Result<IndexMap<String, Xyz>> {
    let mut out = IndexMap::new();
    for row in read_csv(path)? {
        let field = |k: &str| -> Result<i64> {
            let v = row
                .get(k)
                .ok_or_else(|| anyhow!("{}: missing {k}", path.display()))?;
            Ok(v.trim().parse()?)
        };
        let pin = row
            .get("pin")
            .ok_or_else(|| anyhow!("{}: missing pin", path.display()))?;
        out.insert(pin.to_uppercase(), (field("x")?, field("y")?, field("z")?));
    }
    Ok(out)
}

/// The top module's GENERIC_IOB cells a PCF signal names (scalar cell name,
/// scalar port bit, or `base[index]` port bit), in cell order.
pub(crate) fn iob_matches(top: &Value, signal: &str) -> Vec<String> {
    let empty = Map::new();
    let cells = pyjson::sub(top, "cells").unwrap_or(&empty);
    let suffix = format!(".{signal}");
    let iob = |c: &Value| pyjson::cell_type(c) == Some("GENERIC_IOB");
    let exact: Vec<String> = cells
        .iter()
        .filter(|(n, c)| iob(c) && n.ends_with(&suffix))
        .map(|(n, _)| n.clone())
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    let ports = pyjson::sub(top, "ports");
    let by_pad = |bit: &Value| -> Vec<String> {
        cells
            .iter()
            .filter(|(_, c)| {
                iob(c)
                    && c.get("connections").and_then(|x| x.get("PAD"))
                        == Some(&Value::Array(vec![bit.clone()]))
            })
            .map(|(n, _)| n.clone())
            .collect()
    };
    if let Some(port) = ports.and_then(|p| p.get(signal)) {
        let bits = port
            .get("bits")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if bits.len() == 1 {
            return by_pad(&bits[0]);
        }
    }
    let Some((base, index)) = indexed(signal) else {
        return Vec::new();
    };
    let Some(port) = ports.and_then(|p| p.get(base)) else {
        return Vec::new();
    };
    let offset = port.get("offset").and_then(Value::as_i64).unwrap_or(0);
    let bits = port
        .get("bits")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let position = index - offset;
    if position < 0 || position >= bits.len() as i64 {
        return Vec::new();
    }
    by_pad(&bits[position as usize])
}

/// `re.fullmatch(r"(.+)\[(-?\d+)\]", signal)`.
pub(crate) fn indexed(signal: &str) -> Option<(&str, i64)> {
    let body = signal.strip_suffix(']')?;
    let open = body.rfind('[')?;
    let (base, digits) = (&body[..open], &body[open + 1..]);
    let unsigned = digits.strip_prefix('-').unwrap_or(digits);
    if base.is_empty() || unsigned.is_empty() || !unsigned.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((base, digits.parse().ok()?))
}

/// `pcf_bind_json._fold_output_tbuf_iobs`: fold a one-driver/one-consumer
/// top-output `$_TBUF_` into its GENERIC_IOB's data and enable.
fn fold_output_tbuf_iobs(top: &mut Value) -> Vec<(String, String)> {
    let mut consumers: HashMap<String, Vec<(String, String)>> = HashMap::new();
    if let Some(cells) = pyjson::sub(top, "cells") {
        for (name, cell) in cells {
            if let Some(conns) = pyjson::sub(cell, "connections") {
                for (port, bits) in conns {
                    if !matches!(direction(cell, port), Some("input" | "inout")) {
                        continue;
                    }
                    for bit in bits.as_array().into_iter().flatten() {
                        consumers
                            .entry(key(bit))
                            .or_default()
                            .push((name.clone(), port.clone()));
                    }
                }
            }
        }
    }
    let mut folded = Vec::new();
    let names: Vec<String> = pyjson::sub(top, "cells")
        .map(|c| c.keys().cloned().collect())
        .unwrap_or_default();
    let cells = top.get_mut("cells").and_then(Value::as_object_mut).unwrap();
    for tbuf_name in names {
        let Some(tbuf) = cells.get(&tbuf_name) else {
            continue;
        };
        if pyjson::cell_type(tbuf) != Some("$_TBUF_") {
            continue;
        }
        if ["A", "E", "Y"].iter().any(|p| conn(tbuf, p).len() != 1) {
            continue;
        }
        let (data, enable, output) = (
            conn(tbuf, "A")[0].clone(),
            conn(tbuf, "E")[0].clone(),
            conn(tbuf, "Y")[0].clone(),
        );
        let users = consumers
            .get(&key(&output))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if users.len() != 1 {
            continue;
        }
        let (iob_name, port) = users[0].clone();
        let Some(iob) = cells.get(&iob_name) else {
            continue;
        };
        let iob_conns = pyjson::sub(iob, "connections");
        if port != "I"
            || pyjson::cell_type(iob) != Some("GENERIC_IOB")
            || iob_conns.and_then(|c| c.get("I")) != Some(&Value::Array(vec![output.clone()]))
            || iob_conns.is_some_and(|c| c.contains_key("EN") || c.contains_key("O"))
        {
            continue;
        }
        let iob = cells.get_mut(&iob_name).unwrap();
        let conns = iob
            .get_mut("connections")
            .and_then(Value::as_object_mut)
            .unwrap();
        conns.insert("I".into(), Value::Array(vec![data]));
        conns.insert("EN".into(), Value::Array(vec![enable]));
        if let Ok(dirs) = pyjson::setdefault_obj(iob, "port_directions") {
            dirs.insert("EN".into(), s("input"));
        }
        if let Ok(attrs) = pyjson::setdefault_obj(iob, "attributes") {
            attrs.insert("agrv2k_output_tbuf_folded".into(), s("1"));
        }
        cells.shift_remove(&tbuf_name);
        folded.push((tbuf_name, iob_name));
    }
    folded
}

fn parameter_bool(parameters: Option<&Map<String, Value>>, name: &str) -> Option<bool> {
    let value = parameters?.get(name)?;
    match value {
        Value::Bool(b) => return Some(*b),
        v if is_int(v) => return Some(v.as_i64() != Some(0)),
        _ => {}
    }
    let lowered = py_str(value).trim().to_lowercase();
    let text = lowered.strip_prefix("0b").unwrap_or(&lowered);
    if !text.is_empty() && text.chars().all(|c| c == '0' || c == '1') {
        return Some(text.contains('1'));
    }
    None
}

/// `engine/pcf_bind_json.py`: bind every PCF signal's GENERIC_IOB to its
/// physical IPAD/OPAD/IOB/OEPAD/CLKIN bel through `NEXTPNR_BEL`.
///
/// `constraints` iterate in `AGRV2K_PCF_JSON` order (sorted by port);
/// `device` is `AGRV2K_DEVICE` (default `AGRV2KL48`). Always rewrites.
pub fn pcf_bind(
    design: &mut Value,
    constraints: &[(String, String)],
    data: &Path,
    device: Option<&str>,
) -> Result<Report> {
    let mut report = Report {
        written: true,
        ..Report::default()
    };
    let mut by_pin: HashMap<&str, &str> = HashMap::new();
    for (port, pin) in constraints {
        if let Some(prev) = by_pin.get(pin.as_str()) {
            bail!(
                "pcf_bind_json: {pin} is assigned to both {prev} and {port}; one package pin carries one port"
            );
        }
        by_pin.insert(pin, port);
    }
    let device = device.filter(|d| !d.is_empty()).unwrap_or("AGRV2KL48");
    let &(_, bond_name, qualified) = PACKAGES
        .iter()
        .find(|p| p.0 == device)
        .ok_or_else(|| anyhow!("unknown device {device}"))?;
    if !qualified {
        report.stderr.push(format!(
            "WARN: {device} physical map is recovered-unqualified; generated image is not silicon-qualified for this package"
        ));
    }
    let bond_path = data.join(bond_name);
    if !bond_path.exists() {
        bail!(
            "pcf_bind_json: physical bond map for {device} is not qualified ({bond_name} missing)"
        );
    }
    let bonds = read_sites(&bond_path)?;
    let l48 = device == "AGRV2KL48";
    let mut bidir: IndexMap<String, Xyz> = IndexMap::new();
    let mut dynamic: IndexMap<String, Xyz> = IndexMap::new();
    if l48 && data.join("physical_iob_L48.csv").exists() {
        bidir = read_sites(&data.join("physical_iob_L48.csv"))?;
    }
    if l48 && data.join("physical_oepad_L48.csv").exists() {
        dynamic = read_sites(&data.join("physical_oepad_L48.csv"))?;
    }
    if crate::emit::device::uses_large_package_pads(device) {
        for (pin, pad) in crate::emit::enables::package_enables(device) {
            let site = (pad.x.into(), pad.y.into(), pad.z.into());
            bidir.insert(pin.clone(), site);
            dynamic.insert(pin, site);
        }
    }
    if device == "AGRV2KQ32" {
        for site in Q32_ENABLED_SITES {
            let pin = bonds
                .iter()
                .find(|(_, s)| **s == site)
                .map(|(n, _)| n.clone())
                .ok_or_else(|| anyhow!("pcf_bind_json: Q32 pad {site:?} has no bond"))?;
            bidir.insert(pin.clone(), site);
            dynamic.insert(pin, site);
        }
    }

    let modules = pyjson::modules_mut(design)?;
    let topname = match modules.iter().find(|(_, m)| pyjson::is_marked_top(m)) {
        Some((n, _)) => n.clone(),
        None => pyjson::first_largest(modules).ok_or_else(|| anyhow!("design has no modules"))?,
    };
    let top = modules.get_mut(&topname).unwrap();
    for (tbuf, iob) in fold_output_tbuf_iobs(top) {
        report
            .stdout
            .push(format!("PCF JSON fold {tbuf} -> {iob}.EN"));
    }

    let mut consumed: HashSet<i64> = HashSet::new();
    for cell in pyjson::sub(top, "cells")
        .into_iter()
        .flat_map(|c| c.values())
    {
        for (port, dir) in pyjson::sub(cell, "port_directions").into_iter().flatten() {
            if matches!(dir.as_str(), Some("input" | "inout")) {
                consumed.extend(conn(cell, port).iter().filter_map(Value::as_i64));
            }
        }
    }
    for port in pyjson::sub(top, "ports")
        .into_iter()
        .flat_map(|p| p.values())
    {
        if port.get("direction").and_then(Value::as_str) == Some("output") {
            consumed.extend(
                port.get("bits")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64),
            );
        }
    }

    let mut bound = 0;
    for (signal, pin) in constraints {
        let upper = pin.to_uppercase();
        if upper == "PIN_HSE" {
            if !l48 {
                bail!("pcf_bind_json: PIN_HSE is not characterized for {device}");
            }
            let matches = iob_matches(top, signal);
            if matches.len() != 1 {
                bail!(
                    "pcf_bind_json: signal {signal} matched {} GENERIC_IOB cells",
                    matches.len()
                );
            }
            let name = &matches[0];
            let cell = top["cells"].get_mut(name).unwrap();
            if direction(cell, "O") != Some("output")
                || direction(cell, "I") == Some("input")
                || direction(cell, "EN") == Some("input")
            {
                bail!("pcf_bind_json: PIN_HSE requires a scalar input signal");
            }
            pyjson::setdefault_obj(cell, "attributes")?.insert("NEXTPNR_BEL".into(), s("CLKIN"));
            report.stdout.push(format!(
                "PCF JSON bind {signal} ({name}) -> CLKIN [PIN_HSE]"
            ));
            bound += 1;
            continue;
        }
        let Some(&xyz) = bonds.get(&upper) else {
            bail!("pcf_bind_json: {pin} is not bonded in {bond_name}");
        };
        let matches = iob_matches(top, signal);
        if matches.len() != 1 {
            bail!(
                "pcf_bind_json: signal {signal} matched {} GENERIC_IOB cells",
                matches.len()
            );
        }
        let name = &matches[0];
        let cell = top["cells"].get_mut(name).unwrap();
        let params = pyjson::sub(cell, "parameters");
        let explicit_input_only = parameter_bool(params, "INPUT_USED") == Some(true)
            && parameter_bool(params, "OUTPUT_USED") == Some(false)
            && parameter_bool(params, "ENABLE_USED") == Some(false);
        let output_used = conn(cell, "O")
            .iter()
            .filter_map(Value::as_i64)
            .any(|b| consumed.contains(&b));
        let (o_out, i_in, en_in) = (
            direction(cell, "O") == Some("output"),
            direction(cell, "I") == Some("input"),
            direction(cell, "EN") == Some("input"),
        );
        let is_bidir = !explicit_input_only && o_out && output_used && i_in && en_in;
        let is_dynamic_output = !explicit_input_only && !output_used && i_in && en_in;
        let characterized = bidir.get(&upper).copied();
        let dynamic_xyz = dynamic.get(&upper).copied();
        let kind = if is_bidir && characterized.is_some() {
            if characterized != Some(xyz) {
                bail!("pcf_bind_json: combined-I/O characterization/bond mismatch for {pin}");
            }
            "IOB"
        } else if is_dynamic_output && dynamic_xyz.is_some() {
            if dynamic_xyz != Some(xyz) {
                bail!("pcf_bind_json: dynamic-output characterization/bond mismatch for {pin}");
            }
            if let Some(conns) = cell.get_mut("connections").and_then(Value::as_object_mut)
                && conns.contains_key("O")
            {
                conns.insert("O".into(), Value::Array(vec![]));
            }
            "OEPAD"
        } else if !is_bidir && characterized.is_some() && xyz.0 == 0 && l48 {
            if characterized != Some(xyz) {
                bail!("pcf_bind_json: combined-I/O characterization/bond mismatch for {pin}");
            }
            "IOB"
        } else if explicit_input_only {
            if let Some(conns) = cell.get_mut("connections").and_then(Value::as_object_mut) {
                for port in ["I", "EN"] {
                    if conns.contains_key(port) {
                        conns.insert(port.into(), Value::Array(vec![]));
                    }
                }
            }
            "IPAD"
        } else if is_bidir {
            bail!("pcf_bind_json: bidirectional pin {pin} is not characterized for {device}");
        } else if is_dynamic_output {
            bail!("pcf_bind_json: dynamic-output pin {pin} is not characterized for {device}");
        } else if o_out {
            "IPAD"
        } else if i_in {
            "OPAD"
        } else {
            bail!("pcf_bind_json: cannot determine direction of {signal}");
        };
        let bel = format!("X{}Y{}_{}{}", xyz.0, xyz.1, kind, xyz.2);
        pyjson::setdefault_obj(cell, "attributes")?.insert("NEXTPNR_BEL".into(), s(&bel));
        report
            .stdout
            .push(format!("PCF JSON bind {signal} ({name}) -> {bel}"));
        bound += 1;
    }
    report
        .stdout
        .push(format!("pcf_bind_json: bound {bound} I/O cell(s)"));
    Ok(report)
}

/// The module `cli.py`'s PCF checks read: first marked top, else first largest.
fn pcf_top(design: &Value) -> Result<&Value> {
    let modules = design
        .get("modules")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty());
    let modules = modules.ok_or_else(|| anyhow!("synthesized design has no modules"))?;
    let name = match modules.iter().find(|(_, m)| pyjson::is_marked_top(m)) {
        Some((n, _)) => n.clone(),
        None => pyjson::first_largest(modules).unwrap(),
    };
    Ok(&modules[&name])
}

/// `cli._pcf_output_constraints`: the PCF entries whose IOB can drive its pad.
pub fn output_constraints(design: &Value, pcf: &Pcf) -> Result<Pcf> {
    let top = pcf_top(design)?;
    let mut outputs = Pcf::new();
    for (signal, pin) in pcf {
        let resolved = iob_matches(top, signal);
        if resolved.len() != 1 {
            bail!(
                "PCF signal {signal} matched {} synthesized GENERIC_IOB cells",
                resolved.len()
            );
        }
        let cell = &top["cells"][&resolved[0]];
        let pad_input = direction(cell, "O") == Some("output");
        let pad_output = direction(cell, "I") == Some("input");
        let output_enable = direction(cell, "EN") == Some("input");
        if (output_enable && !pad_output) || (pad_input && pad_output && !output_enable) {
            bail!("PCF signal {signal} has malformed bidirectional I/O directions");
        }
        if !pad_input && !pad_output {
            bail!("cannot determine synthesized I/O direction of PCF signal {signal}");
        }
        if pad_output {
            outputs.insert(signal.clone(), pin.clone());
        }
    }
    Ok(outputs)
}

/// `cli._unconstrained_pads`: output-capable top pads no `set_io` names.
pub fn unconstrained_pads(design: &Value, pcf: &Pcf) -> Result<Vec<String>> {
    let top = pcf_top(design)?;
    let empty = Map::new();
    let ports = pyjson::sub(top, "ports").unwrap_or(&empty);
    let iobs: Vec<(&String, &Value)> = pyjson::sub(top, "cells")
        .into_iter()
        .flatten()
        .filter(|(_, c)| pyjson::cell_type(c) == Some("GENERIC_IOB"))
        .collect();
    if iobs.is_empty() {
        return Ok(Vec::new());
    }
    let pad_bit_of_cell = |cell: &Value| -> Option<Value> {
        let pad = conn(cell, "PAD");
        (pad.len() == 1).then(|| pad[0].clone())
    };
    let bits_of = |port: &Value| -> Vec<Value> {
        port.get("bits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let pad_bit_of_signal = |signal: &str| -> Option<Value> {
        if let Some(port) = ports.get(signal) {
            let bits = bits_of(port);
            if bits.len() == 1 {
                return Some(bits[0].clone());
            }
        }
        if let Some((base, index)) = indexed(signal)
            && let Some(port) = ports.get(base)
        {
            let position = index - port.get("offset").and_then(Value::as_i64).unwrap_or(0);
            let bits = bits_of(port);
            if position >= 0 && (position as usize) < bits.len() {
                return Some(bits[position as usize].clone());
            }
        }
        let suffix = format!(".{signal}");
        for (name, cell) in &iobs {
            if name.as_str() == signal || name.ends_with(&suffix) {
                return pad_bit_of_cell(cell);
            }
        }
        None
    };
    let claimed: HashSet<String> = pcf
        .keys()
        .filter_map(|sig| pad_bit_of_signal(sig))
        .map(|b| key(&b))
        .collect();
    let mut spelled: HashMap<String, String> = HashMap::new();
    for (port, spec) in ports {
        let bits = bits_of(spec);
        let offset = spec.get("offset").and_then(Value::as_i64).unwrap_or(0);
        for (index, bit) in bits.iter().enumerate() {
            let name = if bits.len() == 1 {
                port.clone()
            } else {
                format!("{port}[{}]", index as i64 + offset)
            };
            spelled.insert(key(bit), name);
        }
    }
    let mut sorted = iobs.clone();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut missing = Vec::new();
    for (name, cell) in sorted {
        let Some(bit) = pad_bit_of_cell(cell) else {
            continue;
        };
        if claimed.contains(&key(&bit)) || direction(cell, "I") != Some("input") {
            continue;
        }
        missing.push(
            spelled
                .get(&key(&bit))
                .cloned()
                .unwrap_or_else(|| name.clone()),
        );
    }
    Ok(missing)
}

/// `cli._typed_hard_output_pins`: PCF pins owned by a complete typed
/// hard-peripheral output profile.
pub fn typed_hard_output_pins(design: &Value, output_pcf: &Pcf) -> Result<BTreeSet<String>> {
    let modules = design["modules"]
        .as_object()
        .ok_or_else(|| anyhow!("design has no modules"))?;
    let top = match modules.values().find(|m| pyjson::is_marked_top(m)) {
        Some(m) => m,
        None => {
            &modules
                [&pyjson::first_largest(modules).ok_or_else(|| anyhow!("design has no modules"))?]
        }
    };
    let types: HashSet<&str> = pyjson::sub(top, "cells")
        .into_iter()
        .flatten()
        .filter_map(|(_, c)| pyjson::cell_type(c))
        .collect();
    let selected: HashSet<&str> = output_pcf.values().map(String::as_str).collect();
    let spi = |n: u8| -> Vec<String> {
        ["SCK", "CSN", "MOSI"]
            .iter()
            .flat_map(|p| [format!("MCU_SPI{n}_{p}_DATA"), format!("MCU_SPI{n}_{p}_OE")])
            .collect()
    };
    let profiles: [(Vec<&str>, Vec<String>); 3] = [
        (
            vec!["PIN_10"],
            vec!["MCU_UART0_TXD_DATA".into(), "MCU_UART0_TXD_OE".into()],
        ),
        (vec!["PIN_12", "PIN_13", "PIN_14"], spi(0)),
        (vec!["PIN_12", "PIN_13", "PIN_14"], spi(1)),
    ];
    let mut owned = BTreeSet::new();
    for (pins, need) in profiles {
        if pins.iter().all(|p| selected.contains(p))
            && need.iter().all(|t| types.contains(t.as_str()))
        {
            owned.extend(pins.iter().map(|p| p.to_string()));
        }
    }
    Ok(owned)
}

type Feed = (Option<String>, Option<String>, Option<String>);

fn feed(row: &Row, a: &str, b: &str, c: &str) -> Feed {
    (
        row.get(a).cloned(),
        row.get(b).cloned(),
        row.get(c).cloned(),
    )
}

fn freed_feeds(chipdb: &Path) -> Result<HashSet<Feed>> {
    let path = chipdb.join("pad_output_approaches_L48.csv");
    if !path.exists() {
        return Ok(HashSet::new());
    }
    Ok(read_csv(&path)?
        .iter()
        .map(|r| feed(r, "feed_res", "feed_x", "feed_y"))
        .collect())
}

fn truthy(v: &Option<String>) -> bool {
    v.as_deref().is_some_and(|s| !s.is_empty())
}

/// `cli._shared_pad_corridor_conflicts`: one message per group of output
/// pins whose only qualified corridors share a wire.
pub fn shared_pad_corridor_conflicts(
    output_pcf: &Pcf,
    chipdb: &Path,
    design: Option<&Value>,
) -> Result<Vec<String>> {
    let path = chipdb.join("pad_output_qualified_L48.csv");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let extras = freed_feeds(chipdb)?;
    let mut corridor: IndexMap<Option<String>, Vec<String>> = IndexMap::new();
    for row in read_csv(&path)? {
        let mut wires = Vec::new();
        let f = feed(&row, "src_res", "src_x", "src_y");
        if truthy(&f.0) && truthy(&f.1) && truthy(&f.2) {
            wires.push(format!(
                "{}@({},{})",
                f.0.as_ref().unwrap(),
                f.1.as_ref().unwrap(),
                f.2.as_ref().unwrap()
            ));
        }
        let a = feed(&row, "approach_res", "approach_x", "approach_y");
        if truthy(&a.0) && truthy(&a.1) && truthy(&a.2) && !extras.contains(&f) {
            wires.push(format!(
                "{}@({},{})",
                a.0.unwrap(),
                a.1.unwrap(),
                a.2.unwrap()
            ));
        }
        corridor.insert(row.get("pin").cloned(), wires);
    }
    let mut net_of_port: HashMap<String, String> = HashMap::new();
    if let Some(design) = design
        && let Some(modules) = design.get("modules").and_then(Value::as_object)
        && !modules.is_empty()
    {
        let name = match modules.iter().find(|(_, m)| pyjson::is_marked_top(m)) {
            Some((n, _)) => n.clone(),
            None => pyjson::first_largest(modules).unwrap(),
        };
        for (port, spec) in pyjson::sub(&modules[&name], "ports").into_iter().flatten() {
            net_of_port.insert(
                port.clone(),
                spec.get("bits")
                    .cloned()
                    .unwrap_or(Value::Array(vec![]))
                    .to_string(),
            );
        }
    }
    let wires_of = |pin: &str| {
        corridor
            .get(&Some(pin.to_string()))
            .cloned()
            .unwrap_or_default()
    };
    let mut sorted: Vec<(&String, &String)> = output_pcf.iter().collect();
    sorted.sort();
    let mut holders: IndexMap<String, Vec<(String, String)>> = IndexMap::new();
    for (port, pin) in &sorted {
        for wire in wires_of(pin) {
            holders
                .entry(wire)
                .or_default()
                .push(((*port).clone(), (*pin).clone()));
        }
    }
    let used: HashSet<String> = output_pcf.values().flat_map(|p| wires_of(p)).collect();
    let selected: HashSet<&String> = output_pcf.values().collect();
    let mut free: Vec<String> = corridor
        .iter()
        .filter_map(|(pin, wires)| {
            let pin = pin.as_ref().filter(|p| !p.is_empty())?;
            (!selected.contains(pin) && !wires.iter().any(|w| used.contains(w)))
                .then(|| pin.clone())
        })
        .collect();
    free.sort_by_key(|p| {
        p.chars()
            .filter(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .unwrap_or(0)
    });
    let mut messages = Vec::new();
    let mut reported: HashSet<Vec<String>> = HashSet::new();
    for (wire, users) in &holders {
        let pins: Vec<String> = users
            .iter()
            .map(|(_, p)| p.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if pins.len() < 2 || reported.contains(&pins) {
            continue;
        }
        if !net_of_port.is_empty() {
            let nets: HashSet<String> = users
                .iter()
                .map(|(port, _)| {
                    net_of_port
                        .get(port)
                        .cloned()
                        .unwrap_or_else(|| format!("?{port}"))
                })
                .collect();
            if nets.len() == 1 {
                continue;
            }
        }
        reported.insert(pins.clone());
        let groups: Vec<String> = pins
            .iter()
            .map(|pin| {
                let ports: Vec<&str> = users
                    .iter()
                    .filter(|(_, held)| held == pin)
                    .map(|(p, _)| p.as_str())
                    .collect();
                format!("{pin} ({})", ports.join(", "))
            })
            .collect();
        let free_text = if free.is_empty() {
            "none left in this PCF".to_string()
        } else {
            free.join(", ")
        };
        messages.push(format!(
            "output pads {} share the only qualified feed wire {wire}; two different nets cannot \
             drive them at once, so place-and-route would fail on every attempt. Move one output \
             to a qualified pad with an unshared corridor ({free_text}), or drive both pads from one signal.",
            groups.join(" and ")
        ));
    }
    Ok(messages)
}

/// `cli._qualified_pad_vendor_out`: the one vendor-output slice the
/// output-capable PCF pads require, if any.
pub fn qualified_pad_vendor_out(
    output_pcf: &Pcf,
    chipdb: &Path,
    hard_output_pins: &BTreeSet<String>,
) -> Result<Option<String>> {
    let path = chipdb.join("pad_output_qualified_L48.csv");
    if !path.exists() {
        return Ok(None);
    }
    let freed = freed_feeds(chipdb)?;
    let pins: HashSet<&String> = output_pcf.values().collect();
    let mut selected = BTreeSet::new();
    for row in read_csv(&path)? {
        let Some(pin) = row.get("pin") else { continue };
        let slice = row
            .get("vendor_out_slice")
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        if pins.contains(pin)
            && !hard_output_pins.contains(pin)
            && !slice.is_empty()
            && !freed.contains(&feed(&row, "src_res", "src_x", "src_y"))
        {
            selected.insert(slice);
        }
    }
    if selected.len() > 1 {
        bail!(
            "PCF selects qualified pads requiring multiple vendor-output slices: {}; \
             the current architecture option admits one exact slice",
            selected.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    Ok(selected.into_iter().next())
}
