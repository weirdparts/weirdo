//! Independent routed-netlist closure for the bounded GCLK0 clock (`features/clock_validate.py`).

use super::clock_resources::{
    self as resources, BRAM_ROOT_EDGE, ClockCatalog, ClockSourceProfile, SPINE,
};
use super::pyjson::{as_int, sorted_sha256};
use super::retained;
use crate::options::Options;
use anyhow::{Result, anyhow};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

static SLICE_BEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap());
static SLICE_LEAF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X\d+Y\d+_ClkMUX\d{2}$").unwrap());
static HEX64: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{64}$").unwrap());
const BRAM_TYPES: [&str; 5] = ["BRAM9K", "ALTA_BRAM9K", "ALTA_BRAM", "$mem", "BRAM"];
const LEGACY_PACK_REGISTRY_SHA256: &str =
    "147eed324030c07b214e84dbc1972ecd47f1251f25ec6e52645aeb3cdc9f6ced";
const LEGACY_RUNTIME_REGISTRY_SHA256: &str =
    "1df340f37cc2e34318b3fc99128536e5a0ef4bc46c749bb22a1cf91fc66ceb01";
const CLOCK_METADATA_KEYS: [&str; 7] = [
    "AGRV2K_CLOCK_CLASS",
    "AGRV2K_CLOCK_OWNER_NET",
    "AGRV2K_CLOCK_SCHEMA",
    "AGRV2K_CLOCK_SOURCE_CATALOG_SHA256",
    "AGRV2K_CLOCK_SOURCE_CLASS",
    "AGRV2K_CLOCK_SOURCE_PROFILE",
    "AGRV2K_CLOCK_TOPOLOGY_SHA256",
];

type Edge = (String, String);

/// `ClockValidationResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockValidation {
    pub owner_bit: Option<i64>,
    pub source_profile: Option<String>,
    pub source_class: Option<String>,
    pub clocked_tiles: BTreeSet<(i64, i64)>,
    pub active_slice_leaves: BTreeSet<String>,
    pub bram_edges: BTreeSet<Edge>,
    pub quarantined_extra_leaves: BTreeSet<String>,
    pub quarantined_bitstream_sha256: Option<String>,
    pub catalog_sha256: String,
    pub topology_sha256: String,
}

fn reject(reason: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("GCLK0 route: {reason}")
}

#[derive(Clone, PartialEq, Eq)]
struct Route {
    edges: BTreeSet<Edge>,
    roots: BTreeSet<String>,
}

fn obj<'a>(value: Option<&'a Value>, empty: &'a Map<String, Value>) -> &'a Map<String, Value> {
    value.and_then(Value::as_object).unwrap_or(empty)
}

fn module_of(value: &Value) -> Result<&Map<String, Value>> {
    let Some(map) = value.as_object() else {
        return Err(reject("routed module/document is not an object"));
    };
    if !map.contains_key("modules") {
        return Ok(map);
    }
    let modules = map.get("modules").and_then(Value::as_object);
    let Some(modules) = modules.filter(|m| m.get("top").is_some_and(Value::is_object)) else {
        return Err(reject("document requires exact modules['top']"));
    };
    let empty = Map::new();
    let marked: Vec<&str> = modules
        .iter()
        .filter(|(_, module)| {
            let attrs = obj(module.get("attributes"), &empty);
            super::pyjson::is_one(Some(attrs.get("top").unwrap_or(&Value::String("0".into()))))
        })
        .map(|(name, _)| name.as_str())
        .collect();
    if marked.len() > 1 || (!marked.is_empty() && marked != ["top"]) {
        return Err(reject(
            "physical top marker conflicts with exact modules['top']",
        ));
    }
    Ok(modules["top"].as_object().unwrap())
}

fn bits(value: Option<&Value>) -> Vec<i64> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(as_int).collect(),
        _ => Vec::new(),
    }
}

fn scalar_bit(value: Option<&Value>, what: &str) -> Result<i64> {
    match value {
        Some(Value::Array(items)) if items.len() == 1 => as_int(&items[0])
            .ok_or_else(|| reject(format!("{what} must be exactly one integer signal bit"))),
        _ => Err(reject(format!(
            "{what} must be exactly one integer signal bit"
        ))),
    }
}

fn ff_used(cell: &Map<String, Value>, name: &str) -> Result<i64> {
    let empty = Map::new();
    let value = obj(cell.get("parameters"), &empty).get("FF_USED");
    let parsed = match value {
        None | Some(Value::Null) | Some(Value::Bool(_)) => {
            return Err(reject(format!(
                "GENERIC_SLICE '{name}' has missing/mistyped FF_USED"
            )));
        }
        Some(v) if as_int(v).is_some() => as_int(v).unwrap(),
        Some(Value::String(text)) if !text.is_empty() => {
            let parsed = if text.chars().all(|c| c == '0' || c == '1') {
                i64::from_str_radix(text, 2).map_err(anyhow::Error::from)
            } else {
                crate::py::int(text)
            };
            parsed.map_err(|_| reject(format!("GENERIC_SLICE '{name}' has malformed FF_USED")))?
        }
        _ => {
            return Err(reject(format!(
                "GENERIC_SLICE '{name}' has missing/mistyped FF_USED"
            )));
        }
    };
    if parsed != 0 && parsed != 1 {
        return Err(reject(format!(
            "GENERIC_SLICE '{name}' FF_USED must be exactly zero or one"
        )));
    }
    Ok(parsed)
}

fn distinct(values: &[&Value]) -> usize {
    let mut seen: Vec<&Value> = Vec::new();
    for value in values {
        if !seen.contains(value) {
            seen.push(value);
        }
    }
    seen.len()
}

fn placement(cell: &Map<String, Value>) -> Vec<Value> {
    let attrs = cell.get("attributes").and_then(Value::as_object);
    let Some(attrs) = attrs else {
        return Vec::new();
    };
    ["BEL", "NEXTPNR_BEL"]
        .iter()
        .filter_map(|key| attrs.get(*key).cloned())
        .collect()
}

fn placed_bel(cell: &Map<String, Value>, name: &str) -> Result<String> {
    let values = placement(cell);
    let refs: Vec<&Value> = values.iter().collect();
    if distinct(&refs) > 1 {
        return Err(reject(format!(
            "cell '{name}' has conflicting BEL/NEXTPNR_BEL placement"
        )));
    }
    match values.first() {
        Some(Value::String(bel)) if !bel.is_empty() => Ok(bel.clone()),
        _ => Err(reject(format!("cell '{name}' lacks a valid placed BEL"))),
    }
}

