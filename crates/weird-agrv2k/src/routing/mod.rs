//! General data-routing selector loading, resolution and emission (`features/routing.py`,
//! `routing_selectors.py`, `routing_admission.py`, `sel_byteexact.py`, `mesh_template.py`,
//! `crossbar_outputs.py`, `chipdb_schema.py`).

pub mod agdb;
mod inflate;
pub mod mesh;
pub mod prepare;
pub mod selectors;

use crate::canvas::Canvas;
use crate::cells::Bit;
use crate::data::Data;
use crate::options::Options;
use crate::ownership::Writer;
use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use selectors::{CleanEdges, Relative};
use serde_json::Value;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

pub use prepare::prepare;

/// A parsed wire `(x, y, family, index)` (`physical_io.parse_wire`).
pub type Wire = (i64, i64, String, i64);
/// `source + destination`.
pub type Edge = (Wire, Wire);
/// `(sx, sy, si, dx, dy, di)` of a perimeter pad-input hop.
pub type PadKey = (i64, i64, i64, i64, i64, i64);
/// `(cfg, selections, set_bits, clear_bits)`.
pub type PadInput = (String, Vec<i64>, Vec<Bit>, Vec<Bit>);
/// One `physical_io_state.pad_input_used` entry: `(pad_key, set_bits, clear_bits)`.
pub type PadInputUse = (PadKey, Vec<Bit>, Vec<Bit>);
/// `(df, dx, dy, di, sx, sy, sf, si)`.
pub type VendorKey = (String, i64, i64, i64, i64, i64, String, i64);
/// `(dx, dy, di, sx, sy, sf, si)`.
pub type PadfeedKey = (i64, i64, i64, i64, i64, String, i64);
/// `(cx, cy, cfg, selections, clear_scope)`.
pub type PhysicalOe = (i64, i64, String, Vec<i64>, String);
/// `(edge_x, edge_y, edge_family, edge_index, src_x, src_y, src_family, src_index)`.
pub type ExitKey = (i64, i64, String, i64, i64, i64, String, i64);
/// `(table, cfg, clear_selections, set_selections)`.
pub type ExactPip = (String, String, Vec<i64>, Vec<i64>);

/// `physical_io_state` fields the routing resolver reads.
#[derive(Default, Clone)]
pub struct PhysicalIoInputs {
    /// Routed pip names `SRC.DST` (a Python set; resolved here in sorted order).
    pub pips: BTreeSet<String>,
    pub pad_input_edge: HashMap<PadKey, PadInput>,
    pub physical_fixed_pip: HashSet<Edge>,
    pub physical_oe_pip: HashMap<Edge, PhysicalOe>,
    /// `io_emit.CELLS`: `(x, y, cfg) -> {selection: bit}` in insertion order.
    pub io_cells: HashMap<(i64, i64, String), IndexMap<i64, Bit>>,
    pub vendor_exact: HashMap<VendorKey, Vec<Bit>>,
    pub padfeed_unowned: HashSet<PadfeedKey>,
    pub padfeed_exact: HashMap<PadfeedKey, Vec<Bit>>,
    pub io_pad_hops: HashSet<(i64, i64, i64)>,
}

/// `McuRoutingMetadata`.
#[derive(Default, Clone)]
pub struct McuMetadata {
    pub exact_pips: HashMap<Edge, ExactPip>,
    pub exit_pairs: HashMap<ExitKey, Vec<i64>>,
}

/// q32_pads tables the router reads when `AGRV2K_DEVICE=AGRV2KQ32`.
#[derive(Default, Clone)]
pub struct Q32Inputs {
    /// `q32_pads.FIXED_HOPS` as `(source wire, destination wire)`.
    pub fixed_hops: Vec<(String, String)>,
    /// `q32_pads.mcu_entry_hops()`: `(dx, dy, di, sx, sy, si) -> (cfg, selections)`.
    pub mcu_entry_hops: HashMap<(i64, i64, i64, i64, i64, i64), (String, Vec<i64>)>,
}

/// The BRAM feature's per-pip resolver (`BramFeature.resolve_route`).
pub trait BramRouter {
    /// Python passes `(state, source, destination, cell, NPG, state.sets, route_clears=state.clears,
    /// debug=debug, exact_pair=exact_pair)`: note the `mux_groups` argument receives routing's
    /// `NPG = {"RMUX": 6, "IMUX": 4, "OMUX": 3}`, not the cell map's mux groups.
    /// `exact_pair` is the block-local clean_edge pair at a BramTILE destination.
    /// Returns `None` when BRAM does not own the hop, else whether it mapped.
    #[allow(clippy::too_many_arguments)]
    fn resolve_route(
        &mut self,
        source: &Wire,
        destination: &Wire,
        cell: &crate::cells::CellMap,
        sets: &mut Vec<Bit>,
        clears: &mut Vec<Bit>,
        debug: bool,
        exact_pair: Option<(i64, i64)>,
    ) -> Result<Option<bool>>;
}

pub(crate) const NPG_RMUX: i64 = 6;
pub(crate) const NPG_IMUX: i64 = 4;

