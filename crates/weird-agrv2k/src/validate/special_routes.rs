//! Typed special-route authority and the routed-snapshot validation bitgen runs first
//! (`special_routes.py`).

mod active;

use super::pyjson::{as_int, is_one, py_str};
use crate::csv::Table;
use crate::options::Options;
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const CLASS: &str = "L48_LEFT_OUTPUT";
const SCHEMA: &str = "1";
const VERSION: &str = "1";
const ROUTED_VERSION: &str = "v1";
const DEVICE: &str = "AGRV2KL48";
const PACKAGE: &str = "L48";
const PROFILE: &str = "physical-io";
const CATALOG_NAME: &str = "special_routes_l48_left_output.csv";
const TOKEN_CLASS: &str = "AGRV2K_SPECIAL_ROUTE_CLASS";
const TOKEN_LANE: &str = "AGRV2K_SPECIAL_ROUTE_LANE";
const TOKEN_DIGEST: &str = "AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256";
const TOKEN_VERSION: &str = "AGRV2K_SPECIAL_ROUTE_VERSION";
const MODULE_SCHEMA: &str = "AGRV2K_SPECIAL_ROUTE_SCHEMA";
const MODULE_DEVICE: &str = "AGRV2K_SPECIAL_ROUTE_DEVICE";
const MODULE_PACKAGE: &str = "AGRV2K_SPECIAL_ROUTE_PACKAGE";
const MODULE_PROFILE: &str = "AGRV2K_SPECIAL_ROUTE_PROFILE";
const MODULE_ENABLED: &str = "AGRV2K_SPECIAL_ROUTE_ENABLED";
pub const DEVDB_ENV: &str = "AGRV2K_SPECIAL_ROUTE_DEVDB";
const EXPECTED_CATALOG_SHA256: &str =
    "c900368abe07fe61e0c97a76dcb11e9e8b3d9acdfc56ada99d56de6e5bf30e8e";

const FROZEN_LANES: [[&str; 5]; 4] = [
    ["PIN_25", "X14Y11_SLICE4", "Q", "X0Y4_IOB0", "I"],
    ["PIN_26", "X14Y11_SLICE5", "Q", "X0Y4_IOB1", "I"],
    ["PIN_27", "X14Y11_SLICE6", "Q", "X0Y4_IOB2", "I"],
    ["PIN_28", "X14Y11_SLICE7", "Q", "X0Y4_IOB3", "I"],
];

const FIELDS: [&str; 16] = [
    "schema",
    "device",
    "package",
    "profile",
    "class",
    "version",
    "lane",
    "pin",
    "source_bel",
    "source_port",
    "sink_bel",
    "sink_port",
    "step",
    "src_wire",
    "dst_wire",
    "evidence",
];

/// `retained` routed checkpoints whose canonical-LF hash selects legacy replay handling.
const AUTHENTICATED_RETAINED_SHA256S: &[&str] = &[
    "2fbb058fdfc8a054917aba6e9d0b3bae5a9164b3bbfe962c4c05b7042493d805",
    "e3cec1567e1dbcd6aafb9b734407c13b8c3e469fced23ac84eb62286eecaf576",
    "4ffe1076ce65a9a2e0bbbdcbeb67900c6c6249367b3c4f7da41210fdec4563d2",
    "a6bd7af0038ceaedc6134c446b5a58801e336a50ad5820eb4e10f1aed9a3d830",
    "3ba005c8d8a48dcb48e87573fbee83072eefc9c0383a80e729585a4f61f568d5",
    "a8bc5940fd5c2bd18e6622fa21b39a0d78bd29cecf7a9480bdb8b7bbc6a9c55c",
    "48438cf5a6b35b2ee2d57be42299d40fac1ba3134f8696f43f20b12b39d6ae9a",
    "00eb1537293d28e4547a69bedbf16158f12cf520b45e68af9760ccfd92881b43",
    "b512d1b6d183fd5c5b81229aa7c2297362a5aa222a05d62edee4eb18e42d8b85",
    "d20fd1734bb991042d8e622852be7d87f361d2788fb53057cbd35b3615b34e57",
    "424007afbbad74d267f11a036900123f1722811b1089b3921830b8e7db377234",
    "07cbbe31ddba7c1943375570652371c8d0baf995b0bf151aa87600d5492424a2",
    "b2ac1448106262a71bba927f03e262808adf620c49aa310a06f12f1ee76f3d3c",
    "bf1523f0b54c54119b6debd8909613db03ede4c38ca36b254fd5ad479c8d3f59",
    "8670571959a469e5f401cd1585ec601419b686a3a7294cb84f8b0e3be5393a53",
    "653548276f85a45e1bb618eef06a38ba0a456a8032b3f34281f2fb6e2fec469b",
    "589fa824da97b77ab45e6a06ae21999481add8bc99272dec1613fa42d9abe96f",
    "128e679934732efbe73d743b3a9a5af44f3fae2c19648a4d29c6cc4054d01075",
];