fn parse_route(value: Option<&Value>, net_name: &str) -> Result<Option<Route>> {
    let text = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(text)) => text,
        Some(_) => {
            return Err(reject(format!(
                "net '{net_name}' has a non-string ROUTING attribute"
            )));
        }
    };
    let mut route = Route {
        edges: BTreeSet::new(),
        roots: BTreeSet::new(),
    };
    if text.trim().is_empty() {
        return Ok(Some(route));
    }
    let fields: Vec<&str> = text.split(';').collect();
    if !fields.len().is_multiple_of(3) {
        return Err(reject(format!(
            "net '{net_name}' ROUTING is not wire/PIP/strength triples"
        )));
    }
    let mut triples = BTreeSet::new();
    for chunk in fields.chunks(3) {
        let (wire, pip, strength) = (chunk[0], chunk[1], chunk[2]);
        if wire.is_empty() || wire != wire.trim() || pip != pip.trim() {
            return Err(reject(format!(
                "net '{net_name}' ROUTING contains an empty/non-canonical token"
            )));
        }
        if !matches!(strength, "0" | "1" | "2" | "3" | "4" | "5" | "6") {
            return Err(reject(format!(
                "net '{net_name}' ROUTING has invalid strength '{strength}'"
            )));
        }
        if !triples.insert((wire, pip)) {
            return Err(reject(format!(
                "net '{net_name}' ROUTING duplicates a wire/PIP triple"
            )));
        }
        if pip.is_empty() {
            if !route.roots.insert(wire.to_string()) {
                return Err(reject(format!(
                    "net '{net_name}' ROUTING duplicates root {wire}"
                )));
            }
            continue;
        }
        if pip.matches('.').count() != 1 {
            return Err(reject(format!(
                "net '{net_name}' ROUTING has malformed PIP '{pip}'"
            )));
        }
        let (src, dst) = pip.split_once('.').unwrap();
        if dst != wire {
            return Err(reject(format!(
                "net '{net_name}' PIP destination {dst} does not match wire {wire}"
            )));
        }
        if !route.edges.insert((src.to_string(), dst.to_string())) {
            return Err(reject(format!(
                "net '{net_name}' ROUTING duplicates PIP {pip}"
            )));
        }
    }
    Ok(Some(route))
}

fn bram_wire(wire: &str) -> bool {
    wire == BRAM_ROOT_EDGE.1
        || (1..=4).any(|y| {
            resources::bram_site_branches(y)
                .iter()
                .any(|(a, b)| a == wire || b == wire)
        })
}

fn protected_wire(wire: &str) -> bool {
    wire == SPINE || SLICE_LEAF.is_match(wire) || bram_wire(wire)
}

fn protected_route(route: Option<&Route>) -> bool {
    route.is_some_and(|route| {
        route
            .edges
            .iter()
            .any(|(src, dst)| protected_wire(src) || protected_wire(dst))
            || route.roots.iter().any(|root| protected_wire(root))
    })
}

fn routes_by_bit(module: &Map<String, Value>) -> Result<BTreeMap<i64, Option<Route>>> {
    let empty = Map::new();
    let netnames = match module.get("netnames") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(map)) => map,
        Some(_) => return Err(reject("top module netnames is not a mapping")),
    };
    let mut routes: BTreeMap<i64, Option<Route>> = BTreeMap::new();
    let mut aliases: HashMap<i64, Vec<String>> = HashMap::new();
    for (name, net) in netnames {
        let Some(net) = net.as_object() else {
            return Err(reject(format!("netname '{name}' is not an object")));
        };
        let attrs = obj(net.get("attributes"), &empty);
        let explicit = attrs.contains_key("ROUTING");
        let route = if explicit {
            parse_route(attrs.get("ROUTING"), name)?
        } else {
            None
        };
        let raw = net.get("bits");
        let one_int = matches!(raw, Some(Value::Array(items)) if items.len() == 1 && as_int(&items[0]).is_some());
        if protected_route(route.as_ref()) && !one_int {
            return Err(reject(format!(
                "net '{name}' claims clock resources without one integer alias"
            )));
        }
        for bit in bits(raw) {
            aliases.entry(bit).or_default().push(name.clone());
            match routes.get(&bit) {
                None => {
                    routes.insert(bit, route.clone());
                }
                Some(existing) => {
                    if explicit && existing.is_some() && *existing != route {
                        return Err(reject(format!(
                            "signal aliases for bit {bit} disagree about ROUTING ({})",
                            aliases[&bit].join(", ")
                        )));
                    } else if explicit {
                        routes.insert(bit, route.clone());
                    }
                }
            }
        }
    }
    Ok(routes)
}

enum Driver<'a> {
    Cell {
        cell: &'a Map<String, Value>,
        port: &'a str,
    },
    Port,
}

fn drivers_of(module: &Map<String, Value>, bit: i64) -> Vec<Driver<'_>> {
    let empty = Map::new();
    let mut result = Vec::new();
    if let Some(cells) = module.get("cells").and_then(Value::as_object) {
        for cell in cells.values() {
            let Some(cell) = cell.as_object() else {
                continue;
            };
            let directions = obj(cell.get("port_directions"), &empty);
            let Some(connections) = cell.get("connections").and_then(Value::as_object) else {
                continue;
            };
            for (port, value) in connections {
                let direction = directions.get(port).and_then(Value::as_str);
                if !matches!(direction, Some("output" | "inout")) {
                    continue;
                }
                for _ in bits(Some(value)).into_iter().filter(|b| *b == bit) {
                    result.push(Driver::Cell { cell, port });
                }
            }
        }
    }
    if let Some(ports) = module.get("ports").and_then(Value::as_object) {
        for port in ports.values() {
            if !matches!(
                port.get("direction").and_then(Value::as_str),
                Some("input" | "inout")
            ) {
                continue;
            }
            for _ in bits(port.get("bits")).into_iter().filter(|b| *b == bit) {
                result.push(Driver::Port);
            }
        }
    }
    result
}

fn source_for_bit<'c>(
    module: &Map<String, Value>,
    bit: i64,
    catalog: &'c ClockCatalog,
    require_complete: bool,
) -> Result<&'c ClockSourceProfile> {
    let drivers = drivers_of(module, bit);
    let mut matches = Vec::new();
    for driver in &drivers {
        let Driver::Cell { cell, port } = driver else {
            continue;
        };
        let values = placement(cell);
        let refs: Vec<&Value> = values.iter().collect();
        if distinct(&refs) > 1 {
            let name = cell_name(module, cell);
            return Err(reject(format!(
                "clock source cell '{name}' has conflicting placement"
            )));
        }
        let bel = values.first();
        let cell_type = cell.get("type");
        for profile in &catalog.profiles {
            let endpoint = cell_type.and_then(Value::as_str) == Some(profile.cell_type.as_str())
                && *port == profile.port;
            let placed = match bel {
                Some(Value::String(bel)) => *bel == profile.bel,
                Some(_) => false,
                None => !require_complete,
            };
            if endpoint && placed {
                matches.push(profile);
            }
        }
    }
    if drivers.len() != 1 || matches.len() != 1 {
        return Err(reject(format!(
            "clock owner bit {bit} must have exactly one typed source driver"
        )));
    }
    let profile = matches[0];
    if !profile.admitted {
        return Err(reject(format!(
            "source profile {} is classified but unsupported",
            profile.profile
        )));
    }
    Ok(profile)
}

