//! `features/placement_congestion.py`: refuse a routed design that uses a
//! pip listed in `congestion_marginal_edges.csv`.

use crate::csv::Table;
use crate::q32::tables::FEED_HOPS;
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

static EDGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\w+)@(-?\d+),(-?\d+)->(\w+)@(-?\d+),(-?\d+)$").expect("static pattern")
});

/// `congestion_marginal_pip_sources`: routed-JSON pip name to evidence source.
/// `device` is the process `AGRV2K_DEVICE` (Q32 drops its pad feed hops).
pub fn pip_sources(chipdb_root: &Path, device: Option<&str>) -> Result<BTreeMap<String, String>> {
    let path = chipdb_root.join("congestion_marginal_edges.csv");
    let mut sources = BTreeMap::new();
    if !path.exists() {
        return Ok(sources);
    }
    let table = Table::read(&path)?;
    for row in table.rows() {
        let edge = row.get("edge").unwrap_or("").trim();
        let Some(m) = EDGE.captures(edge) else {
            bail!(
                "malformed congestion-marginal edge in {}: {edge:?}",
                path.display()
            );
        };
        sources.insert(
            format!(
                "X{}Y{}_{}.X{}Y{}_{}",
                &m[2], &m[3], &m[1], &m[5], &m[6], &m[4]
            ),
            row.get("source").unwrap_or("").trim().to_string(),
        );
    }
    if device == Some("AGRV2KQ32") {
        for (pip, _) in FEED_HOPS {
            sources.remove(*pip);
        }
    }
    Ok(sources)
}

fn routed_pips(routing: Option<&Value>) -> Vec<&str> {
    let Some(text) = routing.and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let parts: Vec<&str> = text.split(';').collect();
    if !parts.len().is_multiple_of(3) {
        return Vec::new();
    }
    parts
        .iter()
        .skip(1)
        .step_by(3)
        .copied()
        .filter(|p| !p.is_empty())
        .collect()
}

/// `validate_document_congestion_marginal`.
pub fn validate_document(document: &Value, chipdb_root: &Path, device: Option<&str>) -> Result<()> {
    let Some(module) = document
        .get("modules")
        .and_then(|m| m.get("top"))
        .filter(|m| m.is_object())
    else {
        bail!("routed document requires exact modules['top'] for the congestion-marginal check");
    };
    let banned = pip_sources(chipdb_root, device)?;
    if banned.is_empty() {
        return Ok(());
    }
    let Some(netnames) = module.get("netnames").and_then(Value::as_object) else {
        return Ok(());
    };
    let mut hits: Vec<(&str, &str)> = Vec::new();
    for (name, net) in netnames {
        let Some(attrs) = net.get("attributes").and_then(Value::as_object) else {
            continue;
        };
        for pip in routed_pips(attrs.get("ROUTING")) {
            if banned.contains_key(pip) {
                hits.push((name, pip));
            }
        }
    }
    if hits.is_empty() {
        return Ok(());
    }
    let shown = &hits[..hits.len().min(8)];
    let detail = shown
        .iter()
        .map(|(n, p)| format!("net {} uses {p}", crate::front::pcf::py_repr(n)))
        .collect::<Vec<_>>()
        .join("; ");
    let more = if hits.len() > shown.len() {
        format!(" (+{} more)", hits.len() - shown.len())
    } else {
        String::new()
    };
    let classes: std::collections::BTreeSet<&str> = hits
        .iter()
        .map(|(_, p)| {
            let src = banned[*p].as_str();
            src.rsplit_once('_').map_or(src, |(a, _)| a)
        })
        .collect();
    let mut reasons: Vec<&str> = Vec::new();
    for (class, reason) in [
        (
            "board_congestion",
            "board-confirmed congestion-marginal pip(s) conduct in isolation (ring/corpus witnessed) but failed on silicon as the forced sole route into a scarce corner-tile IMUX terminal (2x-rate / 0-edges, twice-confirmed; see qualification/x20y12_congestion_marginal_evidence.jsonl)",
        ),
        (
            "unproven_shape",
            "never-proven pip shape(s): no board-passing open image or qualified fixture uses this source/destination mux pair and offset anywhere on the device, and every silicon-failing default image of the 2026-09-29 stronger holdouts used one (see qualification/unproven_shape_refusal_20260929.json)",
        ),
        (
            "board_pair",
            "pip(s) isolated by a same-placement pass/fail board comparison (see qualification/unproven_shape_refusal_20260929.json)",
        ),
        (
            "afexe_absent_board",
            "pip(s) unknown to the vendor router and board-proven wrong: af.exe's bitgen writes nothing for this hop, and a board bisection isolated it as the single cause of silently wrong images (see qualification/afexe_absent_refusal_20260929.json)",
        ),
        (
            "afexe_absent",
            "pip(s) unknown to the vendor router: af.exe's bitgen writes nothing for this hop at this position, so our selector codeword has no confirmed source (see qualification/afexe_absent_refusal_20260929.json)",
        ),
        (
            "afexe_codeword_conflict",
            "pip(s) whose emitted selector the vendor bitgen assigns to a different source or writes differently, so the route would not connect as modelled (see qualification/afexe_absent_refusal_20260929.json)",
        ),
    ] {
        if classes.contains(class) {
            reasons.push(reason);
        }
    }
    if reasons.is_empty() {
        reasons.push("pip(s) listed in chipdb/congestion_marginal_edges.csv");
    }
    bail!(
        "routed design uses {} refused pip use(s): {detail}{more} -- {}. Refusing to emit a bitstream that may read back wrong on real hardware. Retry with a different --seed/--cap so the placer/router is not forced through this pip, or investigate why no alternative route was available.",
        hits.len(),
        reasons.join("; ")
    )
}
