//! Identity-LUT buffer insertion: `pad_isolate.py`, `bram_pin_buffer.py`
//! and `fanout_split.py`.

use super::Report;
#[cfg(not(feature = "ordered"))]
use super::ShiftRemove as _;
use super::pcf::py_repr;
use super::pyjson::{self, K4, conn, direction};
use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

type Sink = (String, String, usize);

/// Remove generated bus buffers whose outputs have no consumers. `keep`
/// preserves live lane isolation through synthesis, but unused lanes must not
/// compete for the MCU's narrow ingress corridors during placement.
pub fn discard_unused_bus_buffers(design: &mut Value) -> Result<Report> {
    let top = pyjson::top_name(pyjson::modules_mut(design)?, true)?;
    let module = &design["modules"][&top];
    let cells = module["cells"]
        .as_object()
        .ok_or_else(|| anyhow!("missing cells"))?;
    let mut used = HashSet::new();
    for cell in cells.values() {
        for (port, bits) in pyjson::sub(cell, "connections").into_iter().flatten() {
            if direction(cell, port) != Some("output") {
                used.extend(
                    bits.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64),
                );
            }
        }
    }
    // A top-level output is also an observable consumer.
    for port in module["ports"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.values())
    {
        if port["direction"] != "input" {
            used.extend(
                port["bits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64),
            );
        }
    }
    let remove: Vec<_> = cells
        .iter()
        .filter_map(|(name, cell)| {
            let marked = cell["attributes"]["agrv2k_bus_buffer"]
                .as_str()
                .is_some_and(|s| {
                    !s.is_empty() && s.bytes().all(|b| b == b'0' || b == b'1') && s.contains('1')
                });
            (marked
                && pyjson::cell_type(cell) == Some("LUT")
                && cell["attributes"].get("BEL").is_none()
                && conn(cell, "Q")
                    .iter()
                    .all(|b| b.as_i64().is_none_or(|b| !used.contains(&b))))
            .then(|| name.clone())
        })
        .collect();
    let cells = pyjson::cells_mut(design, &top)?;
    for name in &remove {
        cells.remove(name);
    }
    Ok(Report {
        written: !remove.is_empty(),
        stdout: if remove.is_empty() {
            Vec::new()
        } else {
            vec![format!(
                "[build] removed {} unused generated bus buffer(s)",
                remove.len()
            )]
        },
        stderr: Vec::new(),
    })
}

fn top_cells(design: &mut Value) -> Result<&mut Map<String, Value>> {
    let top = pyjson::top_name(pyjson::modules_mut(design)?, true)?;
    pyjson::cells_mut(design, &top)
}

fn max_bit(cells: &Map<String, Value>) -> i64 {
    cells
        .values()
        .flat_map(|c| {
            pyjson::sub(c, "connections")
                .into_iter()
                .flat_map(|m| m.values())
        })
        .flat_map(|b| b.as_array().into_iter().flatten())
        .filter_map(Value::as_i64)
        .max()
        .unwrap_or(0)
}

fn set_conn(cells: &mut Map<String, Value>, cell: &str, port: &str, bits: Value) {
    if let Some(c) = cells
        .get_mut(cell)
        .and_then(|c| c.get_mut("connections"))
        .and_then(Value::as_object_mut)
    {
        c.insert(port.to_string(), bits);
    }
}

/// Processor lanes whose only vendor exit reaches the second LUT input.
const SECOND_INPUT_LANES: [&str; 1] = ["MCU_GPIO1_OUT5"];

/// `pad_isolate.py`: give every GENERIC_IOB output (and logic-driven output
/// enable) a dedicated identity-LUT driver whose only consumer is the pad;
/// turn constant open-drain data into a LUT.
pub fn pad_isolate(design: &mut Value) -> Result<Report> {
    isolate_pad_drivers(design, None)
}

