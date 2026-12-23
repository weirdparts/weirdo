//! Fail-closed routed validation for the typed HWDATA25 endpoint (`mcu_endpoint.py`).

use super::pyval::{as_int, attrs, cell_type, py_str, repr_opt, repr_str};
use crate::data::Data;
use anyhow::Result;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

const INTENT: [&str; 4] = [
    "AGRV2K_MCU_ENDPOINT_INTERFACE",
    "AGRV2K_MCU_ENDPOINT_LANE",
    "AGRV2K_MCU_ENDPOINT_MODE",
    "AGRV2K_MCU_ENDPOINT_VERSION",
];
const HEADER: [&str; 15] = [
    "schema_version",
    "interface",
    "lane",
    "cell_type",
    "cell_port",
    "hard_pin",
    "hard_bel",
    "source_root",
    "first_hop_dst",
    "mode",
    "selector_owner",
    "selector_field",
    "selector_selection",
    "evidence_tier",
    "evidence",
];
/// The one admitted capability row, in `HEADER` order.
const CAPABILITY: [&str; 15] = [
    "1",
    "HWDATA",
    "25",
    "MCU_DIN",
    "DIN",
    "MCU_DIN69",
    "X10Y5_MCU_DIN69",
    "X13Y9_BufMUX07",
    "X13Y9_InputMUX06",
    "DIRECT_FABRIC_INPUT",
    "mcu",
    "InputMUX6",
    "0",
    "silicon_lane_identity",
    "group6-hwdata25-lane-identity-and-vendor-ahbrwide32-route",
];
const SOURCE_ROOT: &str = "X13Y9_BufMUX07";
const FIRST_HOP_DST: &str = "X13Y9_InputMUX06";

static SLICE_BEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap());
static LUT_PIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^I\[([0-3])\]$").unwrap());
static BINARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[01]+$").unwrap());

fn reject(reason: String) -> anyhow::Error {
    anyhow::anyhow!("MCU endpoint: {reason}")
}

fn canonical_integer(value: &str, field: &str, label: &str) -> Result<i64> {
    match crate::py::int(value) {
        Ok(parsed) if value.trim() == parsed.to_string() => Ok(parsed),
        _ => Err(reject(format!(
            "{label} field {field} is not a canonical decimal integer"
        ))),
    }
}

