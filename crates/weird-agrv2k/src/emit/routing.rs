//! `features/routing.py` `RoutingFeature.add_architecture`: the general
//! routing graph (RRG edges under the admission gates, feedback/presentation
//! pips, pad feeds, Q32 pad pips, left-bank corridors) and the predicates and
//! tables later features share.

#[path = "routing_gates.rs"]
pub mod gates;

use super::{Arch, fam, wire_name};
use crate::csv::{Row as CsvRow, Table};
use crate::routing::selectors::{self, CleanEdges, EdgeKey, FastSet, Relative};
use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

/// One edge in the `r` dict shape the routing predicates take. Coordinates
/// are text, as in the CSV rows (`int(...)` is applied where Python does).
#[derive(Clone, Copy, Debug)]
pub struct EdgeRow<'a> {
    pub src_res: &'a str,
    pub src_x: &'a str,
    pub src_y: &'a str,
    pub dst_res: &'a str,
    pub dst_x: &'a str,
    pub dst_y: &'a str,
}

/// `_norm_edge`: `(src_res, sx, sy, dst_res, dx, dy)` with bare resource
/// indices and integer coordinates.
type NormEdge = (String, i64, i64, String, i64, i64);
type Node = (i64, i64, String);

/// What `RoutingFeature.add_architecture` puts in `shared` (its closures
/// become methods).
#[derive(Default)]
pub struct RoutingShared {
    edge_blacklist: HashSet<NormEdge>,
    column_dead: HashSet<(String, i64, i64, i64, String, i64, i64)>,
    clean_sel_gate: bool,
    clean_gate: Option<Rc<CleanEdges>>,
    identity_conflicts: FastSet<EdgeKey>,
    mcu_first_hops: HashMap<String, HashSet<String>>,
    qual_terminal: HashMap<(i64, i64, i64), i64>,
    qual_feed: HashMap<(i64, i64, i64), (String, i64, i64)>,
    qual_approach: HashMap<(String, i64, i64), (String, i64, i64)>,
    extra_approach: HashMap<(String, i64, i64), Vec<(String, i64, i64)>>,

    wt_source: IndexMap<String, f64>,
    wt_fallback: f64,
    wt_margin: f64,
    wt_measured: HashMap<String, f64>,

    bram_cov_only: bool,
    bres: Option<Value>,
    bram_obs: Option<Rc<CleanEdges>>,
    bram_exact_cfg: HashSet<(String, String, i64, i64)>,
    bram_final_dst: HashSet<(String, String, String)>,
    bram_final_ok: HashSet<(String, String, String, String, String, String)>,
    corridor_dst: HashSet<Node>,
    corridor_src: HashSet<Node>,
    corridor_ok: HashSet<(Node, Node)>,
    exit_src: HashSet<Node>,
    exit_ok: HashSet<(Node, Node)>,
    entry_dst: HashSet<Node>,
    entry_ok: HashSet<(Node, Node)>,

    /// `shared["routing_tier_records"]` under a tiered admission model:
    /// sidecar rows (keyed by `routing_tiers.SIDECAR_FIELDS`, values as
    /// `str()`) and the meta dict in Python insertion order.
    pub tier_records: Option<(Vec<IndexMap<String, String>>, IndexMap<String, Value>)>,
}

impl RoutingShared {
    /// `bool(shared["edge_blacklist"])`.
    pub fn edge_blacklist_nonempty(&self) -> bool {
        !self.edge_blacklist.is_empty()
    }

    fn norm_edge(r: &EdgeRow) -> Option<NormEdge> {
        Some((
            norm_res(r.src_res),
            pyint(r.src_x)?,
            pyint(r.src_y)?,
            norm_res(r.dst_res),
            pyint(r.dst_x)?,
            pyint(r.dst_y)?,
        ))
    }

    /// `shared["is_blacklisted"](r)`.
    pub fn is_blacklisted(&self, r: &EdgeRow) -> bool {
        if Self::norm_edge(r).is_some_and(|k| self.edge_blacklist.contains(&k)) {
            return true;
        }
        if !self.column_dead.is_empty() {
            let (sn, si) = res_parts(r.src_res);
            let (dn, di) = res_parts(r.dst_res);
            if let (Some(sx), Some(sy), Some(dx), Some(dy)) = (
                pyint(r.src_x),
                pyint(r.src_y),
                pyint(r.dst_x),
                pyint(r.dst_y),
            ) && self
                .column_dead
                .contains(&(sn, si, sx - dx, sy - dy, dn, di, dx))
            {
                return true;
            }
        }
        let source = wire_name(r.src_x, r.src_y, r.src_res);
        let destination = wire_name(r.dst_x, r.dst_y, r.dst_res);
        if self.clean_sel_gate
            && let Some(clean) = &self.clean_gate
            && selectors::nonportable_translation(
                clean,
                &self.identity_conflicts,
                &source,
                &destination,
            )
        {
            return true;
        }
        if self
            .mcu_first_hops
            .get(&source)
            .is_some_and(|required| !required.contains(&destination))
        {
            return true;
        }
        self.pad_composition_denied(r)
    }

    fn pad_composition_denied(&self, r: &EdgeRow) -> bool {
        let (Some(sx), Some(sy), Some(dx), Some(dy)) = (
            pyint(r.src_x),
            pyint(r.src_y),
            pyint(r.dst_x),
            pyint(r.dst_y),
        ) else {
            return false;
        };
        let src = (norm_res(r.src_res), sx, sy);
        let (dst_family, dst_index) = match family_index_full(r.dst_res) {
            Some((f, i)) => (Some(f), i),
            None => (None, 0),
        };
        if dst_family == Some("IOMUX")
            && let Some(feeder) = self.qual_terminal.get(&(dx, dy, dst_index))
            && src != (norm_res(&format!("RMUX{feeder}")), dx, dy)
        {
            return true;
        }
        if dst_family == Some("RMUX") {
            if let Some(want) = self.qual_feed.get(&(dx, dy, dst_index))
                && src != (norm_res(&want.0), want.1, want.2)
            {
                return true;
            }
            let key = (r.dst_res.to_string(), dx, dy);
            if let Some(approach) = self.qual_approach.get(&key)
                && src != (norm_res(&approach.0), approach.1, approach.2)
            {
                let extra = self.extra_approach.get(&key);
                let allowed = extra
                    .is_some_and(|list| list.iter().any(|a| src == (norm_res(&a.0), a.1, a.2)));
                if !allowed {
                    return true;
                }
            }
        }
        false
    }

    /// `shared["is_blacklisted_wires"](src_wire, dst_wire)`.
    pub fn is_blacklisted_wires(&self, src: &str, dst: &str) -> bool {
        let (Some(s), Some(d)) = (wire_endpoint(src), wire_endpoint(dst)) else {
            return false;
        };
        self.is_blacklisted(&EdgeRow {
            src_res: s.0,
            src_x: s.1,
            src_y: s.2,
            dst_res: d.0,
            dst_x: d.1,
            dst_y: d.2,
        })
    }

    /// `shared["is_edge_blacklisted_wires"](src_wire, dst_wire)`.
    pub fn is_edge_blacklisted_wires(&self, src: &str, dst: &str) -> bool {
        let (Some(s), Some(d)) = (wire_endpoint(src), wire_endpoint(dst)) else {
            return false;
        };
        let r = EdgeRow {
            src_res: s.0,
            src_x: s.1,
            src_y: s.2,
            dst_res: d.0,
            dst_x: d.1,
            dst_y: d.2,
        };
        Self::norm_edge(&r).is_some_and(|k| self.edge_blacklist.contains(&k))
    }

    fn wire_delay_ns(&self, resource: &str) -> f64 {
        let family = fam(resource);
        if let Some(v) = self.wt_measured.get(family) {
            return v * self.wt_margin;
        }
        if let Some(v) = self.wt_source.get(family) {
            return v * self.wt_margin;
        }
        let folded = family.to_lowercase();
        let mut best: Option<f64> = None;
        for (name, &value) in &self.wt_source {
            let lower = name.to_lowercase();
            if lower.starts_with(&folded) || folded.starts_with(&lower) {
                best = Some(best.map_or(value, |b: f64| if value > b { value } else { b }));
            }
        }
        best.unwrap_or(self.wt_fallback) * self.wt_margin
    }

    /// `shared["wire_delay"](resource)` (ns).
    pub fn wire_delay(&self, resource: &str) -> f64 {
        self.wire_delay_ns(resource)
    }

    /// `shared["bram_coverage_only"]`.
    pub fn bram_coverage_only(&self) -> bool {
        self.bram_cov_only
    }

    /// `bool(shared["bram_resolver"])` (loaded and non-empty).
    pub fn has_bram_resolver(&self) -> bool {
        match &self.bres {
            Some(Value::Object(m)) => !m.is_empty(),
            Some(Value::Array(a)) => !a.is_empty(),
            Some(Value::Null) | None => false,
            Some(_) => true,
        }
    }

    /// `shared["bram_resolvable"](dres, sres, ddx, ddy, dst, src)`.
    pub fn bram_resolvable(
        &self,
        dres: &str,
        sres: &str,
        ddx: i64,
        ddy: i64,
        dst: Option<(i64, i64)>,
        src: Option<(i64, i64)>,
    ) -> bool {
        let dm = BRAM_DST_RE.captures(dres);
        let sm = SRC_RE.captures(sres);
        let parsed = match (&dm, &sm) {
            (Some(dm), Some(sm)) => {
                let didx: i64 = dm[2].parse().unwrap_or(0);
                let sidx: i64 = sm[2].parse().unwrap_or(0);
                Some((dm[1].to_string(), didx, sm[1].to_string(), sidx))
            }
            _ => None,
        };
        if let Some((dfam, didx, sfam, sidx)) = &parsed {
            if self.bram_exact_cfg.contains(&(
                format!("{dfam}{didx}"),
                format!("{sfam}{sidx}"),
                ddx,
                ddy,
            )) {
                return true;
            }
            if dfam == "RMUX" && sfam == "BufMUX" {
                return false;
            }
        }
        let Some(bres) = &self.bres else {
            return true;
        };
        let Some((dfam, didx, sfam, sidx)) = parsed else {
            return true;
        };
        let npi = bres
            .get("NPI")
            .and_then(|n| n.get(&dfam))
            .and_then(Value::as_i64)
            .unwrap_or(1);
        let go = didx.rem_euclid(npi);
        let has = |table: &str, key: String| {
            bres.get(table).is_some_and(|t| match t {
                Value::Object(m) => m.contains_key(&key),
                Value::Array(a) => a.iter().any(|v| v.as_str() == Some(key.as_str())),
                _ => false,
            })
        };
        if has("L0", format!("{dfam}|{didx}|{sfam}|{sidx}|{ddx}|{ddy}"))
            || has("L1", format!("{dfam}|{go}|{sfam}|{sidx}|{ddx}|{ddy}"))
        {
            return true;
        }
        if has(
            "L2",
            format!("{dfam}|{sfam}|{ddx}|{ddy}|{}", sidx.rem_euclid(16)),
        ) {
            let (Some(dst), Some(src)) = (dst, src) else {
                return false;
            };
            return self.bram_obs.as_ref().is_some_and(|obs| {
                obs.contains(dst.0, dst.1, &dfam, didx, &sfam, src.0, src.1, sidx)
            });
        }
        false
    }

    /// `shared["outside_bram_corridor"](r)`.
    pub fn outside_bram_corridor(&self, r: &EdgeRow) -> bool {
        let (Some(sx), Some(sy), Some(dx), Some(dy)) = (
            pyint(r.src_x),
            pyint(r.src_y),
            pyint(r.dst_x),
            pyint(r.dst_y),
        ) else {
            return false;
        };
        let s = (sx, sy, pad_resource(r.src_res));
        let d = (dx, dy, pad_resource(r.dst_res));
        let pair = (s.clone(), d.clone());
        if (self.corridor_dst.contains(&d) || self.corridor_src.contains(&s))
            && !self.corridor_ok.contains(&pair)
        {
            return true;
        }
        if self.entry_dst.contains(&d) && !self.entry_ok.contains(&pair) {
            return true;
        }
        self.exit_src.contains(&s) && !self.exit_ok.contains(&pair)
    }

    /// `(dst_x, dst_y, _padres(dst_res)) in shared["bram_final_destinations"]`
    /// (coordinates as text; the resource is normalised here).
    pub fn bram_final_destination(&self, x: &str, y: &str, res: &str) -> bool {
        self.bram_final_dst
            .contains(&(x.to_string(), y.to_string(), pad_resource(res)))
    }

    /// `(src_x, src_y, src_res, dst_x, dst_y, dst_res) in shared["bram_final_edges"]`
    /// (coordinates as text; resources are `_padres`-normalised here).
    pub fn bram_final_edge(&self, src: (&str, &str, &str), dst: (&str, &str, &str)) -> bool {
        self.bram_final_ok.contains(&(
            src.0.to_string(),
            src.1.to_string(),
            pad_resource(src.2),
            dst.0.to_string(),
            dst.1.to_string(),
            pad_resource(dst.2),
        ))
    }
}