pub(super) fn isolate_pad_drivers(design: &mut Value, device: Option<&str>) -> Result<Report> {
    let cells = top_cells(design)?;
    let mut next_bit = max_bit(cells) + 1;
    let mut users: HashMap<i64, Vec<Sink>> = HashMap::new();
    let mut drivers: HashMap<i64, String> = HashMap::new();
    for (name, cell) in cells.iter() {
        for (port, bits) in pyjson::sub(cell, "connections").into_iter().flatten() {
            let bits = bits.as_array().map(Vec::as_slice).unwrap_or(&[]);
            if direction(cell, port) == Some("output") {
                for bit in bits.iter().filter_map(Value::as_i64) {
                    drivers.insert(bit, name.clone());
                }
                continue;
            }
            for (index, bit) in bits.iter().enumerate() {
                if let Some(bit) = bit.as_i64() {
                    users
                        .entry(bit)
                        .or_default()
                        .push((name.clone(), port.clone(), index));
                }
            }
        }
    }
    // A shared LUT may have no site reachable from every package input.
    // Give each receiver one transparent LUT before fanout. This leaves
    // the placer free to permute its input axis on short local wires.
    let mut added = 0;
    if device.is_some_and(crate::emit::device::uses_large_package_pads) {
        let pads: Vec<_> = cells
            .iter()
            .filter_map(|(name, cell)| {
                let port = match pyjson::cell_type(cell)? {
                    "GENERIC_IOB" => "O",
                    // A processor endpoint cannot reach a whole bank of
                    // dedicated pad drivers. Share one fabric exit first.
                    "MCU_DIN" => {
                        let bit = conn(cell, "DIN").first()?.as_i64()?;
                        let sinks = users.get(&bit)?;
                        if sinks.len() < 2
                            || !sinks.iter().any(|(n, _, _)| {
                                pyjson::cell_type(&cells[n]) == Some("GENERIC_IOB")
                                    && !conn(&cells[n], "EN").is_empty()
                            })
                        {
                            return None;
                        }
                        "DIN"
                    }
                    _ => return None,
                };
                Some((name.clone(), port, conn(cell, port).first()?.as_i64()?))
            })
            .collect();
        for (name, port, bit) in pads {
            let wire = next_bit;
            next_bit += 1;
            let buf = format!("$package_input{name}");
            if cells.contains_key(&buf) {
                bail!("duplicate package input buffer {buf}");
            }
            // qin tagged direct pad-to-register paths before isolation.
            // Their LUT now reads fabric data, so pack it as ordinary logic.
            for (sink, port, _) in users.get(&bit).into_iter().flatten() {
                if port == "I"
                    && pyjson::cell_type(&cells[sink]) == Some("LUT")
                    && let Some(attrs) = cells[sink]
                        .get_mut("attributes")
                        .and_then(Value::as_object_mut)
                {
                    attrs.shift_remove("agrv2k_registered_pad_input");
                }
            }
            set_conn(cells, &name, port, json!([wire]));
            cells.insert(
                buf.clone(),
                json!({
                    "hide_name":1,"type":"LUT",
                    "parameters":{"INIT":"1010101010101010","K":K4},
                    "attributes":{"keep":"1"},
                    "port_directions":{"I":"input","Q":"output"},
                    "connections":{"I":[wire,"0","0","0"],"Q":[bit]}
                }),
            );
            drivers.insert(bit, buf);
            added += 1;
        }
    }
    let inputs = if added == 0 {
        String::new()
    } else {
        format!("{added} input buffer(s), ")
    };
    let (mut examined, mut serial) = (0, 1);
    let mut names: Vec<String> = cells.keys().cloned().collect();
    names.sort();
    for name in names {
        if pyjson::cell_type(&cells[&name]) != Some("GENERIC_IOB") {
            continue;
        }
        for pad_port in ["I", "EN"] {
            let data = conn(&cells[&name], pad_port).to_vec();
            let enable = conn(&cells[&name], "EN").to_vec();
            let constant =
                matches!(data.as_slice(), [Value::String(c)] if c == "0" || c == "1" || c == "x");
            if pad_port == "I" && constant && enable.len() == 1 && pyjson::is_int(&enable[0]) {
                let output_bit = next_bit;
                next_bit += 1;
                let buf = format!("$pad_const${serial}");
                serial += 1;
                let init = if data[0] == "1" { "1" } else { "0" }.repeat(16);
                cells.insert(
                    buf,
                    json!({
                        "hide_name": 1, "type": "LUT",
                        "parameters": {"INIT": init, "K": K4},
                        "attributes": {"agrv2k_pad_buffer": "1", "keep": "1"},
                        "port_directions": {"I": "input", "Q": "output"},
                        "connections": {"I": ["0", "0", "0", "0"], "Q": [output_bit]},
                    }),
                );
                set_conn(cells, &name, "I", json!([output_bit]));
                users.insert(output_bit, vec![(name.clone(), "I".into(), 0)]);
                added += 1;
                continue;
            }
            let bit = match data.as_slice() {
                [b] if pyjson::is_int(b) => b.as_i64().unwrap(),
                _ => continue,
            };
            if pad_port == "I" {
                examined += 1;
            }
            let driver = drivers.get(&bit).and_then(|d| cells.get(d));
            let driver_type = driver.and_then(pyjson::cell_type);
            let dedicated = users.entry(bit).or_default().len() <= 1 && driver_type == Some("LUT");
            let pad_buffer = driver
                .and_then(|d| d.get("attributes"))
                .and_then(|a| a.get("agrv2k_pad_buffer"))
                .is_some_and(truthy);
            // The X0Y4 left-bank driver has a fixed slice. An MCU address or
            // data lane may only reach LUT inputs elsewhere. Keep an ordinary
            // LUT between that endpoint and the fixed pad driver.
            let bel = cells[&name]["attributes"]["NEXTPNR_BEL"].as_str();
            let left_output = pad_port == "I"
                && match device {
                    Some("AGRV2KL48") => matches!(
                        bel,
                        Some("X0Y4_IOB0" | "X0Y4_IOB1" | "X0Y4_IOB2" | "X0Y4_IOB3")
                    ),
                    Some("AGRV2KL64" | "AGRV2KL100") => matches!(
                        bel,
                        Some(
                            "X0Y4_OPAD0"
                                | "X0Y4_OPAD1"
                                | "X0Y4_OPAD2"
                                | "X0Y4_OPAD3"
                                | "X0Y4_IOB0"
                                | "X0Y4_IOB1"
                                | "X0Y4_IOB2"
                                | "X0Y4_IOB3"
                                | "X0Y4_OEPAD0"
                                | "X0Y4_OEPAD1"
                                | "X0Y4_OEPAD2"
                                | "X0Y4_OEPAD3"
                        )
                    ),
                    _ => false,
                };
            let fixed_input = left_output
                && dedicated
                && driver.is_some_and(|lut| {
                    conn(lut, "I")
                        .iter()
                        .filter_map(Value::as_i64)
                        .filter_map(|b| drivers.get(&b))
                        .any(|cell| pyjson::cell_type(&cells[cell]) == Some("MCU_DIN"))
                });
            // The input buffer must stay close to its receiver. Some
            // output feeders cannot be reached from those same sites.
            let shared_input_site = !enable.is_empty()
                && drivers
                    .get(&bit)
                    .is_some_and(|d| d.starts_with("$package_input"));
            if dedicated && (pad_port == "I" || pad_buffer) && !fixed_input && !shared_input_site {
                continue;
            }
            let stages = if left_output && driver_type == Some("MCU_DIN") {
                2
            } else {
                1
            };
            let mut bit = bit;
            let mut pin = usize::from(driver_type.is_some_and(|t| SECOND_INPUT_LANES.contains(&t)));
            for _ in 0..stages {
                let output_bit = next_bit;
                next_bit += 1;
                let mut buf = format!("$pad_buf${serial}");
                while cells.contains_key(&buf) {
                    serial += 1;
                    buf = format!("$pad_buf${serial}");
                }
                serial += 1;
                let mut inputs = vec![json!("0"); 4];
                inputs[pin] = json!(bit);
                let init = ["1010101010101010", "1100110011001100"][pin];
                cells.insert(
                    buf.clone(),
                    json!({
                        "hide_name": 1, "type": "LUT",
                        "parameters": {"INIT": init, "K": K4},
                        "attributes": {"agrv2k_pad_buffer": "1", "keep": "1"},
                        "port_directions": {"I": "input", "Q": "output"},
                        "connections": {"I": inputs, "Q": [output_bit]},
                    }),
                );
                set_conn(cells, &name, pad_port, json!([output_bit]));
                let list = users.entry(bit).or_default();
                list.retain(|u| !(u.0 == name && u.1 == pad_port));
                list.push((buf, "I".into(), pin));
                users.insert(output_bit, vec![(name.clone(), pad_port.into(), 0)]);
                added += 1;
                bit = output_bit;
                pin = 0;
            }
        }
    }
    Ok(Report {
        written: added > 0,
        stdout: vec![format!(
            "pad_isolate: {inputs}{examined} output pad(s), inserted {added} dedicated identity LUT driver(s)"
        )],
        stderr: Vec::new(),
    })
}

