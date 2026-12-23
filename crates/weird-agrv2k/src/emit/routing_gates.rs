//! The opt-in admission gates of `routing_tiers.py` (decode uniqueness,
//! selector-alias repair, codeword ownership, distance encoding, adjacent-row,
//! selector certainty) and the wire-timing tables of `wire_timing.py`.

use super::EdgeRow;
use crate::csv::Table;
use crate::emit::fam;
use crate::routing::agdb::{self, Parser};
use crate::routing::mesh::{Mesh, closed_form_selector};
use crate::routing::selectors::{CleanEdges, Relative, is_bram_destination};
use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

fn pyint(text: &str) -> Option<i64> {
    crate::py::int(text).ok()
}

fn key6(sr: &str, sx: &str, sy: &str, dr: &str, dx: &str, dy: &str) -> String {
    [sr, sx, sy, dr, dx, dy].join("\t")
}

/// `wire_timing.normalize_resource`.
pub fn normalize_resource(resource: &str) -> String {
    static RES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z_]+)(\d+)$").unwrap());
    match RES.captures(resource) {
        Some(c) => match c[2].parse::<u64>() {
            Ok(n) => format!("{}{n:02}", &c[1]),
            Err(_) => resource.to_string(),
        },
        None => resource.to_string(),
    }
}

/// `wire_timing.load_safe_exact`.
pub fn load_safe_exact(
    chipdb: &Path,
    conservative_omux_ns: f64,
) -> Result<HashMap<(String, String), f64>> {
    let table_path = chipdb.join("wire_timing_exact_safe.json");
    let manifest_path = chipdb.join("wire_timing_exact_safe_manifest.json");
    let read = |p: &Path| -> Result<(Value, Vec<u8>)> {
        let raw = std::fs::read(p)
            .map_err(|e| anyhow!("exact timing table unavailable or malformed: {e}"))?;
        let v = serde_json::from_slice(&raw)
            .map_err(|e| anyhow!("exact timing table unavailable or malformed: {e}"))?;
        Ok((v, raw))
    };
    let (table, raw) = read(&table_path)?;
    let (manifest, _) = read(&manifest_path)?;
    let one = Some(&Value::from(1));
    if table.get("schema") != one || manifest.get("schema") != one {
        bail!("unsupported exact timing schema");
    }
    let ns = Some(&Value::from("nanoseconds"));
    if table.get("units") != ns || manifest.get("units") != ns {
        bail!("exact timing units are not nanoseconds");
    }
    if manifest.get("table").and_then(Value::as_str) != Some("wire_timing_exact_safe.json")
        || manifest.get("table_sha256").and_then(Value::as_str)
            != Some(crate::py::sha256_hex(&raw).as_str())
    {
        bail!("exact timing table hash mismatch");
    }
    let cert = manifest
        .get("certification")
        .cloned()
        .unwrap_or(Value::Null);
    if cert.get("under_conservative") != Some(&Value::Bool(false)) {
        bail!("exact timing batch lacks a non-optimistic certification");
    }
    let entries = table.get("entries").and_then(Value::as_array);
    let expected = cert.get("public_matched_pairs").and_then(Value::as_u64);
    let Some(entries) = entries.filter(|e| Some(e.len() as u64) == expected) else {
        bail!("exact timing entry denominator mismatch");
    };
    let decoded_max = cert
        .get("decoded_slow_max_ns")
        .and_then(Value::as_f64)
        .unwrap_or(-1.0);
    if !decoded_max.is_finite() || decoded_max < 0.0 {
        bail!("invalid certified decoded delay");
    }
    if decoded_max > conservative_omux_ns {
        bail!("decoded delay exceeds its conservative comparison bound");
    }
    static OMUX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^OMUX\d{2}$").unwrap());
    static IMUX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^IMUX\d{2}$").unwrap());
    let mut exact = HashMap::new();
    for entry in entries {
        let s = normalize_resource(entry.get("src").and_then(Value::as_str).unwrap_or(""));
        let d = normalize_resource(entry.get("dst").and_then(Value::as_str).unwrap_or(""));
        let delay = entry
            .get("slow_max_ns")
            .and_then(Value::as_f64)
            .unwrap_or(-1.0);
        if !OMUX.is_match(&s) || !IMUX.is_match(&d) {
            bail!("exact timing entry is outside the certified OMUX->IMUX pattern");
        }
        if !delay.is_finite() || delay != decoded_max {
            bail!("exact timing entry differs from its certified pattern delay");
        }
        if exact.insert((s.clone(), d.clone()), delay).is_some() {
            bail!("duplicate exact timing key {s}>{d}");
        }
    }
    Ok(exact)
}