/// `load_mcu_endpoint_capability(chipdb_root)`: cross-checks the single admitted row.
pub fn load_mcu_endpoint_capability(data: &Data) -> Result<()> {
    let table_path = data.chipdb_path("mcu_endpoint_capabilities.csv");
    let manifest_path = data.chipdb_path("mcu_endpoint_capability_manifest.json");
    let raw = std::fs::read(&table_path)
        .map_err(|e| reject(format!("capability table or manifest is unreadable: {e}")))?;
    let manifest: Value = std::fs::read_to_string(&manifest_path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        .map_err(|e| reject(format!("capability table or manifest is unreadable: {e}")))?;
    let expected = json!({
        "schema_version": 1,
        "scope": "HWDATA25-only",
        "table": "mcu_endpoint_capabilities.csv",
        "table_bytes": raw.len(),
        "table_rows": 1,
        "table_sha256": crate::py::sha256_hex(&raw),
    });
    if manifest != expected {
        return Err(reject(
            "capability manifest does not bind the exact table bytes".into(),
        ));
    }
    let name = "mcu_endpoint_capabilities.csv";
    let text = String::from_utf8(raw).map_err(|e| reject(format!("cannot read {name}: {e}")))?;
    let table = crate::csv::Table::parse(&text);
    if table
        .header
        .iter()
        .map(String::as_str)
        .ne(HEADER.iter().copied())
    {
        return Err(reject(format!("{name} has a malformed schema")));
    }
    if table.len() != 1 {
        return Err(reject(format!(
            "{name} must contain exactly one capability row"
        )));
    }
    let row = table.row(0);
    for field in ["schema_version", "lane", "selector_selection"] {
        canonical_integer(row.get(field).unwrap_or("None"), field, name)?;
    }
    let canonical = |field: &str, value: &str| -> String {
        if matches!(field, "schema_version" | "lane" | "selector_selection") {
            crate::py::int(value)
                .map(|v| v.to_string())
                .unwrap_or_default()
        } else {
            value.to_string()
        }
    };
    let matches = HEADER.iter().zip(CAPABILITY).all(|(field, expected)| {
        row.get(field)
            .is_some_and(|v| canonical(field, v) == expected)
    });
    if !matches {
        return Err(reject(
            "the sole capability row is not the bounded HWDATA25 authority".into(),
        ));
    }

    let lanes = data
        .chipdb_table("mcu_hwdata_lanes.csv")
        .map_err(|e| reject(format!("cannot validate against mcu_hwdata_lanes.csv: {e}")))?;
    let expected_lane = [
        ("logical_bit", "25"),
        ("bel_bit", "69"),
        ("entry_x", "13"),
        ("entry_y", "9"),
        ("entry_res", "BufMUX07"),
        ("next_res", "InputMUX06"),
        ("evidence", "vendor-ahbrwide32"),
    ];
    let lane_rows: Vec<_> = lanes
        .rows()
        .filter(|r| r.get("logical_bit") == Some("25"))
        .collect();
    let lane_ok = lane_rows.len() == 1
        && lanes.header.len() == expected_lane.len()
        && !lane_rows[0].has_extra()
        && expected_lane
            .iter()
            .all(|(k, v)| lanes.has_column(k) && lane_rows[0].get(k) == Some(*v));
    if !lane_ok {
        return Err(reject(
            "capability conflicts with the unique HWDATA25 lane mapping".into(),
        ));
    }

    let corridors = data.chipdb_table("mcu_ahb32_corridors.csv").map_err(|e| {
        reject(format!(
            "cannot validate against mcu_ahb32_corridors.csv: {e}"
        ))
    })?;
    let step_zero: Vec<_> = corridors
        .rows()
        .filter(|r| r.get("logical_bit") == Some("25") && r.get("step") == Some("0"))
        .collect();
    if step_zero.len() != 1
        || (step_zero[0].get("src_wire"), step_zero[0].get("dst_wire"))
            != (Some(SOURCE_ROOT), Some(FIRST_HOP_DST))
    {
        return Err(reject(
            "capability first hop conflicts with the HWDATA25 corridor".into(),
        ));
    }

    let selectors = data.chipdb_table("mcu_ahb32_pip_cfg.csv").map_err(|e| {
        reject(format!(
            "cannot validate against mcu_ahb32_pip_cfg.csv: {e}"
        ))
    })?;
    let selector: Vec<_> = selectors
        .rows()
        .filter(|r| {
            (r.get("src_wire"), r.get("dst_wire")) == (Some(SOURCE_ROOT), Some(FIRST_HOP_DST))
        })
        .collect();
    if selector.len() != 1
        || selector[0].get("cell_table") != Some("mcu")
        || selector[0].get("cfg_group") != Some("InputMUX6")
        || selector[0].get("clear_selectors") != Some("0")
        || selector[0].get("set_selectors") != Some("0")
    {
        return Err(reject(
            "capability first-hop selector identity is missing or contradictory".into(),
        ));
    }
    Ok(())
}

fn attribute_integer(
    cell_name: &str,
    attributes: &serde_json::Map<String, Value>,
    name: &str,
) -> Result<i128> {
    let value = attributes.get(name);
    if let Some(i) = value.and_then(as_int) {
        return Ok(i as i128);
    }
    let fail = || {
        reject(format!(
            "cell {} attribute {} is not an integer",
            repr_str(cell_name),
            name
        ))
    };
    let Some(Value::String(text)) = value else {
        return Err(fail());
    };
    if text.is_empty() {
        return Err(fail());
    }
    let parsed = if BINARY.is_match(text) {
        super::pyval::int_base(text, 2)
    } else {
        super::pyval::int_base(text, 0)
    };
    parsed.ok_or_else(fail)
}

fn port_bits(cell_name: &str, cell: &Value, port: &str) -> Result<Vec<i64>> {
    let Some(conns) = cell.get("connections").and_then(Value::as_object) else {
        return Err(reject(format!(
            "cell {} has malformed connections",
            repr_str(cell_name)
        )));
    };
    match conns.get(port) {
        Some(Value::Array(items)) if items.iter().all(|b| as_int(b).is_some()) => {
            Ok(items.iter().filter_map(as_int).collect())
        }
        _ => Err(reject(format!(
            "connected port {cell_name}.{port} is not an integer-bit list"
        ))),
    }
}

/// `_known_direction`: `Some(Some(dir))` known, `Some(None)` unknown port, `None` untyped cell.
fn known_direction(cell_type: Option<&str>, port: &str) -> Option<Option<&'static str>> {
    match cell_type {
        Some("MCU_DIN") => Some((port == "DIN").then_some("output")),
        Some("GENERIC_SLICE") => Some(if matches!(port, "F" | "Q" | "COUT") {
            Some("output")
        } else if matches!(port, "A" | "B" | "C" | "D" | "CLK" | "I" | "CIN")
            || LUT_PIN.is_match(port)
        {
            Some("input")
        } else {
            None
        }),
        _ => None,
    }
}

