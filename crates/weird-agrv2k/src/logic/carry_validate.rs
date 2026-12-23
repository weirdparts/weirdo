//! Independent routed-netlist closure for dedicated carry resources (`carry_validate.py`).
//! Only the verdict is ported: bitgen uses the validator to refuse, never its result.

use super::pyval::{as_int, obj_of, py_str, repr_str};
use crate::options::Options;
use anyhow::Result;
use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

static BEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap());
static OMUX_WIRE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_OMUX(\d+)$").unwrap());
static IMUX_WIRE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_IMUX(\d+)$").unwrap());

const LEGACY_PARTIAL_TFF_MODULE_SHA256: &str =
    "8a633d51fd19dfa6df62d66349794fd2c962804f6e21948fd6907ed87c069786";

type Site = (i64, i64, i64);
type Edge = (String, String);

/// `CARRY_LOCAL_INPUT_PATH`.
pub fn carry_local_input_path() -> Vec<Site> {
    let mut path: Vec<Site> = (1..16).map(|z| (20, 12, z)).collect();
    path.extend((0..16).map(|z| (20, 11, z)));
    path.push((20, 10, 0));
    path
}

fn caps3(re: &Regex, text: &str) -> Option<(i64, i64, i64)> {
    let c = re.captures(text)?;
    let n = |i: usize| c[i].parse::<i64>().unwrap_or(i64::MAX);
    Some((n(1), n(2), n(3)))
}

/// `carry_a_qfb_site(source, destination)`.
pub fn carry_a_qfb_site(source: &str, destination: &str) -> Option<Site> {
    let (sx, sy, index) = caps3(&OMUX_WIRE, source)?;
    let (dx, dy, pin) = caps3(&IMUX_WIRE, destination)?;
    let site = (sx, sy, index.div_euclid(3));
    ((sx, sy) == (dx, dy)
        && index.rem_euclid(3) == 1
        && pin == 4 * site.2
        && carry_local_input_path().contains(&site))
    .then_some(site)
}

fn reject(reason: String) -> anyhow::Error {
    anyhow::anyhow!("carry route: {reason}")
}

fn integer_bit(value: Option<&Value>, what: &str) -> Result<i64> {
    match value {
        Some(Value::Array(items)) if items.len() == 1 && as_int(&items[0]).is_some() => {
            Ok(as_int(&items[0]).unwrap())
        }
        _ => Err(reject(format!(
            "{what} must be exactly one integer signal bit"
        ))),
    }
}

fn bits(value: Option<&Value>) -> Vec<i64> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(as_int).collect(),
        _ => Vec::new(),
    }
}

fn parameter(cell: &Value, name: &str) -> Option<i128> {
    let value = obj_of(cell.get("parameters")).get(name)?;
    if let Some(i) = as_int(value) {
        return Some(i as i128);
    }
    let text = value.as_str().filter(|s| !s.is_empty())?;
    if text.chars().all(|c| c == '0' || c == '1') {
        super::pyval::int_base(text, 2)
    } else {
        super::pyval::int_base(text, 0)
    }
}