/// `wire_timing.load_measured_families`.
pub fn load_measured_families(
    chipdb: &Path,
    worst: &IndexMap<String, f64>,
) -> Result<HashMap<String, f64>> {
    let raw = std::fs::read(chipdb.join("wire_timing_measured.json"))
        .map_err(|e| anyhow!("measured wire timing table unavailable or malformed: {e}"))?;
    let table: Value = serde_json::from_slice(&raw)
        .map_err(|e| anyhow!("measured wire timing table unavailable or malformed: {e}"))?;
    if table.get("schema") != Some(&Value::from(1)) {
        bail!("unsupported measured wire timing schema");
    }
    if table.get("units").and_then(Value::as_str) != Some("nanoseconds") {
        bail!("measured wire timing units are not nanoseconds");
    }
    let Some(families) = table
        .get("families_ns")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
    else {
        bail!("measured wire timing table has no families_ns");
    };
    let mut measured = HashMap::new();
    for family in ["RMUX", "ClkMUX", "BufMUX"] {
        let Some(value) = families.get(family) else {
            continue;
        };
        let v = match value {
            Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
            _ => f64::NAN,
        };
        if !v.is_finite() || v <= 0.0 {
            bail!("measured delay for {family} is not a positive finite number");
        }
        if let Some(&w) = worst.get(family)
            && v >= w
        {
            bail!(
                "measured delay for {family} is not below its worst-case charge; refusing to treat a non-improvement as measured evidence"
            );
        }
        measured.insert(family.to_string(), v);
    }
    Ok(measured)
}

/// `routing_tiers.SelectorAliasRepair`.
pub struct SelectorAliasRepair {
    pub contested: HashSet<String>,
}

impl SelectorAliasRepair {
    pub fn from_chipdb(chipdb: &Path) -> Result<Self> {
        let path = chipdb.join("selector_alias_repair.csv");
        let mut contested = HashSet::new();
        if path.exists() {
            let t = Table::read(&path)?;
            for r in t.rows() {
                if r.get("table") != Some("rrg_edges_full.csv") {
                    continue;
                }
                contested.insert(key6(
                    r.req("src_res")?,
                    r.req("src_x")?,
                    r.req("src_y")?,
                    r.req("dst_res")?,
                    r.req("dst_x")?,
                    r.req("dst_y")?,
                ));
            }
        }
        Ok(Self { contested })
    }
}

/// `DecodeUniqueness.codeword`.
fn codeword(cfg: Option<&str>) -> Option<Vec<i64>> {
    let cfg = cfg?;
    if cfg.is_empty() || !cfg.contains('[') || !cfg.ends_with(']') {
        return None;
    }
    let inner = &cfg[cfg.find('[')? + 1..cfg.len() - 1];
    let mut v: Vec<i64> = inner
        .split(',')
        .map(|s| pyint(s).ok_or(()))
        .collect::<Result<_, _>>()
        .ok()?;
    v.sort();
    Some(v)
}

/// `routing_tiers.DecodeUniqueness`.
pub struct DecodeUniqueness {
    fanin: HashMap<(String, String, String), HashMap<Vec<i64>, i64>>,
    witnessed: HashSet<String>,
}