pub(crate) fn npg(family: &str) -> i64 {
    match family {
        "RMUX" => NPG_RMUX,
        "IMUX" => NPG_IMUX,
        _ => 3,
    }
}

pub(crate) fn bs(family: &str) -> Option<i64> {
    match family {
        "RMUX" => Some(10),
        "IMUX" => Some(12),
        _ => None,
    }
}

/// `physical_io.parse_wire`: `re.match(r"X(\d+)Y(\d+)_([A-Za-z]+)(\d+)", wire)` (a prefix match).
pub fn parse_wire(wire: &str) -> Option<Wire> {
    let rest = wire.strip_prefix('X')?;
    let n = rest.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let x: i64 = rest[..n].parse().ok()?;
    let rest = rest[n..].strip_prefix('Y')?;
    let n = rest.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let y: i64 = rest[..n].parse().ok()?;
    let rest = rest[n..].strip_prefix('_')?;
    let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters == 0 {
        return None;
    }
    let family = &rest[..letters];
    let rest = &rest[letters..];
    let n = rest.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    Some((x, y, family.to_string(), rest[..n].parse().ok()?))
}

/// `routing.load_mcu_cells`: configurable MCU-edge BBMUX and InputMUX selector cells.
pub fn load_mcu_cells(data: &Data) -> Result<IndexMap<(i64, i64, String, i64), Bit>> {
    let table = data.chipdb_table("pips_mcuedge.csv")?;
    let mut cells = IndexMap::new();
    for row in table.rows() {
        let mux = row.req("mux")?;
        if !["BBMUXS", "BBMUXE", "BBMUXW", "InputMUX"]
            .iter()
            .any(|p| mux.starts_with(p))
        {
            continue;
        }
        let int = |name: &str| -> Result<i64> { crate::py::int(row.req(name)?) };
        cells.insert(
            (int("x")?, int("y")?, mux.to_string(), int("sel_index")?),
            (int("byte")? as usize, int("mask")? as u8),
        );
    }
    Ok(cells)
}

/// `retained_replay.enabled`.
pub(crate) fn retained_replay_enabled(options: &Options) -> Result<bool> {
    let value = options
        .raw("AGRV2K_RETAINED_REPLAY")
        .filter(|v| !v.is_empty());
    let qualified = options
        .raw("AGRV2K_QUALIFIED_RETAINED_REPLAY")
        .filter(|v| !v.is_empty());
    if value.is_some() && qualified.is_some() {
        bail!("legacy and qualified retained replay modes are mutually exclusive");
    }
    if let Some(q) = qualified {
        if ![
            "mcu-ahb-bank16-read-word0",
            "mcu-ahb-bank16-public-scratch4",
        ]
        .contains(&q)
        {
            bail!("unknown qualified retained replay profile: {q}");
        }
        return Ok(true);
    }
    match value {
        None => Ok(false),
        Some("pre-owner-v1") => Ok(true),
        Some(v) => bail!("unknown retained replay version: {v}"),
    }
}

pub const BBMUXS_PAIR: [(i64, (i64, i64)); 12] = [
    (2, (1, 4)),
    (9, (1, 5)),
    (19, (1, 6)),
    (25, (0, 4)),
    (32, (0, 5)),
    (39, (0, 6)),
    (55, (3, 4)),
    (62, (3, 5)),
    (69, (3, 6)),
    (92, (2, 6)),
    (75, (2, 4)),
    (85, (2, 5)),
];
pub const BBMUXE_PAIR: [(i64, (i64, i64)); 14] = [
    (93, (3, 6)),
    (26, (1, 4)),
    (20, (2, 6)),
    (49, (0, 4)),
    (56, (0, 5)),
    (33, (1, 5)),
    (63, (0, 6)),
    (79, (3, 4)),
    (86, (3, 5)),
    (13, (2, 5)),
    (3, (2, 4)),
    (43, (1, 6)),
    (25, (0, 4)),
    (92, (2, 6)),
];

pub(crate) fn pair_lookup(table: &[(i64, (i64, i64))], index: i64) -> Option<(i64, i64)> {
    table.iter().find(|(i, _)| *i == index).map(|(_, p)| *p)
}

/// `mcu_ahb.EXIT_PAIR_FILES`.
pub const EXIT_PAIR_FILES: [&str; 10] = [
    "mcu_hrdata_lanes.csv",
    "mcu_hrdata_addr_lanes.csv",
    "mcu_ahb_response_controls.csv",
    "mcu_ahb_control_exit_pairs.csv",
    "mcu_haddr_missing_exit_pairs.csv",
    "mcu_haddr_full_exit_pairs.csv",
    "bram_x9_data3_mcu_exit.csv",
    "bram_x9_data4_mcu_exit.csv",
    "bram_x9_data5_mcu_exit.csv",
    "mcu_edge_feeder_exit_pairs.csv",
];