fn cell_name(module: &Map<String, Value>, cell: &Map<String, Value>) -> String {
    module
        .get("cells")
        .and_then(Value::as_object)
        .and_then(|cells| {
            cells
                .iter()
                .find(|(_, c)| c.as_object().is_some_and(|c| std::ptr::eq(c, cell)))
        })
        .map(|(name, _)| name.clone())
        .unwrap_or_default()
}

fn is_list_of_one_text(value: Option<&Value>, text: &str) -> bool {
    matches!(value, Some(Value::Array(items)) if items.len() == 1 && items[0].as_str() == Some(text))
}

fn unused_bram_port_b(module: &Map<String, Value>, cell: &Map<String, Value>) -> bool {
    let empty = Map::new();
    let connections = obj(cell.get("connections"), &empty);
    match connections.get("WeB") {
        None => {}
        Some(Value::Array(items)) if items.is_empty() => {}
        value if is_list_of_one_text(value, "0") => {}
        _ => return false,
    }
    let mut outputs = BTreeSet::new();
    for (port, value) in connections {
        if port == "DataOutB" || port.starts_with("DataOutB[") {
            outputs.extend(bits(Some(value)));
        }
    }
    if outputs.is_empty() {
        return true;
    }
    if let Some(ports) = module.get("ports").and_then(Value::as_object) {
        for port in ports.values() {
            if matches!(
                port.get("direction").and_then(Value::as_str),
                Some("output" | "inout")
            ) && bits(port.get("bits")).iter().any(|b| outputs.contains(b))
            {
                return false;
            }
        }
    }
    if let Some(cells) = module.get("cells").and_then(Value::as_object) {
        for consumer in cells.values() {
            let directions = obj(consumer.get("port_directions"), &empty);
            let connections = obj(consumer.get("connections"), &empty);
            for (port, value) in connections {
                if matches!(
                    directions.get(port).and_then(Value::as_str),
                    Some("input" | "inout")
                ) && bits(Some(value)).iter().any(|b| outputs.contains(b))
                {
                    return false;
                }
            }
        }
    }
    true
}

struct Endpoints {
    active: BTreeMap<String, i64>,
    inactive: HashMap<String, i64>,
    tiles: BTreeSet<(i64, i64)>,
    active_bits: BTreeSet<i64>,
    bram_bits: BTreeSet<i64>,
    bram_sites: BTreeSet<i32>,
}

fn leaf_name(captures: &regex::Captures) -> String {
    format!(
        "X{}Y{}_ClkMUX{:02}",
        &captures[1],
        &captures[2],
        captures[3].parse::<i64>().unwrap_or(0)
    )
}

fn active_endpoints(
    module: &Map<String, Value>,
    require_complete: bool,
    sites: resources::BramSites,
) -> Result<Endpoints> {
    let mut out = Endpoints {
        active: BTreeMap::new(),
        inactive: HashMap::new(),
        tiles: BTreeSet::new(),
        active_bits: BTreeSet::new(),
        bram_bits: BTreeSet::new(),
        bram_sites: BTreeSet::new(),
    };
    let empty = Map::new();
    let Some(cells) = module.get("cells").and_then(Value::as_object) else {
        return Ok(out);
    };
    for (name, cell) in cells {
        let Some(cell) = cell.as_object() else {
            return Err(reject(format!("cell '{name}' is not an object")));
        };
        let cell_type = cell.get("type").and_then(Value::as_str);
        let connections = obj(cell.get("connections"), &empty);
        if !require_complete && matches!(cell_type, Some("DFF" | "DFFE")) {
            out.active_bits.insert(scalar_bit(
                connections.get("CLK"),
                &format!("unpacked FF '{name}' CLK"),
            )?);
        }
        if cell_type == Some("GENERIC_SLICE") {
            if ff_used(cell, name)? != 0 {
                let bit = scalar_bit(connections.get("CLK"), &format!("active FF '{name}' CLK"))?;
                out.active_bits.insert(bit);
                let surfaces = placement(cell);
                let refs: Vec<&Value> = surfaces.iter().collect();
                if distinct(&refs) > 1 {
                    return Err(reject(format!(
                        "cell '{name}' has conflicting BEL/NEXTPNR_BEL placement"
                    )));
                }
                if surfaces.is_empty() && !require_complete {
                    continue;
                }
                let bel = placed_bel(cell, name)?;
                let captures = SLICE_BEL
                    .captures(&bel)
                    .filter(|c| c[3].parse::<i64>().is_ok_and(|z| z < 16));
                let Some(captures) = captures else {
                    return Err(reject(format!(
                        "active FF '{name}' is not placed at a slice BEL"
                    )));
                };
                let leaf = leaf_name(&captures);
                if out.active.contains_key(&leaf) {
                    return Err(reject(format!(
                        "active FFs duplicate slice clock leaf {leaf}"
                    )));
                }
                out.active.insert(leaf, bit);
                out.tiles
                    .insert((captures[1].parse()?, captures[2].parse()?));
            } else if let Some(Value::Array(clk)) = connections.get("CLK")
                && clk.len() == 1
                && as_int(&clk[0]).is_some()
            {
                let attrs = obj(cell.get("attributes"), &empty);
                let bel = attrs.get("NEXTPNR_BEL").or_else(|| attrs.get("BEL"));
                let bel = super::pyjson::py_str(bel);
                if let Some(captures) = SLICE_BEL.captures(&bel) {
                    out.inactive
                        .insert(leaf_name(&captures), as_int(&clk[0]).unwrap());
                }
            }
        }
        if cell_type.is_some_and(|t| BRAM_TYPES.contains(&t)) {
            let port_map = |key: &str| match cell.get(key) {
                None | Some(Value::Null) => Some(&empty),
                Some(value) => value.as_object(),
            };
            let (Some(directions), Some(connections)) =
                (port_map("port_directions"), port_map("connections"))
            else {
                return Err(reject(format!("BRAM '{name}' has malformed port maps")));
            };
            let mut connected = false;
            let mut declared = 0;
            let mut unbound = Vec::new();
            for port in ["Clk0", "Clk1"] {
                if !(directions.contains_key(port) || connections.contains_key(port)) {
                    continue;
                }
                declared += 1;
                if directions.get(port).and_then(Value::as_str) != Some("input") {
                    return Err(reject(format!(
                        "BRAM '{name}' {port} must be an input port"
                    )));
                }
                let value = connections.get(port);
                if is_list_of_one_text(value, "0") || is_list_of_one_text(value, "1") {
                    if require_complete || port != "Clk1" || !unused_bram_port_b(module, cell) {
                        return Err(reject(format!(
                            "BRAM '{name}' {port} constant clock is not a proven unused Port B"
                        )));
                    }
                    unbound.push(port);
                    continue;
                }
                let empty_value = match value {
                    None | Some(Value::Null) => true,
                    Some(Value::Array(items)) => items.is_empty(),
                    _ => false,
                };
                if empty_value || is_list_of_one_text(value, "x") {
                    unbound.push(port);
                    continue;
                }
                out.bram_bits
                    .insert(scalar_bit(value, &format!("BRAM '{name}' {port}"))?);
                connected = true;
            }
            if declared == 0 {
                return Err(reject(format!("BRAM '{name}' has no declared clock port")));
            }
            if !unbound.is_empty() && !connected {
                return Err(reject(format!(
                    "BRAM '{name}' declares clock ports but has no bound clock"
                )));
            }
            if connected {
                if cell_type != Some("ALTA_BRAM9K") {
                    return Err(reject(format!(
                        "clocked BRAM '{name}' must use exact ALTA_BRAM9K type"
                    )));
                }
                let surfaces = placement(cell);
                let refs: Vec<&Value> = surfaces.iter().collect();
                if distinct(&refs) > 1 {
                    return Err(reject(format!(
                        "clocked BRAM '{name}' has conflicting placement"
                    )));
                }
                if let Some(first) = surfaces.first() {
                    let site = first
                        .as_str()
                        .and_then(|bel| resources::bram_site(bel, sites));
                    let Some(site) = site else {
                        return Err(reject(format!(
                            "clocked BRAM '{name}' must be placed at X13Y4_BRAM or an admitted multi-site array"
                        )));
                    };
                    if !out.bram_sites.insert(site) {
                        return Err(reject(format!(
                            "clocked BRAMs duplicate physical array X13Y{site}_BRAM"
                        )));
                    }
                }
                if require_complete && surfaces.is_empty() {
                    return Err(reject(format!(
                        "clocked BRAM '{name}' lacks exact X13Y4_BRAM placement"
                    )));
                }
            }
        }
    }
    Ok(out)
}