fn direction(cell_name: &str, cell: &Value, port: &str) -> Result<String> {
    let directions = cell.get("port_directions").and_then(Value::as_object);
    let Some(direction) = directions.and_then(|d| d.get(port)) else {
        return Err(reject(format!(
            "connected port direction metadata is missing at {cell_name}.{port}"
        )));
    };
    let direction = direction.as_str().unwrap_or("");
    if !matches!(direction, "input" | "output" | "inout") {
        return Err(reject(format!(
            "connected port direction metadata is unknown at {cell_name}.{port}"
        )));
    }
    let ty = cell_type(cell);
    let type_name = cell
        .get("type")
        .map(py_str)
        .unwrap_or_else(|| "None".into());
    match known_direction(ty, port) {
        Some(None) => Err(reject(format!(
            "connected port names an unknown {type_name} port at {cell_name}.{port}"
        ))),
        Some(Some(known)) if known != direction => Err(reject(format!(
            "connected port direction contradicts known {type_name} semantics at {cell_name}.{port}"
        ))),
        _ => Ok(direction.to_string()),
    }
}

type Route = (
    BTreeSet<String>,
    BTreeSet<(String, String)>,
    BTreeSet<String>,
);

fn parse_route(name: &str, value: &Value) -> Result<Route> {
    let text = match value {
        Value::String(s) if !s.is_empty() => s,
        _ => {
            return Err(reject(format!(
                "active signal route {} has no textual ROUTING attribute",
                repr_str(name)
            )));
        }
    };
    let parts: Vec<&str> = text.split(';').collect();
    if !parts.len().is_multiple_of(3) {
        return Err(reject(format!(
            "route {} is not canonical wire/PIP/strength triples",
            repr_str(name)
        )));
    }
    let (mut roots, mut edges, mut triples, mut wires) = (
        BTreeSet::new(),
        BTreeSet::new(),
        HashSet::new(),
        BTreeSet::new(),
    );
    for chunk in parts.chunks(3) {
        let (wire, pip, strength) = (chunk[0], chunk[1], chunk[2]);
        if wire.is_empty() || !matches!(strength, "0" | "1" | "2" | "3" | "4" | "5" | "6") {
            return Err(reject(format!(
                "route {} contains a malformed wire or strength",
                repr_str(name)
            )));
        }
        if !triples.insert((wire, pip)) {
            return Err(reject(format!(
                "route {} duplicates a wire/PIP triple",
                repr_str(name)
            )));
        }
        wires.insert(wire.to_string());
        if pip.is_empty() {
            if !roots.insert(wire.to_string()) {
                return Err(reject(format!(
                    "route {} duplicates a root",
                    repr_str(name)
                )));
            }
            continue;
        }
        if pip.matches('.').count() != 1 {
            return Err(reject(format!(
                "route {} contains malformed PIP {}",
                repr_str(name),
                repr_str(pip)
            )));
        }
        let (src, dst) = pip.split_once('.').unwrap();
        if dst != wire {
            return Err(reject(format!(
                "route {} PIP destination disagrees with its wire",
                repr_str(name)
            )));
        }
        if !edges.insert((src.to_string(), dst.to_string())) {
            return Err(reject(format!(
                "route {} duplicates PIP {}",
                repr_str(name),
                pip
            )));
        }
        wires.insert(src.to_string());
    }
    Ok((roots, edges, wires))
}