impl DecodeUniqueness {
    pub fn from_chipdb(chipdb: &Path) -> Result<Self> {
        let mut fanin: HashMap<(String, String, String), HashMap<Vec<i64>, i64>> = HashMap::new();
        let path = chipdb.join("rrg_edges_full.csv");
        if !path.exists() {
            return Ok(Self {
                fanin,
                witnessed: HashSet::new(),
            });
        }
        let t = Table::read(&path)?;
        for r in t.rows() {
            let Some(code) = codeword(r.get("cfg")) else {
                continue;
            };
            *fanin
                .entry((
                    r.req("dst_x")?.into(),
                    r.req("dst_y")?.into(),
                    r.req("dst_res")?.into(),
                ))
                .or_default()
                .entry(code)
                .or_default() += 1;
        }
        let mut witnessed = HashSet::new();
        for name in ["pip_usage.csv", "corpus_conduction.csv"] {
            let p = chipdb.join(name);
            if !p.exists() {
                continue;
            }
            let t = Table::read(&p)?;
            for r in t.rows() {
                witnessed.insert(key6(
                    r.req("src_res")?,
                    r.req("src_x")?,
                    r.req("src_y")?,
                    r.req("dst_res")?,
                    r.req("dst_x")?,
                    r.req("dst_y")?,
                ));
            }
        }
        Ok(Self { fanin, witnessed })
    }

    pub fn should_refuse(
        &self,
        row: &EdgeRow,
        cfg: Option<&str>,
        source: Option<&str>,
        key: &str,
    ) -> bool {
        let sharing = match codeword(cfg) {
            None => 1,
            Some(code) => self
                .fanin
                .get(&(
                    row.dst_x.to_string(),
                    row.dst_y.to_string(),
                    row.dst_res.to_string(),
                ))
                .and_then(|m| m.get(&code).copied())
                .unwrap_or(1),
        };
        if sharing <= 1 {
            return false;
        }
        !(source == Some("observed") || self.witnessed.contains(key))
    }
}

/// `routing_tiers.MandatoryPips`.
pub struct MandatoryPips {
    pub pips: HashSet<((i64, i64, String), (i64, i64, String))>,
}

impl MandatoryPips {
    pub fn from_chipdb(chipdb: &Path) -> Result<Self> {
        static WIRE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_([A-Za-z]+\d+)$").unwrap());
        let mut pips = HashSet::new();
        for name in [
            "bram_serv_write_paths.csv",
            "bram_x9_haddr_paths.csv",
            "bram_portb_entry_corridors.csv",
            "bram_x9_data4_simultaneous_paths.csv",
            "bram_site_read_paths.csv",
            "bram_portb_corridors.csv",
            "bram_portb_exit_corridors.csv",
            "bram_tmux9_source_paths.csv",
        ] {
            let p = chipdb.join(name);
            if !p.exists() {
                continue;
            }
            let t = Table::read(&p)?;
            for r in t.rows() {
                let wires: Vec<(i64, i64, String)> = (0..t.header.len().min(r.len()))
                    .filter_map(|i| {
                        let c = WIRE.captures(r.field(i)?.trim())?;
                        Some((c[1].parse().ok()?, c[2].parse().ok()?, c[3].to_string()))
                    })
                    .collect();
                for w in wires.windows(2) {
                    pips.insert((w[0].clone(), w[1].clone()));
                }
            }
        }
        Ok(Self { pips })
    }
}

/// `UnmodelledAdjacentRow.should_refuse`.
pub fn adjacent_row_should_refuse(m: &MandatoryPips, r: &EdgeRow) -> bool {
    let (Some(sx), Some(sy), Some(dx), Some(dy)) = (
        pyint(r.src_x),
        pyint(r.src_y),
        pyint(r.dst_x),
        pyint(r.dst_y),
    ) else {
        return false;
    };
    if !(r.src_res.starts_with("RMUX") && r.dst_res.starts_with("RMUX")) {
        return false;
    }
    if !(dx - sx == 0 && (dy - sy).abs() == 1) {
        return false;
    }
    !m.pips.contains(&(
        (sx, sy, r.src_res.to_string()),
        (dx, dy, r.dst_res.to_string()),
    ))
}