struct QuarantineRow {
    routed_sha256: String,
    canonical_module_sha256: String,
    profile: String,
    owner_bit: i64,
    bitstream_sha256: String,
    leaves: BTreeSet<String>,
}

fn load_quarantine(chipdb_root: &Path, catalog: &ClockCatalog) -> Result<Vec<QuarantineRow>> {
    let path = chipdb_root.join(resources::LEGACY_QUARANTINE_NAME);
    let document: Value = std::fs::read(&path)
        .map_err(anyhow::Error::from)
        .and_then(|raw| serde_json::from_slice(&raw).map_err(anyhow::Error::from))
        .map_err(|e| reject(format!("cannot read legacy quarantine: {e}")))?;
    if as_int(document.get("schema").unwrap_or(&Value::Null)) != Some(1)
        || document.get("class").and_then(Value::as_str) != Some("GCLK0_LEGACY_EXTRA_LEAVES")
    {
        return Err(reject("legacy quarantine has wrong schema/class"));
    }
    let leaf_sets = document.get("leaf_sets").and_then(Value::as_object);
    let artifacts = document.get("artifacts").and_then(Value::as_array);
    let (Some(leaf_sets), Some(artifacts)) = (leaf_sets, artifacts.filter(|a| a.len() == 19))
    else {
        return Err(reject(
            "legacy quarantine must contain exactly 19 artifacts",
        ));
    };
    let mut sets: HashMap<&str, BTreeSet<String>> = HashMap::new();
    for (name, leaves) in leaf_sets {
        let list: Option<Vec<String>> = leaves.as_array().and_then(|items| {
            items
                .iter()
                .map(|i| i.as_str().map(str::to_string))
                .collect()
        });
        let valid = list.as_ref().is_some_and(|list| {
            let mut sorted = list.clone();
            sorted.sort();
            sorted.dedup();
            sorted == *list && list.iter().all(|leaf| SLICE_LEAF.is_match(leaf))
        });
        if !valid {
            return Err(reject(format!(
                "legacy quarantine leaf set '{name}' is malformed"
            )));
        }
        sets.insert(name, list.unwrap().into_iter().collect());
    }
    let mut rows = Vec::new();
    let mut routed_hashes = BTreeSet::new();
    let mut module_hashes = BTreeSet::new();
    let required = [
        "bitstream_sha256",
        "canonical_module_sha256",
        "leaf_set",
        "owner_bit",
        "profile",
        "routed_sha256",
    ];
    for row in artifacts {
        let Some(map) = row.as_object() else {
            return Err(reject("legacy quarantine artifact has wrong fields"));
        };
        let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
        keys.sort();
        if keys != required {
            return Err(reject("legacy quarantine artifact has wrong fields"));
        }
        let hash = |key: &str| {
            map[key]
                .as_str()
                .filter(|v| HEX64.is_match(v))
                .map(str::to_string)
        };
        let (Some(routed), Some(module), Some(image)) = (
            hash("routed_sha256"),
            hash("canonical_module_sha256"),
            hash("bitstream_sha256"),
        ) else {
            return Err(reject("legacy quarantine artifact has malformed hash"));
        };
        if routed_hashes.contains(&routed) || module_hashes.contains(&module) {
            return Err(reject("legacy quarantine artifact hashes are not unique"));
        }
        let profile = map["profile"].as_str().and_then(|p| catalog.by_id(p));
        if !profile.is_some_and(|p| {
            p.admitted && ["MCU_BUS_DEFAULT_V1", "HSE_PLL_CLKIN_V1"].contains(&p.profile.as_str())
        }) {
            return Err(reject(
                "legacy quarantine requires an exact admitted retained profile",
            ));
        }
        let owner = as_int(&map["owner_bit"]);
        let leaf_set = map["leaf_set"].as_str().and_then(|name| sets.get(name));
        let (Some(owner), Some(leaves)) = (owner, leaf_set) else {
            return Err(reject(
                "legacy quarantine owner/leaf-set identity is malformed",
            ));
        };
        routed_hashes.insert(routed.clone());
        module_hashes.insert(module.clone());
        rows.push(QuarantineRow {
            routed_sha256: routed,
            canonical_module_sha256: module,
            profile: profile.unwrap().profile.clone(),
            owner_bit: owner,
            bitstream_sha256: image,
            leaves: leaves.clone(),
        });
    }
    if rows.iter().map(|r| r.leaves.len()).sum::<usize>() != 440 {
        return Err(reject(
            "legacy quarantine must describe exactly 440 leaf occurrences",
        ));
    }
    Ok(rows)
}