type AllRoutes = Vec<(String, Vec<i64>, Route)>;

fn route_for_bit(module: &Value, signal_bit: i64) -> Result<(String, Route, AllRoutes)> {
    let Some(netnames) = module.get("netnames").and_then(Value::as_object) else {
        return Err(reject("physical module netnames is not an object".into()));
    };
    let mut carriers: Vec<(String, Value, Route)> = Vec::new();
    let mut all_routes = Vec::new();
    for (name, net) in netnames {
        if !net.is_object() {
            return Err(reject(format!(
                "netname {} is not an object",
                repr_str(name)
            )));
        }
        let attrs = match net.get("attributes") {
            None | Some(Value::Null) => serde_json::Map::new(),
            Some(Value::Object(o)) => o.clone(),
            Some(v) if !super::pyval::truthy(Some(v)) => serde_json::Map::new(),
            Some(_) => {
                return Err(reject(format!(
                    "netname {} attributes is not an object",
                    repr_str(name)
                )));
            }
        };
        let bits = match net.get("bits") {
            Some(Value::Array(items)) if items.iter().all(|b| as_int(b).is_some()) => {
                items.iter().filter_map(as_int).collect::<Vec<_>>()
            }
            _ => {
                if attrs.contains_key("ROUTING") {
                    return Err(reject(format!(
                        "ROUTING carrier {} lacks exact integer bits",
                        repr_str(name)
                    )));
                }
                continue;
            }
        };
        let routing_text = attrs.get("ROUTING").map(py_str).unwrap_or_default();
        if !bits.contains(&signal_bit) && routing_text.trim().is_empty() {
            continue;
        }
        if let Some(raw) = attrs.get("ROUTING") {
            let route = parse_route(name, raw)?;
            all_routes.push((name.clone(), bits.clone(), route.clone()));
            if bits.contains(&signal_bit) {
                if bits != [signal_bit] {
                    return Err(reject(format!(
                        "typed endpoint route {} is not a scalar signal carrier",
                        repr_str(name)
                    )));
                }
                carriers.push((name.clone(), raw.clone(), route));
            }
        }
    }
    if carriers.is_empty() {
        return Err(reject(
            "active typed endpoint signal has no ROUTING carrier".into(),
        ));
    }
    if carriers.iter().any(|(_, raw, _)| raw != &carriers[0].1) {
        return Err(reject(
            "typed endpoint signal aliases disagree about ROUTING".into(),
        ));
    }
    let (name, _, route) = carriers.swap_remove(0);
    Ok((name, route, all_routes))
}

fn sink_wire(cell_name: &str, cell: &Value, port: &str, bit_index: usize) -> Result<String> {
    let bel = attrs(cell).get("NEXTPNR_BEL");
    let bel_text = bel.map(py_str).unwrap_or_else(|| "None".into());
    let Some(caps) = SLICE_BEL.captures(&bel_text) else {
        return Err(reject(format!(
            "consumer {} has malformed or unbound slice NEXTPNR_BEL {}",
            repr_str(cell_name),
            repr_opt(bel)
        )));
    };
    let n = |i: usize| caps[i].parse::<i64>().unwrap_or(i64::MAX);
    let (x, y, z) = (n(1), n(2), n(3));
    let pin = if port == "I" {
        bit_index as i64
    } else {
        match LUT_PIN.captures(port) {
            Some(c) if bit_index == 0 => c[1].parse().unwrap(),
            _ => {
                return Err(reject(format!(
                    "consumer {} uses incompatible endpoint port {}",
                    repr_str(cell_name),
                    port
                )));
            }
        }
    };
    if !(0..4).contains(&pin) {
        return Err(reject(format!(
            "consumer {} uses out-of-range LUT input {}",
            repr_str(cell_name),
            pin
        )));
    }
    Ok(format!("X{x}Y{y}_IMUX{:02}", 4 * z + pin))
}