/// `DistanceEncoding.should_refuse`.
pub fn distance_should_refuse(clean: &CleanEdges, relative: &Relative, r: &EdgeRow) -> bool {
    if !(r.src_res.starts_with("RMUX") && r.dst_res.starts_with("RMUX")) {
        return false;
    }
    let (Some(sx), Some(sy), Some(dx), Some(dy), Some(si), Some(di)) = (
        pyint(r.src_x),
        pyint(r.src_y),
        pyint(r.dst_x),
        pyint(r.dst_y),
        pyint(&r.src_res[4..]),
        pyint(&r.dst_res[4..]),
    ) else {
        return false;
    };
    if !(2..13).contains(&sy) || !(2..13).contains(&dy) {
        return false;
    }
    let d = dy - sy;
    if d == 0 || d.abs() < 2 {
        return false;
    }
    let expected = if d < 0 {
        d.abs() + 2
    } else {
        (d.abs() - 2) % 7
    };
    if clean.contains(dx, dy, "RMUX", di, "RMUX", sx, sy, si) {
        return false;
    }
    let Some(pair) = clean
        .rel_key("RMUX", di, "RMUX", si, dx - sx, dy - sy)
        .and_then(|k| relative.map.get(&k))
    else {
        return false;
    };
    i64::from(pair.0.min(pair.1)) != expected
}

/// `routing_tiers.CodewordOwnership`.
pub struct CodewordOwnership {
    pub owners: HashMap<(i64, i64, String, i64, Vec<i64>), HashSet<(String, i64, i64, i64)>>,
    witnessed: HashSet<String>,
}

impl CodewordOwnership {
    pub fn from_chipdb(chipdb: &Path, clean: &CleanEdges) -> Result<Self> {
        let mut owners: HashMap<
            (i64, i64, String, i64, Vec<i64>),
            HashSet<(String, i64, i64, i64)>,
        > = HashMap::new();
        for (&key, &(lo, hi)) in &clean.map {
            let (dx, dy, df, di, sf, sx, sy, si) = clean.unpack(key);
            if sf == "IMUX" || sf == "TileSyncMUX" {
                continue;
            }
            owners
                .entry((
                    dx,
                    dy,
                    df.to_string(),
                    di,
                    vec![i64::from(lo), i64::from(hi)],
                ))
                .or_default()
                .insert((sf.to_string(), sx, sy, si));
        }
        let mut witnessed = HashSet::new();
        let p = chipdb.join("codeword_board_witness.csv");
        if p.exists() {
            let t = Table::read(&p)?;
            for r in t.rows() {
                witnessed.insert(key6(
                    r.req("src_res")?,
                    r.req("src_x")?,
                    r.req("src_y")?,
                    r.req("dst_res")?,
                    r.req("dst_x")?,
                    r.req("dst_y")?,
                ));
            }
        }
        Ok(Self { owners, witnessed })
    }

    pub fn should_refuse(&self, clean: &CleanEdges, r: &EdgeRow, cfg: Option<&str>) -> bool {
        let cfg = cfg.unwrap_or("");
        if !cfg.contains('[') || !cfg.ends_with(']') {
            return false;
        }
        let Some(pair) = codeword(Some(cfg)) else {
            return false;
        };
        let (df, sf) = (fam(r.dst_res), fam(r.src_res));
        if sf == "IMUX" || sf == "TileSyncMUX" {
            return false;
        }
        let (Some(dx), Some(dy), Some(di), Some(sx), Some(sy), Some(si)) = (
            pyint(r.dst_x),
            pyint(r.dst_y),
            pyint(&r.dst_res[df.len()..]),
            pyint(r.src_x),
            pyint(r.src_y),
            pyint(&r.src_res[sf.len()..]),
        ) else {
            return false;
        };
        if self.witnessed.contains(&key6(
            r.src_res, r.src_x, r.src_y, r.dst_res, r.dst_x, r.dst_y,
        )) {
            return false;
        }
        if clean.contains(dx, dy, df, di, sf, sx, sy, si) {
            return false;
        }
        match self.owners.get(&(dx, dy, df.to_string(), di, pair)) {
            Some(holders) if !holders.is_empty() => {
                !holders.contains(&(sf.to_string(), sx, sy, si))
            }
            _ => false,
        }
    }
}