/// Python truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `bram_pin_buffer.py`: put an identity LUT between a non-LUT driver and
/// BRAM `AddressA[4]`, whose qualified source slot splits F and Q.
pub fn bram_pin_buffer(design: &mut Value) -> Result<Report> {
    let cells = top_cells(design)?;
    let mut next_bit = max_bit(cells) + 1;
    let mut drivers: HashMap<i64, String> = HashMap::new();
    for (name, cell) in cells.iter() {
        for (port, bits) in pyjson::sub(cell, "connections").into_iter().flatten() {
            if direction(cell, port) == Some("output") {
                for bit in bits
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                {
                    drivers.insert(bit, name.clone());
                }
            }
        }
    }
    // Opposite read clocks also put the B address and write registers in
    // different domains. Decouple those inputs from the shared ingress
    // tiles and give RAM-to-RAM nets a routable combinational midpoint.
    let mixed = cells
        .values()
        .filter(|c| {
            pyjson::cell_type(c) == Some("ALTA_BRAM9K")
                && c["attributes"]
                    .get(crate::clockbram::split::STYLE)
                    .is_some()
        })
        .filter_map(|c| conn(c, "Clk0").first().and_then(Value::as_i64))
        .collect::<HashSet<_>>()
        .len()
        > 1;
    let (mut added, mut examined, mut serial) = (0, 0, 1);
    let mut names: Vec<String> = cells.keys().cloned().collect();
    names.sort();
    for name in names {
        if pyjson::cell_type(&cells[&name]) != Some("ALTA_BRAM9K") {
            continue;
        }
        // Independent address registers cannot share the same clock tile.
        // Re-drive port A combinationally so the pin packer can still place
        // both buses at the scarce X14Y4 and X14Y10 ingress sites.
        let split = cells[&name]["attributes"]
            .get(crate::clockbram::split::STYLE)
            .is_some();
        let mut ports = vec![("AddressA", 4..if split { 13 } else { 5 })];
        if split && mixed {
            ports.extend([("AddressB", 4..13), ("DataInB", 0..18), ("WeB", 0..1)]);
        }
        for (port, index) in ports
            .into_iter()
            .flat_map(|(port, indices)| indices.map(move |i| (port, i)))
        {
            let Some(bit) = conn(&cells[&name], port).get(index).and_then(Value::as_i64) else {
                continue;
            };
            examined += 1;
            if drivers
                .get(&bit)
                .and_then(|d| cells.get(d))
                .and_then(pyjson::cell_type)
                == Some("LUT")
            {
                continue;
            }
            let output_bit = next_bit;
            next_bit += 1;
            let mut buf = format!("$bram_pin_buf${serial}");
            while cells.contains_key(&buf) {
                serial += 1;
                buf = format!("$bram_pin_buf${serial}");
            }
            serial += 1;
            cells.insert(
                buf,
                json!({
                    "hide_name": 1, "type": "LUT",
                    "parameters": {"INIT": "1010101010101010", "K": K4},
                    "attributes": {"agrv2k_bram_pin_buffer": format!("{port}[{index}]"), "keep": "1"},
                    "port_directions": {"I": "input", "Q": "output"},
                    "connections": {"I": [bit, "0", "0", "0"], "Q": [output_bit]},
                }),
            );
            cells[&name]["connections"][port][index] = json!(output_bit);
            added += 1;
        }
    }
    Ok(Report {
        written: added > 0,
        stdout: vec![format!(
            "bram_pin_buffer: {examined} split-presentation BRAM pin(s), inserted {added} identity LUT driver(s)"
        )],
        stderr: Vec::new(),
    })
}