fn legacy_metadata_absence(
    module: &Map<String, Value>,
    routed_sha256: Option<&str>,
    profile: &ClockSourceProfile,
    owner: i64,
    chipdb_root: &Path,
    catalog: &ClockCatalog,
    options: &Options,
) -> Result<Option<String>> {
    let Some(routed_sha256) = routed_sha256.filter(|h| HEX64.is_match(h)) else {
        return Err(reject(
            "typed clock metadata is absent outside an exact legacy checkpoint",
        ));
    };
    let module_sha256 = sorted_sha256(&Value::Object(module.clone()));
    if let Some(image) =
        retained::qualified_clock_identity(options, routed_sha256, module, chipdb_root)
            .map_err(reject)?
    {
        return Ok(Some(image));
    }
    for row in load_quarantine(chipdb_root, catalog)? {
        if row.routed_sha256 == routed_sha256
            && row.canonical_module_sha256 == module_sha256
            && row.profile == profile.profile
            && row.owner_bit == owner
        {
            return Ok(Some(row.bitstream_sha256));
        }
    }
    let registry_path = chipdb_root.join("clock_legacy_pack_registry.json");
    let raw = std::fs::read(&registry_path)
        .map_err(|e| reject(format!("cannot load legacy metadata-absence registry: {e}")))?;
    let raw = super::special_routes::canonical_lf(&raw);
    if crate::py::sha256_hex(&raw) != LEGACY_RUNTIME_REGISTRY_SHA256 {
        return Err(reject("legacy metadata-absence registry digest drifted"));
    }
    let registry: Value = serde_json::from_slice(&raw)
        .map_err(|e| reject(format!("cannot load legacy metadata-absence registry: {e}")))?;
    let Some(artifacts) = registry.get("artifacts") else {
        return Err(reject(
            "cannot load legacy metadata-absence registry: 'artifacts'",
        ));
    };
    let artifacts = artifacts.as_array().filter(|a| a.len() == 58);
    let identity_ok = registry
        .get("source_registry_sha256")
        .and_then(Value::as_str)
        == Some(LEGACY_PACK_REGISTRY_SHA256)
        && as_int(registry.get("schema").unwrap_or(&Value::Null)) == Some(1)
        && registry.get("hash_mode").and_then(Value::as_str)
            == Some("routed-sha256-lf-v1+bitstream-sha256-binary-v1");
    let Some(artifacts) = artifacts.filter(|_| identity_ok) else {
        return Err(reject(
            "legacy metadata-absence registry has wrong identity/count",
        ));
    };
    let mut seen_paths = BTreeSet::new();
    let mut seen_hashes = BTreeSet::new();
    let mut matched = None;
    for artifact in artifacts {
        let malformed = || reject("legacy metadata-absence registry row is malformed");
        let Some(map) = artifact.as_object() else {
            return Err(malformed());
        };
        let routed = map.get("routed").and_then(Value::as_str);
        let hex = |key: &str| HEX64.is_match(&super::pyjson::py_str(map.get(key)));
        let routed_hash = super::pyjson::py_str(map.get("routed_sha256"));
        let Some(routed) = routed.filter(|r| r.starts_with("qualification/")) else {
            return Err(malformed());
        };
        if !hex("routed_sha256")
            || !hex("bitstream_sha256")
            || !hex("canonical_module_sha256")
            || !map.get("environment").is_some_and(Value::is_object)
            || seen_paths.contains(routed)
            || seen_hashes.contains(&routed_hash)
        {
            return Err(malformed());
        }
        seen_paths.insert(routed.to_string());
        seen_hashes.insert(routed_hash.clone());
        if routed_hash == routed_sha256 {
            matched = Some(map);
        }
    }
    let Some(matched) = matched else {
        return Err(reject(
            "typed clock metadata is absent outside an exact legacy checkpoint",
        ));
    };
    if matched
        .get("canonical_module_sha256")
        .and_then(Value::as_str)
        != Some(module_sha256.as_str())
    {
        return Err(reject("legacy metadata-absence checkpoint module mismatch"));
    }
    Ok(matched
        .get("bitstream_sha256")
        .and_then(Value::as_str)
        .map(str::to_string))
}

fn validate_routed_metadata(
    module: &Map<String, Value>,
    owner: i64,
    profile: &ClockSourceProfile,
    catalog: &ClockCatalog,
    routed_sha256: Option<&str>,
    chipdb_root: &Path,
    options: &Options,
) -> Result<Option<String>> {
    let empty = Map::new();
    let attrs = match module.get("attributes") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(map)) => map,
        Some(_) => return Err(reject("top module attributes are not a mapping")),
    };
    let mut present: Vec<&str> = attrs
        .keys()
        .map(String::as_str)
        .filter(|k| k.starts_with("AGRV2K_CLOCK_"))
        .collect();
    if present.is_empty() {
        return legacy_metadata_absence(
            module,
            routed_sha256,
            profile,
            owner,
            chipdb_root,
            catalog,
            options,
        );
    }
    present.sort();
    if present != CLOCK_METADATA_KEYS {
        return Err(reject(
            "typed clock metadata is missing or has extra fields",
        ));
    }
    let schema_ok = match &attrs["AGRV2K_CLOCK_SCHEMA"] {
        Value::String(s) => s == "1" || s == "00000000000000000000000000000001",
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() == Some(1.0),
        _ => false,
    };
    if !schema_ok {
        return Err(reject("typed clock metadata has the wrong schema"));
    }
    let expected = [
        ("AGRV2K_CLOCK_CLASS", resources::CLASS),
        (
            "AGRV2K_CLOCK_SOURCE_CATALOG_SHA256",
            catalog.digest.as_str(),
        ),
        (
            "AGRV2K_CLOCK_TOPOLOGY_SHA256",
            resources::BramSites::options(options).digest(),
        ),
        ("AGRV2K_CLOCK_SOURCE_CLASS", profile.source_class.as_str()),
        ("AGRV2K_CLOCK_SOURCE_PROFILE", profile.profile.as_str()),
    ];
    for (key, value) in expected {
        if attrs[key].as_str() != Some(value) {
            return Err(reject(format!("typed clock metadata mismatch at {key}")));
        }
    }
    let owner_net = attrs["AGRV2K_CLOCK_OWNER_NET"].as_str();
    let named = owner_net.is_some_and(|owner_net| {
        module.get("netnames").and_then(Value::as_object).is_some_and(|nets| {
            nets.get(owner_net).and_then(Value::as_object).is_some_and(|net| {
                matches!(net.get("bits"), Some(Value::Array(items)) if items.len() == 1 && as_int(&items[0]) == Some(owner))
            })
        })
    });
    if !named {
        return Err(reject(
            "typed clock metadata owner does not name the routed owner bit",
        ));
    }
    Ok(None)
}

/// `_option(options, name, default)`: the integer value, or `default` when it does not parse.
fn option_int(options: &Options, name: &str, default: Option<i64>) -> Option<i64> {
    options.integer(name).ok().or(default)
}

/// Independently close the pad input path, including imported routes and aliases.
fn validate_pin_entry(
    module: &Map<String, Value>,
    routes: &BTreeMap<i64, Option<Route>>,
    profile: Option<&ClockSourceProfile>,
    options: &Options,
    complete: bool,
) -> Result<()> {
    use crate::clockbram::{enable_entry, pin_entry};
    let route = enable_entry::Pin5::profile(options).map_err(reject)?;
    let empty = Map::new();
    for cell in obj(module.get("cells"), &empty).values() {
        if cell.get("type").and_then(Value::as_str) == Some(pin_entry::CELL)
            && cell
                .get("connections")
                .and_then(|c| c.get("SECOND"))
                .is_some()
            && !matches!(route, Some(enable_entry::Pin5::Clock { .. }))
        {
            return Err(reject("unexpected PIN5 clock input"));
        }
        if cell.get("type").and_then(Value::as_str) == Some(pin_entry::CELL)
            && !matches!(route, Some(enable_entry::Pin5::Enable(_)))
            && cell
                .get("connections")
                .and_then(|c| c.get("ENA"))
                .is_some_and(|value| {
                    value
                        .as_array()
                        .is_none_or(|bits| bits.iter().any(|bit| bit.as_str() != Some("x")))
                })
        {
            return Err(reject(
                "clock enable requires the explicit PIN5 gate profile",
            ));
        }
    }
    validate_pin_input(module, routes, profile, options, complete, false)?;
    if route.is_some() {
        validate_pin_input(module, routes, profile, options, complete, true)?;
    }
    Ok(())
}