/// A tier-2 admission basis (`SelectorCertainty.classify`).
pub struct Basis {
    pub basis: &'static str,
    pub sel: (i64, i64),
    pub support: i64,
    pub positions: Vec<String>,
}

/// `routing_tiers.SelectorCertainty`.
pub struct SelectorCertainty<'a> {
    relative: &'a Relative,
    relative_bram: &'a Relative,
    allow_closed_form: bool,
    enforce_ownership: bool,
    tile_typed: bool,
    mesh: Mesh,
    /// relative key -> (support, first four positions), over the clean table in file order.
    support: HashMap<(String, i64, String, i64, i64, i64), (i64, Vec<String>)>,
    closed_form_support: HashMap<(String, String), i64>,
    owner: HashMap<(i64, i64, String, i64, (i64, i64)), HashSet<(String, i64, i64, i64)>>,
}

/// The clean-edge keys in file order (`load_clean_edges` dict order).
fn clean_edge_order(
    path: &Path,
) -> Result<Vec<(i64, i64, String, i64, String, i64, i64, i64, (i64, i64))>> {
    let raw = agdb::payload(path)?;
    let mut out = Vec::new();
    agdb::walk(&raw, &["clean_edge"], |_, p: &mut Parser| {
        p.expect(b'[')?;
        if p.raw_str()? != b"T" {
            bail!("invalid tagged AGDB sequence");
        }
        let mut ints = [0i64; 6];
        let mut names = [String::new(), String::new()];
        let (mut ni, mut ii) = (0, 0);
        for f in 0..8 {
            p.expect(b',')?;
            if f == 2 || f == 4 {
                names[ni] = String::from_utf8(p.raw_str()?.to_vec())?;
                ni += 1;
            } else {
                ints[ii] = p.int()?;
                ii += 1;
            }
        }
        p.comma()?;
        p.expect(b']')?;
        p.expect(b',')?;
        p.expect(b'[')?;
        if p.raw_str()? != b"T" {
            bail!("invalid tagged AGDB sequence");
        }
        p.expect(b',')?;
        let lo = p.int()?;
        p.expect(b',')?;
        let hi = p.int()?;
        p.comma()?;
        p.expect(b']')?;
        let [n0, n1] = names;
        out.push((
            ints[0],
            ints[1],
            n0,
            ints[2],
            n1,
            ints[3],
            ints[4],
            ints[5],
            (lo, hi),
        ));
        Ok(())
    })?;
    Ok(out)
}

