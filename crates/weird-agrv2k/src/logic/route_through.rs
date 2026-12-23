//! Fail-closed emission of characterized identity route-through footprints (`route_through.py`).

use super::physmap::Site;
use super::pyval::{BitKey, attrs, cell_type, connections, list, obj, params, py_str};
use crate::canvas::Canvas;
use crate::data::Data;
use crate::options::Options;
use crate::ownership::Writer;
use anyhow::Result;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::LazyLock;

/// `RouteThroughPolicyError`.
#[derive(Debug, Clone)]
pub struct RouteThroughPolicyError(pub String);

impl std::fmt::Display for RouteThroughPolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RouteThroughPolicyError {}

type PolicyResult<T> = Result<T>;

fn policy(message: String) -> anyhow::Error {
    anyhow::Error::new(RouteThroughPolicyError(message))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footprint {
    pub edge: String,
    pub init: i64,
    pub byte: usize,
    pub value: i64,
    pub write_mask: i64,
    pub selector_mask: i64,
    pub sparse_policy: String,
}

pub type Footprints = IndexMap<Site, Vec<Footprint>>;

/// `(net name, bit set, ROUTING text)` per netname.
pub type RoutedNets = Vec<(String, HashSet<BitKey>, String)>;

fn int(text: Option<&str>, column: &str) -> Result<i64> {
    let text =
        text.ok_or_else(|| anyhow::anyhow!("route-through footprint row has no `{column}`"))?;
    crate::py::int(text)
}

/// `load_footprints(path)`.
pub fn load_footprints(data: &Data, path: &Path) -> Result<Footprints> {
    let table = data.table(path)?;
    let mut footprints: Footprints = IndexMap::new();
    let mut seen_bytes = HashSet::new();
    for row in table.rows() {
        let site = (
            int(row.get("x"), "x")?,
            int(row.get("y"), "y")?,
            int(row.get("z"), "z")?,
        );
        let byte = int(row.get("byte"), "byte")?;
        if !seen_bytes.insert(byte) {
            return Err(policy(format!(
                "route-through footprint byte {byte} is owned more than once"
            )));
        }
        for column in ["write_mask", "sparse_policy"] {
            if row.get(column).unwrap_or("").trim().is_empty() {
                let consequence = if column == "write_mask" {
                    "grant a full-byte write mask that disables both mask validators"
                } else {
                    "downgrade a fail-closed site to permissive"
                };
                return Err(policy(format!(
                    "route-through footprint row for X{}Y{} slice{} byte {} has no `{}`; defaulting it would {}",
                    site.0, site.1, site.2, byte, column, consequence
                )));
            }
        }
        footprints.entry(site).or_default().push(Footprint {
            edge: format!("{}.{}", row.req("source_wire")?, row.req("dest_wire")?),
            init: int(row.get("init"), "init")?,
            byte: byte as usize,
            value: int(row.get("value"), "value")?,
            write_mask: int(row.get("write_mask"), "write_mask")?,
            selector_mask: int(row.get("selector_mask"), "selector_mask")?,
            sparse_policy: row.req("sparse_policy")?.to_string(),
        });
    }
    for (site, entries) in &footprints {
        let (x, y, z) = *site;
        let edges: HashSet<&str> = entries.iter().map(|e| e.edge.as_str()).collect();
        if edges.len() != 1 {
            return Err(policy(format!(
                "route-through site X{x}Y{y} slice{z} has mixed final edges"
            )));
        }
        let inits: HashSet<i64> = entries.iter().map(|e| e.init).collect();
        if inits.len() != 1 {
            return Err(policy(format!(
                "route-through site X{x}Y{y} slice{z} has mixed logical INIT values"
            )));
        }
        let policies: HashSet<&str> = entries.iter().map(|e| e.sparse_policy.as_str()).collect();
        if policies.len() != 1
            || !policies
                .iter()
                .all(|p| *p == "allow" || *p == "fail_closed")
        {
            return Err(policy(format!(
                "route-through site X{x}Y{y} slice{z} has invalid sparse policy"
            )));
        }
        if entries.len() < 4 {
            return Err(policy(format!(
                "route-through site X{x}Y{y} slice{z} has an incomplete footprint"
            )));
        }
        for entry in entries {
            if entry.value & !entry.write_mask != 0 {
                return Err(policy(format!(
                    "route-through site X{x}Y{y} slice{z} writes value bits outside its mask"
                )));
            }
            if entry.selector_mask & !entry.write_mask != 0 {
                return Err(policy(format!(
                    "route-through site X{x}Y{y} slice{z} owns selector bits outside its mask"
                )));
            }
        }
    }
    Ok(footprints)
}

fn enabled_attribute(cell: &Value) -> PolicyResult<bool> {
    let Some(value) = attrs(cell).get("AGRV2K_ROUTE_THROUGH") else {
        return Ok(false);
    };
    super::pyval::int_base(&py_str(value), 2)
        .map(|v| v != 0)
        .ok_or_else(|| policy("AGRV2K_ROUTE_THROUGH must be a binary integer".into()))
}

static SLICE_BEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_(?:DUAL_)?SLICE(\d+)$").unwrap());

fn site_of(cell: &Value) -> PolicyResult<Site> {
    let bel = attrs(cell)
        .get("NEXTPNR_BEL")
        .and_then(Value::as_str)
        .unwrap_or("");
    let caps = SLICE_BEL
        .captures(bel)
        .ok_or_else(|| policy("route-through cell has no concrete logic-slice placement".into()))?;
    let n = |i: usize| caps[i].parse::<i64>().unwrap_or(i64::MAX);
    Ok((n(1), n(2), n(3)))
}

fn binary_param(cell: &Value, name: &str) -> PolicyResult<i128> {
    let text = params(cell)
        .get(name)
        .map(py_str)
        .unwrap_or_else(|| "0".into());
    super::pyval::int_base(&text, 2)
        .ok_or_else(|| anyhow::anyhow!("invalid literal for int() with base 2: '{text}'"))
}

/// `complete_footprint_for_cell(cell, routed_nets, footprints)`.
pub fn complete_footprint_for_cell(
    cell: &Value,
    routed_nets: &RoutedNets,
    footprints: &Footprints,
) -> PolicyResult<Vec<Footprint>> {
    let requested = enabled_attribute(cell)?;
    let site = site_of(cell)?;
    let footprint = footprints.get(&site).filter(|f| !f.is_empty());
    let (x, y, z) = site;
    if requested && footprint.is_none() {
        return Err(policy(format!(
            "no characterized complete route-through footprint for X{x}Y{y} slice{z}"
        )));
    }
    let init = binary_param(cell, "INIT")?;
    let ff_used = binary_param(cell, "FF_USED")?;
    let expected_init = footprint.map(|f| f[0].init as i128);
    if requested && (ff_used != 0 || Some(init) != expected_init) {
        return Err(policy(format!(
            "characterized route-through at X{x}Y{y} slice{z} requires combinational INIT=0x{:04X}",
            expected_init.unwrap_or(0)
        )));
    }
    let expected_edge = footprint.map(|f| f[0].edge.as_str());
    let input_bits: HashSet<BitKey> = super::pyval::list_of(connections(cell).get("I"))
        .iter()
        .map(BitKey::of)
        .collect();
    let matching = match expected_edge {
        Some(edge) if !edge.is_empty() => routed_nets
            .iter()
            .filter(|(_, bits, route)| !input_bits.is_disjoint(bits) && route.contains(edge))
            .count(),
        _ => 0,
    };
    let candidate = footprint.is_some_and(|f| {
        f[0].sparse_policy == "fail_closed" && ff_used == 0 && Some(init) == expected_init
    });
    if (requested || candidate) && matching == 0 {
        return Err(policy(format!(
            "route-through X{x}Y{y} slice{z} lacks characterized final edge {}; sparse identity emission is unsafe",
            expected_edge.unwrap_or("None")
        )));
    }
    if let Some(f) = footprint
        && matching > 0
        && ff_used == 0
        && Some(init) == expected_init
    {
        return Ok(f.clone());
    }
    Ok(Vec::new())
}

/// `[(name, set(bits), ROUTING)]` over the module's netnames.
pub fn routed_nets(module: &Value) -> RoutedNets {
    obj(module, "netnames")
        .iter()
        .map(|(name, net)| {
            let bits = list(net, "bits").iter().map(BitKey::of).collect();
            let route = attrs(net).get("ROUTING").map(py_str).unwrap_or_default();
            (name.clone(), bits, route)
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct RouteThroughState {
    pub writes: Vec<Footprint>,
}

/// `RouteThroughFeature.prepare(module, chipdb_root)`.
pub fn prepare(module: &Value, data: &Data, options: &Options) -> Result<RouteThroughState> {
    let mut footprints = load_footprints(data, &data.chipdb_path("route_through_footprints.csv"))?;
    let mut experimental = Footprints::new();
    if options.env("AGRV2K_BRAM_SITE_READ_PATHS").is_some() {
        experimental = load_footprints(
            data,
            &data.chipdb_path("bram_control_route_through_footprints.csv"),
        )?;
        let overlap: BTreeSet<Site> = footprints
            .keys()
            .filter(|s| experimental.contains_key(*s))
            .copied()
            .collect();
        if !overlap.is_empty() {
            let list = overlap
                .iter()
                .map(|(x, y, z)| format!("({x}, {y}, {z})"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(policy(format!(
                "experimental BRAM-control route-through sites overlap release sites: [{list}]"
            )));
        }
        for (site, entries) in &experimental {
            footprints.insert(*site, entries.clone());
        }
    }
    let nets = routed_nets(module);
    let mut writes = Vec::new();
    let mut explicit_sites = HashSet::new();
    for cell in obj(module, "cells").values() {
        if !matches!(
            cell_type(cell),
            Some("GENERIC_SLICE" | "AGRV2K_DUAL_LUT_CONST")
        ) {
            continue;
        }
        let complete = complete_footprint_for_cell(cell, &nets, &footprints)?;
        if !complete.is_empty() {
            explicit_sites.insert(site_of(cell)?);
            writes.extend(complete);
        }
    }
    for (site, footprint) in &experimental {
        if explicit_sites.contains(site) {
            continue;
        }
        let (x, y, z) = *site;
        let edge = &footprint[0].edge;
        let destination = edge.split_once('.').map(|(_, d)| d).unwrap_or("");
        let ingress = format!("{destination}.X{x}Y{y}_alta_slice{z:02}");
        let mut matches: Vec<&str> = nets
            .iter()
            .filter(|(_, _, route)| route.contains(edge.as_str()) && route.contains(&ingress))
            .map(|(name, _, _)| name.as_str())
            .collect();
        if matches.len() > 1 {
            matches.sort();
            let list = matches
                .iter()
                .map(|m| format!("'{m}'"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(policy(format!(
                "implicit route-through X{x}Y{y} slice{z} is used by multiple nets: [{list}]"
            )));
        }
        if !matches.is_empty() {
            writes.extend(footprint.iter().cloned());
        }
    }
    Ok(RouteThroughState { writes })
}

/// Returns the number of footprint writes.
pub fn emit_bitstream(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &RouteThroughState,
) -> Result<usize> {
    for entry in &state.writes {
        let mask = entry.write_mask as u8;
        let byte = entry.byte;
        canvas.image[byte] = (canvas.image[byte] & !mask) | (entry.value as u8 & mask);
        canvas.ownership.touch_feature(writer, byte, mask, "LUT")?;
        if entry.selector_mask != 0 {
            canvas
                .ownership
                .touch_feature(writer, byte, entry.selector_mask as u8, "PIP")?;
        }
    }
    Ok(state.writes.len())
}

pub fn writable_bits(state: &RouteThroughState) -> Vec<(usize, u8)> {
    let set: BTreeSet<(usize, u8)> = state
        .writes
        .iter()
        .map(|e| (e.byte, e.write_mask as u8))
        .collect();
    set.into_iter().collect()
}