fn placed_site(name: &str, cell: &Value) -> Result<Site> {
    let attrs = obj_of(cell.get("attributes"));
    let bel = attrs.get("NEXTPNR_BEL");
    if attrs.contains_key("BEL") && Some(&attrs["BEL"]) != bel {
        return Err(reject(format!(
            "cell {} has conflicting BEL/NEXTPNR_BEL placement",
            repr_str(name)
        )));
    }
    let text = bel.map(py_str).unwrap_or_else(|| "None".into());
    let Some((x, y, z)) = caps3(&BEL, &text) else {
        return Err(reject(format!(
            "cell {} lacks a valid placed slice NEXTPNR_BEL",
            repr_str(name)
        )));
    };
    if !(0..16).contains(&z) {
        return Err(reject(format!(
            "cell {} is placed at invalid slice index {}",
            repr_str(name),
            z
        )));
    }
    Ok((x, y, z))
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct Route {
    edges: BTreeSet<Edge>,
    roots: BTreeSet<String>,
}

fn parse_route(value: Option<&Value>, net_name: &str) -> Result<Option<Route>> {
    let Some(value) = value else { return Ok(None) };
    if value.is_null() {
        return Ok(None);
    }
    let Some(raw) = value.as_str() else {
        return Err(reject(format!(
            "net {} has a non-string ROUTING attribute",
            repr_str(net_name)
        )));
    };
    let text = raw.trim();
    if text.is_empty() {
        return Ok(Some(Route::default()));
    }
    let fields: Vec<&str> = text.split(';').collect();
    if !fields.len().is_multiple_of(3) {
        return Err(reject(format!(
            "net {} ROUTING is not wire/PIP/strength triples",
            repr_str(net_name)
        )));
    }
    let mut route = Route::default();
    let mut triples = HashSet::new();
    for chunk in fields.chunks(3) {
        let (wire, pip, strength) = (chunk[0], chunk[1], chunk[2]);
        if wire.is_empty() || wire != wire.trim() || pip != pip.trim() {
            return Err(reject(format!(
                "net {} ROUTING contains an empty or non-canonical token",
                repr_str(net_name)
            )));
        }
        if !matches!(strength, "0" | "1" | "2" | "3" | "4" | "5" | "6") {
            return Err(reject(format!(
                "net {} ROUTING has invalid strength {}",
                repr_str(net_name),
                repr_str(strength)
            )));
        }
        if !triples.insert((wire, pip)) {
            return Err(reject(format!(
                "net {} ROUTING duplicates a wire/PIP triple",
                repr_str(net_name)
            )));
        }
        if pip.is_empty() {
            if !route.roots.insert(wire.to_string()) {
                return Err(reject(format!(
                    "net {} ROUTING duplicates root {}",
                    repr_str(net_name),
                    wire
                )));
            }
            continue;
        }
        if pip.matches('.').count() != 1 {
            return Err(reject(format!(
                "net {} ROUTING has malformed PIP {}",
                repr_str(net_name),
                repr_str(pip)
            )));
        }
        let (src, dst) = pip.split_once('.').unwrap();
        if dst != wire {
            return Err(reject(format!(
                "net {} ROUTING PIP destination {} does not match wire {}",
                repr_str(net_name),
                dst,
                wire
            )));
        }
        if !route.edges.insert((src.to_string(), dst.to_string())) {
            return Err(reject(format!(
                "net {} ROUTING duplicates PIP {}",
                repr_str(net_name),
                pip
            )));
        }
    }
    Ok(Some(route))
}

fn protected_carry_wire(wire: &str) -> bool {
    wire.contains("_CARRYIN") || wire.contains("_CARRYOUT")
}

fn qfb_edge(src: &str, dst: &str) -> bool {
    let (Some((sx, sy, si)), Some((dx, dy, di))) = (caps3(&OMUX_WIRE, src), caps3(&IMUX_WIRE, dst))
    else {
        return false;
    };
    if (sx, sy) != (dx, dy) || si.rem_euclid(3) != 1 {
        return false;
    }
    let z = si.div_euclid(3);
    (0..16).contains(&z) && di == 4 * z + 1
}

fn route_uses_protected(route: &Option<Route>) -> bool {
    let Some(route) = route else { return false };
    route.edges.iter().any(|(s, d)| {
        protected_carry_wire(s)
            || protected_carry_wire(d)
            || qfb_edge(s, d)
            || carry_a_qfb_site(s, d).is_some()
    }) || route.roots.iter().any(|r| protected_carry_wire(r))
}

type Routes = IndexMap<i64, Option<Route>>;
type Aliases = IndexMap<i64, Vec<String>>;

fn routes_by_bit(module: &Map<String, Value>) -> Result<(Routes, Aliases)> {
    let mut routes: Routes = IndexMap::new();
    let mut aliases: Aliases = IndexMap::new();
    let netnames = match module.get("netnames") {
        Some(v) if !super::pyval::truthy(Some(v)) => return Ok((routes, aliases)),
        None => return Ok((routes, aliases)),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(reject("top module netnames is not a mapping".into())),
    };
    for (name, net) in netnames {
        if !net.is_object() {
            return Err(reject(format!(
                "netname {} is not an object",
                repr_str(name)
            )));
        }
        let attrs = obj_of(net.get("attributes"));
        let explicit = attrs.contains_key("ROUTING");
        let route = if explicit {
            parse_route(attrs.get("ROUTING"), name)?
        } else {
            None
        };
        let one_int = matches!(net.get("bits"), Some(Value::Array(b)) if b.len() == 1 && as_int(&b[0]).is_some());
        if route_uses_protected(&route) && !one_int {
            return Err(reject(format!(
                "net {} claims protected carry/Q-feedback resources but its ROUTING alias must contain exactly one integer signal bit",
                repr_str(name)
            )));
        }
        for bit in bits(net.get("bits")) {
            aliases.entry(bit).or_default().push(name.clone());
            match routes.get(&bit) {
                None => {
                    routes.insert(bit, route.clone());
                }
                Some(existing) if explicit && existing.is_some() && *existing != route => {
                    return Err(reject(format!(
                        "signal aliases for bit {} disagree about ROUTING ({})",
                        bit,
                        aliases[&bit].join(", ")
                    )));
                }
                Some(_) if explicit => {
                    routes.insert(bit, route.clone());
                }
                Some(_) => {}
            }
        }
    }
    Ok((routes, aliases))
}

type Endpoint = (String, String, String);

fn signal_ends(
    module: &Map<String, Value>,
) -> (HashMap<i64, Vec<Endpoint>>, HashMap<i64, Vec<Endpoint>>) {
    let mut drivers: HashMap<i64, Vec<Endpoint>> = HashMap::new();
    let mut users: HashMap<i64, Vec<Endpoint>> = HashMap::new();
    for (cell_name, cell) in obj_of(module.get("cells")) {
        let directions = obj_of(cell.get("port_directions"));
        for (port, value) in obj_of(cell.get("connections")) {
            let direction = directions.get(port).and_then(Value::as_str);
            for bit in bits(Some(value)) {
                let endpoint = ("cell".to_string(), cell_name.clone(), port.clone());
                if matches!(direction, Some("output" | "inout")) {
                    drivers.entry(bit).or_default().push(endpoint.clone());
                }
                if matches!(direction, Some("input" | "inout")) {
                    users.entry(bit).or_default().push(endpoint);
                }
            }
        }
    }
    for (port_name, port) in obj_of(module.get("ports")) {
        let direction = port.get("direction").and_then(Value::as_str);
        for bit in bits(port.get("bits")) {
            let endpoint = (
                "port".to_string(),
                port_name.clone(),
                direction.unwrap_or("").to_string(),
            );
            if matches!(direction, Some("input" | "inout")) {
                drivers.entry(bit).or_default().push(endpoint.clone());
            }
            if matches!(direction, Some("output" | "inout")) {
                users.entry(bit).or_default().push(endpoint);
            }
        }
    }
    (drivers, users)
}

fn live_integer_bits(module: &Map<String, Value>) -> HashSet<i64> {
    let mut named = HashSet::new();
    for net in obj_of(module.get("netnames")).values() {
        named.extend(bits(net.get("bits")));
    }
    for port in obj_of(module.get("ports")).values() {
        named.extend(bits(port.get("bits")));
    }
    let mut occurrences: HashMap<i64, usize> = HashMap::new();
    for cell in obj_of(module.get("cells")).values() {
        for value in obj_of(cell.get("connections")).values() {
            for bit in bits(Some(value)) {
                *occurrences.entry(bit).or_default() += 1;
            }
        }
    }
    named.extend(
        occurrences
            .into_iter()
            .filter(|&(_, c)| c > 1)
            .map(|(b, _)| b),
    );
    named
}

fn carry_edge(before: Site, after: Site) -> Edge {
    (
        format!("X{}Y{}_CARRYOUT{:02}", before.0, before.1, before.2),
        format!("X{}Y{}_CARRYIN{:02}", after.0, after.1, after.2),
    )
}

fn qfb_resources(site: Site) -> (String, Edge, Edge) {
    let (x, y, z) = site;
    let q_root = format!("X{x}Y{y}_OMUX{:02}", 3 * z + 2);
    let feedback = format!("X{x}Y{y}_OMUX{:02}", 3 * z + 1);
    let sink = format!("X{x}Y{y}_IMUX{:02}", 4 * z + 1);
    (q_root.clone(), (q_root, feedback.clone()), (feedback, sink))
}

fn profile_sites(count: usize, profile: &str) -> Vec<Site> {
    let mut sites: Vec<Site> = (0..16).map(|z| (0, 0, z)).collect();
    if profile == "legacy-25" {
        sites.extend((0..9).map(|z| (0, -1, z)));
    } else {
        sites.extend((0..16).map(|z| (0, -1, z)));
        sites.push((0, -2, 0));
    }
    sites.truncate(count);
    sites
}

struct CarryCell<'a> {
    name: String,
    cell: &'a Value,
    site: Site,
    cin: Option<i64>,
    cout: i64,
    ff_used: i128,
}

