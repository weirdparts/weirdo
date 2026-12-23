//! LogicTile mesh crossbar resolver from the decoded vendor tile template (`mesh_template.py`)
//! and the tier-2 byte-exact closed forms (`routing_tiers.py`).

use crate::csv::parse_records;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub const BASIS_CLOSED_FORM: &str = "byte-exact-closed-form";

fn block_size(fam: &str) -> Option<i64> {
    match fam {
        "RMUX" => Some(10),
        "IMUX" => Some(12),
        _ => None,
    }
}

fn nodes_per_instance(fam: &str) -> i64 {
    if fam == "RMUX" { 6 } else { 4 }
}

pub struct Mesh {
    template: PathBuf,
    table: PathBuf,
    fanin: OnceCell<HashMap<(String, i64), HashSet<i64>>>,
    lookup: OnceCell<Value>,
}

impl Mesh {
    /// `root` is the data directory.
    pub fn new(root: &std::path::Path) -> Mesh {
        Mesh {
            template: root.join("archdec_cfg").join("alta_tile_agr_cfg.csv"),
            table: root.join("engine").join("mesh_resolver_table.json"),
            fanin: OnceCell::new(),
            lookup: OnceCell::new(),
        }
    }

    fn fanin(&self) -> Result<&HashMap<(String, i64), HashSet<i64>>> {
        if let Some(f) = self.fanin.get() {
            return Ok(f);
        }
        let text = std::fs::read_to_string(&self.template)
            .with_context(|| format!("cannot read {}", self.template.display()))?;
        let mut fanin: HashMap<(String, i64), HashSet<i64>> = HashMap::new();
        for line in parse_records(&text).into_iter().skip(1) {
            if line.first().is_none_or(|c| !c.starts_with('W')) {
                continue;
            }
            for cell in &line[1..] {
                if let Some((fam, inst, sel)) = template_cell(cell.trim()) {
                    fanin.entry((fam, inst)).or_default().insert(sel);
                }
            }
        }
        Ok(self.fanin.get_or_init(|| fanin))
    }

    fn lookup(&self) -> Result<&Value> {
        if let Some(t) = self.lookup.get() {
            return Ok(t);
        }
        let value = if self.table.exists() {
            serde_json::from_slice(&std::fs::read(&self.table)?)?
        } else {
            serde_json::json!({"full": {}, "modl": {}})
        };
        Ok(self.lookup.get_or_init(|| value))
    }

    pub fn legal_sels(&self, fam: &str, inst: i64) -> Result<HashSet<i64>> {
        Ok(self
            .fanin()?
            .get(&(fam.to_string(), inst))
            .cloned()
            .unwrap_or_default())
    }

    fn require_legal_sels(&self, fam: &str, inst: i64) -> Result<HashSet<i64>> {
        let sels = self.legal_sels(fam, inst)?;
        if sels.is_empty() {
            bail!(
                "'mesh template fan-in has no entry for {fam} instance {inst} (alta_tile_agr_cfg.csv); \
                 refusing to accept a selector codeword that no fan-in check has validated'"
            );
        }
        Ok(sels)
    }