pub fn ambiguous_sources(table: &[(i64, (i64, i64))], witnessed: &HashSet<i64>) -> HashSet<i64> {
    let mut groups: Vec<((i64, i64), HashSet<i64>)> = Vec::new();
    for &(index, pair) in table {
        match groups.iter_mut().find(|(p, _)| *p == pair) {
            Some((_, set)) => {
                set.insert(index);
            }
            None => groups.push((pair, HashSet::from([index]))),
        }
    }
    let mut refused = HashSet::new();
    for (_, indices) in groups {
        if indices.len() < 2 {
            continue;
        }
        let backed: HashSet<i64> = indices.intersection(witnessed).copied().collect();
        if backed.len() == 1 {
            refused.extend(indices.difference(&backed).copied());
        } else {
            refused.extend(indices);
        }
    }
    refused
}

fn witnessed_boundary_sources(data: &Data, family: &str) -> Result<HashSet<i64>> {
    let mut indices = HashSet::new();
    for filename in EXIT_PAIR_FILES {
        let path = data.chipdb_path(filename);
        if !path.exists() {
            continue;
        }
        let table = data.table(&path)?;
        for row in table.rows() {
            if !row.s("edge_res").starts_with(family) {
                continue;
            }
            // re.fullmatch(r"RMUX0*([0-9]+)", src_res)
            if let Some(digits) = row.s("src_res").strip_prefix("RMUX")
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
            {
                indices.insert(digits.parse::<i64>()?);
            }
        }
    }
    Ok(indices)
}

/// Fallback selector tables built from the vendor corpus (`ensure_legacy`).
pub struct Legacy {
    pub geom_rmux: HashMap<(i64, i64, i64), i64>,
    pub absolute: HashMap<(i64, i64, String, i64, String, i64, i64, i64), (i64, i64)>,
    pub group_context: HashMap<(i64, i64, String, Vec<(i64, String, i64, i64, i64)>), Vec<i64>>,
}

type LutKey = (String, String, i64, i64, i64, i64);

/// `RoutingSelectorTables`.
pub struct RoutingSelectorTables {
    pub chipdb: PathBuf,
    pub archival_legacy: bool,
    pub dir_bank: HashMap<(i64, i64), i64>,
    pub clean_edge: CleanEdges,
    pub relative_edge: Relative,
    pub relative_edge_bram: Option<Relative>,
    pub tile_typed: bool,
    /// `admission_binding`: `None` unless experimental routing admission rows are selected.
    pub admission_binding: Option<Value>,
    pub conflicted_edge: HashMap<(i64, i64, String, i64, String, i64, i64, i64), (i64, i64)>,
    pub ambiguous_bbmuxe: HashSet<i64>,
    pub ambiguous_bbmuxs: HashSet<i64>,
    pub unsupported_edges: HashSet<Edge>,
    /// Lines the Python prints while loading.
    pub log: Vec<String>,
    lut: OnceCell<HashMap<LutKey, (i64, i64)>>,
    legacy: OnceCell<Legacy>,
    pub(crate) mesh: mesh::Mesh,
}

impl RoutingSelectorTables {
    /// `RoutingSelectorTables.load` (`RoutingFeature.load_selector_tables`).
    pub fn load(data: &Data, options: &Options) -> Result<RoutingSelectorTables> {
        let chipdb = data.chipdb.clone();
        let selector_map = data.json(&chipdb.join("sel_map.json"))?;
        let mut dir_bank = HashMap::new();
        let banks = selector_map
            .get("RMUX_from_RMUX_hi_bank_by_dxdy")
            .and_then(Value::as_object)
            .context("sel_map.json has no RMUX_from_RMUX_hi_bank_by_dxdy")?;
        for (key, bank) in banks {
            let parts = key
                .split(',')
                .map(crate::py::int)
                .collect::<Result<Vec<_>>>()?;
            if parts.len() != 2 {
                bail!("malformed sel_map.json bank key {key:?}");
            }
            dir_bank.insert(
                (parts[0], parts[1]),
                bank.as_i64().context("non-integer sel_map bank")?,
            );
        }
        if !chipdb.join("sel_edge_pairs.agdb").exists() {
            bail!(
                "routing requires chipdb/sel_edge_pairs.agdb; refusing to continue without release selector evidence"
            );
        }
        let mut log = Vec::new();
        let clean_edge = CleanEdges::load(&chipdb)?;
        log.push(format!(
            "loaded {} block-clean physical edge sel pairs",
            clean_edge.len()
        ));
        let relative_edge = selectors::relative_edges(&clean_edge, false);
        log.push(format!(
            "derived {} unanimous tile-relative sel pairs ({} conflicting keys rejected)",
            relative_edge.map.len(),
            relative_edge.conflicts.len()
        ));
        let tile_typed = options.env("AGRV2K_TILE_TYPED_RELATIVE") == Some("1");
        let relative_edge_bram = if tile_typed {
            let bram = selectors::relative_edges(&clean_edge, true);
            log.push(format!(
                "tile-typed relative keying ON: BramTILE destinations use {} BRAM-derived keys ({} conflicting), never the {} LogicTile keys",
                bram.map.len(),
                bram.conflicts.len(),
                relative_edge.map.len()
            ));
            Some(bram)
        } else {
            None
        };
        select_admission_rows(data, options)?;
        let admission_binding = None;
        let mut conflicted_edge = HashMap::new();
        if options.enabled("AGRV2K_RESEARCH_UNSAFE") {
            let path = chipdb.join("selector_conflict_atlas.agdb");
            if !path.exists() {
                bail!("research-unsafe requires chipdb/selector_conflict_atlas.agdb");
            }
            let raw = agdb::payload(&path)?;
            let mut source = String::from("unknown");
            for (_, records) in agdb::load(&path, &["conflicted_edge"])? {
                for (key, value) in records {
                    let key = edge_tuple(&key)?;
                    let first = value
                        .items()?
                        .first()
                        .context("empty conflicted_edge value")?;
                    let pair = pair_of(first)?;
                    if conflicted_edge.insert(key, pair).is_some() {
                        bail!("duplicate AGDB key in conflicted_edge");
                    }
                }
            }
            if let Ok(meta) = metadata_source(&raw) {
                source = meta;
            }
            log.push(format!(
                "loaded {} vendor-derived conflicted physical selector rows (research-unsafe; source {})",
                conflicted_edge.len(),
                source
            ));
        }
        let ambiguous_bbmuxe =
            ambiguous_sources(&BBMUXE_PAIR, &witnessed_boundary_sources(data, "BBMUXE")?);
        let ambiguous_bbmuxs =
            ambiguous_sources(&BBMUXS_PAIR, &witnessed_boundary_sources(data, "BBMUXS")?);
        let unsupported_edges = unsupported_selector_edges(data)?;
        Ok(RoutingSelectorTables {
            chipdb,
            archival_legacy: options.enabled("AGRV2K_ALLOW_UNMAPPED"),
            dir_bank,
            clean_edge,
            relative_edge,
            relative_edge_bram,
            tile_typed,
            admission_binding,
            conflicted_edge,
            ambiguous_bbmuxe,
            ambiguous_bbmuxs,
            unsupported_edges,
            log,
            lut: OnceCell::new(),
            legacy: OnceCell::new(),
            mesh: mesh::Mesh::new(&data.root),
        })
    }