fn validate_physical_profiles(
    chains: &[Vec<&CarryCell>],
    wide_sites: &HashSet<(i64, i64)>,
    wide_cap: usize,
    options: &Options,
) -> Result<String> {
    if chains.len() == 1 {
        let exact: Vec<Site> = chains[0].iter().map(|c| c.site).collect();
        if exact == [(10, 4, 14), (10, 4, 15), (10, 3, 0)] {
            return Ok("retained-seam-x10y4-down".into());
        }
        if exact == [(15, 2, 14), (15, 2, 15), (15, 1, 0)] {
            return Ok("retained-seam-x15y2-down".into());
        }
    }
    let total: usize = chains.iter().map(Vec::len).sum();
    let segments = options.env("AGRV2K_CARRY_SEGMENTS") == Some("1");
    if total <= wide_cap || (segments && chains.iter().all(|c| c.len() <= wide_cap)) {
        for chain in chains {
            let sites: Vec<Site> = chain.iter().map(|c| c.site).collect();
            let root = sites[0];
            if sites.iter().any(|s| (s.0, s.1) != (root.0, root.1)) {
                return Err(reject("short carry chain crosses a tile boundary".into()));
            }
            let expected: Vec<i64> = (root.2..root.2 + sites.len() as i64).collect();
            if root.2 + sites.len() as i64 > 16
                || sites.iter().map(|s| s.2).collect::<Vec<_>>() != expected
            {
                return Err(reject(
                    "short carry chain is not consecutive in increasing slice order".into(),
                ));
            }
            if sites.len() > 9 && !wide_sites.contains(&(root.0, root.1)) {
                return Err(reject(format!(
                    "wide native carry chain of {} sites at X{}Y{} is not a silicon-witnessed site (chipdb/carry_qualified_sites.csv)",
                    sites.len(),
                    root.0,
                    root.1
                )));
            }
        }
        return Ok("short-same-tile".into());
    }
    if chains.len() != 1 {
        return Err(reject(format!(
            "more than {wide_cap} seeded sites requires one retained legacy chain"
        )));
    }
    let count = chains[0].len();
    let profile = if count <= 25 {
        "legacy-25"
    } else if count <= 33 {
        "x20-downward-33"
    } else {
        return Err(reject(
            "carry chain exceeds the retained 33-site profile".into(),
        ));
    };
    let root = chains[0][0].site;
    let retained_counter24 = count == 25 && root == (10, 4, 0);
    if root != (20, 12, 0) && !retained_counter24 {
        return Err(reject(
            "long carry requires the X20Y12 downward footprint or the exact retained X10Y4 25-site footprint; rebuild legacy 33-site designs"
                .into(),
        ));
    }
    let relative: Vec<Site> = chains[0]
        .iter()
        .map(|c| (c.site.0 - root.0, c.site.1 - root.1, c.site.2))
        .collect();
    if relative != profile_sites(count, profile) {
        return Err(reject(format!(
            "carry chain does not match the exact retained {profile} profile"
        )));
    }
    Ok(profile.into())
}