    /// `mesh_template.resolve`: absolute `(lo, hi)` sels, or None.
    pub fn resolve(
        &self,
        dst_fam: &str,
        dst_idx: i64,
        src_fam: &str,
        src_idx: i64,
        dx: i64,
        dy: i64,
    ) -> Result<Option<(i64, i64)>> {
        let Some(bs) = block_size(dst_fam) else {
            return Ok(None);
        };
        let n = nodes_per_instance(dst_fam);
        let (inst, go) = (dst_idx.div_euclid(n), dst_idx.rem_euclid(n));
        let block = go * bs;
        if dst_fam == "IMUX"
            && src_fam == "OMUX"
            && dx == 0
            && dy == 0
            && (src_idx - 1).rem_euclid(3) == 0
        {
            let (lo, hi) = xbar_omux_imux_local(src_idx, dst_idx);
            let (lo, hi) = (block + lo, block + hi);
            let ls = self.require_legal_sels("IMUX", inst)?;
            if ls.contains(&lo) && ls.contains(&hi) {
                return Ok(Some((lo, hi)));
            }
        }
        let tbl = self.lookup()?;
        let k0 = format!("{dst_fam}|{dst_idx}|{src_fam}|{src_idx}|{dx}|{dy}");
        let k1 = format!("{dst_fam}|{go}|{src_fam}|{src_idx}|{dx}|{dy}");
        let k2 = format!("{dst_fam}|{src_fam}|{dx}|{dy}|{}", src_idx.rem_euclid(16));
        let truthy = |v: Option<&Value>| -> Option<Value> {
            match v {
                None | Some(Value::Null) | Some(Value::Bool(false)) => None,
                Some(Value::Array(a)) if a.is_empty() => None,
                Some(v) => Some(v.clone()),
            }
        };
        let lp = truthy(tbl.get("L0").and_then(|t| t.get(&k0)))
            .or_else(|| truthy(tbl.get("L1").and_then(|t| t.get(&k1))))
            .or_else(|| truthy(tbl.get("L2").and_then(|t| t.get(&k2))));
        let Some(lp) = lp else { return Ok(None) };
        let pair = |i: usize| {
            lp.get(i)
                .and_then(Value::as_i64)
                .context("malformed mesh resolver entry")
        };
        let (lo, hi) = (block + pair(0)?, block + pair(1)?);
        let ls = self.require_legal_sels(dst_fam, inst)?;
        if !ls.contains(&lo) || !ls.contains(&hi) {
            return Ok(None);
        }
        Ok(Some((lo, hi)))
    }

    /// `routing_tiers.closed_form_is_legal_fanin`.
    pub fn closed_form_is_legal_fanin(
        &self,
        dst_fam: &str,
        dst_idx: i64,
        pair: (i64, i64),
    ) -> Result<bool> {
        let Some(bs) = block_size(dst_fam) else {
            return Ok(false);
        };
        let n = nodes_per_instance(dst_fam);
        let (inst, go) = (dst_idx.div_euclid(n), dst_idx.rem_euclid(n));
        let block = go * bs;
        let legal = self.legal_sels(dst_fam, inst)?;
        if legal.is_empty() {
            return Ok(false);
        }
        Ok(legal.contains(&(block + pair.0)) && legal.contains(&(block + pair.1)))
    }
}

/// `re.match(r"(CFG_[A-Za-z]+)(\d+)<(\d+)>", cell)` -> (family without `CFG_`, instance, sel).
fn template_cell(cell: &str) -> Option<(String, i64, i64)> {
    let rest = cell.strip_prefix("CFG_")?;
    let letters = rest.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
    if letters == 0 {
        return None;
    }
    let (fam, rest) = rest.split_at(letters);
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let inst: i64 = rest[..digits].parse().ok()?;
    let rest = rest[digits..].strip_prefix('<')?;
    let digits2 = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits2 == 0 || !rest[digits2..].starts_with('>') {
        return None;
    }
    Some((fam.to_string(), inst, rest[..digits2].parse().ok()?))
}

/// `_xbar_omux_imux_local`: local `(lo, hi)` of the intra-tile OMUX[3z+1] -> IMUX crossbar.
pub fn xbar_omux_imux_local(src_idx: i64, dst_idx: i64) -> (i64, i64) {
    let z = (src_idx - 1).div_euclid(3);
    let d = dst_idx.div_euclid(4);
    let lo = z.div_euclid(2) + if d < 2 * (z + 1).div_euclid(2) { 1 } else { 0 };
    (lo, 9)
}

/// `routing_tiers.closed_form_selector`.
pub fn closed_form_selector(
    dst_fam: &str,
    dst_idx: i64,
    src_fam: &str,
    src_idx: i64,
    dx: i64,
    dy: i64,
) -> Option<(i64, i64)> {
    if dst_fam == "IMUX"
        && src_fam == "OMUX"
        && dx == 0
        && dy == 0
        && (src_idx - 1).rem_euclid(3) == 0
    {
        return Some(xbar_omux_imux_local(src_idx, dst_idx));
    }
    if dst_fam == "RMUX" && src_fam == "OMUX" && matches!((dx, dy), (0, 0) | (1, 0)) {
        return Some((src_idx.div_euclid(3).rem_euclid(4), 7));
    }
    None
}