pub struct Lane {
    pub index: usize,
    pub edges: Vec<(String, String)>,
}

pub struct Catalog {
    pub lanes: Vec<Lane>,
    pub digest: String,
}

/// One byte-exact routed checkpoint and its validated parsed form.
pub struct ValidatedRoutedJson {
    pub raw: Vec<u8>,
    pub document: Value,
    /// SHA-256 of the raw file bytes.
    pub sha256: String,
}

fn read_exact_csv(path: &Path, fields: &[&str]) -> Result<Vec<HashMap<String, String>>> {
    let raw = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let Ok(text) = std::str::from_utf8(&raw) else {
        bail!("cannot decode {} as UTF-8", path.display());
    };
    let table = Table::parse(text);
    if table.header != fields {
        bail!(
            "{} has wrong columns (expected {})",
            path.display(),
            fields.join(",")
        );
    }
    let mut rows = Vec::new();
    for (index, row) in table.rows().enumerate() {
        if row.len() != fields.len() {
            bail!(
                "{} row {} does not have exactly {} fields",
                path.display(),
                index + 1,
                fields.len()
            );
        }
        rows.push(
            fields
                .iter()
                .map(|f| (f.to_string(), row.s(f).to_string()))
                .collect(),
        );
    }
    Ok(rows)
}