fn slice_qfb_claims(
    module: &Map<String, Value>,
    routes: &Routes,
) -> Result<(IndexMap<Edge, i64>, HashSet<String>)> {
    let mut claims: IndexMap<Edge, i64> = IndexMap::new();
    let mut owners = HashSet::new();
    let (drivers, _) = signal_ends(module);
    for (name, cell) in obj_of(module.get("cells")) {
        if !cell.is_object() || cell.get("type").and_then(Value::as_str) != Some("GENERIC_SLICE") {
            continue;
        }
        let conns = obj_of(cell.get("connections"));
        let q_bits = bits(conns.get("Q"));
        let Some(Value::Array(inputs)) = conns.get("I") else {
            continue;
        };
        if q_bits.len() != 1 || inputs.len() < 2 {
            continue;
        }
        let q_bit = q_bits[0];
        if as_int(&inputs[1]) != Some(q_bit) {
            continue;
        }
        let Some(Some(route)) = routes.get(&q_bit) else {
            continue;
        };
        let routed_qfb: Vec<&Edge> = route.edges.iter().filter(|(s, d)| qfb_edge(s, d)).collect();
        if routed_qfb.is_empty() {
            continue;
        }
        if parameter(cell, "FF_USED") != Some(1) {
            return Err(reject(format!(
                "slice {} uses local Q-feedback without FF_USED",
                repr_str(name)
            )));
        }
        let directions = obj_of(cell.get("port_directions"));
        let expected = ("cell".to_string(), name.clone(), "Q".to_string());
        let found = drivers.get(&q_bit).cloned().unwrap_or_default();
        if directions.get("Q").and_then(Value::as_str) != Some("output")
            || directions.get("I").and_then(Value::as_str) != Some("input")
            || found.iter().filter(|d| **d == expected).count() != 1
            || found.iter().any(|d| *d != expected)
        {
            return Err(reject(format!(
                "slice {} local Q-feedback lacks one exact Q driver",
                repr_str(name)
            )));
        }
        let site = placed_site(name, cell)?;
        let (q_root, bridge, qfb) = qfb_resources(site);
        if routed_qfb != [&qfb] || !route.roots.contains(&q_root) || !route.edges.contains(&bridge)
        {
            return Err(reject(format!(
                "slice Q-feedback net bit {q_bit} lacks its exact root/bridge/SLICE_QFB path"
            )));
        }
        if claims.get(&qfb).is_some_and(|&b| b != q_bit) {
            return Err(reject(
                "two slice feedback nets claim one SLICE_QFB PIP".into(),
            ));
        }
        claims.insert(qfb, q_bit);
        owners.insert(name.clone());
    }
    Ok((claims, owners))
}

fn module_sha256(module: &Value) -> String {
    let mut text = String::new();
    super::pyval::json_dumps_sorted(module, &mut text);
    crate::py::sha256_hex(text.as_bytes())
}

fn alias_name(aliases: &Aliases, bit: i64) -> String {
    aliases
        .get(&bit)
        .map(|a| a.join(", "))
        .unwrap_or_else(|| format!("bit {bit}"))
}