/// `validate_module_mcu_endpoints(module, chipdb_root)`: endpoint cell name to sink count.
pub fn validate_module_mcu_endpoints(
    module: &Value,
    data: &Data,
) -> Result<IndexMap<String, usize>> {
    let Some(cells) = module.get("cells").and_then(Value::as_object) else {
        return Err(reject("physical module cells is not an object".into()));
    };
    let mut result = IndexMap::new();
    let any_intent = cells.values().filter(|c| c.is_object()).any(|c| {
        INTENT
            .iter()
            .any(|name| super::pyval::obj_of(c.get("attributes")).contains_key(*name))
    });
    if !any_intent {
        return Ok(result);
    }
    load_mcu_endpoint_capability(data)?;
    let mut typed: Vec<(&String, &Value, i64)> = Vec::new();
    for (cell_name, cell) in cells {
        if !cell.is_object() {
            return Err(reject(format!(
                "cell {} is not an object",
                repr_str(cell_name)
            )));
        }
        let attrs = match cell.get("attributes") {
            None | Some(Value::Null) => serde_json::Map::new(),
            Some(Value::Object(o)) => o.clone(),
            Some(_) => {
                return Err(reject(format!(
                    "cell {} attributes is not an object",
                    repr_str(cell_name)
                )));
            }
        };
        let present = INTENT
            .iter()
            .filter(|name| attrs.contains_key(**name))
            .count();
        if present == 0 {
            continue;
        }
        if present != INTENT.len() {
            return Err(reject(format!(
                "cell {} has partial endpoint intent metadata",
                repr_str(cell_name)
            )));
        }
        let (Some(interface), Some(mode)) = (attrs[INTENT[0]].as_str(), attrs[INTENT[2]].as_str())
        else {
            return Err(reject(format!(
                "cell {} endpoint interface/mode metadata is malformed",
                repr_str(cell_name)
            )));
        };
        let lane = attribute_integer(cell_name, &attrs, INTENT[1])?;
        let version = attribute_integer(cell_name, &attrs, INTENT[3])?;
        if (interface, lane, mode, version) != ("HWDATA", 25, "DIRECT_FABRIC_INPUT", 1) {
            return Err(reject(format!(
                "cell {} endpoint intent has no exact capability (HWDATA24/26 and other lanes are not generalized)",
                repr_str(cell_name)
            )));
        }
        if cell_type(cell) != Some("MCU_DIN") {
            return Err(reject(format!(
                "cell {} endpoint intent requires type MCU_DIN",
                repr_str(cell_name)
            )));
        }
        direction(cell_name, cell, "DIN")?;
        let bits = port_bits(cell_name, cell, "DIN")?;
        if bits.len() != 1 {
            return Err(reject(format!(
                "cell {} endpoint port must carry exactly one signal bit",
                repr_str(cell_name)
            )));
        }
        typed.push((cell_name, cell, bits[0]));
    }
    if typed.len() > 1 {
        return Err(reject(
            "duplicate HWDATA25 endpoint intents are forbidden".into(),
        ));
    }
    let Some(&(endpoint_name, endpoint, signal_bit)) = typed.first() else {
        return Ok(result);
    };
    let endpoint_bel = attrs(endpoint).get("NEXTPNR_BEL");
    if endpoint_bel.and_then(Value::as_str) != Some("X10Y5_MCU_DIN69") {
        return Err(reject(format!(
            "endpoint {} is bound to {}, not exact hard BEL X10Y5_MCU_DIN69",
            repr_str(endpoint_name),
            repr_opt(endpoint_bel)
        )));
    }
    let mut sinks: Vec<(String, String, usize, String)> = Vec::new();
    for (cell_name, cell) in cells {
        let Some(conns) = cell.get("connections").and_then(Value::as_object) else {
            return Err(reject(format!(
                "cell {} has malformed connections",
                repr_str(cell_name)
            )));
        };
        for (port, raw_bits) in conns {
            let Some(raw_bits) = raw_bits.as_array() else {
                return Err(reject(format!(
                    "connected port {cell_name}.{port} is malformed"
                )));
            };
            let indices: Vec<usize> = raw_bits
                .iter()
                .enumerate()
                .filter(|(_, b)| as_int(b) == Some(signal_bit))
                .map(|(i, _)| i)
                .collect();
            if indices.is_empty() {
                continue;
            }
            let dir = direction(cell_name, cell, port)?;
            if cell_name == endpoint_name && port == "DIN" {
                if indices != [0] || dir != "output" {
                    return Err(reject("typed endpoint source port is contradictory".into()));
                }
                continue;
            }
            if dir != "input" {
                return Err(reject(format!(
                    "typed endpoint signal has a foreign or duplicate driver at {cell_name}.{port}"
                )));
            }
            if cell_type(cell) != Some("GENERIC_SLICE") {
                return Err(reject(format!(
                    "typed endpoint drives non-slice consumer {cell_name}.{port}"
                )));
            }
            if indices.len() != 1 {
                return Err(reject(format!(
                    "typed endpoint appears more than once on consumer {cell_name}.{port}"
                )));
            }
            let wire = sink_wire(cell_name, cell, port, indices[0])?;
            sinks.push((cell_name.clone(), port.clone(), indices[0], wire));
        }
    }
    sinks.sort_by(|a, b| (&a.0, &a.1, a.2).cmp(&(&b.0, &b.1, b.2)));
    if sinks.is_empty() {
        result.insert(endpoint_name.clone(), 0);
        return Ok(result);
    }
    let (_route_name, (roots, edges, wires), all_routes) = route_for_bit(module, signal_bit)?;
    let first_hop = (SOURCE_ROOT.to_string(), FIRST_HOP_DST.to_string());
    if roots != BTreeSet::from([SOURCE_ROOT.to_string()]) {
        return Err(reject(
            "typed endpoint route must have exactly the capability source root".into(),
        ));
    }
    if !edges.contains(&first_hop) {
        return Err(reject(
            "typed endpoint route omits its mandatory first hop".into(),
        ));
    }
    let from_root: BTreeSet<&(String, String)> =
        edges.iter().filter(|e| e.0 == SOURCE_ROOT).collect();
    if from_root != BTreeSet::from([&first_hop]) {
        return Err(reject(
            "typed endpoint source root uses a wrong or additional first hop".into(),
        ));
    }
    let mut reachable: HashSet<String> = roots.iter().cloned().collect();
    let mut pending: BTreeSet<(String, String)> = edges.clone();
    while !pending.is_empty() {
        let admitted: Vec<(String, String)> = pending
            .iter()
            .filter(|e| reachable.contains(&e.0))
            .cloned()
            .collect();
        if admitted.is_empty() {
            return Err(reject(
                "typed endpoint ROUTING contains a disconnected tree".into(),
            ));
        }
        for edge in admitted {
            reachable.insert(edge.1.clone());
            pending.remove(&edge);
        }
    }
    for (cell, port, _, wire) in &sinks {
        if !reachable.contains(wire) || !wires.contains(wire) {
            return Err(reject(format!(
                "typed endpoint route does not reach consumer {cell}.{port} at {wire}"
            )));
        }
    }
    for (other_name, other_bits, (_, other_edges, other_wires)) in &all_routes {
        if other_bits.contains(&signal_bit) {
            continue;
        }
        let collision: BTreeSet<&String> = wires.intersection(other_wires).collect();
        if !collision.is_empty() || other_edges.contains(&first_hop) {
            let what = match collision.iter().next() {
                Some(c) => (*c).clone(),
                None => format!("{SOURCE_ROOT}.{FIRST_HOP_DST}"),
            };
            return Err(reject(format!(
                "foreign route {} collides with typed endpoint resource {}",
                repr_str(other_name),
                what
            )));
        }
    }
    result.insert(endpoint_name.clone(), sinks.len());
    Ok(result)
}