    /// `relative_for(dx, dy)`.
    pub fn relative_for(&self, dx: i64, dy: i64) -> &Relative {
        match &self.relative_edge_bram {
            Some(bram) if self.tile_typed && selectors::is_bram_destination(dx, dy) => bram,
            _ => &self.relative_edge,
        }
    }

    /// `sel_byteexact.train_lut("__none__", chipdb_root)`, loaded on first use.
    pub fn lut(&self) -> Result<&HashMap<LutKey, (i64, i64)>> {
        if let Some(lut) = self.lut.get() {
            return Ok(lut);
        }
        let path = self.chipdb.join("train_lut.agdb");
        if !path.exists() {
            bail!(
                "train_lut.agdb is absent; rebuilding the held-out LUT from sel_dataset.csv is not supported"
            );
        }
        let mut lut = HashMap::new();
        for (_, records) in agdb::load(&path, &["train_lut"])? {
            for (key, value) in records {
                let k = key.items()?;
                if k.len() != 6 {
                    bail!("malformed train_lut key");
                }
                let key = (
                    k[0].str()?.to_string(),
                    k[1].str()?.to_string(),
                    k[2].int()?,
                    k[3].int()?,
                    k[4].int()?,
                    k[5].int()?,
                );
                if lut.insert(key, pair_of(&value)?).is_some() {
                    bail!("duplicate AGDB key in train_lut");
                }
            }
        }
        Ok(self.lut.get_or_init(|| lut))
    }

    /// `ensure_legacy`: the vendor-corpus fallback tables from `sel_tables.agdb`.
    pub fn legacy(&self) -> Result<&Legacy> {
        if let Some(legacy) = self.legacy.get() {
            return Ok(legacy);
        }
        let dataset = self.chipdb.join("sel_dataset.csv");
        let cache = self.chipdb.join("sel_tables.agdb");
        let fresh = cache.exists()
            && (!dataset.exists() || {
                let c = std::fs::metadata(&cache)?.modified()?;
                let d = std::fs::metadata(&dataset)?.modified()?;
                c >= d
            });
        if !fresh {
            bail!(
                "sel_tables.agdb is absent or older than sel_dataset.csv; rebuilding it is not supported"
            );
        }
        let mut legacy = Legacy {
            geom_rmux: HashMap::new(),
            absolute: HashMap::new(),
            group_context: HashMap::new(),
        };
        for (name, records) in agdb::load(&cache, &["geom_rmux", "absolute", "group_context"])? {
            for (key, value) in records {
                let duplicate = match name.as_str() {
                    "geom_rmux" => {
                        let k = key.items()?;
                        legacy
                            .geom_rmux
                            .insert((k[0].int()?, k[1].int()?, k[2].int()?), value.int()?)
                            .is_some()
                    }
                    "absolute" => legacy
                        .absolute
                        .insert(edge_tuple(&key)?, pair_of(&value)?)
                        .is_some(),
                    _ => {
                        let k = key.items()?;
                        let mut edges = Vec::new();
                        for e in k[3].items()? {
                            let e = e.items()?;
                            edges.push((
                                e[0].int()?,
                                e[1].str()?.to_string(),
                                e[2].int()?,
                                e[3].int()?,
                                e[4].int()?,
                            ));
                        }
                        edges.sort();
                        edges.dedup();
                        let mut sels = value
                            .items()?
                            .iter()
                            .map(agdb::V::int)
                            .collect::<Result<Vec<_>>>()?;
                        sels.sort();
                        legacy
                            .group_context
                            .insert(
                                (k[0].int()?, k[1].int()?, k[2].str()?.to_string(), edges),
                                sels,
                            )
                            .is_some()
                    }
                };
                if duplicate {
                    bail!("duplicate AGDB key in {name}");
                }
            }
        }
        Ok(self.legacy.get_or_init(|| legacy))
    }
}