/// `validate_routed_carry(module, wide_sites, wide_cap)`: refuse a malformed carry composition.
pub fn validate_routed_carry(
    module_value: &Value,
    wide_sites: &HashSet<(i64, i64)>,
    wide_cap: usize,
    options: &Options,
) -> Result<()> {
    let Some(module) = module_value.as_object() else {
        return Err(reject("top module is not an object".into()));
    };
    if module_sha256(module_value) == LEGACY_PARTIAL_TFF_MODULE_SHA256 {
        return Ok(());
    }
    let empty = Map::new();
    let cells = match module.get("cells") {
        None => &empty,
        Some(v) if !super::pyval::truthy(Some(v)) => &empty,
        Some(Value::Object(o)) => o,
        Some(_) => return Err(reject("top module cells is not a mapping".into())),
    };
    let mut raw_carry: IndexMap<String, CarryCell> = IndexMap::new();
    let mut default_high_cells: IndexSet<String> = IndexSet::new();
    let mut default_high_wires: HashSet<String> = HashSet::new();
    let mut occupied: HashMap<String, String> = HashMap::new();
    let live_bits = live_integer_bits(module);
    for (name, cell) in cells {
        if !cell.is_object() {
            return Err(reject(format!("cell {} is not an object", repr_str(name))));
        }
        let conns = obj_of(cell.get("connections"));
        let attrs = obj_of(cell.get("attributes"));
        let has_cin = conns.contains_key("CIN");
        let has_cout = conns.contains_key("COUT");
        let d_default = attrs.get("AGRV2K_CARRY_D_DEFAULT_HIGH");
        let a_feedback = attrs.get("AGRV2K_CARRY_A_Q_FEEDBACK");
        if let Some(a) = a_feedback
            && (a.as_str() != Some("LOCAL_PRESENTATION_V1") || !has_cin || !has_cout)
        {
            return Err(reject(format!(
                "cell {} has malformed carry A feedback",
                repr_str(name)
            )));
        }
        if let Some(d) = d_default
            && (d.as_str() != Some("IMUX_UNSELECTED_HIGH_V1") || !has_cin || !has_cout)
        {
            return Err(reject(format!(
                "cell {} has malformed carry D default",
                repr_str(name)
            )));
        }
        if !(has_cin || has_cout) {
            continue;
        }
        if cell.get("type").and_then(Value::as_str) != Some("GENERIC_SLICE") {
            return Err(reject(format!(
                "cell {} carries CIN/COUT but is not GENERIC_SLICE",
                repr_str(name)
            )));
        }
        if !has_cout {
            return Err(reject(format!(
                "cell {} has CIN without COUT",
                repr_str(name)
            )));
        }
        let directions = obj_of(cell.get("port_directions"));
        if directions.get("COUT").and_then(Value::as_str) != Some("output") {
            return Err(reject(format!(
                "cell {} COUT is not declared output",
                repr_str(name)
            )));
        }
        if has_cin && directions.get("CIN").and_then(Value::as_str) != Some("input") {
            return Err(reject(format!(
                "cell {} CIN is not declared input",
                repr_str(name)
            )));
        }
        let cout = integer_bit(conns.get("COUT"), &format!("cell {} COUT", repr_str(name)))?;
        let cin = if has_cin {
            Some(integer_bit(
                conns.get("CIN"),
                &format!("cell {} CIN", repr_str(name)),
            )?)
        } else {
            None
        };
        let site = placed_site(name, cell)?;
        let bel = format!("X{}Y{}_SLICE{}", site.0, site.1, site.2);
        if let Some(other) = occupied.get(&bel) {
            return Err(reject(format!(
                "carry cells {} and {} duplicate site {}",
                repr_str(other),
                repr_str(name),
                bel
            )));
        }
        occupied.insert(bel, name.clone());
        let k = parameter(cell, "K");
        let ff_used = parameter(cell, "FF_USED");
        let init = parameter(cell, "INIT");
        let (Some(4), Some(ff_used @ (0 | 1)), Some(init)) = (k, ff_used, init) else {
            return Err(reject(format!(
                "cell {} has malformed K/FF_USED/INIT carry parameters",
                repr_str(name)
            )));
        };
        let mode = attrs.get("AGRV2K_REGISTER_INPUT_MODE");
        let expected_mode = if has_cin && ff_used != 0 {
            "CARRY_SUM_TO_FF"
        } else {
            "NONE"
        };
        if let Some(mode) = mode
            && py_str(mode) != expected_mode
        {
            return Err(reject(format!(
                "cell {} has carry/register mode {}, expected {}",
                repr_str(name),
                super::pyval::py_repr(mode),
                expected_mode
            )));
        }
        if !has_cin {
            if ff_used != 0 || !matches!(init, 0x0000 | 0x00AA | 0x00FF) {
                return Err(reject(format!(
                    "seed cell {} has malformed folded/dynamic seed shape",
                    repr_str(name)
                )));
            }
            if ["Q", "F", "CLK"]
                .iter()
                .any(|p| !bits(conns.get(*p)).is_empty())
            {
                return Err(reject(format!(
                    "seed cell {} has active Q/F/CLK state",
                    repr_str(name)
                )));
            }
            let inputs = match conns.get("I") {
                Some(Value::Array(items)) if items.len() == 4 => items,
                _ => {
                    return Err(reject(format!(
                        "seed cell {} requires exactly four serialized I pins",
                        repr_str(name)
                    )));
                }
            };
            let live_inputs: Vec<usize> = inputs
                .iter()
                .enumerate()
                .filter(|(_, b)| as_int(b).is_some_and(|v| live_bits.contains(&v)))
                .map(|(i, _)| i)
                .collect();
            let expected: Vec<usize> = if init == 0x00AA { vec![0] } else { vec![] };
            if live_inputs != expected {
                return Err(reject(format!(
                    "seed cell {} does not match its folded/dynamic I[0] role",
                    repr_str(name)
                )));
            }
        } else {
            let inputs = match conns.get("I") {
                Some(Value::Array(items)) if items.len() == 4 => items,
                _ => {
                    return Err(reject(format!(
                        "carry member {} requires exactly four serialized I pins",
                        repr_str(name)
                    )));
                }
            };
            let Some(d_source) = as_int(&inputs[3]) else {
                return Err(reject(format!(
                    "carry member {} lacks its ordinary I[3] D source",
                    repr_str(name)
                )));
            };
            if d_default.is_some() {
                if live_bits.contains(&d_source) || ff_used != 1 {
                    return Err(reject(
                        "carry D default requires an undriven registered member".into(),
                    ));
                }
                default_high_cells.insert(name.clone());
                default_high_wires.insert(format!(
                    "X{}Y{}_IMUX{:02}",
                    site.0,
                    site.1,
                    4 * site.2 + 3
                ));
            }
            if ff_used != 0 {
                integer_bit(
                    conns.get("Q"),
                    &format!("registered carry cell {} Q", repr_str(name)),
                )?;
                integer_bit(
                    conns.get("CLK"),
                    &format!("registered carry cell {} CLK", repr_str(name)),
                )?;
                if !bits(conns.get("F")).is_empty() {
                    return Err(reject(format!(
                        "registered carry cell {} has an active F output",
                        repr_str(name)
                    )));
                }
            } else {
                if !bits(conns.get("Q")).is_empty() || !bits(conns.get("CLK")).is_empty() {
                    return Err(reject(format!(
                        "combinational carry cell {} has active Q/CLK state",
                        repr_str(name)
                    )));
                }
                integer_bit(
                    conns.get("F"),
                    &format!("combinational carry cell {} F", repr_str(name)),
                )?;
            }
        }
        raw_carry.insert(
            name.clone(),
            CarryCell {
                name: name.clone(),
                cell,
                site,
                cin,
                cout,
                ff_used,
            },
        );
    }

    if raw_carry.is_empty() {
        let (routes, _) = routes_by_bit(module)?;
        let (expected_qfb, _) = slice_qfb_claims(module, &routes)?;
        for (bit, route) in &routes {
            let Some(route) = route else { continue };
            for (s, d) in &route.edges {
                if protected_carry_wire(s) || protected_carry_wire(d) {
                    return Err(reject(format!(
                        "bit {bit} makes foreign use of carry PIP {s} -> {d}"
                    )));
                }
                if qfb_edge(s, d) && expected_qfb.get(&(s.clone(), d.clone())) != Some(bit) {
                    return Err(reject(format!(
                        "bit {bit} makes foreign use of SLICE_QFB PIP {s} -> {d}"
                    )));
                }
                if carry_a_qfb_site(s, d).is_some() {
                    return Err(reject(format!(
                        "bit {bit} makes foreign use of CARRY_QFB_A PIP {s} -> {d}"
                    )));
                }
            }
            for root in &route.roots {
                if protected_carry_wire(root) {
                    return Err(reject(format!(
                        "bit {bit} makes foreign root use of protected carry wire {root}"
                    )));
                }
            }
        }
        return Ok(());
    }

    for (name, cell) in cells {
        if raw_carry.contains_key(name) {
            continue;
        }
        let attrs = obj_of(cell.get("attributes"));
        for key in ["BEL", "NEXTPNR_BEL"] {
            if let Some(bel) = attrs.get(key).and_then(Value::as_str)
                && occupied.contains_key(bel)
            {
                return Err(reject(format!(
                    "foreign cell {} also occupies carry site {}",
                    repr_str(name),
                    bel
                )));
            }
        }
    }

    let (drivers, users) = signal_ends(module);
    let none: Vec<Endpoint> = Vec::new();
    let mut successors: IndexMap<String, Vec<String>> =
        raw_carry.keys().map(|n| (n.clone(), Vec::new())).collect();
    for (name, item) in &raw_carry {
        let expected = ("cell".to_string(), name.clone(), "COUT".to_string());
        let found = drivers.get(&item.cout).unwrap_or(&none);
        if found.iter().filter(|d| **d == expected).count() != 1 {
            return Err(reject(format!(
                "cell {} is not the unique declared driver of its COUT bit",
                repr_str(name)
            )));
        }
        if found.iter().any(|d| *d != expected) {
            return Err(reject(format!(
                "cell {} COUT bit has multiple output drivers",
                repr_str(name)
            )));
        }
        let Some(cin) = item.cin else { continue };
        let carry_drivers: Vec<&CarryCell> = raw_carry.values().filter(|o| o.cout == cin).collect();
        if carry_drivers.len() != 1 {
            return Err(reject(format!(
                "carry member {} CIN lacks one direct carry COUT driver",
                repr_str(name)
            )));
        }
        let before = carry_drivers[0];
        if before.name == *name {
            return Err(reject(format!(
                "carry member {} drives its own CIN",
                repr_str(name)
            )));
        }
        successors[&before.name].push(name.clone());
    }
    let mut seeds = Vec::new();
    for (name, item) in &raw_carry {
        let next = &successors[name];
        if next.len() > 1 {
            return Err(reject(format!(
                "carry COUT from cell {} branches to multiple CIN users",
                repr_str(name)
            )));
        }
        let successor = next
            .first()
            .map(|n| ("cell".to_string(), n.clone(), "CIN".to_string()));
        let external = users
            .get(&item.cout)
            .unwrap_or(&none)
            .iter()
            .any(|e| Some(e) != successor.as_ref());
        if !next.is_empty() && external {
            return Err(reject(format!(
                "interior carry COUT from cell {} has ordinary fanout",
                repr_str(name)
            )));
        }
        if next.is_empty() && external {
            return Err(reject(format!(
                "terminal carry COUT from cell {} has ordinary fanout; a CIN-to-F export slice is required",
                repr_str(name)
            )));
        }
        if item.cin.is_none() {
            if next.is_empty() {
                return Err(reject(format!(
                    "carry seed {} does not drive a first member",
                    repr_str(name)
                )));
            }
            seeds.push(name.clone());
        }
    }
    let mut chains: Vec<Vec<&CarryCell>> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for seed in &seeds {
        let mut chain = Vec::new();
        let mut current = Some(seed.clone());
        while let Some(name) = current {
            if !seen.insert(name.clone()) {
                return Err(reject(format!(
                    "carry graph merges or cycles at cell {}",
                    repr_str(&name)
                )));
            }
            chain.push(&raw_carry[&name]);
            current = successors[&name].first().cloned();
        }
        chains.push(chain);
    }
    if chains.is_empty() {
        return Err(reject("dedicated carry graph contains no seed".into()));
    }
    if seen.len() != raw_carry.len() {
        return Err(reject(
            "dedicated carry graph has untraced members (cycle, merge, or missing seed)".into(),
        ));
    }

    let members: IndexSet<String> = raw_carry
        .values()
        .filter(|i| i.cin.is_some())
        .map(|i| i.name.clone())
        .collect();
    let d_bits: BTreeSet<i64> = raw_carry
        .values()
        .filter(|i| i.cin.is_some())
        .map(|i| as_int(&i.cell["connections"]["I"][3]).unwrap())
        .collect();
    if !default_high_cells.is_empty() {
        let a: BTreeSet<&String> = default_high_cells.iter().collect();
        let b: BTreeSet<&String> = members.iter().collect();
        if a != b {
            return Err(reject("mixed ordinary and carry D sources".into()));
        }
    } else {
        if d_bits.len() != 1 {
            return Err(reject(
                "carry members do not share exactly one ordinary I[3] D source".into(),
            ));
        }
        let d_bit = *d_bits.iter().next().unwrap();
        let d_drivers = drivers.get(&d_bit).unwrap_or(&none);
        if d_drivers.len() != 1 || d_drivers[0].0 != "cell" {
            return Err(reject(
                "carry I[3] D source lacks one ordinary cell driver".into(),
            ));
        }
        let (_, d_name, d_port) = &d_drivers[0];
        let empty_cell = Value::Object(Map::new());
        let d_cell = cells.get(d_name).unwrap_or(&empty_cell);
        let d_conns = obj_of(d_cell.get("connections"));
        if raw_carry.contains_key(d_name)
            || d_cell.get("type").and_then(Value::as_str) != Some("GENERIC_SLICE")
            || d_port != "F"
            || d_conns.contains_key("CIN")
            || d_conns.contains_key("COUT")
        {
            return Err(reject(
                "carry I[3] D source is not one ordinary GENERIC_SLICE.F".into(),
            ));
        }
        if parameter(d_cell, "K") != Some(4)
            || parameter(d_cell, "FF_USED") != Some(0)
            || parameter(d_cell, "INIT") != Some(0xFFFF)
            || bits(d_conns.get("F")) != [d_bit]
        {
            return Err(reject(
                "carry I[3] D source is not the exact ordinary VCC shape".into(),
            ));
        }
    }
    for seed in &seeds {
        let seed_cell = &raw_carry[seed];
        if parameter(seed_cell.cell, "INIT") != Some(0x00AA) {
            continue;
        }
        let input = as_int(&seed_cell.cell["connections"]["I"][0]);
        let input_drivers = input.and_then(|b| drivers.get(&b)).unwrap_or(&none);
        if input_drivers.len() != 1
            || input_drivers[0] == ("cell".to_string(), seed.clone(), "COUT".to_string())
        {
            return Err(reject(format!(
                "dynamic carry seed {} lacks one external I[0] driver",
                repr_str(seed)
            )));
        }
    }
    let profile = validate_physical_profiles(
        &chains,
        wide_sites,
        if default_high_cells.is_empty() {
            wide_cap
        } else {
            9
        },
        options,
    )?;
    if !default_high_cells.is_empty() {
        let path = carry_local_input_path();
        let chain = &chains[0];
        let tail: Vec<Site> = chain[1..].iter().map(|i| i.site).collect();
        if chains.len() != 1
            || !(10..=33).contains(&chain.len())
            || chain[0].site != (20, 12, 0)
            || tail != path[..(chain.len() - 1).min(path.len())]
        {
            return Err(reject(
                "carry local inputs require a fixed X20 downward 10-33-site prefix".into(),
            ));
        }
        let clocks: HashSet<String> = chain[1..]
            .iter()
            .map(|i| {
                i.cell["connections"]
                    .get("CLK")
                    .map(|v| v.to_string())
                    .unwrap_or_default()
            })
            .collect();
        if clocks.len() != 1 {
            return Err(reject("carry local inputs require one shared clock".into()));
        }
    }
    let (routes, aliases) = routes_by_bit(module)?;
    for route in routes.values().flatten() {
        if route.roots.iter().any(|r| default_high_wires.contains(r))
            || route
                .edges
                .iter()
                .any(|(s, d)| default_high_wires.contains(s) || default_high_wires.contains(d))
        {
            return Err(reject(
                "a route drives an unselected-high carry D selector".into(),
            ));
        }
    }
    let mut expected_carry: IndexMap<Edge, i64> = IndexMap::new();
    let (expected_qfb, slice_qfb_owners) = slice_qfb_claims(module, &routes)?;
    let mut expected_a_qfb: IndexMap<Edge, i64> = IndexMap::new();
    for chain in &chains {
        for pair in chain.windows(2) {
            let (before, after) = (pair[0], pair[1]);
            let edge = carry_edge(before.site, after.site);
            if expected_carry.contains_key(&edge) {
                return Err(reject(format!(
                    "two logical links claim protected carry PIP {} -> {}",
                    edge.0, edge.1
                )));
            }
            expected_carry.insert(edge.clone(), before.cout);
            let route_name = alias_name(&aliases, before.cout);
            let Some(Some(route)) = routes.get(&before.cout) else {
                return Err(reject(format!(
                    "internal carry net {route_name} has no ROUTING attribute"
                )));
            };
            if route.edges != BTreeSet::from([edge.clone()])
                || route.roots != BTreeSet::from([edge.0.clone()])
            {
                return Err(reject(format!(
                    "internal carry net {route_name} does not contain its exact one-edge route"
                )));
            }
        }
        for item in &chain[1..] {
            let conns = obj_of(item.cell.get("connections"));
            let q_bits = bits(conns.get("Q"));
            let inputs = super::pyval::list_of(conns.get("I"));
            let own: Vec<usize> = if q_bits.len() == 1 {
                inputs
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| as_int(b) == Some(q_bits[0]))
                    .map(|(i, _)| i)
                    .collect()
            } else {
                Vec::new()
            };
            if default_high_cells.contains(&item.name) && own != [0] && own != [1] {
                return Err(reject(
                    "carry local inputs require exactly one own-Q arithmetic operand".into(),
                ));
            }
            let a_feedback = obj_of(item.cell.get("attributes")).get("AGRV2K_CARRY_A_Q_FEEDBACK");
            if a_feedback.is_some() {
                if own != [0] || item.ff_used == 0 || !default_high_cells.contains(&item.name) {
                    return Err(reject(
                        "carry A feedback requires registered own Q on I[0] only in the local-input profile".into(),
                    ));
                }
                let (q_root, bridge, _) = qfb_resources(item.site);
                let sink = format!(
                    "X{}Y{}_IMUX{:02}",
                    item.site.0,
                    item.site.1,
                    4 * item.site.2
                );
                let edge = (bridge.1.clone(), sink);
                let directions = obj_of(item.cell.get("port_directions"));
                let expected = vec![("cell".to_string(), item.name.clone(), "Q".to_string())];
                if directions.get("Q").and_then(Value::as_str) != Some("output")
                    || directions.get("I").and_then(Value::as_str) != Some("input")
                    || drivers.get(&q_bits[0]) != Some(&expected)
                {
                    return Err(reject("carry A feedback lacks one exact Q driver".into()));
                }
                let ok = matches!(routes.get(&q_bits[0]), Some(Some(r))
                    if r.roots.contains(&q_root) && r.edges.contains(&bridge) && r.edges.contains(&edge));
                if !ok {
                    return Err(reject(
                        "carry A feedback lacks its exact local presentation path".into(),
                    ));
                }
                expected_a_qfb.insert(edge, q_bits[0]);
                continue;
            }
            if !own.is_empty() && own != [1] {
                return Err(reject(format!(
                    "carry cell {} uses own Q outside the typed B/I[1] feedback",
                    repr_str(&item.name)
                )));
            }
            if own.is_empty() {
                continue;
            }
            if item.ff_used == 0 {
                return Err(reject(format!(
                    "unregistered carry cell {} claims own-Q feedback",
                    repr_str(&item.name)
                )));
            }
            let q_bit = q_bits[0];
            let route_name = alias_name(&aliases, q_bit);
            if !matches!(routes.get(&q_bit), Some(Some(_))) {
                return Err(reject(format!(
                    "carry Q-feedback net {route_name} has no ROUTING attribute"
                )));
            }
            if (profile == "short-same-tile" || default_high_cells.contains(&item.name))
                && !slice_qfb_owners.contains(&item.name)
            {
                return Err(reject(format!(
                    "carry Q-feedback net {route_name} lacks its exact root/bridge/SLICE_QFB path"
                )));
            }
        }
    }
    let mut claimed: HashMap<Edge, i64> = HashMap::new();
    for (bit, route) in &routes {
        let Some(route) = route else { continue };
        for edge in &route.edges {
            let (s, d) = edge;
            if carry_a_qfb_site(s, d).is_some() {
                if expected_a_qfb.get(edge) != Some(bit) {
                    return Err(reject(format!(
                        "bit {bit} makes foreign use of CARRY_QFB_A PIP {s} -> {d}"
                    )));
                }
                if claimed.get(edge).is_some_and(|b| b != bit) {
                    return Err(reject(
                        "protected CARRY_QFB_A PIP has multiple routed owners".into(),
                    ));
                }
                claimed.insert(edge.clone(), *bit);
            }
            if protected_carry_wire(s) || protected_carry_wire(d) {
                if expected_carry.get(edge) != Some(bit) {
                    return Err(reject(format!(
                        "bit {bit} makes foreign use of carry PIP {s} -> {d}"
                    )));
                }
                if claimed.get(edge).is_some_and(|b| b != bit) {
                    return Err(reject(
                        "protected carry PIP has multiple routed owners".into(),
                    ));
                }
                claimed.insert(edge.clone(), *bit);
            }
            if qfb_edge(s, d) {
                if expected_qfb.get(edge) != Some(bit) {
                    return Err(reject(format!(
                        "bit {bit} makes foreign use of SLICE_QFB PIP {s} -> {d}"
                    )));
                }
                if claimed.get(edge).is_some_and(|b| b != bit) {
                    return Err(reject(
                        "protected SLICE_QFB PIP has multiple routed owners".into(),
                    ));
                }
                claimed.insert(edge.clone(), *bit);
            }
        }
        for root in &route.roots {
            if !protected_carry_wire(root) {
                continue;
            }
            let owned = expected_carry
                .iter()
                .any(|(e, owner)| owner == bit && e.0 == *root);
            if !owned {
                return Err(reject(format!(
                    "bit {bit} makes foreign root use of protected carry wire {root}"
                )));
            }
        }
    }
    Ok(())
}