fn validate_pin_input(
    module: &Map<String, Value>,
    routes: &BTreeMap<i64, Option<Route>>,
    profile: Option<&ClockSourceProfile>,
    options: &Options,
    complete: bool,
    enable: bool,
) -> Result<()> {
    use crate::clockbram::{enable_entry, pin_entry};
    let (pad_bel, wires, input): (&str, &[&str], &str) = if enable {
        let route = enable_entry::Pin5::profile(options)
            .map_err(reject)?
            .ok_or_else(|| reject("missing PIN5 assignment"))?;
        (enable_entry::PAD_BEL, &route.wires(), route.port())
    } else {
        (
            pin_entry::PAD_BEL,
            &pin_entry::Buffer::select(options.env(pin_entry::BUFFER_OPTION))
                .map_err(reject)?
                .wires(),
            "I",
        )
    };
    let empty = Map::new();
    let cells = obj(module.get("cells"), &empty);
    let sources: Vec<_> = cells
        .values()
        .filter_map(Value::as_object)
        .filter(|cell| cell.get("type").and_then(Value::as_str) == Some(pin_entry::CELL))
        .collect();
    let active = profile.is_some_and(|p| p.source_class == "PIN_BUFFER0");
    if sources.len() != usize::from(active) {
        return Err(reject(
            "PIN21 clock buffer must be the one active clock source",
        ));
    }
    let mut input_bit = None;
    for (name, net) in obj(module.get("netnames"), &empty) {
        let attrs = obj(net.get("attributes"), &empty);
        if let Some(route) = parse_route(attrs.get("ROUTING"), name)? {
            let touches = route
                .roots
                .iter()
                .any(|wire| wires.contains(&wire.as_str()))
                || route
                    .edges
                    .iter()
                    .any(|(a, b)| wires.contains(&a.as_str()) || wires.contains(&b.as_str()));
            if touches {
                scalar_bit(net.get("bits"), "PIN21 clock-entry route alias")?;
            }
        }
    }
    if active {
        if cells.values().any(|cell| {
            cell.get("type")
                .and_then(Value::as_str)
                .is_some_and(|ty| ty.starts_with("MCU_"))
        }) {
            return Err(reject(
                "PIN21 clock profile does not admit processor connections",
            ));
        }
        pin_entry::validate_options(options).map_err(reject)?;
        let source = sources[0];
        let conns = obj(source.get("connections"), &empty);
        let bit = scalar_bit(conns.get(input), "PIN21 clock buffer input I")?;
        let drivers = drivers_of(module, bit);
        let [
            Driver::Cell {
                cell: pad,
                port: "O",
            },
        ] = drivers.as_slice()
        else {
            return Err(reject(
                "PIN21 clock input must have exactly one physical pad driver",
            ));
        };
        if pad.get("type").and_then(Value::as_str) != Some("GENERIC_IOB") {
            return Err(reject("PIN21 clock input requires GENERIC_IOB"));
        }
        let placement = placement(pad);
        if (complete && placement.is_empty())
            || placement
                .iter()
                .any(|value| value.as_str() != Some(pad_bel))
        {
            return Err(reject("PIN21 clock input is on the wrong physical pad"));
        }
        let mut users = 0;
        for cell in cells.values().filter_map(Value::as_object) {
            let dirs = obj(cell.get("port_directions"), &empty);
            for (port, value) in obj(cell.get("connections"), &empty) {
                if dirs.get(port).and_then(Value::as_str) != Some("output")
                    && bits(Some(value)).contains(&bit)
                {
                    if !std::ptr::eq(cell, source) || port != input {
                        return Err(reject("PIN21 clock input has unqualified fanout"));
                    }
                    users += 1;
                }
            }
        }
        if users != 1 {
            return Err(reject("PIN21 clock input must exclusively feed its buffer"));
        }
        let expected = Route {
            roots: BTreeSet::from([wires[0].to_string()]),
            edges: wires
                .windows(2)
                .map(|pair| (pair[0].to_string(), pair[1].to_string()))
                .collect(),
        };
        let actual = routes.get(&bit).and_then(Option::as_ref);
        if complete && actual != Some(&expected) {
            return Err(reject("PIN21 clock-entry route is incomplete or foreign"));
        }
        if let Some(actual) = actual
            && (actual
                .edges
                .iter()
                .any(|edge| !expected.edges.contains(edge))
                || actual
                    .roots
                    .iter()
                    .any(|root| !expected.roots.contains(root)))
        {
            return Err(reject("PIN21 clock input departs its qualified corridor"));
        }
        input_bit = Some(bit);
    }
    for (&bit, route) in routes {
        if input_bit == Some(bit) {
            continue;
        }
        if route.as_ref().is_some_and(|route| {
            route.roots.iter().any(|s| wires.contains(&s.as_str()))
                || route
                    .edges
                    .iter()
                    .any(|(s, d)| wires.contains(&s.as_str()) || wires.contains(&d.as_str()))
        }) {
            return Err(reject(
                "foreign net claims reserved PIN21 clock-entry resources",
            ));
        }
    }
    Ok(())
}

// The logical GCLK0 BRAM tree is shared with the processor profile. Only this
// full-word simple dual-port mapping has been measured with both taps on PIN21.
fn validate_pin_memory(
    module: &Map<String, Value>,
    endpoints: &Endpoints,
    routed: bool,
) -> Result<()> {
    let fail = || {
        reject(
            "PIN21 requires each x18 A reader and full-word B writer at a distinct X13Y1_BRAM through X13Y4_BRAM site",
        )
    };
    let cells = module
        .get("cells")
        .and_then(Value::as_object)
        .ok_or_else(fail)?;
    let memories = cells.values().filter(|c| c["type"] == "ALTA_BRAM9K");
    let count = endpoints.bram_sites.len();
    if count == 0 || memories.clone().count() != count {
        return Err(fail());
    }
    let mut private = BTreeSet::new();
    for ram in memories {
        validate_pin_array(ram, routed, &mut private)?;
    }
    // Each packed byte-enable pin has its own undriven net. Count all
    // references together to catch aliases between arrays or to a top port.
    if routed {
        let refs = cells
            .values()
            .filter_map(|c| c["connections"].as_object())
            .flat_map(|ports| ports.values())
            .chain(
                module
                    .get("ports")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(|ports| ports.values())
                    .map(|p| &p["bits"]),
            )
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(as_int)
            .filter(|b| private.contains(b))
            .count();
        if private.len() != 4 * count || refs != private.len() {
            return Err(fail());
        }
    }
    Ok(())
}