/// `shared["pad_resource"]` (`_padres`): zero-pad a resource's numeric suffix
/// to two digits (`OMUX1` -> `OMUX01`).
pub fn pad_resource(res: &str) -> String {
    let family = res.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &res[family.len()..];
    if family.is_empty() || digits.is_empty() || !family.chars().all(|c| c.is_ascii_alphabetic()) {
        return res.to_string();
    }
    match digits.parse::<u64>() {
        Ok(n) => format!("{family}{n:02}"),
        Err(_) => res.to_string(),
    }
}

static BRAM_DST_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(IMUX|RMUX)(\d+)").unwrap());
static SRC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z]+)(\d+)").unwrap());
static DEAD_EDGE: &str = r"(\w+)@(-?\d+),(-?\d+)\s*->\s*(\w+)@(-?\d+),(-?\d+)";
static DEAD_EDGE_ANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(DEAD_EDGE).unwrap());
static DEAD_EDGE_FULL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^(?:{DEAD_EDGE})$")).unwrap());
static WIRE_ENDPOINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(-?\d+)Y(-?\d+)_(.+)$").unwrap());
static WIRE_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_(.+)").unwrap());

type RawEdge = (String, String, String, String, String, String);

fn raw_edge(c: &regex::Captures) -> RawEdge {
    (
        c[1].to_string(),
        c[2].to_string(),
        c[3].to_string(),
        c[4].to_string(),
        c[5].to_string(),
        c[6].to_string(),
    )
}

fn pyint(text: &str) -> Option<i64> {
    crate::py::int(text).ok()
}

/// `re.fullmatch(r"([A-Za-z]+)0*(\d+)", res)` -> `(family, index)`.
fn family_index_full(res: &str) -> Option<(&str, i64)> {
    let letters = res.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters == 0 {
        return None;
    }
    let digits = &res[letters..];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((&res[..letters], digits.parse().ok()?))
}

/// `_norm_res`.
fn norm_res(res: &str) -> String {
    match family_index_full(res) {
        Some((f, i)) => format!("{f}{i}"),
        None => res.to_string(),
    }
}

/// `_res_parts`.
fn res_parts(res: &str) -> (String, i64) {
    match family_index_full(res) {
        Some((f, i)) => (f.to_string(), i),
        None => (res.to_string(), -1),
    }
}

/// `wire_endpoint`: `"X14Y8_RMUX21"` -> `("RMUX21", "14", "8")`.
pub fn wire_endpoint(wire: &str) -> Option<(&str, &str, &str)> {
    let c = WIRE_ENDPOINT.captures(wire)?;
    let g = |i: usize| c.get(i).unwrap().as_str();
    Some((g(3), g(1), g(2)))
}

/// Python `repr` of a str.
fn repr(s: &str) -> String {
    if s.contains('\'') && !s.contains('"') {
        format!("\"{s}\"")
    } else {
        format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

fn repr_tuple(items: &[&str]) -> String {
    let parts: Vec<String> = items.iter().map(|s| repr(s)).collect();
    if parts.len() == 1 {
        format!("({},)", parts[0])
    } else {
        format!("({})", parts.join(", "))
    }
}

/// Read a chipdb table when it exists.
fn table_if(path: &Path) -> Result<Option<Table>> {
    if path.exists() {
        Ok(Some(Table::read(path)?))
    } else {
        Ok(None)
    }
}

fn field<'a>(r: &CsvRow<'a>, name: &str) -> Result<&'a str> {
    r.req(name)
}

fn int_field(r: &CsvRow, name: &str) -> Result<i64> {
    crate::py::int(r.req(name)?)
}

/// `unsupported_selector_edges`.
fn unsupported_selector_edges(chipdb: &Path) -> Result<Vec<RawEdge>> {
    let table = Table::read(&chipdb.join("unsupported_selector_edges.csv"))?;
    let mut edges = Vec::new();
    for r in table.rows() {
        let edge = r.s("edge").trim();
        let m = DEAD_EDGE_FULL.captures(edge);
        match m {
            Some(m) if !r.s("reason").trim().is_empty() => edges.push(raw_edge(&m)),
            _ => bail!("malformed unsupported selector edge: {edge:?}"),
        }
    }
    Ok(edges)
}

const MCU_ENTRY_FIRST_HOP_FILES: [&str; 4] = [
    "mcu_hwdata_lanes.csv",
    "mcu_ahb_request_controls.csv",
    "mcu_haddr_lanes.csv",
    "mcu_haddr_missing_lanes.csv",
];

/// `mcu_entry_first_hops`.
pub fn mcu_entry_first_hops(chipdb: &Path) -> Result<HashMap<String, HashSet<String>>> {
    let mut constraints: HashMap<String, HashSet<String>> = HashMap::new();
    for filename in MCU_ENTRY_FIRST_HOP_FILES {
        let path = chipdb.join(filename);
        if !path.exists() {
            bail!("missing qualified MCU entry table {filename}");
        }
        let table = Table::read(&path)?;
        for r in table.rows() {
            let next = r.get("next_res").unwrap_or("").trim();
            if next.is_empty() {
                continue;
            }
            let (x, y) = (int_field(&r, "entry_x")?, int_field(&r, "entry_y")?);
            constraints
                .entry(format!("X{x}Y{y}_{}", field(&r, "entry_res")?))
                .or_default()
                .insert(format!("X{x}Y{y}_{next}"));
        }
    }
    for filename in [
        "mcu_ahb_control_pip_cfg.csv",
        "mcu_hsize1_logic_pip_cfg.csv",
    ] {
        let path = chipdb.join(filename);
        if !path.exists() {
            bail!("missing qualified MCU entry table {filename}");
        }
        let table = Table::read(&path)?;
        for r in table.rows() {
            if r.get("cell_table") != Some("mcu") {
                continue;
            }
            let (s, d) = (field(&r, "src_wire")?, field(&r, "dst_wire")?);
            if let Some(set) = constraints.get_mut(s) {
                set.insert(d.to_string());
            }
        }
    }
    if let Some(table) = table_if(&chipdb.join("bram_site_read_paths.csv"))? {
        for r in table.rows() {
            if !matches!(r.get("class"), Some("hready") | Some("hwrite")) {
                continue;
            }
            if int_field(&r, "segment")? != 0 || int_field(&r, "hop")? != 0 {
                continue;
            }
            let (s, d) = (field(&r, "src_wire")?, field(&r, "dst_wire")?);
            if let Some(set) = constraints.get_mut(s) {
                set.insert(d.to_string());
            }
        }
    }
    for filename in [
        "mcu_uart0_tx_l48_paths.csv",
        "mcu_uart1_tx_l48_paths.csv",
        "mcu_uart2_tx_l48_paths.csv",
        "mcu_spi0_tx_l48_paths.csv",
        "mcu_spi1_tx_l48_paths.csv",
        "mcu_i2c0_l48_paths.csv",
        "mcu_i2c1_l48_paths.csv",
    ] {
        let path = chipdb.join(filename);
        if !path.exists() {
            bail!("missing qualified MCU entry table {filename}");
        }
        let table = Table::read(&path)?;
        for r in table.rows() {
            if int_field(&r, "step")? != 0 {
                continue;
            }
            constraints
                .entry(field(&r, "src_wire")?.to_string())
                .or_default()
                .insert(field(&r, "dst_wire")?.to_string());
        }
    }
    Ok(constraints)
}

fn exit_pair_rows(
    chipdb: &Path,
    family: &str,
    mut f: impl FnMut(&CsvRow) -> Result<()>,
) -> Result<()> {
    for filename in crate::io::mcu_ahb::EXIT_PAIR_FILES {
        let Some(table) = table_if(&chipdb.join(filename))? else {
            continue;
        };
        for r in table.rows() {
            if !r.s("edge_res").starts_with(family) {
                continue;
            }
            f(&r)?;
        }
    }
    Ok(())
}

/// `witnessed_boundary_sources`.
fn witnessed_boundary_sources(chipdb: &Path, family: &str) -> Result<HashSet<i64>> {
    static RMUX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^RMUX0*([0-9]+)$").unwrap());
    let mut out = HashSet::new();
    exit_pair_rows(chipdb, family, |r| {
        if let Some(m) = RMUX.captures(r.s("src_res")) {
            out.insert(m[1].parse()?);
        }
        Ok(())
    })?;
    Ok(out)
}

/// `exact_boundary_edges`.
fn exact_boundary_edges(chipdb: &Path, family: &str) -> Result<HashSet<String>> {
    let mut out = HashSet::new();
    exit_pair_rows(chipdb, family, |r| {
        out.insert(format!(
            "X{}Y{}_{}.X{}Y{}_{}",
            r.req("src_x")?,
            r.req("src_y")?,
            r.req("src_res")?,
            r.req("edge_x")?,
            r.req("edge_y")?,
            r.req("edge_res")?
        ));
        Ok(())
    })?;
    Ok(out)
}

/// `_ambiguous_boundary_sources`.
fn ambiguous_boundary_sources(
    table: &[(i64, (i64, i64))],
    witnessed: &HashSet<i64>,
) -> BTreeSet<i64> {
    let mut groups: HashMap<(i64, i64), BTreeSet<i64>> = HashMap::new();
    for &(index, pair) in table {
        groups.entry(pair).or_default().insert(index);
    }
    let mut refused = BTreeSet::new();
    for indices in groups.values() {
        if indices.len() < 2 {
            continue;
        }
        let backed: Vec<i64> = indices
            .iter()
            .copied()
            .filter(|i| witnessed.contains(i))
            .collect();
        if backed.len() == 1 {
            refused.extend(indices.iter().copied().filter(|i| !backed.contains(i)));
        } else {
            refused.extend(indices.iter().copied());
        }
    }
    refused
}

/// `routing_admission.selected_edge_map`: the exact experimental routing
/// rows. Only the empty selection is supported here.
fn admitted_rows_empty(a: &Arch) -> Result<()> {
    if a.opts.enabled("AGRV2K_ROUTING_SELECTOR_EXPERIMENT") {
        bail!(
            "AGRV2K_ROUTING_SELECTOR_EXPERIMENT: the experimental routing-row admission is not ported"
        );
    }
    if a.opts.raw("AGRV2K_STRICT_POLICY") == Some("release-strict")
        && a.opts.raw("AGRV2K_DEVICE") == Some("AGRV2KL48")
        && a.data
            .chipdb
            .join("d0_default_promotion_approval.json")
            .exists()
    {
        bail!("d0 default-promotion routing rows are not ported");
    }
    Ok(())
}

/// One RRG row as the main loop sees it.
struct Edge<'a> {
    src_tile: &'a str,
    src_x: &'a str,
    src_y: &'a str,
    src_res: String,
    dst_tile: &'a str,
    dst_x: &'a str,
    dst_y: &'a str,
    dst_res: String,
    source: Option<&'a str>,
    cfg: Option<&'a str>,
    tier: Option<&'a str>,
}

impl Edge<'_> {
    fn view(&self) -> EdgeRow<'_> {
        EdgeRow {
            src_res: &self.src_res,
            src_x: self.src_x,
            src_y: self.src_y,
            dst_res: &self.dst_res,
            dst_x: self.dst_x,
            dst_y: self.dst_y,
        }
    }

    fn key(&self) -> String {
        cond_key(
            &self.src_res,
            self.src_x,
            self.src_y,
            &self.dst_res,
            self.dst_x,
            self.dst_y,
        )
    }

    fn ints(&self) -> Option<(i64, i64, i64, i64)> {
        Some((
            pyint(self.src_x)?,
            pyint(self.src_y)?,
            pyint(self.dst_x)?,
            pyint(self.dst_y)?,
        ))
    }
}

fn cond_key(sr: &str, sx: &str, sy: &str, dr: &str, dx: &str, dy: &str) -> String {
    let mut k = String::with_capacity(sr.len() + dr.len() + 16);
    for (i, p) in [sr, sx, sy, dr, dx, dy].iter().enumerate() {
        if i > 0 {
            k.push('\t');
        }
        k.push_str(p);
    }
    k
}

/// `_edge_key`'s family split: `(family, index)` or `None` on a bad index.
fn split_res(res: &str) -> Option<(&str, i64)> {
    let f = fam(res);
    Some((f, pyint(&res[f.len()..])?))
}

const SIDECAR_FIELDS: [&str; 13] = [
    "pip",
    "tier",
    "basis",
    "src_x",
    "src_y",
    "src_res",
    "dst_x",
    "dst_y",
    "dst_res",
    "sel_lo",
    "sel_hi",
    "support",
    "witness_positions",
];

const MCU_ENTRY: [(i64, i64, i64); 3] = [(14, 10, 14), (14, 12, 73), (14, 12, 21)];
const SILICON_QUALIFIED_UNSCOPED_ENTRY: [(i64, i64, i64); 1] = [(11, 4, 93)];