fn metadata_source(raw: &[u8]) -> Result<String> {
    let value: Value = serde_json::from_slice(raw)?;
    Ok(value
        .get("metadata")
        .and_then(|m| m.get("source_sha256"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string())
}

fn edge_tuple(key: &agdb::V) -> Result<(i64, i64, String, i64, String, i64, i64, i64)> {
    let k = key.items()?;
    if k.len() != 8 {
        bail!("malformed AGDB edge key");
    }
    Ok((
        k[0].int()?,
        k[1].int()?,
        k[2].str()?.to_string(),
        k[3].int()?,
        k[4].str()?.to_string(),
        k[5].int()?,
        k[6].int()?,
        k[7].int()?,
    ))
}

fn pair_of(value: &agdb::V) -> Result<(i64, i64)> {
    let v = value.items()?;
    if v.len() != 2 {
        bail!("AGDB selector value is not a pair");
    }
    Ok((v[0].int()?, v[1].int()?))
}

/// `routing_admission.selected_edge_map` for the reachable surface: the opt-in experiment is
/// scoped to AGRV2KL48 experimental-strict builds, and the default promotion needs an amendment
/// approval artifact that is not shipped. Both select no rows here or refuse.
fn select_admission_rows(data: &Data, options: &Options) -> Result<()> {
    if options.enabled("AGRV2K_ROUTING_SELECTOR_EXPERIMENT") {
        let explicit: HashSet<&str> = options
            .raw("AGRV2K_EXPERIMENTAL_FEATURES")
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if options.raw("AGRV2K_STRICT_POLICY") != Some("experimental-strict") {
            bail!("routing selectors require experimental-strict policy");
        }
        if !explicit.contains("AGRV2K_ROUTING_SELECTOR_EXPERIMENT")
            && !explicit.contains("option:AGRV2K_ROUTING_SELECTOR_EXPERIMENT")
        {
            bail!("routing selector experiment requires its explicit feature ID");
        }
        if options.raw("AGRV2K_DEVICE") != Some("AGRV2KL48") {
            bail!("routing selector admission is scoped to AGRV2KL48/L48");
        }
        reject_graph_modifiers(options)?;
        bail!(
            "routing selector admission rows (L48 experimental-strict) are not supported by this generator"
        );
    }
    if options.raw("AGRV2K_STRICT_POLICY") != Some("release-strict")
        || options.raw("AGRV2K_DEVICE") != Some("AGRV2KL48")
    {
        return Ok(());
    }
    if data
        .chipdb_path("d0_default_promotion_approval.json")
        .is_file()
    {
        bail!("D0 default-promotion approval artifacts are not supported by this generator");
    }
    Ok(())
}

fn reject_graph_modifiers(options: &Options) -> Result<()> {
    let incompatible: Vec<&str> = [
        "AGRV2K_TRUE_TOPO",
        "AGRV2K_NO_INTRA_RMUX",
        "AGRV2K_OBS_IMUX",
        "AGRV2K_NO_EXIT_WL",
        "AGRV2K_BRAM_APPROACH",
        "AGRV2K_BRAM_PORTB_MCU_EXIT",
        "AGRV2K_BRAM_PORTB_EXIT",
    ]
    .into_iter()
    .filter(|name| options.enabled(name))
    .collect();
    if !incompatible.is_empty() {
        bail!(
            "routing selector experiment is incompatible with graph modifier(s): {}",
            incompatible.join(", ")
        );
    }
    if options
        .raw("AGRV2K_EDGE_BLACKLIST")
        .is_some_and(|v| !v.is_empty())
    {
        bail!("routing selector experiment rejects a dynamic edge blacklist");
    }
    if options
        .raw("AGRV2K_EDGE_BLACKLIST_FILE")
        .is_some_and(|v| !v.is_empty())
    {
        bail!("routing selector experiment rejects a dynamic edge blacklist file");
    }
    Ok(())
}

/// `unsupported_selector_edges` as parsed `(source, destination)` wires.
fn unsupported_selector_edges(data: &Data) -> Result<HashSet<Edge>> {
    let table = data.chipdb_table("unsupported_selector_edges.csv")?;
    let mut edges = HashSet::new();
    for row in table.rows() {
        let text = row.get("edge").unwrap_or("").trim();
        let parsed = parse_edge_spec(text);
        let reason = row.get("reason").unwrap_or("").trim();
        let Some((sr, sx, sy, dr, dx, dy)) = parsed.filter(|_| !reason.is_empty()) else {
            bail!("malformed unsupported selector edge: {text:?}");
        };
        let source = parse_wire(&format!("X{sx}Y{sy}_{sr}"));
        let destination = parse_wire(&format!("X{dx}Y{dy}_{dr}"));
        let (Some(source), Some(destination)) = (source, destination) else {
            bail!("unsupported selector edge does not name two wires: {text:?}");
        };
        edges.insert((source, destination));
    }
    Ok(edges)
}

/// `re.fullmatch(r"(\w+)@(-?\d+),(-?\d+)\s*->\s*(\w+)@(-?\d+),(-?\d+)", text)`.
fn parse_edge_spec(text: &str) -> Option<(String, String, String, String, String, String)> {
    let (left, right) = text.split_once("->")?;
    let side = |s: &str| -> Option<(String, String, String)> {
        let (res, at) = s.split_once('@')?;
        if res.is_empty() || !res.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return None;
        }
        let (x, y) = at.split_once(',')?;
        let num = |n: &str| {
            let body = n.strip_prefix('-').unwrap_or(n);
            (!body.is_empty() && body.bytes().all(|b| b.is_ascii_digit())).then(|| n.to_string())
        };
        Some((res.to_string(), num(x)?, num(y)?))
    };
    let (sr, sx, sy) = side(left.trim_end())?;
    let (dr, dx, dy) = side(right.trim_start())?;
    Some((sr, sx, sy, dr, dx, dy))
}

/// `RoutingState`.
#[derive(Default, Clone, Debug)]
pub struct RoutingState {
    pub sets: Vec<Bit>,
    pub clears: Vec<Bit>,
    pub mapped: i64,
    pub unmapped: i64,
    pub predicted: i64,
    pub admission_binding: Option<Value>,
    pub provenance_counts: BTreeMap<String, i64>,
    /// Control pips handed to shared_control_graph, in resolution order.
    pub shared_control_pips: Vec<String>,
    /// The `data pips: ...` summary line the Python prints.
    pub summary: String,
}

/// `writable_bits`: `set(clears) | set(sets)`, sorted.
pub fn writable_bits(state: &RoutingState) -> Vec<Bit> {
    let set: BTreeSet<Bit> = state.clears.iter().chain(&state.sets).copied().collect();
    set.into_iter().collect()
}

/// `delegate_bits`: drop set masks already owned by another feature; returns the drop count.
pub fn delegate_bits(state: &mut RoutingState, owner_bits: impl IntoIterator<Item = Bit>) -> usize {
    let mut owner_masks: HashMap<usize, u8> = HashMap::new();
    for (byte, mask) in owner_bits {
        *owner_masks.entry(byte).or_insert(0) |= mask;
    }
    let before = state.sets.len();
    state.sets = state
        .sets
        .iter()
        .filter_map(|&(byte, mask)| {
            let remaining = mask & !owner_masks.get(&byte).copied().unwrap_or(0);
            (remaining != 0).then_some((byte, remaining))
        })
        .collect();
    before - state.sets.len()
}

pub fn clear_bitstream(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &RoutingState,
) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.clears {
        if byte < canvas.image.len() {
            canvas.clear(writer, byte, mask, "PIP")?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn emit_bitstream(canvas: &mut Canvas, writer: &Writer, state: &RoutingState) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "PIP")?;
            count += 1;
        }
    }
    Ok(count)
}