fn validate_pin_array(ram: &Value, routed: bool, private: &mut BTreeSet<i64>) -> Result<()> {
    use crate::clockbram::pint::param_i64;
    let fail = || reject("PIN21 expects x18 A reads and full-word B writes");
    let ports = &ram["connections"];
    let attrs = &ram["attributes"];
    let common = super::pyjson::is_one(attrs.get("agrv2k_common_clock_x18"));
    let split = super::pyjson::is_one(attrs.get(crate::clockbram::split::STYLE));
    if common == split
        || attrs.get("agrv2k_clock_domain").is_some()
        || ports["Clk0"] != ports["Clk1"]
    {
        return Err(fail());
    }
    let params = ram
        .get("parameters")
        .and_then(Value::as_object)
        .ok_or_else(fail)?;
    let profile = [
        ("PORTA_WIDTH", 0),
        ("PORTB_WIDTH", 0),
        ("CLKMODE", 0),
        ("PORTB_CLKIN_EN", 1),
        ("PORTB_CLKOUT_EN", 1),
    ];
    // No initialization, optional output register or write-through overrides.
    if params.len() != profile.len() {
        return Err(fail());
    }
    for (field, expected) in profile {
        if param_i64(ram.get("parameters"), field, -1)? != Some(expected) {
            return Err(fail());
        }
    }
    for (port, width) in [
        ("AddressA", 13),
        ("AddressB", 13),
        ("DataInB", 18),
        ("DataOutA", 18),
        ("WeB", 1),
        ("ByteEnA", 2),
        ("ByteEnB", 2),
    ] {
        if ports[port]
            .as_array()
            .is_none_or(|pins| pins.len() != width)
        {
            return Err(fail());
        }
    }
    if ["DataOutB", "AsyncReset1"].iter().any(|p| {
        ports
            .get(p)
            .is_some_and(|v| v.as_array().is_none_or(|bits| !bits.is_empty()))
    }) {
        return Err(fail());
    }
    // Fixed controls become empty ports during packing. Byte enables become
    // private undriven nets checked together by validate_pin_memory.
    for (port, value) in [
        ("WeA", "0"),
        ("ReA", "1"),
        ("ReB", "0"),
        ("ClkEn0", "1"),
        ("ClkEn1", "1"),
        ("AsyncReset0", "0"),
    ] {
        let pins = ports[port].as_array().ok_or_else(fail)?;
        let valid = if routed {
            pins.is_empty()
        } else {
            pins.as_slice() == [value]
        };
        if !valid {
            return Err(fail());
        }
    }
    let mut masks = ["ByteEnA", "ByteEnB"]
        .into_iter()
        .filter_map(|p| ports[p].as_array())
        .flatten();
    if routed {
        private.extend(masks.filter_map(as_int));
    } else if !masks.all(|v| v == "1") {
        return Err(fail());
    }
    Ok(())
}