pub fn load_catalog(chipdb_root: &Path) -> Result<Catalog> {
    let rows = read_exact_csv(&chipdb_root.join(CATALOG_NAME), &FIELDS)?;
    if rows.len() != 36 {
        bail!("{CLASS} must contain exactly 36 PIPs, found {}", rows.len());
    }
    let mut lanes = Vec::new();
    let mut all_wires: HashSet<String> = HashSet::new();
    let mut all_edges: HashSet<(String, String)> = HashSet::new();
    for (lane_index, edge_count) in [10usize, 9, 9, 8].into_iter().enumerate() {
        let lane_text = lane_index.to_string();
        let mut selected: Vec<&HashMap<String, String>> =
            rows.iter().filter(|r| r["lane"] == lane_text).collect();
        let mut keyed = Vec::new();
        for row in selected.drain(..) {
            keyed.push((crate::py::int(&row["step"])?, row));
        }
        keyed.sort_by_key(|(step, _)| *step);
        let selected: Vec<&HashMap<String, String>> = keyed.into_iter().map(|(_, r)| r).collect();
        if selected.len() != edge_count {
            bail!(
                "{CLASS} lane {lane_index} must contain {edge_count} PIPs, found {}",
                selected.len()
            );
        }
        let expected = [
            ("schema", SCHEMA),
            ("device", DEVICE),
            ("package", PACKAGE),
            ("profile", PROFILE),
            ("class", CLASS),
            ("version", VERSION),
            ("source_port", "Q"),
            ("sink_port", "I"),
        ];
        for (step, row) in selected.iter().enumerate() {
            for (key, value) in expected {
                if row[key] != value {
                    bail!(
                        "{CLASS} lane {lane_index} step {step} has {key}='{}', expected '{value}'",
                        row[key]
                    );
                }
            }
            if row["step"] != step.to_string() {
                bail!("{CLASS} lane {lane_index} steps are not contiguous");
            }
            if step > 0 && selected[step - 1]["dst_wire"] != row["src_wire"] {
                bail!("{CLASS} lane {lane_index} is not continuous at step {step}");
            }
        }
        let keys = ["pin", "source_bel", "source_port", "sink_bel", "sink_port"];
        let identity: Vec<&str> = keys.iter().map(|k| selected[0][*k].as_str()).collect();
        if selected
            .iter()
            .any(|row| keys.iter().map(|k| row[*k].as_str()).collect::<Vec<_>>() != identity)
        {
            bail!("{CLASS} lane {lane_index} changes endpoint identity");
        }
        if identity != FROZEN_LANES[lane_index] {
            bail!(
                "{CLASS} lane {lane_index} endpoint identity is not the frozen qualified identity"
            );
        }
        let edges: Vec<(String, String)> = selected
            .iter()
            .map(|row| (row["src_wire"].clone(), row["dst_wire"].clone()))
            .collect();
        let wires: HashSet<String> = edges
            .iter()
            .flat_map(|(a, b)| [a.clone(), b.clone()])
            .collect();
        if wires.iter().any(|wire| all_wires.contains(wire)) {
            bail!("{CLASS} lanes are not wire-disjoint");
        }
        all_wires.extend(wires);
        for edge in &edges {
            if !all_edges.insert(edge.clone()) {
                bail!("{CLASS} contains a duplicate PIP");
            }
        }
        lanes.push(Lane {
            index: lane_index,
            edges,
        });
    }
    if all_wires.len() != 40 {
        bail!(
            "{CLASS} must protect exactly 40 wires, found {}",
            all_wires.len()
        );
    }
    if rows
        .iter()
        .any(|row| !["0", "1", "2", "3"].contains(&row["lane"].as_str()))
    {
        bail!("{CLASS} contains an unknown lane");
    }
    let mut canonical = FIELDS.join(",");
    for row in &rows {
        canonical.push('\n');
        canonical.push_str(
            &FIELDS
                .iter()
                .map(|f| row[*f].as_str())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    canonical.push('\n');
    let digest = crate::py::sha256_hex(canonical.as_bytes());
    if digest != EXPECTED_CATALOG_SHA256 {
        bail!("{CLASS} catalog digest is not the exact reviewed topology/evidence authority");
    }
    Ok(Catalog { lanes, digest })
}

fn truthy(value: Option<&str>) -> bool {
    !matches!(
        value,
        None | Some("" | "0" | "false" | "False" | "no" | "No")
    )
}

/// Whether the selected device/profile enables the L48 left-output special routes.
pub fn expected_enabled(options: &Options) -> bool {
    options.env_or("AGRV2K_DEVICE", DEVICE) == DEVICE
        && truthy(options.env("AGRV2K_PHYSICAL_IO"))
        && truthy(options.env("AGRV2K_LEFT_PAD_OUT"))
}

/// Canonical-LF routed identity (`pack_regression.json`).
pub fn canonical_routed_sha256(raw: &[u8]) -> String {
    crate::py::sha256_hex(&canonical_lf(raw))
}

/// `raw.replace(b"\r\n", b"\n").replace(b"\r", b"\n")`.
pub fn canonical_lf(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'\r' {
            out.push(b'\n');
            if index + 1 < raw.len() && raw[index + 1] == b'\n' {
                index += 1;
            }
        } else {
            out.push(raw[index]);
        }
        index += 1;
    }
    out
}

type EdgeSet = HashSet<(String, String)>;

pub(crate) fn route_edges(route: Option<&Value>) -> Result<(EdgeSet, HashSet<String>)> {
    let text = match route {
        None | Some(Value::Null) => "",
        Some(Value::String(text)) => text.as_str(),
        Some(_) => bail!("malformed ROUTING attribute (must be text)"),
    };
    let text = text.trim();
    let mut edges = EdgeSet::new();
    let mut roots = HashSet::new();
    if text.is_empty() {
        return Ok((edges, roots));
    }
    let parts: Vec<&str> = text.split(';').collect();
    if !parts.len().is_multiple_of(3) {
        bail!("malformed ROUTING attribute (not wire/pip/strength triples)");
    }
    let mut triples = HashSet::new();
    for chunk in parts.chunks(3) {
        let (wire, pip, strength) = (chunk[0], chunk[1], chunk[2]);
        if wire.is_empty() {
            bail!("malformed ROUTING attribute (empty wire)");
        }
        if !matches!(strength, "0" | "1" | "2" | "3" | "4" | "5" | "6") {
            bail!("malformed ROUTING attribute (invalid canonical strength '{strength}')");
        }
        if !triples.insert((wire, pip)) {
            bail!("ROUTING contains a duplicate wire/PIP triple");
        }
        if pip.is_empty() {
            if !roots.insert(wire.to_string()) {
                bail!("ROUTING contains a duplicate root");
            }
            continue;
        }
        let Some((src, dst)) = pip.split_once('.') else {
            bail!("malformed ROUTING PIP '{pip}'");
        };
        if dst != wire {
            bail!("ROUTING PIP destination {dst} does not match wire {wire}");
        }
        if !edges.insert((src.to_string(), dst.to_string())) {
            bail!("ROUTING contains a duplicate PIP");
        }
    }
    Ok((edges, roots))
}

fn object_or_empty<'a>(
    value: Option<&'a Value>,
    empty: &'a Map<String, Value>,
) -> Result<&'a Map<String, Value>> {
    match value {
        None | Some(Value::Null) => Ok(empty),
        Some(Value::Object(map)) => Ok(map),
        Some(Value::Bool(false)) => Ok(empty),
        Some(Value::String(s)) if s.is_empty() => Ok(empty),
        Some(Value::Array(a)) if a.is_empty() => Ok(empty),
        Some(other) => bail!("expected a JSON object, found {other}"),
    }
}