fn connections(cell: &Value) -> Result<&Map<String, Value>> {
    cell.get("connections")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("KeyError: 'connections'"))
}

/// `fanout_split.py <json> <maxfo>`: bound data-net fanout of LUT/DFF/IOB
/// drivers with balanced identity-LUT trees.
pub fn fanout_split(design: &mut Value, maxfo: usize) -> Result<Report> {
    if maxfo < 2 {
        bail!("fanout_split: MAXFO must be at least 2");
    }
    let cells = top_cells(design)?;
    let mut next_bit = cells
        .values()
        .map(|c| {
            connections(c).map(|m| {
                m.values()
                    .flat_map(|b| b.as_array().into_iter().flatten())
                    .filter_map(Value::as_i64)
                    .max()
            })
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(0)
        + 1;
    let mut drivers: HashMap<i64, String> = HashMap::new();
    let mut users: IndexMap<i64, Vec<Sink>> = IndexMap::new();
    for (name, cell) in cells.iter() {
        for (port, bits) in connections(cell)? {
            for (index, bit) in bits.as_array().into_iter().flatten().enumerate() {
                let Some(bit) = bit.as_i64() else { continue };
                if direction(cell, port) == Some("output") {
                    drivers.insert(bit, name.clone());
                } else {
                    users
                        .entry(bit)
                        .or_default()
                        .push((name.clone(), port.clone(), index));
                }
            }
        }
    }
    let type_of = |cells: &Map<String, Value>, n: &str| -> Result<String> {
        pyjson::cell_type(&cells[n])
            .map(str::to_string)
            .ok_or_else(|| anyhow!("KeyError: 'type'"))
    };
    let mut targets = Vec::new();
    for (bit, sinks) in &users {
        let Some(driver) = drivers.get(bit) else {
            continue;
        };
        if sinks.len() <= maxfo {
            continue;
        }
        let driver_type = type_of(cells, driver)?;
        if !["LUT", "DFF", "GENERIC_IOB"].contains(&driver_type.as_str()) {
            continue;
        }
        if driver_type == "GENERIC_IOB"
            && sinks
                .iter()
                .any(|(_, p, _)| ["CLK", "C", "Clk0", "Clk1"].contains(&p.as_str()))
        {
            continue;
        }
        targets.push(*bit);
    }
    let mut ff_by_d: HashMap<String, Vec<&String>> = HashMap::new();
    for (name, ff) in cells.iter() {
        if ["DFF", "DFFE", "$_DFF_PP0_"].contains(&type_of(cells, name)?.as_str()) {
            let d = ff
                .get("connections")
                .and_then(|c| c.get("D"))
                .map(Value::to_string)
                .unwrap_or_default();
            ff_by_d.entry(d).or_default().push(name);
        }
    }
    let mut protected: HashSet<(String, String, String, usize)> = HashSet::new();
    for (name, lut) in cells.iter() {
        let attrs = lut.get("attributes");
        let attr = |k: &str| attrs.and_then(|a| a.get(k)).and_then(Value::as_str) == Some("1");
        let axis = if attr("agrv2k_local_qin_feedback") {
            Some(2)
        } else if attr("agrv2k_direct_d_feedback") {
            Some(3)
        } else {
            None
        };
        let (inputs, output) = (conn(lut, "I"), conn(lut, "Q"));
        let Some(axis) = axis else { continue };
        if type_of(cells, name)? != "LUT" || inputs.len() != 4 || output.len() != 1 {
            continue;
        }
        let paired = ff_by_d
            .get(&Value::Array(output.to_vec()).to_string())
            .cloned()
            .unwrap_or_default();
        if paired.len() != 1 || conn(&cells[paired[0]], "Q") != [inputs[axis].clone()] {
            continue;
        }
        protected.insert((output[0].to_string(), paired[0].clone(), "D".into(), 0));
        protected.insert((inputs[axis].to_string(), name.clone(), "I".into(), axis));
    }
    let (mut made, mut next_name) = (0, 1);
    let mut new_buffer = |cells: &mut Map<String, Value>| -> (String, i64) {
        made += 1;
        let output_bit = next_bit;
        next_bit += 1;
        let mut name = format!("$fanout_buf${next_name}");
        while cells.contains_key(&name) {
            next_name += 1;
            name = format!("$fanout_buf${next_name}");
        }
        next_name += 1;
        cells.insert(
            name.clone(),
            json!({
                "hide_name": 1, "type": "LUT",
                "parameters": {"INIT": "1010101010101010", "K": K4},
                "attributes": {"agrv2k_fanout_buffer": "1"},
                "port_directions": {"I": "input", "Q": "output"},
                "connections": {"I": ["0", "0", "0", "0"], "Q": [output_bit]},
            }),
        );
        (name, output_bit)
    };
    const HARD: [&str; 4] = ["ALTA_BRAM9K", "MCU", "MCU_DIN", "MCU_DOUT"];
    for &bit in &targets {
        let mut sinks = Vec::new();
        for sink in &users[&bit] {
            let hard = HARD.contains(&type_of(cells, &sink.0)?.as_str());
            if !hard
                && !protected.contains(&(bit.to_string(), sink.0.clone(), sink.1.clone(), sink.2))
            {
                sinks.push(sink.clone());
            }
        }
        if sinks.len() <= maxfo {
            continue;
        }
        let mut level = Vec::new();
        for chunk in sinks.chunks(maxfo) {
            let (name, output_bit) = new_buffer(cells);
            for (cell_name, port, index) in chunk {
                cells[cell_name]["connections"][port][*index] = json!(output_bit);
            }
            level.push(name);
        }
        while level.len() > maxfo {
            let mut parents = Vec::new();
            for chunk in level.chunks(maxfo) {
                let (parent, parent_bit) = new_buffer(cells);
                for child in chunk {
                    cells[child]["connections"]["I"][0] = json!(parent_bit);
                }
                parents.push(parent);
            }
            level = parents;
        }
        for root in &level {
            cells[root]["connections"]["I"][0] = json!(bit);
        }
    }
    let mut check: IndexMap<i64, Vec<(String, String)>> = IndexMap::new();
    for (name, cell) in cells.iter() {
        for (port, bits) in connections(cell)? {
            if direction(cell, port) != Some("output") {
                continue;
            }
            for bit in bits
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
            {
                check
                    .entry(bit)
                    .or_default()
                    .push((name.clone(), port.clone()));
            }
        }
    }
    if let Some((bit, ports)) = check.iter().find(|(_, p)| p.len() > 1) {
        let shown: Vec<String> = ports
            .iter()
            .map(|(n, p)| format!("({}, {})", py_repr(n), py_repr(p)))
            .collect();
        bail!(
            "fanout_split: internal error: bit {bit} has multiple drivers [{}]",
            shown.join(", ")
        );
    }
    Ok(Report {
        written: made > 0,
        stdout: vec![format!(
            "fanout_split: MAXFO={maxfo}, inserted {made} identity LUT buffers across {} nets",
            targets.len()
        )],
        stderr: Vec::new(),
    })
}