/// `validate_routed_clock`: reconstruct and strictly close the serialized GCLK0 owner tree.
/// `document` may be the whole routed document or its top module.
pub fn validate_routed_clock(
    document: &Value,
    chipdb_root: &Path,
    options: &Options,
    routed_sha256: Option<&str>,
    require_complete: bool,
) -> Result<ClockValidation> {
    let module = module_of(document)?;
    crate::clockbram::split::validate(module, options, require_complete).map_err(reject)?;
    crate::clockbram::enable_entry::validate(options).map_err(reject)?;
    let catalog = resources::load_source_catalog_for(
        chipdb_root,
        resources::pin_clock0_enabled(options.env("AGRV2K_PIN_CLOCK0"))?,
    )
    .map_err(reject)?;
    if options.enabled(resources::EXTERNAL_SITES)
        && (!options.enabled("AGRV2K_PIN_CLOCK0") || options.enabled("AGRV2K_BRAM_MULTISITE"))
    {
        return Err(reject("external RAM sites require PIN21 memory"));
    }
    let endpoints = active_endpoints(
        module,
        require_complete,
        resources::BramSites::options(options),
    )?;
    if options.enabled(resources::EXTERNAL_SITES)
        && !endpoints.bram_sites.iter().any(|&site| site < 4)
    {
        return Err(reject("expected an external RAM at X13Y1 through X13Y3"));
    }
    let owners: BTreeSet<i64> = endpoints
        .active_bits
        .union(&endpoints.bram_bits)
        .copied()
        .collect();
    let routes = routes_by_bit(module)?;
    let protected_bits: BTreeSet<i64> = routes
        .iter()
        .filter(|(_, route)| protected_route(route.as_ref()))
        .map(|(bit, _)| *bit)
        .collect();
    if owners.len() > 1 {
        return Err(reject(
            "active endpoints use more than one whole-device clock owner",
        ));
    }
    let Some(&owner) = owners.iter().next() else {
        if resources::pin_clock0_enabled(options.env("AGRV2K_PIN_CLOCK0"))? {
            validate_pin_entry(module, &routes, None, options, require_complete)?;
        }
        if !protected_bits.is_empty() {
            return Err(reject(
                "clock resources are claimed without an active endpoint",
            ));
        }
        return Ok(ClockValidation {
            owner_bit: None,
            source_profile: None,
            source_class: None,
            clocked_tiles: BTreeSet::new(),
            active_slice_leaves: BTreeSet::new(),
            bram_edges: BTreeSet::new(),
            quarantined_extra_leaves: BTreeSet::new(),
            quarantined_bitstream_sha256: None,
            catalog_sha256: catalog.digest.clone(),
            topology_sha256: resources::BramSites::options(options).digest().to_string(),
        });
    };
    if protected_bits.iter().any(|bit| *bit != owner) {
        return Err(reject(
            "foreign signal alias claims protected clock resources",
        ));
    }
    let profile = source_for_bit(module, owner, &catalog, require_complete)?;
    if resources::pin_clock0_enabled(options.env("AGRV2K_PIN_CLOCK0"))? {
        validate_pin_entry(module, &routes, Some(profile), options, require_complete)?;
    }
    if profile.source_class == "PIN_BUFFER0" {
        if endpoints
            .tiles
            .iter()
            .any(|&(x, y)| !crate::clockbram::pin_entry::has_tap(x, y))
        {
            return Err(reject(
                "PIN21 clock profile requires FFs on Q32 logic tiles",
            ));
        }
        if !endpoints.bram_bits.is_empty() {
            validate_pin_memory(module, &endpoints, require_complete)?;
        }
    }
    let mut legacy_bitstream_sha256 = None;
    if require_complete {
        legacy_bitstream_sha256 = validate_routed_metadata(
            module,
            owner,
            profile,
            &catalog,
            routed_sha256,
            chipdb_root,
            options,
        )?;
    }
    if option_int(options, "AGRV2K_NGCLK", Some(1)) != Some(1) {
        return Err(reject("strict GCLK0 closure requires AGRV2K_NGCLK=1"));
    }
    let expected_seam = if profile.source_class == "PIN_BUFFER0" {
        0
    } else {
        5
    };
    if option_int(options, "AGRV2K_CLK_SEAM", Some(5)) != Some(expected_seam) {
        return Err(reject(format!(
            "strict GCLK0 closure requires the qualified seam selector {expected_seam}"
        )));
    }
    for name in ["AGRV2K_NOSPINE", "AGRV2K_NO_SEAM", "AGRV2K_NO_CLKGEN"] {
        if options.enabled(name) {
            return Err(reject(format!(
                "strict GCLK0 closure does not admit {name}"
            )));
        }
    }
    if profile.rate_policy == "SUPPORTED_PLL_RATIOS" {
        let sysclk = option_int(options, "AGRV2K_SYSCLK", None);
        let hse = option_int(options, "AGRV2K_HSE", None);
        let result = match (sysclk, hse) {
            (Some(sysclk), Some(hse)) => crate::pll::require_supported_ratio(sysclk, hse, options),
            _ => Err(anyhow!(
                "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'"
            )),
        };
        if let Err(error) = result {
            return Err(reject(format!(
                "source profile {} has unsupported PLL options: {error}",
                profile.profile
            )));
        }
    }
    let expected_leaves: BTreeSet<String> = endpoints.active.keys().cloned().collect();
    let expected_bram: BTreeSet<Edge> = if endpoints.bram_bits.is_empty() {
        BTreeSet::new()
    } else {
        let mut edges =
            BTreeSet::from([(BRAM_ROOT_EDGE.0.to_string(), BRAM_ROOT_EDGE.1.to_string())]);
        // Unpacked validation may not have placement yet. The default array
        // remains Y4; completed multi-site designs name every occupied array.
        let sites = if endpoints.bram_sites.is_empty() {
            BTreeSet::from([4])
        } else {
            endpoints.bram_sites.clone()
        };
        for y in sites {
            edges.extend(resources::bram_site_branches(y));
        }
        edges
    };
    let mut expected_edges: BTreeSet<Edge> = expected_leaves
        .iter()
        .map(|leaf| (SPINE.to_string(), leaf.clone()))
        .collect();
    expected_edges.extend(expected_bram.iter().cloned());
    if let Some(entry) = &profile.entry_edge {
        expected_edges.insert(entry.clone());
    }
    let expected_roots: BTreeSet<String> = [profile.root_wire.clone()].into();
    let route = routes.get(&owner).cloned().flatten();
    let actual_edges = route.as_ref().map(|r| r.edges.clone()).unwrap_or_default();
    let actual_roots = route.as_ref().map(|r| r.roots.clone()).unwrap_or_default();
    let actual_protected: BTreeSet<Edge> = actual_edges
        .iter()
        .filter(|(a, b)| protected_wire(a) || protected_wire(b))
        .cloned()
        .collect();
    let extra_edges: BTreeSet<Edge> = actual_protected
        .difference(&expected_edges)
        .cloned()
        .collect();
    let extra_leaves: BTreeSet<String> = extra_edges
        .iter()
        .filter(|(src, dst)| src == SPINE && SLICE_LEAF.is_match(dst))
        .map(|(_, dst)| dst.clone())
        .collect();
    let spine_edges = |leaves: &BTreeSet<String>| -> BTreeSet<Edge> {
        leaves
            .iter()
            .map(|leaf| (SPINE.to_string(), leaf.clone()))
            .collect()
    };
    if extra_edges != spine_edges(&extra_leaves) {
        return Err(reject("route claims a foreign or wrong-class clock edge"));
    }
    let mut quarantined = BTreeSet::new();
    let mut quarantined_bitstream_sha256 = legacy_bitstream_sha256;
    if !extra_leaves.is_empty() {
        let Some(routed_sha256) = routed_sha256 else {
            return Err(reject("inactive/extra slice clock leaves are not admitted"));
        };
        let module_sha256 = sorted_sha256(&Value::Object(module.clone()));
        let rows = load_quarantine(chipdb_root, &catalog)?;
        let matched = rows.into_iter().find(|row| {
            row.routed_sha256 == routed_sha256
                && row.canonical_module_sha256 == module_sha256
                && row.profile == profile.profile
                && row.owner_bit == owner
                && row.leaves == extra_leaves
        });
        let Some(row) = matched.filter(|row| !row.leaves.is_empty()) else {
            return Err(reject(
                "inactive/extra slice clock leaves do not match an exact quarantine",
            ));
        };
        quarantined = row.leaves.clone();
        if quarantined
            .iter()
            .any(|leaf| endpoints.inactive.get(leaf) != Some(&owner))
        {
            return Err(reject(
                "quarantined leaf is not an inactive FF leaf on the admitted owner",
            ));
        }
        let qualified =
            retained::qualified_clock_identity(options, routed_sha256, module, chipdb_root)
                .map_err(reject)?;
        if let Some(image) = qualified {
            if quarantined_bitstream_sha256.as_deref() != Some(image.as_str()) {
                return Err(reject("qualified retained replay image identity mismatch"));
            }
            quarantined_bitstream_sha256 = Some(image);
        } else {
            if quarantined_bitstream_sha256
                .as_ref()
                .is_some_and(|h| *h != row.bitstream_sha256)
            {
                return Err(reject("legacy metadata/quarantine image identity mismatch"));
            }
            quarantined_bitstream_sha256 = Some(row.bitstream_sha256.clone());
        }
    }
    let missing = expected_edges
        .difference(&actual_protected)
        .next()
        .is_some();
    if require_complete && (missing || actual_roots != expected_roots) {
        return Err(reject(
            "routed owner tree is incomplete or has the wrong source root",
        ));
    }
    if !require_complete {
        let allowed: BTreeSet<Edge> = expected_edges
            .union(&spine_edges(&quarantined))
            .cloned()
            .collect();
        if actual_protected.difference(&allowed).next().is_some()
            || !actual_roots.is_subset(&expected_roots)
        {
            return Err(reject(
                "partial routed owner tree contains a foreign edge/root",
            ));
        }
    }
    if !endpoints.bram_bits.is_empty() && endpoints.bram_bits != BTreeSet::from([owner]) {
        return Err(reject("BRAM clocks do not share the one admitted owner"));
    }
    Ok(ClockValidation {
        owner_bit: Some(owner),
        source_profile: Some(profile.profile.clone()),
        source_class: Some(profile.source_class.clone()),
        clocked_tiles: endpoints.tiles,
        active_slice_leaves: expected_leaves,
        bram_edges: expected_bram,
        quarantined_extra_leaves: quarantined,
        quarantined_bitstream_sha256,
        catalog_sha256: catalog.digest.clone(),
        topology_sha256: resources::BramSites::options(options).digest().to_string(),
    })
}