/// Resolve the one module consumed by bitgen and every strict validator.
pub fn physical_top_module(document: &Value) -> Result<&Map<String, Value>> {
    let empty = Map::new();
    let modules = match document.get("modules") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) if map.is_empty() => None,
        Some(Value::Object(map)) => Some(map),
        _ => None,
    };
    let Some(top) = modules
        .and_then(|m| m.get("top"))
        .and_then(Value::as_object)
    else {
        bail!("typed special routes require exact modules['top']");
    };
    let modules = modules.unwrap();
    let mut marked = Vec::new();
    for (name, module) in modules {
        let attrs = object_or_empty(module.get("attributes"), &empty)?;
        if is_one(Some(attrs.get("top").unwrap_or(&Value::String("0".into())))) {
            marked.push(name.as_str());
        }
    }
    if marked.len() > 1 {
        bail!("routed design marks multiple physical top modules");
    }
    if !marked.is_empty() && marked != ["top"] {
        bail!("physical top marker conflicts with exact modules['top'] emission module");
    }
    Ok(top)
}

struct RouteRecord {
    bits: Vec<i64>,
    roots: HashSet<String>,
    route: Option<String>,
    edges: EdgeSet,
}

fn routing_records(module: &Map<String, Value>) -> Result<Vec<RouteRecord>> {
    let empty = Map::new();
    let netnames = match module.get("netnames") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(map)) => map,
        Some(_) => bail!("physical-top netnames must be an object"),
    };
    let mut grouped: HashMap<Vec<i64>, (String, Option<String>)> = HashMap::new();
    let mut records = Vec::new();
    for (name, net) in netnames {
        let Some(net) = net.as_object() else {
            bail!("netname {name} must be an object")
        };
        let attrs = match net.get("attributes") {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(map)) => map,
            Some(_) => bail!("netname {name} attributes must be an object"),
        };
        let route_present = attrs.contains_key("ROUTING");
        let route = attrs.get("ROUTING");
        if route_present && !matches!(route, Some(Value::String(_))) {
            bail!("malformed ROUTING attribute on {name} (present value must be text)");
        }
        let signal_bits: Option<Vec<i64>> = match net.get("bits") {
            Some(Value::Array(items)) if !items.is_empty() => items.iter().map(as_int).collect(),
            _ => None,
        };
        if route_present && signal_bits.is_none() {
            bail!("ROUTING carrier {name} must have a nonempty exact integer signal-bit tuple");
        }
        let bits = signal_bits.unwrap_or_default();
        let (edges, roots) = if route_present {
            route_edges(route)?
        } else {
            Default::default()
        };
        let route_text = route.and_then(Value::as_str).map(str::to_string);
        records.push(RouteRecord {
            bits: bits.clone(),
            roots,
            route: route_text.clone(),
            edges,
        });
        if bits.is_empty() {
            continue;
        }
        let prior = grouped.get(&bits);
        if let Some(route_text) = route_text {
            if let Some((prior_name, Some(prior_route))) = prior
                && *prior_route != route_text
            {
                bail!(
                    "signal aliases for bits ({}) disagree about ROUTING ({prior_name} versus {name})",
                    bits.iter()
                        .map(|b| b.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            grouped.insert(bits, (name.clone(), Some(route_text)));
        } else if prior.is_none() {
            grouped.insert(bits, (name.clone(), None));
        }
    }
    Ok(records)
}

fn validate_routed_snapshot(
    raw: &[u8],
    document: &Value,
    phase: &str,
    chipdb_root: &Path,
    options: &Options,
    devdb: Option<&str>,
) -> Result<()> {
    let catalog = load_catalog(chipdb_root)?;
    let module = physical_top_module(document)?;
    let records = routing_records(module)?;
    let strict = phase != "pre-nextpnr";
    let routed_identity = canonical_routed_sha256(raw);
    let legacy = strict && AUTHENTICATED_RETAINED_SHA256S.contains(&routed_identity.as_str());
    let selected_enabled = expected_enabled(options);
    let selected_devdb = devdb
        .or_else(|| options.raw(DEVDB_ENV))
        .filter(|d| !d.is_empty());
    let empty = Map::new();
    let cells = object_or_empty(module.get("cells"), &empty)?;
    let module_attrs = object_or_empty(module.get("attributes"), &empty)?;
    let marker_present = [
        MODULE_SCHEMA,
        TOKEN_CLASS,
        TOKEN_VERSION,
        MODULE_DEVICE,
        MODULE_PACKAGE,
        MODULE_PROFILE,
        MODULE_ENABLED,
        TOKEN_DIGEST,
    ]
    .iter()
    .any(|key| module_attrs.contains_key(*key));
    let mut token_present = false;
    for cell in cells.values() {
        let attrs = object_or_empty(cell.get("attributes"), &empty)?;
        if [TOKEN_CLASS, TOKEN_VERSION, TOKEN_LANE, TOKEN_DIGEST]
            .iter()
            .any(|k| attrs.contains_key(*k))
        {
            token_present = true;
        }
    }
    let class_enabled;
    if marker_present {
        let expected = [
            (TOKEN_CLASS, CLASS),
            (TOKEN_VERSION, ROUTED_VERSION),
            (MODULE_DEVICE, DEVICE),
            (MODULE_PACKAGE, PACKAGE),
            (MODULE_PROFILE, PROFILE),
            (TOKEN_DIGEST, catalog.digest.as_str()),
        ];
        for (key, value) in expected {
            if py_str(module_attrs.get(key)) != value {
                bail!("physical-top special-route marker drift at {key}");
            }
        }
        if !is_one(module_attrs.get(MODULE_SCHEMA)) {
            bail!("physical-top special-route marker drift at {MODULE_SCHEMA}");
        }
        let Some(enabled) = module_attrs.get(MODULE_ENABLED) else {
            bail!("physical-top special-route marker lacks enabled state");
        };
        let enabled_text = py_str(Some(enabled));
        if ![
            "0",
            "1",
            "00000000000000000000000000000000",
            "00000000000000000000000000000001",
        ]
        .contains(&enabled_text.as_str())
        {
            bail!("physical-top special-route marker has malformed enabled state");
        }
        class_enabled = is_one(Some(enabled));
        if !class_enabled && token_present {
            bail!("disabled special-route profile contains active lane tokens");
        }
    } else {
        if token_present {
            bail!("special-route lane token lacks authenticated physical-top marker");
        }
        class_enabled = legacy && selected_enabled && selected_devdb.is_some();
    }
    let historical_legacy_replay = legacy && !marker_present && selected_devdb.is_none();
    if (strict || marker_present) && class_enabled != selected_enabled && !historical_legacy_replay
    {
        bail!("routed special-route enabled state does not match selected device/profile");
    }
    if class_enabled {
        let devdb = selected_devdb
            .context("active typed special routes require the selected uarch devdb")?;
        return active::validate(
            &catalog,
            cells,
            &records,
            devdb,
            options,
            strict,
            legacy.then_some(routed_identity.as_str()),
        );
    }
    let mut serialized: EdgeSet = HashSet::new();
    for record in &records {
        if record.route.is_some() {
            serialized.extend(record.edges.iter().cloned());
        }
    }
    for lane in &catalog.lanes {
        let complete = lane.edges.iter().all(|edge| serialized.contains(edge));
        if marker_present && complete {
            if strict
                && truthy(options.env("AGRV2K_PHYSICAL_IO"))
                && crate::emit::device::uses_large_package_pads(options.env_or("AGRV2K_DEVICE", ""))
            {
                active::validate_shared_output(
                    lane,
                    cells,
                    &records,
                    &document["modules"]["top"],
                    options,
                )?;
                continue;
            }
            bail!("disabled special-route profile contains a complete physical lane");
        }
        if !marker_present && !legacy && complete {
            bail!("complete physical special-route lane lacks authenticated physical-top marker");
        }
    }
    Ok(())
}

/// Read, parse, and validate `path` once, returning that exact snapshot.
pub fn load_validated_routed_json(
    path: &Path,
    phase: &str,
    chipdb_root: &Path,
    options: &Options,
    devdb: Option<&str>,
) -> Result<ValidatedRoutedJson> {
    let raw = std::fs::read(path).map_err(|e| anyhow::anyhow!("cannot read routed design: {e}"))?;
    let document: Value = serde_json::from_slice(&raw)
        .map_err(|e| anyhow::anyhow!("cannot read routed design: {e}"))?;
    if !document.is_object() {
        bail!("routed design must be a JSON object");
    }
    validate_routed_snapshot(&raw, &document, phase, chipdb_root, options, devdb)?;
    let sha256 = crate::py::sha256_hex(&raw);
    Ok(ValidatedRoutedJson {
        raw,
        document,
        sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shared_lane_requires_package_owner_and_exclusive_route() {
        let db = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/chipdb");
        let catalog = load_catalog(&db).unwrap();
        let lane = &catalog.lanes[3];
        let mut route = format!("{};;1", lane.edges[0].0);
        for (src, dst) in &lane.edges {
            route.push_str(&format!(";{dst};{src}.{dst};1"));
        }
        let module = json!({
            "attributes": {
                (MODULE_SCHEMA): 1, (TOKEN_CLASS): CLASS, (TOKEN_VERSION): ROUTED_VERSION,
                (MODULE_DEVICE): DEVICE, (MODULE_PACKAGE): PACKAGE, (MODULE_PROFILE): PROFILE,
                (MODULE_ENABLED): "0", (TOKEN_DIGEST): catalog.digest,
            },
            "ports": {"q": {"direction":"output", "bits":[2]}},
            "cells": {
                "pad.q": {"type":"GENERIC_IOB", "attributes":{"NEXTPNR_BEL":"X0Y4_OPAD3"},
                    "connections":{"I":[3], "PAD":[]}, "port_directions":{"I":"input"}},
                "driver": {"type":"GENERIC_SLICE", "attributes":{"NEXTPNR_BEL":"X14Y11_SLICE7"},
                    "connections":{"F":[3]}, "port_directions":{"F":"output"}},
            },
            "netnames": {"out":{"bits":[3], "attributes":{"ROUTING":route}}},
        });
        let validate = |m: &Value, device: &str, pin: &str| {
            let doc = json!({"modules":{"top":m}});
            let opts = Options::from_vars([
                ("AGRV2K_DEVICE", device.to_owned()),
                ("AGRV2K_PHYSICAL_IO", "1".to_owned()),
                ("AGRV2K_PCF_JSON", json!({"q":pin}).to_string()),
            ]);
            validate_routed_snapshot(
                &serde_json::to_vec(&doc).unwrap(),
                &doc,
                "post-nextpnr",
                &db,
                &opts,
                None,
            )
        };
        validate(&module, "AGRV2KL64", "PIN_36").unwrap();
        validate(&module, "AGRV2KL100", "PIN_54").unwrap();
        assert!(validate(&module, "AGRV2KL64", "PIN_35").is_err());
        assert!(validate(&module, "AGRV2KL48", "PIN_28").is_err());
        for (key, value) in [
            (
                "/cells/driver/attributes/NEXTPNR_BEL",
                json!("X14Y11_SLICE6"),
            ),
            ("/cells/driver/port_directions/F", json!("input")),
            (
                "/netnames/out/attributes/ROUTING",
                json!(format!("{route};X0Y4_RMUX00;X4Y4_RMUX49.X0Y4_RMUX00;1")),
            ),
            (
                "/netnames/out/attributes/ROUTING",
                json!(format!("{route};X0Y4_RMUX00;;1")),
            ),
        ] {
            let mut bad = module.clone();
            *bad.pointer_mut(key).unwrap() = value;
            assert!(validate(&bad, "AGRV2KL64", "PIN_36").is_err(), "{key}");
        }
        let mut tapped = module.clone();
        tapped["cells"]["tap"] = json!({"type":"GENERIC_SLICE","connections":{"I":[3]}});
        assert!(validate(&tapped, "AGRV2KL100", "PIN_54").is_err());
    }
}