/// All `X(\d+)Y(\d+)_<resource>` matches of `text` in `re.findall` order, where `resource` is
/// matched by `tail` at the position after `_` and returns its byte length.
fn find_tiles(text: &str, tail: impl Fn(&str) -> Option<usize>) -> Vec<(i64, i64, &str)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'X'
            && let Some((x, y, start)) = tile_prefix(text, i)
            && let Some(len) = tail(&text[start..])
        {
            out.push((x, y, &text[start..start + len]));
            i = start + len;
            continue;
        }
        i += 1;
    }
    out
}

fn tile_prefix(text: &str, at: usize) -> Option<(i64, i64, usize)> {
    let b = text.as_bytes();
    let mut i = at + 1;
    let xs = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == xs || i >= b.len() || b[i] != b'Y' {
        return None;
    }
    let x: i64 = text[xs..i].parse().ok()?;
    i += 1;
    let ys = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == ys || i >= b.len() || b[i] != b'_' {
        return None;
    }
    let y: i64 = text[ys..i].parse().ok()?;
    Some((x, y, i + 1))
}

/// `[A-Za-z][A-Za-z0-9_]*MUX[A-Za-z0-9_]*\d+` with Python's backtracking: the longest match.
fn routed_mux_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return None;
    }
    let run = 1 + b[1..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
        .count();
    let last_digit = (0..run).rev().find(|&i| b[i].is_ascii_digit())?;
    let has_mux = (1..run.saturating_sub(2)).any(|p| &b[p..p + 3] == b"MUX" && p + 3 <= last_digit);
    has_mux.then_some(last_digit + 1)
}

/// `OMUX(\d+)`.
fn omux_len(s: &str) -> Option<usize> {
    let rest = s.strip_prefix("OMUX")?;
    let n = rest.bytes().take_while(u8::is_ascii_digit).count();
    (n > 0).then_some(4 + n)
}