impl<'a> SelectorCertainty<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        _clean: &CleanEdges,
        agdb_path: &Path,
        relative: &'a Relative,
        relative_bram: &'a Relative,
        allow_closed_form: bool,
        enforce_ownership: bool,
        tile_typed: bool,
        mesh: Mesh,
    ) -> Result<Self> {
        let mut support: HashMap<(String, i64, String, i64, i64, i64), (i64, Vec<String>)> =
            HashMap::new();
        let mut closed_form_support: HashMap<(String, String), i64> = HashMap::new();
        let mut owner: HashMap<
            (i64, i64, String, i64, (i64, i64)),
            HashSet<(String, i64, i64, i64)>,
        > = HashMap::new();
        for (dx, dy, df, di, sf, sx, sy, si, pair) in clean_edge_order(agdb_path)? {
            let entry = support
                .entry((df.clone(), di, sf.clone(), si, dx - sx, dy - sy))
                .or_insert_with(|| (0, Vec::new()));
            entry.0 += 1;
            if entry.1.len() < 4 {
                entry.1.push(format!("X{dx}Y{dy}"));
            }
            if closed_form_selector(&df, di, &sf, si, dx - sx, dy - sy).is_some() {
                *closed_form_support
                    .entry((df.clone(), sf.clone()))
                    .or_default() += 1;
            }
            if enforce_ownership {
                owner
                    .entry((dx, dy, df, di, pair))
                    .or_default()
                    .insert((sf, sx, sy, si));
            }
        }
        Ok(Self {
            relative,
            relative_bram,
            allow_closed_form,
            enforce_ownership,
            tile_typed,
            mesh,
            support,
            closed_form_support,
            owner,
        })
    }

    fn owned_by_other(
        &self,
        dx: i64,
        dy: i64,
        df: &str,
        di: i64,
        pair: (i64, i64),
        source: (&str, i64, i64, i64),
    ) -> bool {
        if !self.enforce_ownership {
            return false;
        }
        match self.owner.get(&(dx, dy, df.to_string(), di, pair)) {
            Some(owners) if !owners.is_empty() => {
                !owners.contains(&(source.0.to_string(), source.1, source.2, source.3))
            }
            _ => false,
        }
    }

    pub fn classify(&self, clean: &CleanEdges, r: &EdgeRow) -> Result<Option<Basis>> {
        let (df, sf) = (fam(r.dst_res), fam(r.src_res));
        let (Some(dx), Some(dy), Some(di), Some(sx), Some(sy), Some(si)) = (
            pyint(r.dst_x),
            pyint(r.dst_y),
            pyint(&r.dst_res[df.len()..]),
            pyint(r.src_x),
            pyint(r.src_y),
            pyint(&r.src_res[sf.len()..]),
        ) else {
            return Ok(None);
        };
        if !matches!(df, "RMUX" | "IMUX") || !matches!(sf, "RMUX" | "OMUX") {
            return Ok(None);
        }
        if let Some((lo, hi)) = clean.get(dx, dy, df, di, sf, sx, sy, si) {
            return Ok(Some(Basis {
                basis: "clean-physical",
                sel: (lo.into(), hi.into()),
                support: 1,
                positions: vec![format!("X{dx}Y{dy}")],
            }));
        }
        let (ox, oy) = (dx - sx, dy - sy);
        let table = if self.tile_typed && is_bram_destination(dx, dy) {
            self.relative_bram
        } else {
            self.relative
        };
        let rk = clean.rel_key(df, di, sf, si, ox, oy);
        let pair = rk
            .and_then(|k| table.map.get(&k))
            .map(|&(a, b)| (i64::from(a), i64::from(b)));
        if let Some(pair) = pair {
            if self.owned_by_other(dx, dy, df, di, pair, (sf, sx, sy, si)) {
                return Ok(None);
            }
            let (support, positions) = self
                .support
                .get(&(df.to_string(), di, sf.to_string(), si, ox, oy))
                .cloned()
                .unwrap_or((0, Vec::new()));
            return Ok(Some(Basis {
                basis: "unanimous-relative",
                sel: pair,
                support,
                positions,
            }));
        }
        if rk.is_some_and(|k| table.conflicts.contains(&k)) {
            return Ok(None);
        }
        if !self.allow_closed_form {
            return Ok(None);
        }
        let Some(pair) = closed_form_selector(df, di, sf, si, ox, oy) else {
            return Ok(None);
        };
        if !self.mesh.closed_form_is_legal_fanin(df, di, pair)? {
            return Ok(None);
        }
        if self.owned_by_other(dx, dy, df, di, pair, (sf, sx, sy, si)) {
            return Ok(None);
        }
        Ok(Some(Basis {
            basis: "byte-exact-closed-form",
            sel: pair,
            support: self
                .closed_form_support
                .get(&(df.to_string(), sf.to_string()))
                .copied()
                .unwrap_or(0),
            positions: Vec::new(),
        }))
    }
}