pub fn add_architecture(a: &mut Arch) -> Result<usize> {
    admitted_rows_empty(a)?;
    let chipdb: PathBuf = a.data.chipdb.clone();
    let data = chipdb.as_path();
    let opts = a.opts.clone();
    let env = |name: &str| opts.env_set(name);
    let env_is = |name: &str, v: &str| opts.env(name) == Some(v);
    let q32 = env_is("AGRV2K_DEVICE", "AGRV2KQ32");
    let dev_name = a.dev.name.clone();
    let mut rs = RoutingShared::default();

    // ---- edge blacklist ----
    let mut blacklist_raw: HashSet<RawEdge> = DEAD_EDGE_ANY
        .captures_iter(a.opts.env("AGRV2K_EDGE_BLACKLIST").unwrap_or(""))
        .map(|c| raw_edge(&c))
        .collect();
    if q32 {
        let banned = crate::q32::tables::BANNED_EDGES.join(";");
        blacklist_raw.extend(DEAD_EDGE_ANY.captures_iter(&banned).map(|c| raw_edge(&c)));
    }
    if q32 || a.opts.env_set("AGRV2K_PACKAGE_INPUTS") || a.opts.env_set("AGRV2K_PACKAGE_ENABLES") {
        // Only Q32 may reuse its separately validated feed hops.
        let feed: HashSet<&str> = crate::q32::tables::FEED_HOPS
            .iter()
            .map(|(p, _)| *p)
            .collect();
        let table = Table::read(&data.join("congestion_marginal_edges.csv"))?;
        for r in table.rows() {
            let Some(m) = DEAD_EDGE_FULL.captures(r.req("edge")?.trim()) else {
                continue;
            };
            let e = raw_edge(&m);
            let pip = format!("X{}Y{}_{}.X{}Y{}_{}", e.1, e.2, e.0, e.4, e.5, e.3);
            if !q32 || !feed.contains(pip.as_str()) {
                blacklist_raw.insert(e);
            }
        }
    }
    let ban_file = a
        .opts
        .env("AGRV2K_EDGE_BLACKLIST_FILE")
        .unwrap_or("")
        .to_string();
    if !ban_file.is_empty() {
        if !Path::new(&ban_file).exists() {
            bail!(
                "AGRV2K_EDGE_BLACKLIST_FILE={} does not exist; refusing to build with a silently empty cut",
                repr(&ban_file)
            );
        }
        let text = std::fs::read_to_string(&ban_file)?;
        let mut count = 0;
        for (lineno, raw) in text.split_inclusive('\n').enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some(m) = DEAD_EDGE_FULL.captures(line) else {
                bail!(
                    "{}:{}: not an edge: {} (expected <src_res>@<sx>,<sy>-><dst_res>@<dx>,<dy>)",
                    ban_file,
                    lineno + 1,
                    repr(line)
                );
            };
            blacklist_raw.insert(raw_edge(&m));
            count += 1;
        }
        a.print(format!(
            "AGRV2K arch: edge-blacklist file {ban_file} contributed {count} edge(s)"
        ));
    }
    if let Some(table) = table_if(&data.join("dead_edges_silicon.csv"))? {
        for r in table.rows() {
            let Some(m) = DEAD_EDGE_FULL.captures(r.get("edge").unwrap_or("").trim()) else {
                bail!("malformed silicon-dead edge in dead_edges_silicon.csv");
            };
            blacklist_raw.insert(raw_edge(&m));
        }
    }
    blacklist_raw.extend(unsupported_selector_edges(data)?);
    if env_is("AGRV2K_AFEXE_ABSENT", "1")
        && let Some(table) = table_if(&data.join("afexe_absent_edges.csv"))?
    {
        let mut count = 0;
        for r in table.rows() {
            let Some(m) = DEAD_EDGE_FULL.captures(r.get("edge").unwrap_or("").trim()) else {
                bail!("malformed af.exe-absent edge in afexe_absent_edges.csv");
            };
            blacklist_raw.insert(raw_edge(&m));
            count += 1;
        }
        a.print(format!(
            "AGRV2K arch: af.exe-ABSENT edges excluded ({count}): the vendor bitgen resolves no selector for them at that coordinate, in two independently constructed routes each"
        ));
    }
    if env_is("AGRV2K_COLUMN_DEAD", "1")
        && let Some(table) = table_if(&data.join("afexe_column_dead.csv"))?
    {
        for r in table.rows() {
            rs.column_dead.insert((
                field(&r, "src_res")?.trim().to_string(),
                int_field(&r, "src_idx")?,
                int_field(&r, "dx")?,
                int_field(&r, "dy")?,
                field(&r, "dst_res")?.trim().to_string(),
                int_field(&r, "dst_idx")?,
                int_field(&r, "dst_column")?,
            ));
        }
        a.print(format!(
            "AGRV2K arch: COLUMN-DEAD rules active ({} per-(template, column) cells); the vendor bitgen resolves no selector for these templates in these columns",
            rs.column_dead.len()
        ));
    }
    if !blacklist_raw.is_empty() {
        let mut sorted: Vec<&RawEdge> = blacklist_raw.iter().collect();
        sorted.sort();
        let shown: Vec<String> = sorted
            .iter()
            .take(24)
            .map(|e| repr_tuple(&[&e.0, &e.1, &e.2, &e.3, &e.4, &e.5]))
            .collect();
        let more = if sorted.len() > shown.len() {
            format!(" ... (+{} more)", sorted.len() - shown.len())
        } else {
            String::new()
        };
        a.print(format!(
            "AGRV2K arch: SILICON-DEAD EDGE BLACKLIST active ({} edge(s)): [{}]{}",
            sorted.len(),
            shown.join(", "),
            more
        ));
    }
    for e in &blacklist_raw {
        let r = EdgeRow {
            src_res: &e.0,
            src_x: &e.1,
            src_y: &e.2,
            dst_res: &e.3,
            dst_x: &e.4,
            dst_y: &e.5,
        };
        rs.edge_blacklist
            .insert(RoutingShared::norm_edge(&r).context("unparseable blacklist edge")?);
    }
    rs.mcu_first_hops = mcu_entry_first_hops(data)?;
    a.print(format!(
        "AGRV2K arch: qualified MCU entry first-hop constraints active for {} hard roots",
        rs.mcu_first_hops.len()
    ));

    // ---- qualified pad compositions ----
    let mut qualified: IndexMap<(i64, i64, i64), HashMap<String, String>> = IndexMap::new();
    if let Some(table) = table_if(&data.join("pad_output_qualified_L48.csv"))? {
        for r in table.rows() {
            let row: HashMap<String, String> = table
                .header
                .iter()
                .enumerate()
                .map(|(i, h)| (h.clone(), r.field(i).unwrap_or("").to_string()))
                .collect();
            qualified.insert(
                (
                    int_field(&r, "pad_x")?,
                    int_field(&r, "pad_y")?,
                    int_field(&r, "z")?,
                ),
                row,
            );
        }
    }
    let qint = |row: &HashMap<String, String>, k: &str| -> Result<i64> { crate::py::int(&row[k]) };
    for q in qualified.values() {
        rs.qual_approach.insert(
            (q["src_res"].clone(), qint(q, "src_x")?, qint(q, "src_y")?),
            (
                q["approach_res"].clone(),
                qint(q, "approach_x")?,
                qint(q, "approach_y")?,
            ),
        );
    }
    if let Some(table) = table_if(&data.join("pad_output_approaches_L48.csv"))? {
        for r in table.rows() {
            let key = (
                field(&r, "feed_res")?.to_string(),
                int_field(&r, "feed_x")?,
                int_field(&r, "feed_y")?,
            );
            let v = (
                field(&r, "approach_res")?.to_string(),
                int_field(&r, "approach_x")?,
                int_field(&r, "approach_y")?,
            );
            let list = rs.extra_approach.entry(key).or_default();
            if !list.contains(&v) {
                list.push(v);
            }
        }
    }
    for q in qualified.values() {
        rs.qual_terminal.insert(
            (qint(q, "pad_x")?, qint(q, "pad_y")?, qint(q, "z")?),
            qint(q, "feeder_rmux")?,
        );
        rs.qual_feed.insert(
            (
                qint(q, "pad_x")?,
                qint(q, "pad_y")?,
                qint(q, "feeder_rmux")?,
            ),
            (q["src_res"].clone(), qint(q, "src_x")?, qint(q, "src_y")?),
        );
    }

    // ---- exit-feeder whitelist ----
    let mut exit_wl: BTreeMap<(String, String, String), HashSet<(String, String, String)>> =
        BTreeMap::new();
    if !env("AGRV2K_NO_EXIT_WL")
        && let Some(table) = table_if(&data.join("exit_feeder_whitelist.csv"))?
    {
        for r in table.rows() {
            exit_wl
                .entry((
                    r.req("dst_res")?.into(),
                    r.req("dst_x")?.into(),
                    r.req("dst_y")?.into(),
                ))
                .or_default()
                .insert((
                    r.req("src_res")?.into(),
                    r.req("src_x")?.into(),
                    r.req("src_y")?.into(),
                ));
        }
        let keys: Vec<String> = exit_wl
            .keys()
            .map(|k| repr_tuple(&[&k.0, &k.1, &k.2]))
            .collect();
        a.print(format!(
            "AGRV2K arch: EXIT-FEEDER WHITELIST active for {} exit node(s): [{}]",
            exit_wl.len(),
            keys.join(", ")
        ));
    }

    // ---- conduction evidence ----
    let mut conduct: HashSet<String> = HashSet::new();
    for cf in [
        "master_conduction.csv",
        "ff2_conduction.csv",
        "harvest_conduction.csv",
        "ring_witness_conduction.csv",
        "corpus_conduction.csv",
        "vendor_recovered_edges.csv",
        "bram_vendor_recovered_exits.csv",
    ] {
        let Some(table) = table_if(&data.join(cf))? else {
            continue;
        };
        let n0 = conduct.len();
        for r in table.rows() {
            conduct.insert(cond_key(
                r.req("src_res")?,
                r.req("src_x")?,
                r.req("src_y")?,
                r.req("dst_res")?,
                r.req("dst_x")?,
                r.req("dst_y")?,
            ));
        }
        let added = conduct.len() - n0;
        a.print(format!(
            "AGRV2K arch: loaded {added} conducting edges from {cf} (+{added}, total {})",
            conduct.len()
        ));
    }
    {
        let mut conflicts: HashSet<NormEdge> = HashSet::new();
        let mut remove: Vec<String> = Vec::new();
        for k in &conduct {
            let p: Vec<&str> = k.split('\t').collect();
            let r = EdgeRow {
                src_res: p[0],
                src_x: p[1],
                src_y: p[2],
                dst_res: p[3],
                dst_x: p[4],
                dst_y: p[5],
            };
            let Some(n) = RoutingShared::norm_edge(&r) else {
                bail!("unparseable conduction edge {k:?}");
            };
            if rs.edge_blacklist.contains(&n) {
                conflicts.insert(n);
                remove.push(k.clone());
            }
        }
        if !conflicts.is_empty() {
            a.print(format!(
                "AGRV2K arch: negative evidence overrides {} conflicting positive edge(s)",
                conflicts.len()
            ));
            for k in remove {
                conduct.remove(&k);
            }
        }
    }

    let true_topo = a
        .opts
        .env("AGRV2K_TRUE_TOPO")
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let observed_only = env("AGRV2K_OBSERVED_ONLY");
    let trusted = env("AGRV2K_TRUSTED") || env("AGRV2K_CONDUCTION_GATE");
    let strict_gate = env("AGRV2K_STRICT_GATE");
    let admission = match a.opts.raw("AGRV2K_ROUTING_ADMISSION") {
        Some(v) if !v.is_empty() => v.to_string(),
        _ => "release-strict".to_string(),
    };
    if !["release-strict", "tiered", "tiered-tables"].contains(&admission.as_str()) {
        bail!(
            "AGRV2K_ROUTING_ADMISSION must be release-strict, tiered or tiered-tables, not {}",
            repr(&admission)
        );
    }
    let tiered_gate = admission != "release-strict";

    // ---- boundary admission tables ----
    let exact_bbmuxw = exact_boundary_edges(data, "BBMUXW")?;
    let mut exact_bbmux_es = exact_boundary_edges(data, "BBMUXE")?;
    exact_bbmux_es.extend(exact_boundary_edges(data, "BBMUXS")?);
    let mut ambiguous_boundary: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    ambiguous_boundary.insert(
        "BBMUXE",
        ambiguous_boundary_sources(
            &crate::routing::BBMUXE_PAIR,
            &witnessed_boundary_sources(data, "BBMUXE")?,
        ),
    );
    ambiguous_boundary.insert(
        "BBMUXS",
        ambiguous_boundary_sources(
            &crate::routing::BBMUXS_PAIR,
            &witnessed_boundary_sources(data, "BBMUXS")?,
        ),
    );
    if ambiguous_boundary.values().any(|s| !s.is_empty()) {
        let parts: Vec<String> = ambiguous_boundary
            .iter()
            .flat_map(|(f, s)| s.iter().map(move |i| format!("{f}<-RMUX{i}")))
            .collect();
        a.print(format!(
            "AGRV2K arch: boundary fallback withdrawn for unidentifiable source(s): {}",
            parts.join(", ")
        ));
    }

    // ---- wire timing ----
    rs.wt_fallback = 0.1;
    let wt_path = data.join("wire_timing_worst.json");
    if wt_path.exists() {
        let wt: Value = serde_json::from_slice(&std::fs::read(&wt_path)?)?;
        if let Some(m) = wt.get("source_max_ns").and_then(Value::as_object) {
            for (k, v) in m {
                rs.wt_source
                    .insert(k.clone(), v.as_f64().context("bad wire timing")?);
            }
        }
        rs.wt_fallback = match wt.get("fallback_max_ns") {
            Some(v) => v.as_f64().context("bad fallback_max_ns")?,
            None => rs
                .wt_source
                .values()
                .copied()
                .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
                .unwrap_or(0.1),
        };
    }
    rs.wt_margin = a.opts.number("AGRV2K_WIRE_TIMING_MARGIN")?.max(1.0);
    let mut wt_exact: HashMap<(String, String), f64> = HashMap::new();
    if !rs.wt_source.is_empty() && dev_name == "AGRV2KL48" {
        let bound = ["OMUXI", "OMUXL", "OMUXR"]
            .iter()
            .map(|n| rs.wt_source.get(*n).copied().unwrap_or(0.0))
            .fold(0.0f64, f64::max);
        match gates::load_safe_exact(data, bound) {
            Ok(e) => wt_exact = e,
            Err(e) => a.print(format!(
                "AGRV2K arch: exact wire timing disabled; conservative fallback active ({e})"
            )),
        }
    } else if !rs.wt_source.is_empty() {
        a.print(format!(
            "AGRV2K arch: exact local wire timing is L48-scoped; conservative fallback active for {dev_name}"
        ));
    }
    if !rs.wt_source.is_empty() && dev_name == "AGRV2KL48" {
        match gates::load_measured_families(data, &rs.wt_source) {
            Ok(m) => rs.wt_measured = m,
            Err(e) => a.print(format!(
                "AGRV2K arch: measured per-family wire timing disabled; conservative fallback active ({e})"
            )),
        }
    }
    if !rs.wt_source.is_empty() {
        a.print(format!(
            "AGRV2K arch: conservative vendor wire timing for {} source families (unknown fallback {:.3} ns, margin {:.3}x)",
            rs.wt_source.len(),
            rs.wt_fallback,
            rs.wt_margin
        ));
    }
    if !wt_exact.is_empty() {
        a.print(format!(
            "AGRV2K arch: certified exact local timing for {} OMUX->IMUX pairs; conservative fallback for all other routing edges",
            wt_exact.len()
        ));
    }
    if !rs.wt_measured.is_empty() {
        let mut fams: Vec<&String> = rs.wt_measured.keys().collect();
        fams.sort();
        let list: Vec<String> = fams
            .iter()
            .map(|k| format!("{k}={:.3}ns", rs.wt_measured[*k]))
            .collect();
        a.print(format!(
            "AGRV2K arch: measured per-family wire timing (one design/one part/one PVT corner evidence, NOT a characterisation) active for {} families: {}",
            rs.wt_measured.len(),
            list.join(", ")
        ));
    }
    let soft = env("AGRV2K_SOFT_PREFER");
    let soft_penalty = a.opts.number("AGRV2K_SOFT_PENALTY")?;
    let span_delay = env("AGRV2K_SPAN_DELAY");
    let span_step = a.opts.number("AGRV2K_SPAN_STEP")?;

    let mut edge_files: Vec<String> = if let Some(tt) = &true_topo {
        let base = if tt == "2" {
            "rrg_edges_true_repl.csv"
        } else {
            "rrg_edges_true.csv"
        };
        a.print(format!("AGRV2K arch: TRUE-TOPO mode -> loading {base}"));
        vec![base.into(), "rrg_omux_imux_full.csv".into()]
    } else {
        [
            "rrg_edges_full.csv",
            "rrg_omux_imux_full.csv",
            "corpus_conduction.csv",
            "vendor_recovered_edges.csv",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    };
    if env("AGRV2K_PHYSICAL_IO") && dev_name == "AGRV2KL48" {
        edge_files.push("physical_iob_edges_L48.csv".into());
    }
    if env("AGRV2K_XBAR_FULL") {
        edge_files.push("rrg_rmux_imux_full.csv".into());
        a.print("AGRV2K arch: XBAR-FULL -> adding completed RMUX->IMUX input crossbar");
    }

    // ---- selector gates ----
    let clean_sel_gate = env("AGRV2K_CLEAN_SEL_GATE");
    let decode_unique_gate = env("AGRV2K_DECODE_UNIQUE_GATE");
    let decode_unique = if decode_unique_gate {
        Some(gates::DecodeUniqueness::from_chipdb(data)?)
    } else {
        None
    };
    let alias_repair = if env_is("AGRV2K_ALIAS_REPAIR", "1") {
        Some(gates::SelectorAliasRepair::from_chipdb(data)?)
    } else {
        None
    };
    if let Some(ar) = &alias_repair
        && !ar.contested.is_empty()
    {
        a.print(format!(
            "AGRV2K arch: selector-alias repair active ({} contested rows)",
            ar.contested.len()
        ));
    }
    let clean_sel_prefer = env("AGRV2K_CLEAN_SEL_PREFER");
    let clean_sel_penalty = a.opts.number("AGRV2K_CLEAN_SEL_PENALTY")?;
    let mut clean: Option<Rc<CleanEdges>> = None;
    let mut rel: Option<Relative> = None;
    let mut rel_bram: Option<Relative> = None;
    let mut tile_typed = false;
    let mut exact_hard_boundary: HashSet<crate::io::PipKey> = HashSet::new();
    let cse = data.join("sel_edge_pairs.agdb");
    if clean_sel_gate || clean_sel_prefer {
        if !cse.exists() {
            bail!("AGRV2K_CLEAN_SEL_GATE requires chipdb/sel_edge_pairs.agdb");
        }
        let c = Rc::new(CleanEdges::load(data)?);
        let r = selectors::relative_edges(&c, false);
        rs.identity_conflicts = selectors::rmux_identity_conflicts(&c, &r);
        tile_typed = env_is("AGRV2K_TILE_TYPED_RELATIVE", "1");
        if tile_typed {
            let rb = selectors::relative_edges(&c, true);
            a.print(format!(
                "AGRV2K arch: tile-typed relative keying ON ({} BRAM-derived keys, {} conflicting)",
                rb.map.len(),
                rb.conflicts.len()
            ));
            rel_bram = Some(rb);
        }
        let csm = if clean_sel_gate {
            "gate".to_string()
        } else {
            format!("prefer +{clean_sel_penalty:.1} ns")
        };
        a.print(format!(
            "AGRV2K arch: CLEAN-SEL encoding {csm} ON ({} physical + {} unanimous relative keys; {} conflicting relative keys rejected)",
            c.len(),
            r.map.len(),
            r.conflicts.len()
        ));
        // McuAhbFeature.load_routing_metadata(chipdb_root, OPTIONS).exact_pips
        let violations = crate::validate::selector_injectivity::audit(data)?;
        let ambiguous =
            crate::validate::selector_injectivity::ambiguous_exact_pips(data, &violations)?;
        let boundary_exit_pairs: Vec<_> = crate::q32::tables::BOUNDARY_EXIT_PAIRS
            .iter()
            .map(|&((ex, ey, ef, ei, sx, sy, sf, si), (lo, hi))| {
                (
                    ((ex, ey, ef.to_string(), ei), (sx, sy, sf.to_string(), si)),
                    vec![lo, hi],
                )
            })
            .collect();
        let metadata = crate::io::mcu_ahb::load_routing_metadata(
            &a.data,
            &a.opts,
            &[],
            &ambiguous,
            q32.then_some(boundary_exit_pairs.as_slice()),
        )?;
        if !metadata.exact_pips.is_empty() {
            a.print(format!(
                "loaded {} exact protocol-valid AHB32 corridor fields",
                metadata.exact_pips.len()
            ));
        }
        exact_hard_boundary = metadata.exact_pips.keys().cloned().collect();
        clean = Some(c);
        rel = Some(r);
    }
    rs.clean_sel_gate = clean_sel_gate;
    rs.clean_gate = clean.clone();
    let empty_rel = Relative {
        map: Default::default(),
        conflicts: Default::default(),
    };
    let rel_ref: &Relative = rel.as_ref().unwrap_or(&empty_rel);
    let rel_bram_ref: &Relative = rel_bram.as_ref().unwrap_or(&empty_rel);
    let empty_clean = CleanEdges::default();
    let clean_ref: &CleanEdges = clean.as_deref().unwrap_or(&empty_clean);

    let mut bram_exit_cfg_keys: HashSet<(i64, i64)> = HashSet::new();
    if let Some(table) = table_if(&data.join("bram_pip_cfg.csv"))? {
        for r in table.rows() {
            let (s, d) = (r.req("src_res")?, r.req("dst_res")?);
            if s.starts_with("BufMUX")
                && d.starts_with("RMUX")
                && int_field(&r, "ddx")? == 0
                && int_field(&r, "ddy")? == 0
            {
                bram_exit_cfg_keys.insert((crate::py::int(&s[6..])?, crate::py::int(&d[4..])?));
            }
        }
    }
    let distance_gate = env_is("AGRV2K_DISTANCE_GATE", "1");
    if distance_gate && clean_ref.is_empty() {
        bail!(
            "AGRV2K_DISTANCE_GATE needs the clean-sel corpus; without observations there is no encoding to compare against"
        );
    }
    let adjacent_row = if env_is("AGRV2K_ADJACENT_ROW_GATE", "1") {
        let m = gates::MandatoryPips::from_chipdb(data)?;
        a.print(format!(
            "AGRV2K arch: unmodelled-adjacent-row gate ON (refuses dx=0, |dy|=1 RMUX->RMUX; {} architecture-mandated pips exempt)",
            m.pips.len()
        ));
        Some(m)
    } else {
        None
    };
    let ownership_gate = env_is("AGRV2K_OWNERSHIP_GATE", "1");
    let codeword_owner = if ownership_gate {
        let o = gates::CodewordOwnership::from_chipdb(data, clean_ref)?;
        if clean_ref.is_empty() {
            bail!(
                "AGRV2K_OWNERSHIP_GATE needs the clean-sel corpus (AGRV2K_CLEAN_SEL_GATE or AGRV2K_CLEAN_SEL_PREFER); without observations there is no ownership to enforce"
            );
        }
        a.print(format!(
            "AGRV2K arch: codeword-ownership gate ON ({} observed owners)",
            o.owners.len()
        ));
        Some(o)
    } else {
        None
    };
    let selector_certainty = if tiered_gate {
        if !(strict_gate && clean_sel_gate && trusted) {
            bail!(
                "AGRV2K_ROUTING_ADMISSION={admission} requires AGRV2K_STRICT_GATE, AGRV2K_CLEAN_SEL_GATE and a trust gate (AGRV2K_CONDUCTION_GATE or AGRV2K_TRUSTED); tier 1 is defined as the strict bar and tier 3 by the clean-sel prune, so without all three the tier labels do not mean what they say"
            );
        }
        Some(gates::SelectorCertainty::new(
            clean_ref,
            &cse,
            rel_ref,
            rel_bram_ref,
            admission == "tiered",
            ownership_gate,
            tile_typed,
            crate::routing::mesh::Mesh::new(&a.data.root),
        )?)
    } else {
        None
    };
    let mut vendor_exact_entry: HashSet<(i64, i64, i64, i64, i64, i64)> =
        [(15, 10, 92, 13, 10, 11), (14, 10, 34, 13, 10, 5)]
            .into_iter()
            .collect();
    if q32 {
        for k in crate::q32::mcu_entry_hops()?.keys() {
            vendor_exact_entry.insert((
                k.0.into(),
                k.1.into(),
                k.2.into(),
                k.3.into(),
                k.4.into(),
                k.5.into(),
            ));
        }
    }

    // FEEDBACK-TARGET restriction / XBAR dead pairs
    let mut fb_allowed: HashSet<(String, String)> = HashSet::new();
    if env("AGRV2K_FBRESTRICT")
        && let Some(table) = table_if(&data.join("ff_feedback_map.csv"))?
    {
        for r in table.rows() {
            fb_allowed.insert((
                pad_resource(r.req("omux_src")?),
                pad_resource(r.req("imux_fb")?),
            ));
        }
        a.print(format!(
            "AGRV2K arch: FEEDBACK-TARGET restriction ON ({} vendor OMUX->IMUX pairs)",
            fb_allowed.len()
        ));
    }
    let mut xbar_dead: HashSet<(String, String)> = HashSet::new();
    if env("AGRV2K_XBAR_CONDUCT")
        && let Some(table) = table_if(&data.join("xbar_dead_pips.csv"))?
    {
        for r in table.rows() {
            let (o, i) = (r.get("omux").unwrap_or(""), r.get("imux").unwrap_or(""));
            if !o.is_empty() && !i.is_empty() {
                xbar_dead.insert((pad_resource(o), pad_resource(i)));
            }
        }
        a.print(format!(
            "AGRV2K arch: XBAR conduction prune ON ({} dead intra-tile OMUX->IMUX pips blacklisted)",
            xbar_dead.len()
        ));
    }

    // ---- BRAM tables ----
    rs.bram_cov_only = !env("AGRV2K_BRAM_ALL_EDGES");
    let mut bap_allowed: HashMap<(String, String, String), HashSet<(String, String, String)>> =
        HashMap::new();
    let mut bram_bnd_rmux: HashSet<(String, String, String)> = HashSet::new();
    if env("AGRV2K_BRAM_APPROACH")
        && let Some(table) = table_if(&data.join("bram_approach.csv"))?
    {
        for r in table.rows() {
            if r.req("dst_res")?.starts_with("IMUX")
                && r.req("dst_x")? == "13"
                && r.req("dst_y")? == "4"
            {
                bram_bnd_rmux.insert((
                    r.req("src_x")?.into(),
                    r.req("src_y")?.into(),
                    r.req("src_res")?.into(),
                ));
            }
        }
        for r in table.rows() {
            let k = (
                r.req("dst_x")?.to_string(),
                r.req("dst_y")?.to_string(),
                r.req("dst_res")?.to_string(),
            );
            if bram_bnd_rmux.contains(&k) {
                bap_allowed.entry(k).or_default().insert((
                    r.req("src_x")?.into(),
                    r.req("src_y")?.into(),
                    r.req("src_res")?.into(),
                ));
            }
        }
        a.print(format!(
            "AGRV2K arch: BRAM address-approach whitelist: {} boundary RMUX(es)",
            bram_bnd_rmux.len()
        ));
    }
    if !env("AGRV2K_NO_BRAM_WL")
        && let Some(table) = table_if(&data.join("bram_wl.csv"))?
    {
        for r in table.rows() {
            if r.req("dst_res")?.starts_with("IMUX")
                && r.req("dst_x")? == "13"
                && r.req("dst_y")? == "4"
            {
                let dk = (
                    r.req("dst_x")?.to_string(),
                    r.req("dst_y")?.to_string(),
                    pad_resource(r.req("dst_res")?),
                );
                rs.bram_final_dst.insert(dk.clone());
                rs.bram_final_ok.insert((
                    r.req("src_x")?.into(),
                    r.req("src_y")?.into(),
                    pad_resource(r.req("src_res")?),
                    dk.0,
                    dk.1,
                    dk.2,
                ));
            }
        }
        a.print(format!(
            "AGRV2K arch: BRAM final-hop whitelist: {} IMUX terminals restricted to proven feeders",
            rs.bram_final_dst.len()
        ));
    }
    let bram_wl_governed = rs.bram_final_dst.clone();
    let rwc = data.join("ring_witness_conduction.csv");
    if rwc.exists() && !env("AGRV2K_NO_BRAM_DATA_WL") && !env("AGRV2K_NO_BRAM_WL") {
        let mut seen_terminal: HashSet<(String, String, String)> = HashSet::new();
        let mut data_wl = 0;
        let table = Table::read(&rwc)?;
        for r in table.rows() {
            if !(r.req("dst_x")? == "13" && r.req("dst_y")? == "4") {
                continue;
            }
            let dr = r.req("dst_res")?;
            if dr.starts_with("SeamMUX") || dr.starts_with("TileClkMUX") {
                continue;
            }
            let dk = (
                r.req("dst_x")?.to_string(),
                r.req("dst_y")?.to_string(),
                pad_resource(dr),
            );
            if bram_wl_governed.contains(&dk) {
                continue;
            }
            if !rs.bram_final_dst.contains(&dk) {
                seen_terminal.insert(dk.clone());
            }
            rs.bram_final_dst.insert(dk.clone());
            rs.bram_final_ok.insert((
                r.req("src_x")?.into(),
                r.req("src_y")?.into(),
                pad_resource(r.req("src_res")?),
                dk.0,
                dk.1,
                dk.2,
            ));
            data_wl += 1;
        }
        if !seen_terminal.is_empty() {
            a.print(format!(
                "AGRV2K arch: BRAM witnessed-feeder restriction: {} further BRAM-tile node(s) from {} ring/corpus witnesses",
                seen_terminal.len(),
                data_wl
            ));
        }
        let mut joined = 0;
        if let Some(table) = table_if(&data.join("bram_vendor_recovered_exits.csv"))? {
            for r in table.rows() {
                let dk = (
                    r.req("dst_x")?.to_string(),
                    r.req("dst_y")?.to_string(),
                    pad_resource(r.req("dst_res")?),
                );
                if rs.bram_final_dst.contains(&dk) && !bram_wl_governed.contains(&dk) {
                    rs.bram_final_ok.insert((
                        r.req("src_x")?.into(),
                        r.req("src_y")?.into(),
                        pad_resource(r.req("src_res")?),
                        dk.0,
                        dk.1,
                        dk.2,
                    ));
                    joined += 1;
                }
            }
        }
        if joined > 0 {
            a.print(format!(
                "AGRV2K arch: BRAM witnessed-feeder restriction: {joined} vendor-recovered DataOut exit(s) joined restricted terminals"
            ));
        }
    }
    let brj4 = data.join("bram_resolver.json");
    if rs.bram_cov_only && brj4.exists() {
        rs.bres = Some(serde_json::from_slice(&std::fs::read(&brj4)?)?);
    }
    if clean.as_ref().is_some_and(|c| !c.is_empty()) {
        rs.bram_obs = clean.clone();
    } else if rs.bres.is_some() && cse.exists() {
        rs.bram_obs = Some(Rc::new(CleanEdges::load(data)?));
    }
    if let Some(table) = table_if(&data.join("bram_pip_cfg.csv"))? {
        for r in table.rows() {
            rs.bram_exact_cfg.insert((
                r.req("dst_res")?.to_string(),
                r.req("src_res")?.to_string(),
                int_field(&r, "ddx")?,
                int_field(&r, "ddy")?,
            ));
        }
    }
    let node = |r: &CsvRow, side: &str| -> Result<Node> {
        Ok((
            int_field(r, &format!("{side}_x"))?,
            int_field(r, &format!("{side}_y"))?,
            pad_resource(r.req(&format!("{side}_res"))?),
        ))
    };
    if let Some(table) = table_if(&data.join("bram_portb_corridors.csv"))? {
        for r in table.rows() {
            let (s, d) = (node(&r, "src")?, node(&r, "dst")?);
            rs.corridor_ok.insert((s.clone(), d.clone()));
            if r.req("port")? == "AddressB" {
                rs.corridor_dst.insert(d);
            }
            if r.req("port")? == "DataOutB" {
                rs.corridor_src.insert(s);
            }
        }
        a.print(format!(
            "AGRV2K arch: Port-B silicon corridor: {} input + {} output terminals restricted",
            rs.corridor_dst.len(),
            rs.corridor_src.len()
        ));
    }
    for &(si, di) in &bram_exit_cfg_keys {
        rs.corridor_ok.insert((
            (13, 4, pad_resource(&format!("BufMUX{si}"))),
            (13, 4, pad_resource(&format!("RMUX{di}"))),
        ));
    }
    if env("AGRV2K_BRAM_PORTB_MCU_EXIT")
        && let Some(table) = table_if(&data.join("bram_portb_exit_corridors.csv"))?
    {
        for r in table.rows() {
            let (s, d) = (node(&r, "src")?, node(&r, "dst")?);
            rs.exit_src.insert(s.clone());
            rs.exit_ok.insert((s, d));
        }
        a.print(format!(
            "AGRV2K arch: Port-B full exit corridor: {} source nodes restricted",
            rs.exit_src.len()
        ));
    }
    if env("AGRV2K_BRAM_PORTB_EXIT")
        && let Some(table) = table_if(&data.join("bram_portb_entry_corridors.csv"))?
    {
        for r in table.rows() {
            let (s, d) = (node(&r, "src")?, node(&r, "dst")?);
            rs.entry_dst.insert(d.clone());
            rs.entry_ok.insert((s, d));
        }
        a.print(format!(
            "AGRV2K arch: Port-B full entry corridor: {} destination nodes restricted",
            rs.entry_dst.len()
        ));
    }

    // ---- physical I/O terminal tables ----
    let physical_io = env("AGRV2K_PHYSICAL_IO");
    let large_outputs = physical_io && crate::emit::device::uses_large_package_pads(&a.dev.name);
    let package_inputs = large_outputs && env("AGRV2K_PACKAGE_INPUTS");
    let ring_outputs = large_outputs && env("AGRV2K_RING_OUTPUTS");
    let mut phys_pad_term: HashMap<(i64, i64, i64), HashSet<String>> = HashMap::new();
    let mut phys_input_entry: HashMap<(i64, i64, String), HashSet<Node>> = HashMap::new();
    let mut phys_input_cont: HashMap<Node, HashSet<Node>> = HashMap::new();
    if physical_io {
        for name in ["padfeed_L48_top.csv", "padfeed_L48_left.csv"] {
            if let Some(table) = table_if(&data.join(name))? {
                for r in table.rows() {
                    phys_pad_term
                        .entry((
                            int_field(&r, "padtile_x")?,
                            int_field(&r, "padtile_y")?,
                            int_field(&r, "iomux_z")?,
                        ))
                        .or_default()
                        .insert(format!("RMUX{:02}", int_field(&r, "padfeed_rmux")?));
                }
            }
        }
        if let Some(table) = table_if(&data.join("physical_oepad_L48.csv"))? {
            for r in table.rows() {
                let (px, py) = (int_field(&r, "x")?, int_field(&r, "y")?);
                phys_pad_term
                    .entry((px, py, int_field(&r, "data_iomux")?))
                    .or_default()
                    .insert(format!("RMUX{:02}", int_field(&r, "data_rmux")?));
                phys_pad_term
                    .entry((px, py, int_field(&r, "oe_iomux")?))
                    .or_default()
                    .insert(format!("RMUX{:02}", int_field(&r, "oe_rmux")?));
            }
        }
        let hop = data.join("iomux_hop_vendor.csv");
        if hop.exists() {
            let text = std::fs::read_to_string(&hop)?;
            let filtered: String = text
                .split_inclusive('\n')
                .filter(|l| !l.trim_start().starts_with('#'))
                .collect();
            let table = Table::parse(&filtered);
            let mut verified: HashMap<(i64, i64, i64), HashSet<String>> = HashMap::new();
            for r in table.rows() {
                verified
                    .entry((
                        int_field(&r, "pad_x")?,
                        int_field(&r, "pad_y")?,
                        int_field(&r, "z")?,
                    ))
                    .or_default()
                    .insert(format!("RMUX{:02}", int_field(&r, "feeder_R")?));
            }
            phys_pad_term.extend(verified);
        }
        if large_outputs {
            if ring_outputs {
                for pad in super::device::ring_outputs(&a.dev.name).values() {
                    phys_pad_term.insert(
                        (pad.x.into(), pad.y.into(), pad.z.into()),
                        HashSet::from([format!("RMUX{:02}", pad.feeder)]),
                    );
                }
            }
            for pad in super::device::top_outputs(&a.dev.name).values() {
                phys_pad_term.insert(
                    (pad.x.into(), 13, pad.z.into()),
                    HashSet::from([format!("RMUX{:02}", pad.feeder)]),
                );
            }
        }
        if let Some(table) = table_if(&data.join("pad_input_L48.csv"))? {
            for r in table.rows() {
                phys_input_entry
                    .entry((
                        int_field(&r, "pad_x")?,
                        int_field(&r, "pad_y")?,
                        format!("InputMUX{:02}", int_field(&r, "inputmux")?),
                    ))
                    .or_default()
                    .insert((
                        int_field(&r, "dst_x")?,
                        int_field(&r, "dst_y")?,
                        format!("RMUX{:02}", int_field(&r, "dst_rmux")?),
                    ));
            }
        }
        if let Some(table) = table_if(&data.join("pad_input_route_L48.csv"))? {
            for r in table.rows() {
                phys_input_cont
                    .entry((
                        int_field(&r, "src_x")?,
                        int_field(&r, "src_y")?,
                        r.req("src_res")?.to_string(),
                    ))
                    .or_default()
                    .insert((
                        int_field(&r, "dst_x")?,
                        int_field(&r, "dst_y")?,
                        r.req("dst_res")?.to_string(),
                    ));
            }
        }
    }

    // ---- main RRG loop ----
    let hw_carry = env("AGRV2K_HW_CARRY");
    let research_unsafe_w = env("AGRV2K_RESEARCH_UNSAFE") && !q32;
    let harden_padfeed = env("AGRV2K_HARDEN_PADFEED");
    let mcu_entry_env = env("AGRV2K_MCU_ENTRY");
    let no_intra_rmux = env("AGRV2K_NO_INTRA_RMUX");
    let obs_imux = env("AGRV2K_OBS_IMUX");
    let fb_offset3 = env("AGRV2K_FB_OFFSET3");
    let mut n_pip = 0usize;
    let (mut skipped, mut dropped_enum, mut exit_pruned, mut sel_pruned, mut bram_epr) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let (
        mut decode_ambiguous,
        mut alias_repaired,
        mut owner_refused,
        mut distance_refused,
        mut adjacent_row_refused,
    ) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut tier2_rows: Vec<IndexMap<String, String>> = Vec::new();
    let mut tier2_seen: HashSet<String> = HashSet::new();
    let mut witnessed_pips: HashSet<String> = HashSet::new();
    let (mut tier_witnessed, mut tier_certain, mut tier_ambiguous) = (0i64, 0i64, 0i64);
    let mut slice_qfb_pips: HashSet<String> = HashSet::new();
    let mut carry_a_qfb_pips: HashSet<String> = HashSet::new();

    let is_trusted = |rs: &RoutingShared, e: &Edge, fname: &str| -> bool {
        if rs.is_blacklisted(&e.view()) {
            return false;
        }
        if e.source == Some("observed") {
            return true;
        }
        if !conduct.is_empty() && conduct.contains(&e.key()) {
            return true;
        }
        if strict_gate {
            return false;
        }
        if fname == "rrg_omux_imux_full.csv" {
            return true;
        }
        fam(&e.src_res) == "OMUX" && fam(&e.dst_res) == "RMUX"
    };
    let clean_sel_encodable = |e: &Edge| -> bool {
        if e.cfg.is_none_or(str::is_empty) && e.tier.unwrap_or("").ends_with("-fixed") {
            return true;
        }
        let (Some((df, di)), Some((sf, si)), Some((sx, sy, dx, dy))) =
            (split_res(&e.dst_res), split_res(&e.src_res), e.ints())
        else {
            return false;
        };
        if clean_ref.contains(dx, dy, df, di, sf, sx, sy, si) {
            return true;
        }
        let table = if tile_typed && selectors::is_bram_destination(dx, dy) {
            rel_bram_ref
        } else {
            rel_ref
        };
        if clean_ref
            .rel_key(df, di, sf, si, dx - sx, dy - sy)
            .is_some_and(|k| table.map.contains_key(&k))
        {
            return true;
        }
        if df == "RMUX" && sf == "OMUX" {
            return true;
        }
        if df == "IMUX"
            && sf == "OMUX"
            && e.src_x == e.dst_x
            && e.src_y == e.dst_y
            && (si - 1).rem_euclid(3) == 0
        {
            return true;
        }
        if (df == "RMUX" || df == "IMUX") && (sf == "BufMUX" || sf == "InputMUX") {
            let key = (
                (sx as i32, sy as i32, sf.to_string(), si as i32),
                (dx as i32, dy as i32, df.to_string(), di as i32),
            );
            if exact_hard_boundary.contains(&key) {
                return true;
            }
            if sf == "BufMUX"
                && df == "RMUX"
                && bram_exit_cfg_keys.contains(&(si, di))
                && (sx, sy) == (13, 4)
                && (dx, dy) == (13, 4)
            {
                return true;
            }
            if sf == "InputMUX" {
                if vendor_exact_entry.contains(&(dx, dy, di, sx, sy, si)) {
                    return true;
                }
                if MCU_ENTRY.contains(&(dx, dy, di))
                    || SILICON_QUALIFIED_UNSCOPED_ENTRY.contains(&(dx, dy, di))
                {
                    return true;
                }
            }
            return false;
        }
        !(matches!(df, "RMUX" | "IMUX") && matches!(sf, "RMUX" | "OMUX"))
    };
    let pip_delay = |rs: &RoutingShared, e: &Edge, fname: &str| -> f64 {
        let mut base = if span_delay {
            let span = e
                .ints()
                .map_or(0, |(sx, sy, dx, dy)| (dx - sx).abs() + (dy - sy).abs());
            0.05 + span_step * span as f64
        } else {
            let conservative = if !rs.wt_source.is_empty() {
                rs.wire_delay_ns(&e.src_res) / rs.wt_margin
            } else {
                0.1
            };
            let exact = wt_exact.get(&(
                gates::normalize_resource(&e.src_res),
                gates::normalize_resource(&e.dst_res),
            ));
            exact.copied().unwrap_or(conservative) * rs.wt_margin.max(1.0)
        };
        if soft && !is_trusted(rs, e, fname) {
            base += soft_penalty;
        }
        if clean_sel_prefer && !clean_sel_encodable(e) {
            base += clean_sel_penalty;
        }
        base
    };

    for fname in &edge_files {
        let path = data.join(fname);
        if !path.exists() {
            continue;
        }
        let table = a.data.table(&path)?;
        let col = |n: &str| table.column(n);
        let (c_sr, c_sx, c_sy, c_dr, c_dx, c_dy) = (
            col("src_res").context("src_res")?,
            col("src_x").context("src_x")?,
            col("src_y").context("src_y")?,
            col("dst_res").context("dst_res")?,
            col("dst_x").context("dst_x")?,
            col("dst_y").context("dst_y")?,
        );
        let (c_st, c_dt, c_source, c_cfg, c_tier) = (
            col("src_tile"),
            col("dst_tile"),
            col("source"),
            col("cfg"),
            col("tier"),
        );
        for r in table.rows() {
            let f = |i: usize| r.field(i).unwrap_or("");
            let (src_x, src_y, dst_x, dst_y) = (f(c_sx), f(c_sy), f(c_dx), f(c_dy));
            let src_tile = match c_st {
                Some(i) => f(i),
                None => a
                    .tile_types
                    .get(&(src_x.to_string(), src_y.to_string()))
                    .map_or("LogicTILE", String::as_str),
            };
            let dst_tile = match c_dt {
                Some(i) => f(i),
                None => a
                    .tile_types
                    .get(&(dst_x.to_string(), dst_y.to_string()))
                    .map_or("LogicTILE", String::as_str),
            };
            let opt = |c: Option<usize>| c.and_then(|i| r.field(i));
            let e = Edge {
                src_tile,
                src_x,
                src_y,
                src_res: pad_resource(f(c_sr)),
                dst_tile,
                dst_x,
                dst_y,
                dst_res: pad_resource(f(c_dr)),
                source: opt(c_source),
                cfg: opt(c_cfg),
                tier: opt(c_tier),
            };
            let (sf, df) = (fam(&e.src_res), fam(&e.dst_res));
            let s_wire = wire_name(src_x, src_y, &e.src_res);
            let t_wire = wire_name(dst_x, dst_y, &e.dst_res);
            // _slice_qfb_signature
            let qfb_z = (|| {
                if !hw_carry {
                    return None;
                }
                let (sx, sy, dx, dy) = e.ints()?;
                if sx != dx || sy != dy {
                    return None;
                }
                let s = e
                    .src_res
                    .strip_prefix("OMUX")
                    .filter(|d| d.len() == 2 && d.bytes().all(|b| b.is_ascii_digit()))?;
                let d = e
                    .dst_res
                    .strip_prefix("IMUX")
                    .filter(|d| d.len() == 2 && d.bytes().all(|b| b.is_ascii_digit()))?;
                let si: i64 = s.parse().ok()?;
                if si % 3 != 1 {
                    return None;
                }
                let z = (si - 1) / 3;
                ((0..16).contains(&z) && d.parse::<i64>().ok()? == 4 * z + 1).then_some(z)
            })();
            let carry_a = if hw_carry {
                crate::logic::carry_validate::carry_a_qfb_site(&s_wire, &t_wire)
            } else {
                None
            };
            let view = e.view();
            if rs.outside_bram_corridor(&view) {
                bram_epr += 1;
                continue;
            }
            // Large-package pad feeds are added as complete, measured pairs below.
            if large_outputs
                && (dst_y == "13"
                    || (dst_x == "0" && dst_y == "4")
                    || (ring_outputs
                        && (dst_y == "0"
                            || (matches!(dst_x, "0" | "22") && matches!(dst_y, "1" | "2" | "3")))))
                && e.dst_tile == "IOTILE"
                && matches!(df, "RMUX" | "IOMUX")
            {
                continue;
            }
            if physical_io {
                if e.dst_tile == "IOTILE" && df == "IOMUX" && sf == "RMUX" {
                    let z = crate::py::int(&e.dst_res[5..])?;
                    if let Some(want) =
                        phys_pad_term.get(&(crate::py::int(dst_x)?, crate::py::int(dst_y)?, z))
                        && !want.is_empty()
                        && !want.contains(&e.src_res)
                    {
                        skipped += 1;
                        continue;
                    }
                }
                if package_inputs
                    && e.src_tile == "IOTILE"
                    && sf == "InputMUX"
                    && (matches!(src_y, "0" | "13")
                        || (matches!(src_x, "0" | "22")
                            && matches!(src_y, "1" | "2" | "3" | "4")
                            && !(src_x == "22" && src_y == "4")))
                {
                    continue;
                }
                if e.src_tile == "IOTILE" && sf == "InputMUX" {
                    let ik = (
                        crate::py::int(src_x)?,
                        crate::py::int(src_y)?,
                        e.src_res.clone(),
                    );
                    if let Some(want) = phys_input_entry.get(&ik)
                        && !want.is_empty()
                        && !want.contains(&(
                            crate::py::int(dst_x)?,
                            crate::py::int(dst_y)?,
                            e.dst_res.clone(),
                        ))
                    {
                        skipped += 1;
                        continue;
                    }
                }
                let ck = (
                    crate::py::int(src_x)?,
                    crate::py::int(src_y)?,
                    e.src_res.clone(),
                );
                if let Some(want) = phys_input_cont.get(&ck)
                    && !want.is_empty()
                    && !want.contains(&(
                        crate::py::int(dst_x)?,
                        crate::py::int(dst_y)?,
                        e.dst_res.clone(),
                    ))
                {
                    skipped += 1;
                    continue;
                }
            }
            if rs.bram_cov_only
                && rs.has_bram_resolver()
                && dst_x == "13"
                && dst_y == "4"
                && (df == "IMUX" || df == "RMUX")
            {
                let (sx, sy, dx, dy) = e.ints().context("bad BRAM edge coordinates")?;
                if !rs.bram_resolvable(
                    &e.dst_res,
                    &e.src_res,
                    dx - sx,
                    dy - sy,
                    Some((dx, dy)),
                    Some((sx, sy)),
                ) {
                    bram_epr += 1;
                    continue;
                }
            }
            if !bram_bnd_rmux.is_empty() {
                let bnd = (dst_x.to_string(), dst_y.to_string(), e.dst_res.clone());
                if bram_bnd_rmux.contains(&bnd)
                    && !bap_allowed.get(&bnd).is_some_and(|s| {
                        s.contains(&(src_x.to_string(), src_y.to_string(), e.src_res.clone()))
                    })
                {
                    bram_epr += 1;
                    continue;
                }
            }
            if !rs.bram_final_dst.is_empty() {
                let fk = (dst_x.to_string(), dst_y.to_string(), e.dst_res.clone());
                if rs.bram_final_dst.contains(&fk)
                    && !rs.bram_final_ok.contains(&(
                        src_x.to_string(),
                        src_y.to_string(),
                        e.src_res.clone(),
                        fk.0.clone(),
                        fk.1.clone(),
                        fk.2.clone(),
                    ))
                {
                    bram_epr += 1;
                    continue;
                }
            }
            if !fb_allowed.is_empty()
                && sf == "OMUX"
                && df == "IMUX"
                && !fb_allowed.contains(&(e.src_res.clone(), e.dst_res.clone()))
            {
                skipped += 1;
                continue;
            }
            if !xbar_dead.is_empty()
                && sf == "OMUX"
                && df == "IMUX"
                && xbar_dead.contains(&(e.src_res.clone(), e.dst_res.clone()))
            {
                skipped += 1;
                continue;
            }
            if fb_offset3
                && sf == "OMUX"
                && df == "IMUX"
                && crate::py::int(&e.dst_res[4..])? % 4 != 3
            {
                skipped += 1;
                continue;
            }
            if rs.is_blacklisted(&view) {
                skipped += 1;
                continue;
            }
            if !exit_wl.is_empty() {
                let dst = (e.dst_res.clone(), dst_x.to_string(), dst_y.to_string());
                if let Some(allowed) = exit_wl.get(&dst)
                    && !allowed.contains(&(e.src_res.clone(), src_x.to_string(), src_y.to_string()))
                {
                    exit_pruned += 1;
                    continue;
                }
            }
            if sf == "IMUX" || df == "OMUX" {
                skipped += 1;
                continue;
            }
            const CONTROL: [&str; 6] = [
                "CtrlMUX",
                "TileSyncMUX",
                "TileAsyncMUX",
                "AsyncMUX",
                "ClkMUX",
                "SeamMUX",
            ];
            if [sf, df]
                .iter()
                .any(|f| CONTROL.iter().any(|c| f.ends_with(c)))
            {
                skipped += 1;
                continue;
            }
            if df.starts_with("BBMUX") && e.source != Some("observed") {
                skipped += 1;
                continue;
            }
            if let Some(refused) = ambiguous_boundary.get(df)
                && sf == "RMUX"
                && refused.contains(&crate::py::int(&e.src_res[4..])?)
                && !exact_bbmux_es.contains(&format!("{s_wire}.{t_wire}"))
            {
                skipped += 1;
                continue;
            }
            if df == "BBMUXW"
                && !(research_unsafe_w || exact_bbmuxw.contains(&format!("{s_wire}.{t_wire}")))
            {
                skipped += 1;
                continue;
            }
            if harden_padfeed
                && e.dst_tile == "IOTILE"
                && df == "RMUX"
                && e.source != Some("observed")
            {
                skipped += 1;
                continue;
            }
            if mcu_entry_env && (sf.starts_with("BufMUX") || sf.starts_with("InputMUX")) {
                skipped += 1;
                continue;
            }
            if no_intra_rmux && src_x == dst_x && src_y == dst_y && sf == "RMUX" && df == "RMUX" {
                skipped += 1;
                continue;
            }
            if clean_sel_gate && !clean_sel_encodable(&e) {
                sel_pruned += 1;
                continue;
            }
            if distance_gate && gates::distance_should_refuse(clean_ref, rel_ref, &view) {
                distance_refused += 1;
                continue;
            }
            if let Some(m) = &adjacent_row
                && gates::adjacent_row_should_refuse(m, &view)
            {
                adjacent_row_refused += 1;
                continue;
            }
            if let Some(o) = &codeword_owner
                && o.should_refuse(clean_ref, &view, e.cfg)
            {
                owner_refused += 1;
                continue;
            }
            if let Some(ar) = &alias_repair
                && ar.contested.contains(&e.key())
            {
                alias_repaired += 1;
                continue;
            }
            if let Some(du) = &decode_unique
                && du.should_refuse(&e.view(), e.cfg, e.source, &e.key())
            {
                decode_ambiguous += 1;
                continue;
            }
            if obs_imux
                && df == "IMUX"
                && fname == "rrg_edges_full.csv"
                && e.source != Some("observed")
            {
                skipped += 1;
                continue;
            }
            if observed_only && e.source != Some("observed") {
                dropped_enum += 1;
                continue;
            }
            let mut tier: Option<&str> = None;
            let mut basis: Option<gates::Basis> = None;
            if trusted {
                if qfb_z.is_some() || carry_a.is_some() {
                } else if is_trusted(&rs, &e, fname) {
                    tier = Some("witnessed");
                } else if let Some(sc) = &selector_certainty {
                    basis = if rs.is_blacklisted(&view) {
                        None
                    } else {
                        sc.classify(clean_ref, &view)?
                    };
                    if basis.is_none() {
                        dropped_enum += 1;
                        if a.wires.contains(&s_wire) && a.wires.contains(&t_wire) {
                            tier_ambiguous += 1;
                        }
                        continue;
                    }
                    tier = Some("encoding-certain");
                } else {
                    dropped_enum += 1;
                    continue;
                }
            }
            if !a.wires.contains(&s_wire) || !a.wires.contains(&t_wire) {
                skipped += 1;
                continue;
            }
            let nm = format!("{s_wire}.{t_wire}");
            if tier == Some("witnessed") {
                witnessed_pips.insert(nm.clone());
            }
            if a.seen_pips.contains(&nm) {
                continue;
            }
            let ty = if qfb_z.is_some() {
                "SLICE_QFB"
            } else if carry_a.is_some() {
                "CARRY_QFB_A"
            } else {
                "ROUTE"
            };
            let delay = pip_delay(&rs, &e, fname);
            let loc = (crate::py::int(dst_x)?, crate::py::int(dst_y)?, 0);
            a.rec
                .add_pip(nm.clone(), ty, s_wire, t_wire, delay, Some(loc));
            a.seen_pips.insert(nm.clone());
            n_pip += 1;
            if qfb_z.is_some() {
                slice_qfb_pips.insert(nm.clone());
            }
            if carry_a.is_some() {
                carry_a_qfb_pips.insert(nm.clone());
            }
            match tier {
                Some("witnessed") => tier_witnessed += 1,
                Some("encoding-certain") => tier_certain += 1,
                _ => {}
            }
            if let Some(b) = basis
                && !tier2_seen.contains(&nm)
            {
                tier2_seen.insert(nm.clone());
                let values = [
                    nm.clone(),
                    tier.unwrap_or("").to_string(),
                    b.basis.to_string(),
                    src_x.to_string(),
                    src_y.to_string(),
                    e.src_res.clone(),
                    dst_x.to_string(),
                    dst_y.to_string(),
                    e.dst_res.clone(),
                    b.sel.0.to_string(),
                    b.sel.1.to_string(),
                    b.support.to_string(),
                    b.positions.join("|"),
                ];
                tier2_rows.push(
                    SIDECAR_FIELDS
                        .iter()
                        .map(|k| k.to_string())
                        .zip(values)
                        .collect(),
                );
            }
        }
    }
    let mut mode = if observed_only {
        " [OBSERVED-ONLY]".to_string()
    } else if env("AGRV2K_CONDUCTION_GATE") {
        " [CONDUCTION-GATE: observed U conducting U closed-form]".to_string()
    } else if trusted {
        " [TRUSTED]".to_string()
    } else {
        String::new()
    };
    if soft {
        mode += &format!(
            " [SOFT-PREFER conducting, penalty={}ns]",
            a.opts.env("AGRV2K_SOFT_PENALTY").unwrap_or("30")
        );
    }
    a.print(format!(
        "AGRV2K arch: added {n_pip} pips ({skipped} skipped: endpoint absent; {dropped_enum} dropped: enumerated{mode}; {exit_pruned} exit in-edges pruned by whitelist; {sel_pruned} uncertain selector encodings pruned)"
    ));
    let _ = bram_epr;
    if tiered_gate {
        tier2_rows.retain(|row| !witnessed_pips.contains(&row["pip"]));
        let promoted = tier_certain - tier2_rows.len() as i64;
        tier_witnessed += promoted;
        a.seen_pips.record_claims();
        let mut meta: IndexMap<String, Value> = IndexMap::new();
        meta.insert("schema".into(), 1.into());
        meta.insert("tier_1_witnessed".into(), tier_witnessed.into());
        meta.insert(
            "tier_3_refused".into(),
            (sel_pruned as i64 + tier_ambiguous).into(),
        );
        meta.insert(
            "tier_3_refused_at_clean_sel_prune".into(),
            (sel_pruned as i64).into(),
        );
        meta.insert(
            "tier_3_refused_at_admission_gate".into(),
            tier_ambiguous.into(),
        );
        meta.insert(
            "tier_3_refused_at_decode_uniqueness".into(),
            (decode_ambiguous as i64).into(),
        );
        meta.insert(
            "rows_dropped_by_selector_alias_repair".into(),
            (alias_repaired as i64).into(),
        );
        meta.insert(
            "rows_refused_by_codeword_ownership".into(),
            (owner_refused as i64).into(),
        );
        meta.insert(
            "rows_refused_by_distance_encoding".into(),
            (distance_refused as i64).into(),
        );
        meta.insert(
            "rows_refused_by_adjacent_row".into(),
            (adjacent_row_refused as i64).into(),
        );
        meta.insert("decode_uniqueness_gate".into(), decode_unique_gate.into());
        meta.insert(
            "clean_sel_physical_keys".into(),
            (clean_ref.len() as i64).into(),
        );
        meta.insert(
            "clean_sel_unanimous_relative_keys".into(),
            (rel_ref.map.len() as i64).into(),
        );
        meta.insert(
            "clean_sel_conflicting_relative_keys".into(),
            (rel_ref.conflicts.len() as i64).into(),
        );
        meta.insert("admission_model".into(), admission.clone().into());
        meta.insert("device".into(), dev_name.clone().into());
        rs.tier_records = Some((tier2_rows, meta));
    }

    let tiles: Vec<((String, String), String)> = a
        .tile_types
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let logic_tiles: Vec<&(String, String)> = tiles
        .iter()
        .filter(|(_, t)| t == "LogicTILE")
        .map(|(k, _)| k)
        .collect();
    fn local<'s>(sr: &'s str, x: &'s str, y: &'s str, dr: &'s str) -> EdgeRow<'s> {
        EdgeRow {
            src_res: sr,
            src_x: x,
            src_y: y,
            dst_res: dr,
            dst_x: x,
            dst_y: y,
        }
    }

    // ---- 4b. typed ripple feedback checks ----
    if hw_carry {
        let mut expected: HashSet<String> = HashSet::new();
        for (x, y) in &logic_tiles {
            for z in 0..16 {
                let s = wire_name(x, y, &format!("OMUX{:02}", 3 * z + 1));
                let t = wire_name(x, y, &format!("IMUX{:02}", 4 * z + 1));
                if a.wires.contains(&s) && a.wires.contains(&t) {
                    expected.insert(format!("{s}.{t}"));
                }
            }
        }
        if expected != slice_qfb_pips {
            bail!(
                "hard-carry graph requires the complete typed local Q->B set (expected {}, typed {}, missing {}, extra {})",
                expected.len(),
                slice_qfb_pips.len(),
                expected.difference(&slice_qfb_pips).count(),
                slice_qfb_pips.difference(&expected).count()
            );
        }
        a.print(format!(
            "AGRV2K arch: typed {} graph-derived ripple Q->B feedback pips",
            slice_qfb_pips.len()
        ));
        let expected_a: HashSet<String> = crate::logic::carry_validate::carry_local_input_path()
            .into_iter()
            .map(|(x, y, z)| format!("X{x}Y{y}_OMUX{:02}.X{x}Y{y}_IMUX{:02}", 3 * z + 1, 4 * z))
            .collect();
        if carry_a_qfb_pips != expected_a {
            bail!("hard-carry graph requires the exact 32 typed X20 Q->A paths");
        }
        a.print(format!(
            "AGRV2K arch: typed {} bounded carry Q->A feedback pips",
            expected_a.len()
        ));
    }

    // ---- 4c. FF-feedback bridge ----
    if !env("AGRV2K_NO_FFBRIDGE") {
        let mut n_fb = 0;
        for (x, y) in &logic_tiles {
            for z in 0..16 {
                let (sr, dr) = (
                    format!("OMUX{:02}", 3 * z + 2),
                    format!("OMUX{:02}", 3 * z + 1),
                );
                let (s, t) = (wire_name(x, y, &sr), wire_name(x, y, &dr));
                if rs.is_blacklisted(&local(&sr, x, y, &dr)) {
                    continue;
                }
                if a.wires.contains(&s) && a.wires.contains(&t) {
                    let nm = format!("{s}.{t}");
                    if !a.seen_pips.contains(&nm) {
                        a.rec.add_pip(
                            nm.clone(),
                            "OMUXFB",
                            s,
                            t,
                            0.05,
                            Some((crate::py::int(x)?, crate::py::int(y)?, 0)),
                        );
                        a.seen_pips.insert(nm);
                        n_fb += 1;
                    }
                }
            }
        }
        a.print(format!(
            "AGRV2K arch: added {n_fb} FF-feedback bridge pips (OMUX[3z+2]->OMUX[3z+1])"
        ));
    }

    // ---- 4c'. OMUX(3z) presentation ----
    if !env("AGRV2K_NO_OMUX_PRESENT0") {
        let mut typed_owner: HashSet<(i64, i64, i64)> = crate::io::mcu_ahb::MCU_OUTPUT_BRIDGE_SITES
            .iter()
            .map(|&(x, y, z)| (x.into(), y.into(), z.into()))
            .collect();
        if env("AGRV2K_BRAM_TMUX9_SOURCE_PROFILE") {
            let (src, dst) = crate::clockbram::bram::BRAM_FIXED_PRESENTATION;
            if !(src.3 % 3 == 2 && dst.3 == src.3 - 2) {
                bail!("BRAM_FIXED_PRESENTATION is not an OMUX[3z+2] -> OMUX[3z] presentation");
            }
            typed_owner.insert((src.0.into(), src.1.into(), (src.3 / 3).into()));
        }
        let mut evidence: HashSet<(i64, i64, i64)> = HashSet::new();
        let table = Table::read(&data.join("omux3z_presentation_evidence.csv"))?;
        for r in table.rows() {
            if int_field(&r, "witnessed_pips")? > 0 {
                evidence.insert((
                    int_field(&r, "x")?,
                    int_field(&r, "y")?,
                    int_field(&r, "z")?,
                ));
            }
        }
        let mut n_pres = 0;
        for (x, y) in &logic_tiles {
            let (xi, yi) = (crate::py::int(x)?, crate::py::int(y)?);
            for z in 0..16i64 {
                if typed_owner.contains(&(xi, yi, z)) || !evidence.contains(&(xi, yi, z)) {
                    continue;
                }
                let (sr, dr) = (format!("OMUX{:02}", 3 * z + 2), format!("OMUX{:02}", 3 * z));
                let (s, t) = (wire_name(x, y, &sr), wire_name(x, y, &dr));
                if rs.is_blacklisted(&local(&sr, x, y, &dr)) {
                    continue;
                }
                if a.wires.contains(&s) && a.wires.contains(&t) {
                    let nm = format!("{s}.{t}");
                    if !a.seen_pips.contains(&nm) {
                        a.rec
                            .add_pip(nm.clone(), "OMUXPRES", s, t, 0.05, Some((xi, yi, 0)));
                        a.seen_pips.insert(nm);
                        n_pres += 1;
                    }
                }
            }
        }
        a.print(format!(
            "AGRV2K arch: added {n_pres} OMUX(3z) presentation pips (OMUX[3z+2]->OMUX[3z+0]; {} witnessed slices)",
            evidence.len()
        ));
    }

    // ---- local Qin ----
    for (x, y) in &logic_tiles {
        for z in 0..16i64 {
            let (sr, dr) = (
                format!("OMUX{:02}", 3 * z + 2),
                format!("IMUX{:02}", 4 * z + 2),
            );
            if rs.is_blacklisted(&local(&sr, x, y, &dr)) {
                continue;
            }
            let (s, t) = (wire_name(x, y, &sr), wire_name(x, y, &dr));
            let nm = format!("{s}.{t}");
            if a.wires.contains(&s) && a.wires.contains(&t) && !a.seen_pips.contains(&nm) {
                a.rec.add_pip(
                    nm.clone(),
                    "LOCAL_QIN",
                    s,
                    t,
                    0.01,
                    Some((crate::py::int(x)?, crate::py::int(y)?, z)),
                );
                a.seen_pips.insert(nm);
            }
        }
    }

    // ---- 4d. direct-D self-feedback ----
    let mut n_df = 0;
    for (x, y) in &logic_tiles {
        for z in 0..16i64 {
            let (sr, dr) = (
                format!("OMUX{:02}", 3 * z + 1),
                format!("IMUX{:02}", 4 * z + 3),
            );
            let (s, t) = (wire_name(x, y, &sr), wire_name(x, y, &dr));
            let nm = format!("{s}.{t}");
            if rs.is_blacklisted(&local(&sr, x, y, &dr)) {
                continue;
            }
            if a.wires.contains(&s) && a.wires.contains(&t) && !a.seen_pips.contains(&nm) {
                a.rec.add_pip(
                    nm.clone(),
                    "DIRECT_D_FB",
                    s,
                    t,
                    0.01,
                    Some((crate::py::int(x)?, crate::py::int(y)?, z)),
                );
                a.seen_pips.insert(nm);
                n_df += 1;
            }
        }
    }
    a.print(format!(
        "AGRV2K arch: added {n_df} direct-D feedback pips (OMUX[3z+1]->IMUX[4z+3])"
    ));

    // ---- 4b. package pad-feed pips ----
    if env("AGRV2K_PADFEED_TOP") {
        let only: Option<Vec<i64>> =
            match a.opts.env("AGRV2K_PADFEED_ONLY").filter(|v| !v.is_empty()) {
                Some(v) => Some(v.split(',').map(crate::py::int).collect::<Result<_>>()?),
                None => None,
            };
        let mut n_pf = 0;
        for name in ["padfeed_L48_top.csv", "padfeed_L48_left.csv"] {
            if large_outputs && name == "padfeed_L48_top.csv" {
                continue;
            }
            let Some(table) = table_if(&data.join(name))? else {
                continue;
            };
            for r in table.rows() {
                let (px, py, pz) = (
                    int_field(&r, "padtile_x")?,
                    int_field(&r, "padtile_y")?,
                    int_field(&r, "iomux_z")?,
                );
                if let Some(o) = &only
                    && *o != vec![px, py, pz]
                {
                    continue;
                }
                let (src_res, src_x, src_y) = (r.req("src_res")?, r.req("src_x")?, r.req("src_y")?);
                let (ptx, pty) = (r.req("padtile_x")?, r.req("padtile_y")?);
                let feed_rmux = int_field(&r, "padfeed_rmux")?;
                let dst_rmux = format!("RMUX{feed_rmux:02}");
                if rs.is_blacklisted(&EdgeRow {
                    src_res,
                    src_x,
                    src_y,
                    dst_res: &dst_rmux,
                    dst_x: ptx,
                    dst_y: pty,
                }) {
                    continue;
                }
                if let Some(want) = phys_pad_term.get(&(px, py, pz))
                    && !want.is_empty()
                    && !want.contains(&dst_rmux)
                {
                    continue;
                }
                if let Some(q) = qualified.get(&(px, py, pz))
                    && (
                        src_res.to_string(),
                        crate::py::int(src_x)?,
                        crate::py::int(src_y)?,
                        feed_rmux,
                    ) != (
                        q["src_res"].clone(),
                        qint(q, "src_x")?,
                        qint(q, "src_y")?,
                        qint(q, "feeder_rmux")?,
                    )
                {
                    continue;
                }
                let s = wire_name(src_x, src_y, src_res);
                let t = wire_name(ptx, pty, &dst_rmux);
                if !a.wires.contains(&s) || !a.wires.contains(&t) {
                    continue;
                }
                let nm = format!("{s}.{t}");
                if !a.seen_pips.contains(&nm) {
                    a.rec.add_pip(
                        nm.clone(),
                        "ROUTE",
                        s,
                        t.clone(),
                        rs.wire_delay(src_res),
                        Some((px, py, 0)),
                    );
                    a.seen_pips.insert(nm);
                    n_pf += 1;
                }
                let iomux = format!("IOMUX{pz:02}");
                let u = wire_name(ptx, pty, &iomux);
                let tnm = format!("{t}.{u}");
                if rs.is_blacklisted(&EdgeRow {
                    src_res: &dst_rmux,
                    src_x: ptx,
                    src_y: pty,
                    dst_res: &iomux,
                    dst_x: ptx,
                    dst_y: pty,
                }) {
                    continue;
                }
                if a.wires.contains(&u) && !a.seen_pips.contains(&tnm) {
                    a.rec.add_pip(
                        tnm.clone(),
                        "ROUTE",
                        t,
                        u,
                        rs.wire_delay(&dst_rmux),
                        Some((px, py, 0)),
                    );
                    a.seen_pips.insert(tnm);
                    n_pf += 1;
                }
            }
        }
        a.print(format!(
            "AGRV2K arch: PACKAGE PAD-FEED mode -> added {n_pf} feeder/terminal pip(s)"
        ));
        if q32 || large_outputs {
            let mut pips = if q32 {
                let vendor = crate::q32::vendor_hops(&a.data)?;
                let mut pips = crate::q32::extra_pips(&vendor);
                pips.extend(crate::q32::new_input_pips());
                pips.extend(crate::q32::terminal_pips());
                pips
            } else {
                super::device::package_outputs(&a.dev.name)
                    .values()
                    .filter(|pad| match pad {
                        super::device::PackageOutput::Top(_) => true,
                        super::device::PackageOutput::Ring(_) => ring_outputs,
                        super::device::PackageOutput::Left { .. } => false,
                    })
                    .flat_map(|pad| {
                        let [source, local, terminal] = pad.wires();
                        [(source, local.clone()), (local, terminal)]
                    })
                    .collect()
            };
            if large_outputs && env("AGRV2K_PACKAGE_ENABLES") {
                for pad in super::enables::package_enables(&a.dev.name).values() {
                    let [source, local, terminal] = pad.wires();
                    pips.extend([(source, local.clone()), (local, terminal)]);
                }
            }
            if package_inputs {
                for pad in super::inputs::package_inputs(&a.dev.name).values() {
                    let [s, t] = pad.wires();
                    pips.push((s, t));
                    // PIN_1 on L100 exits its first RMUX through this single
                    // long wire, present in the positioned selector table.
                    if (pad.x, pad.y, pad.z) == (22, 1, 4) {
                        pips.push(("X21Y1_RMUX63".into(), "X17Y1_RMUX63".into()));
                    }
                }
            }
            let mut added = 0;
            for (s, t) in pips {
                let nm = format!("{s}.{t}");
                if rs.is_edge_blacklisted_wires(&s, &t) {
                    continue;
                }
                if a.wires.contains(&s) && a.wires.contains(&t) && !a.seen_pips.contains(&nm) {
                    let m = WIRE_PREFIX
                        .captures(&t)
                        .context("bad Q32 pad pip destination")?;
                    let loc = (crate::py::int(&m[1])?, crate::py::int(&m[2])?, 0);
                    let delay = rs.wire_delay(s.split_once('_').map_or("", |p| p.1));
                    a.rec.add_pip(nm.clone(), "ROUTE", s, t, delay, Some(loc));
                    a.seen_pips.insert(nm);
                    added += 1;
                }
            }
            a.print(format!(
                "AGRV2K arch: {} pad pips -> added {added}",
                if q32 { "Q32" } else { "large-package I/O" }
            ));
        }
        if let Some(table) = table_if(&data.join("iomux_term_vendor.csv"))? {
            let mut n_it = 0;
            for r in table.rows() {
                let (sr, sx, sy, dr, dx, dy) = (
                    r.req("src_res")?,
                    r.req("src_x")?,
                    r.req("src_y")?,
                    r.req("dst_res")?,
                    r.req("dst_x")?,
                    r.req("dst_y")?,
                );
                if physical_io && fam(dr) == "IOMUX" && fam(sr) == "RMUX" {
                    let z = crate::py::int(&dr[5..])?;
                    if let Some(want) =
                        phys_pad_term.get(&(crate::py::int(dx)?, crate::py::int(dy)?, z))
                        && !want.is_empty()
                        && !want.contains(sr)
                    {
                        continue;
                    }
                }
                if rs.is_blacklisted(&EdgeRow {
                    src_res: sr,
                    src_x: sx,
                    src_y: sy,
                    dst_res: dr,
                    dst_x: dx,
                    dst_y: dy,
                }) {
                    continue;
                }
                let (s, t) = (wire_name(sx, sy, sr), wire_name(dx, dy, dr));
                if !a.wires.contains(&s) || !a.wires.contains(&t) {
                    continue;
                }
                let nm = format!("{s}.{t}");
                if a.seen_pips.contains(&nm) {
                    continue;
                }
                a.rec.add_pip(
                    nm.clone(),
                    "ROUTE",
                    s,
                    t,
                    rs.wire_delay(sr),
                    Some((crate::py::int(dx)?, crate::py::int(dy)?, 0)),
                );
                a.seen_pips.insert(nm);
                n_it += 1;
            }
            a.print(format!(
                "AGRV2K arch: added {n_it} vendor IOTILE RMUX->IOMUX terminal pip(s)"
            ));
        }
        if physical_io
            && !package_inputs
            && let Some(table) = table_if(&data.join("pad_input_L48.csv"))?
        {
            let mut n = 0;
            for r in table.rows() {
                let sr = format!("InputMUX{:02}", int_field(&r, "inputmux")?);
                let dr = format!("RMUX{:02}", int_field(&r, "dst_rmux")?);
                let (px, py, dx, dy) = (
                    r.req("pad_x")?,
                    r.req("pad_y")?,
                    r.req("dst_x")?,
                    r.req("dst_y")?,
                );
                let (s, t) = (wire_name(px, py, &sr), wire_name(dx, dy, &dr));
                let nm = format!("{s}.{t}");
                if !a.wires.contains(&s) || !a.wires.contains(&t) || a.seen_pips.contains(&nm) {
                    continue;
                }
                if rs.is_blacklisted(&EdgeRow {
                    src_res: &sr,
                    src_x: px,
                    src_y: py,
                    dst_res: &dr,
                    dst_x: dx,
                    dst_y: dy,
                }) {
                    continue;
                }
                a.rec.add_pip(
                    nm.clone(),
                    "PADIN",
                    s,
                    t,
                    rs.wire_delay(&sr),
                    Some((crate::py::int(dx)?, crate::py::int(dy)?, 0)),
                );
                a.seen_pips.insert(nm);
                n += 1;
            }
            a.print(format!(
                "AGRV2K arch: added {n} exact top-edge input-entry pip(s)"
            ));
        }
        if physical_io {
            let mut nlp = 0;
            for name in [
                "padout_L48_left_corridors.csv",
                "pad_oe_L48_left_corridors.csv",
                "pad_input_L48_left_corridors.csv",
            ] {
                // L64/L100 have separate input paths. The L48 enable path
                // also reaches X0Y4_RMUX00 from X4Y4_RMUX49, which competes
                // with the measured data path from X4Y4_RMUX26 to slot 3.
                if large_outputs && name != "padout_L48_left_corridors.csv" {
                    continue;
                }
                let Some(table) = table_if(&data.join(name))? else {
                    continue;
                };
                for r in table.rows() {
                    let (s, t) = (r.req("src_wire")?, r.req("dst_wire")?);
                    let nm = format!("{s}.{t}");
                    if !a.wires.contains(s) || !a.wires.contains(t) || a.seen_pips.contains(&nm) {
                        continue;
                    }
                    if let (Some(sm), Some(dm)) = (WIRE_PREFIX.captures(s), WIRE_PREFIX.captures(t))
                        && rs.is_blacklisted(&EdgeRow {
                            src_res: sm.get(3).unwrap().as_str(),
                            src_x: sm.get(1).unwrap().as_str(),
                            src_y: sm.get(2).unwrap().as_str(),
                            dst_res: dm.get(3).unwrap().as_str(),
                            dst_x: dm.get(1).unwrap().as_str(),
                            dst_y: dm.get(2).unwrap().as_str(),
                        })
                    {
                        continue;
                    }
                    let Some(dm) = WIRE_PREFIX.captures(t) else {
                        continue;
                    };
                    let loc = (crate::py::int(&dm[1])?, crate::py::int(&dm[2])?, 0);
                    let delay = rs.wire_delay(s.rsplit_once('_').map_or(s, |p| p.1));
                    a.rec.add_pip(nm.clone(), "PADOUT", s, t, delay, Some(loc));
                    a.seen_pips.insert(nm);
                    nlp += 1;
                }
                a.print(format!(
                    "AGRV2K arch: added {nlp} exact left-bank corridor pip(s)"
                ));
            }
        }
    }

    a.routing = rs;
    Ok(n_pip)
}