fn str_attr(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or("")
}

/// `validate_mux_ownership`: refuse one physical mux assigned to two logical nets.
pub fn validate_mux_ownership(module: &Value) -> Result<usize> {
    let mut owners: BTreeMap<(i64, i64, String), Vec<(String, BTreeSet<String>)>> = BTreeMap::new();
    let empty = serde_json::Map::new();
    let netnames = module
        .get("netnames")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for (net_name, net) in netnames {
        let route = str_attr(net.get("attributes").and_then(|a| a.get("ROUTING")));
        if route.is_empty() {
            continue;
        }
        let raw_bits: Vec<Value> = net
            .get("bits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let logical = if !raw_bits.is_empty() && raw_bits.iter().all(Value::is_i64) {
            format!("bits:{}", Value::Array(raw_bits))
        } else {
            format!("name:{net_name}")
        };
        let found: BTreeSet<(i64, i64, &str)> =
            find_tiles(route, routed_mux_len).into_iter().collect();
        for (x, y, resource) in found {
            let entry = owners.entry((x, y, resource.to_string())).or_default();
            match entry.iter_mut().find(|(l, _)| *l == logical) {
                Some((_, names)) => {
                    names.insert(net_name.clone());
                }
                None => entry.push((logical.clone(), BTreeSet::from([net_name.clone()]))),
            }
        }
    }
    let mut rows = Vec::new();
    for ((x, y, resource), logical) in &owners {
        if logical.len() > 1 {
            let mut labels: Vec<String> = logical
                .iter()
                .map(|(_, names)| names.iter().cloned().collect::<Vec<_>>().join("/"))
                .collect();
            labels.sort();
            rows.push(format!("X{x}Y{y}_{resource}={}", labels.join(",")));
        }
    }
    if !rows.is_empty() {
        bail!(
            "cross-net physical mux ownership conflict: {}",
            rows.join("; ")
        );
    }
    Ok(owners.len())
}

fn parse_binary(value: Option<&Value>) -> Option<u128> {
    match value {
        None => Some(0),
        Some(Value::String(s)) => {
            let t = s.trim().replace('_', "");
            let t = t
                .strip_prefix("0b")
                .or_else(|| t.strip_prefix("0B"))
                .map(str::to_string)
                .unwrap_or(t);
            let t = t.trim_start_matches('0');
            if t.is_empty() {
                return Some(0);
            }
            if t.len() > 127 || !t.bytes().all(|b| b == b'0' || b == b'1') {
                return None;
            }
            u128::from_str_radix(t, 2).ok()
        }
        _ => None,
    }
}

/// `omux_output_sources`: `(x, y, omux_index) -> registered` (Q true, F false).
pub fn omux_output_sources(module: &Value) -> Result<HashMap<(i64, i64, i64), bool>> {
    let empty = serde_json::Map::new();
    let cells = module
        .get("cells")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut slices: HashMap<(i64, i64, i64), (&str, &Value)> = HashMap::new();
    for (name, instance) in cells {
        if instance.get("type").and_then(Value::as_str) != Some("GENERIC_SLICE") {
            continue;
        }
        let bel = str_attr(
            instance
                .get("attributes")
                .and_then(|a| a.get("NEXTPNR_BEL")),
        );
        let Some(site) = slice_bel(bel) else { continue };
        if slices.contains_key(&site) {
            bail!("OMUX output ownership: multiple cells at {site:?}");
        }
        slices.insert(site, (name, instance));
    }
    let netnames = module
        .get("netnames")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut result = HashMap::new();
    for (net_name, net) in netnames {
        let route = str_attr(net.get("attributes").and_then(|a| a.get("ROUTING")));
        let empty_bits = Vec::new();
        let bits = net
            .get("bits")
            .and_then(Value::as_array)
            .unwrap_or(&empty_bits);
        if route.trim().is_empty() {
            continue;
        }
        let mut found: Vec<(i64, i64, i64)> = find_tiles(route, omux_len)
            .into_iter()
            .map(|(x, y, r)| (x, y, r[4..].parse::<i64>().unwrap()))
            .collect();
        found.sort();
        found.dedup();
        for (x, y, index) in found {
            let Some(&(name, instance)) = slices.get(&(x, y, index / 3)) else {
                continue;
            };
            let connections = instance.get("connections");
            let ports: Vec<&str> = ["F", "Q"]
                .into_iter()
                .filter(|port| {
                    bits.len() == 1
                        && bits[0].is_i64()
                        && connections
                            .and_then(|c| c.get(*port))
                            .and_then(Value::as_array)
                            == Some(bits)
                })
                .collect();
            if ports.len() != 1 {
                bail!(
                    "OMUX output ownership: {net_name} on X{x}Y{y}_OMUX{index} has no unique F/Q driver at {name}"
                );
            }
            let registered = ports[0] == "Q";
            if registered {
                let ff = instance.get("parameters").and_then(|p| p.get("FF_USED"));
                if parse_binary(ff) != Some(1) {
                    if parse_binary(ff).is_none() {
                        bail!("invalid FF_USED parameter on {name}");
                    }
                    bail!("OMUX output ownership: Q driver {name} has no active FF");
                }
            }
            let key = (x, y, index);
            if result.get(&key).is_some_and(|&r| r != registered) {
                bail!("OMUX output ownership: F and Q share {key:?}");
            }
            result.insert(key, registered);
        }
    }
    Ok(result)
}

/// `X(\d+)Y(\d+)_SLICE(\d+)` full match.
fn slice_bel(bel: &str) -> Option<(i64, i64, i64)> {
    let (x, y, start) = tile_prefix(bel, 0).filter(|_| bel.starts_with('X'))?;
    let rest = bel[start..].strip_prefix("SLICE")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((x, y, rest.parse().ok()?))
}

/// `crossbar_outputs.source_modes`: typed lane-1 owners, 0=LUT/F, 1=register/Q.
pub fn source_modes(module: &Value) -> Result<HashMap<(i64, i64, i64), i64>> {
    let empty = serde_json::Map::new();
    let cells = module
        .get("cells")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut sites: HashMap<(i64, i64, i64), &str> = HashMap::new();
    let mut drivers: HashMap<i64, ((i64, i64, i64), i64)> = HashMap::new();
    for (name, cell) in cells {
        if cell.get("type").and_then(Value::as_str) != Some("GENERIC_SLICE") {
            continue;
        }
        let attrs = cell.get("attributes");
        let model = match attrs.and_then(|a| a.get("AGRV2K_SOURCE_TYPED_XBAR")) {
            None => "0".to_string(),
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
        };
        if model != "1" && model != "1 " {
            continue;
        }
        let bel = str_attr(attrs.and_then(|a| a.get("NEXTPNR_BEL")));
        let Some(site) = slice_bel(bel) else {
            bail!("typed crossbar cell has no physical BEL: {name}")
        };
        if sites.contains_key(&site) {
            bail!("multiple typed cells occupy crossbar site {site:?}");
        }
        sites.insert(site, name);
        for (port, mode) in [("F", 0), ("Q", 1)] {
            let bits = cell
                .get("connections")
                .and_then(|c| c.get(port))
                .and_then(Value::as_array);
            let Some(bits) = bits.filter(|b| !b.is_empty()) else {
                continue;
            };
            if bits.len() != 1 || !bits[0].is_i64() {
                bail!("typed crossbar output must have one signal bit");
            }
            let bit = bits[0].as_i64().unwrap();
            if drivers.contains_key(&bit) {
                bail!("ambiguous typed crossbar output driver");
            }
            drivers.insert(bit, (site, mode));
        }
    }
    if sites.is_empty() {
        return Ok(HashMap::new());
    }
    let mut modes = HashMap::new();
    let netnames = module
        .get("netnames")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for net in netnames.values() {
        let route = str_attr(net.get("attributes").and_then(|a| a.get("ROUTING")));
        for token in route.split(';') {
            let Some((src, dst)) = token.split_once('.') else {
                continue;
            };
            let Some((x, y, index)) = omux_full(src) else {
                continue;
            };
            let Some((dx, dy, family, target)) = selectors::full_wire(dst) else {
                continue;
            };
            if !["OMUX", "IMUX", "RMUX"].contains(&family)
                || dst.starts_with("X-")
                || dst.contains("Y-")
            {
                continue;
            }
            let bridge =
                family == "OMUX" && (x, y) == (dx, dy) && index % 3 == 2 && target == index - 1;
            if index % 3 != 1 && !bridge {
                continue;
            }
            let owner = (x, y, index / 3);
            if !sites.contains_key(&owner) {
                continue;
            }
            let empty_bits = Vec::new();
            let bits = net
                .get("bits")
                .and_then(Value::as_array)
                .unwrap_or(&empty_bits);
            let driver = if bits.len() == 1 {
                bits[0].as_i64().and_then(|b| drivers.get(&b))
            } else {
                None
            };
            let Some(&(site, mode)) = driver.filter(|d| d.0 == owner) else {
                bail!("lane-1 route has no matching typed source driver: {token}");
            };
            let _ = site;
            if modes.get(&owner).is_some_and(|&m| m != mode) {
                bail!("F and Q compete for one lane-1 output at {owner:?}");
            }
            modes.insert(owner, mode);
        }
    }
    Ok(modes)
}

/// `X(\d+)Y(\d+)_OMUX(\d+)` full match.
fn omux_full(text: &str) -> Option<(i64, i64, i64)> {
    if !text.starts_with('X') {
        return None;
    }
    let (x, y, start) = tile_prefix(text, 0)?;
    let rest = text[start..].strip_prefix("OMUX")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((x, y, rest.parse().ok()?))
}

/// `shared_control_graph.logic_tiles()`: LogicTile coordinates of the packaged slice map.
pub(crate) fn logic_tiles(data: &Data) -> Result<HashSet<(i64, i64)>> {
    let table = data.table(&data.package_chipdb.join("slice_cfg.csv"))?;
    let mut tiles = HashSet::new();
    for row in table.rows() {
        tiles.insert((
            crate::py::int(row.req("x")?)?,
            crate::py::int(row.req("y")?)?,
        ));
    }
    Ok(tiles)
}
