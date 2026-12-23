//! The place-and-route escalation ladder's bookkeeping: the attempt order
//! (`cli._uarch_attempts`), per-attempt outcomes and logs, the failure
//! classifiers `cli.py` applies to nextpnr's log, and the cross-attempt
//! summary of `engine/attempt_ladder.py` and `engine/router2_diagnostics.py`.

use crate::pnr::FailureKind;
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The marker the build appends to a timed-out attempt's log.
pub const TIME_LIMIT_MARKER: &str = "place&route time limit exceeded";

/// An attempt's classified outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// `ROUTED`.
    Routed,
    /// `ROUTED_UNSAFE`: routed through a refused congestion-marginal pip.
    RoutedUnsafe,
    /// `ROUTED_TIMING_FAILED`.
    TimingFailed,
    /// `NOT_ROUTED`.
    NotRouted,
    /// `ABORTED`.
    Aborted,
    /// `NONRETRYABLE`.
    Nonretryable,
}

impl Outcome {
    /// The tag `attempt_ladder.py` records.
    pub fn tag(self) -> &'static str {
        match self {
            Outcome::Routed => "ROUTED",
            Outcome::RoutedUnsafe => "ROUTED_UNSAFE",
            Outcome::TimingFailed => "ROUTED_TIMING_FAILED",
            Outcome::NotRouted => "NOT_ROUTED",
            Outcome::Aborted => "ABORTED",
            Outcome::Nonretryable => "NONRETRYABLE",
        }
    }
}

/// One rung as actually run (`AttemptRecord`).
#[derive(Clone, Debug)]
pub struct AttemptRecord {
    /// 1-based, in run order.
    pub index: usize,
    /// Tiles cap (0: analytic placement).
    pub cap: i64,
    /// Placement seed.
    pub seed: String,
    /// `fanout_split` limit (0: off).
    pub fanout: i64,
    /// Classified outcome.
    pub outcome: Outcome,
    /// Retained routing and timing events.
    pub status: crate::pnr::RouteStatus,
    /// The full captured log.
    pub log: String,
}

/// A terminal failure signature.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Signature {
    /// `ARC_FAILURE`, `ABORTED`, `NONRETRYABLE`, `TIMING`, `PLACEMENT_TIMING`,
    /// `ROUTE_STALL`, `PLACEMENT`, `ROUTE_SAFETY`, a pre-routing stage
    /// (`PACKING`, ...) or `OTHER`.
    pub kind: String,
    /// Grouping key.
    pub key: String,
    /// One-line description.
    pub detail: String,
}

fn sig(kind: &str, key: &str, detail: impl Into<String>) -> Signature {
    Signature {
        kind: kind.into(),
        key: key.into(),
        detail: detail.into(),
    }
}

/// `_uarch_attempts`: the deterministic (cap, fanout) order.
pub fn uarch_attempts(
    requested_cap: i64,
    maxfo: i64,
    split_first: bool,
    heap_first: bool,
    memory_lowered: bool,
) -> Vec<(i64, i64)> {
    let caps: BTreeSet<i64> = [2, 4, 8, requested_cap].into_iter().collect();
    let caps: Vec<i64> = caps.into_iter().collect();
    let mut attempts: Vec<(i64, i64)> = caps.iter().map(|&c| (c, 0)).collect();
    attempts.push((0, 0));
    let mut fos: Vec<i64> = Vec::new();
    for fo in [16, 8, 4, maxfo] {
        if fo > 0 && !fos.contains(&fo) {
            fos.push(fo);
        }
    }
    let split_caps: BTreeSet<i64> = [requested_cap, *caps.last().unwrap()].into_iter().collect();
    for &fo in &fos {
        for &cap in &split_caps {
            attempts.push((cap, fo));
        }
    }
    if heap_first {
        attempts.retain(|a| *a != (0, 0));
        attempts.insert(0, (0, 0));
    }
    if split_first || memory_lowered {
        let preferred = (requested_cap, 16);
        attempts.retain(|a| *a != preferred);
        attempts.insert(0, preferred);
    }
    attempts
}

/// `_uarch_placement_seeds`.
pub fn placement_seeds(
    generic_place: bool,
    route_seeds: &[String],
    requested: Option<u32>,
) -> Vec<String> {
    if let Some(seed) = requested {
        return vec![seed.to_string()];
    }
    if generic_place {
        ["1", "2", "3", "4"].iter().map(|s| s.to_string()).collect()
    } else {
        route_seeds.to_vec()
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static pattern")
}

static CARRY_SEED: LazyLock<Regex> =
    LazyLock::new(|| re(r"Unable to find legal placement for cell '\$CARRY_SEED"));
static ENABLE_CLUSTER: LazyLock<Regex> =
    LazyLock::new(|| re(r"clock-enable cluster '.*' has no legal same-tile slot assignment"));
static CARRY_GRAPH: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?m)^ERROR: agrv2k: CARRY_GRAPH_INFEASIBLE:"));

/// `_carry_seed_unplaceable`.
pub fn carry_seed_unplaceable(log: &str) -> bool {
    CARRY_SEED.is_match(log)
}

/// `_enable_cluster_unplaceable`.
pub fn enable_cluster_unplaceable(log: &str) -> bool {
    ENABLE_CLUSTER.is_match(log)
}

/// `_unmappable_cell_type`.
pub fn unmappable_cell_type(log: &str) -> bool {
    log.contains("no BELs remaining to implement cell type '")
}

/// `_malformed_register_input`.
pub fn malformed_register_input(log: &str) -> bool {
    log.contains("relative cluster rejects malformed register input on '")
}

/// `_bram_pin_unreachable`.
pub fn bram_pin_unreachable(log: &str) -> bool {
    log.contains("no gated-graph slice output reaches dynamic BRAM pin")
}

/// `_nonretryable_uarch_failure`.
pub fn nonretryable_uarch_failure(log: &str) -> bool {
    [
        "dedicated carry requires",
        "malformed or branched carry graph",
        "dedicated carry contains no chain head",
        "fabric AHB master request control",
        "fabric AHB HADDR[2]",
        "fabric AHB HADDR[29]",
        "fabric AHB request payload",
    ]
    .iter()
    .any(|m| log.contains(m))
}

/// `_nextpnr_aborted` (the in-process run has no crash exit codes).
pub fn aborted(log: &str) -> bool {
    let text = log.to_lowercase();
    text.contains("terminate called after throwing") || text.contains("assertion failure:")
}

/// The `CARRY_GRAPH_INFEASIBLE` refusal line.
pub fn carry_graph_infeasible(log: &str) -> bool {
    CARRY_GRAPH.is_match(log)
}

/// `_route_and_timing_succeeded`.
pub fn route_and_timing_succeeded(log: &str, returncode: i32, require_fmax: bool) -> bool {
    crate::pnr::RouteStatus::from_log(log).succeeded(returncode, require_fmax)
}

/// A parsed router2 "Failed to route arc" message (`RouteArcFailure`).
pub struct ArcFailure {
    /// Net name.
    pub net: String,
    /// Source wire.
    pub src: String,
    /// Sink wire.
    pub dst: String,
}

static ARC_FAILURE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?m)Failed to route arc (\d+)\.(\d+) of net '(.*?)', from (\S+) to (.+?)\.\s*$")
});
static TERMINAL_STAGE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(Loading|Packing|Placing) design failed\."));

/// `parse_last_route_arc_failure`.
pub fn last_route_arc_failure(log: &str) -> Option<ArcFailure> {
    ARC_FAILURE.captures_iter(log).last().map(|c| ArcFailure {
        net: c[3].to_string(),
        src: c[4].to_string(),
        dst: c[5].to_string(),
    })
}

/// `detect_pre_routing_failure`: (stage, reason or raw text).
pub fn pre_routing_failure(log: &str) -> Option<(String, String)> {
    let m = TERMINAL_STAGE.captures_iter(log).last()?;
    let whole = m.get(0).unwrap();
    let stage = m[1].to_lowercase();
    let line_start = log[..whole.start()].rfind('\n').map_or(0, |i| i + 1);
    let mut reason = None;
    for line in log[..line_start].lines().rev() {
        let stripped = line.trim();
        if stripped.is_empty() {
            continue;
        }
        if stripped.starts_with("ERROR:") {
            reason = Some(stripped.to_string());
        }
        break;
    }
    Some((stage, reason.unwrap_or_else(|| whole.as_str().to_string())))
}

/// Compatibility only. Live attempts report typed refusals directly.
pub(crate) fn historical_failure(log: &str) -> Option<FailureKind> {
    use FailureKind::*;
    if nonretryable_uarch_failure(log) {
        return Some(Hardware);
    }
    if carry_graph_infeasible(log) {
        return Some(CarryGraph);
    }
    if carry_seed_unplaceable(log) {
        return Some(CarrySeed);
    }
    if enable_cluster_unplaceable(log) {
        return Some(EnableCluster);
    }
    if unmappable_cell_type(log) {
        return Some(NoBels);
    }
    if malformed_register_input(log) {
        return Some(RegisterInput);
    }
    if last_route_arc_failure(log).is_some() {
        return Some(Arc);
    }
    if log.contains("Unable to find legal placement for all cells") {
        return Some(PlacementLimit);
    }
    if log.contains("agrv2k: witnessed MCU Region ") && log.contains(" free slice BELs for a ") {
        return Some(RegionCapacity);
    }
    let errors: Vec<&str> = log
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("ERROR:"))
        .collect();
    let compaction = "ERROR: agrv2k: compaction requires a legal initial placement (";
    if !errors.is_empty()
        && !log.contains("Routing complete")
        && errors
            .iter()
            .all(|l| l.starts_with(compaction) && l.ends_with(')'))
    {
        return Some(Placement);
    }
    if [
        "Placing design failed.",
        "Unable to place cell",
        "Unable to find legal placement for cell",
        "Unable to find legal placement for all cells",
        "has no legal same-tile slot assignment",
    ]
    .iter()
    .any(|m| log.contains(m))
    {
        return Some(Placement);
    }
    None
}

/// `_signature_for`.
pub fn signature_for(r: &AttemptRecord) -> Option<Signature> {
    match r.outcome {
        Outcome::Routed => return None,
        Outcome::RoutedUnsafe => {
            return Some(sig(
                "ROUTE_SAFETY",
                "CONGESTION_MARGINAL",
                "routed through a known unsafe congestion-marginal pip",
            ));
        }
        Outcome::Aborted => {
            return Some(sig(
                "ABORTED",
                "ABORTED",
                "nextpnr aborted (assertion/exception)",
            ));
        }
        Outcome::Nonretryable => {
            return Some(sig(
                "NONRETRYABLE",
                "NONRETRYABLE",
                "nextpnr rejected a deterministic hardware constraint",
            ));
        }
        _ => {}
    }
    if r.status.failure == Some(FailureKind::Arc) {
        let Some(f) = last_route_arc_failure(&r.log) else {
            return Some(sig("ARC_FAILURE", "ARC_FAILURE", "could not route a net"));
        };
        return Some(sig(
            "ARC_FAILURE",
            &f.net,
            format!("net '{}' ({} -> {})", f.net, f.src, f.dst),
        ));
    }
    if r.outcome == Outcome::TimingFailed && r.status.placement_miss {
        return Some(sig(
            "PLACEMENT_TIMING",
            "PLACEMENT_TIMING",
            "the placement misses the timing target before routing",
        ));
    }
    if r.outcome == Outcome::NotRouted && r.status.stalled {
        return Some(sig(
            "ROUTE_STALL",
            "ROUTE_STALL",
            "routing stalled on overused wires; the placement is probably unroutable",
        ));
    }
    if r.outcome == Outcome::TimingFailed {
        return Some(sig(
            "TIMING",
            "TIMING",
            "routed, but the timing target was not met",
        ));
    }
    let placement = || {
        sig(
            "PLACEMENT",
            "PLACEMENT",
            "placement failed before routing; inspect placement legality diagnostics",
        )
    };
    if r.status.failure.is_some_and(FailureKind::is_placement) {
        return Some(placement());
    }
    if let Some((stage, reason)) = pre_routing_failure(&r.log) {
        let upper = stage.to_uppercase();
        return Some(sig(
            &upper,
            &upper,
            format!("{stage} failed before routing: {reason}"),
        ));
    }
    Some(sig(
        "OTHER",
        "OTHER",
        "implementation did not complete (failure stage undetermined)",
    ))
}

/// `LadderSummary`.
pub struct Summary {
    /// Attempts run.
    pub total: usize,
    /// Any attempt routed.
    pub succeeded: bool,
    /// Signatures, most common first (ties in first-seen order).
    pub signature_counts: Vec<(Signature, usize)>,
    /// Attempt indices per signature.
    pub signature_attempts: Vec<(Signature, Vec<usize>)>,
    /// Position of the representative attempt in the records.
    pub representative: Option<usize>,
    /// Its signature.
    pub representative_signature: Option<Signature>,
    /// Every failing attempt had its own signature.
    pub all_distinct: bool,
}

/// `summarize_ladder`.
pub fn summarize(records: &[AttemptRecord]) -> Option<Summary> {
    if records.is_empty() {
        return None;
    }
    let succeeded = records.iter().any(|r| r.outcome == Outcome::Routed);
    let failing: Vec<usize> = (0..records.len())
        .filter(|&i| records[i].outcome != Outcome::Routed)
        .collect();
    let mut sigs: Vec<(usize, Signature)> = Vec::new();
    let mut counts: Vec<(Signature, usize)> = Vec::new();
    let mut attempts: Vec<(Signature, Vec<usize>)> = Vec::new();
    for &i in &failing {
        let s = signature_for(&records[i]).expect("failing attempt has a signature");
        match counts.iter_mut().find(|(k, _)| *k == s) {
            Some(e) => e.1 += 1,
            None => counts.push((s.clone(), 1)),
        }
        match attempts.iter_mut().find(|(k, _)| *k == s) {
            Some(e) => e.1.push(records[i].index),
            None => attempts.push((s.clone(), vec![records[i].index])),
        }
        sigs.push((i, s));
    }
    // Counter.most_common: stable for ties.
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    let all_distinct =
        failing.len() > 1 && !counts.is_empty() && counts.iter().all(|(_, c)| *c == 1);
    let mut representative = None;
    if let Some((top, _)) = counts.first() {
        representative = if all_distinct {
            failing.last().copied()
        } else {
            sigs.iter().rev().find(|(_, s)| s == top).map(|(i, _)| *i)
        };
    }
    let representative_signature =
        representative.and_then(|r| sigs.iter().find(|(i, _)| *i == r).map(|(_, s)| s.clone()));
    Some(Summary {
        total: records.len(),
        succeeded,
        signature_counts: counts,
        signature_attempts: attempts,
        representative,
        representative_signature,
        all_distinct,
    })
}

/// `format_ladder_summary`.
pub fn format_summary(
    summary: Option<&Summary>,
    records: &[AttemptRecord],
    attempts_dir: Option<&Path>,
) -> Option<String> {
    let s = summary?;
    if s.total == 0 {
        return None;
    }
    if s.total == 1 {
        s.representative?;
        return Some(
            "[build] escalation ladder: 1 attempt ran (no escalation was attempted) -- not enough attempts to identify a recurring failure signature."
                .into(),
        );
    }
    if s.signature_counts.is_empty() {
        return None;
    }
    let mut lines = vec![format!(
        "[build] escalation ladder: {} attempts, 0 routed to completion",
        s.total
    )];
    if s.all_distinct {
        lines.push(format!(
            "[build] every failing attempt had a DIFFERENT terminal signature ({} distinct across {} attempts) -- no single arc recurs. This disagreement is itself the finding: the ladder's failure is unstable across cap/seed/fanout, not one reproducible arc.",
            s.signature_counts.len(),
            s.total
        ));
    } else {
        lines.push("[build] terminal failure signatures (most common first):".into());
        for (sg, count) in &s.signature_counts {
            let idxs = s
                .signature_attempts
                .iter()
                .find(|(k, _)| k == sg)
                .map(|(_, v)| {
                    v.iter()
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            lines.push(format!("    {count}x  {}  (attempts {idxs})", sg.detail));
        }
    }
    if let (Some(ri), Some(rep_sig)) = (s.representative, &s.representative_signature) {
        let r = &records[ri];
        let rep_count = s
            .signature_counts
            .iter()
            .find(|(k, _)| k == rep_sig)
            .map_or(1, |(_, c)| *c);
        let failing_total = s.total - usize::from(s.succeeded);
        let qualifier = if s.all_distinct {
            format!("last of {} disagreeing attempts", s.total)
        } else {
            format!("recurs {rep_count}/{failing_total} failing attempts")
        };
        lines.push(format!(
            "[build] most representative failure ({qualifier}): {}, attempt {} (cap={} seed={} fanout={})",
            rep_sig.detail,
            r.index,
            r.cap,
            r.seed,
            if r.fanout == 0 { "off".to_string() } else { r.fanout.to_string() }
        ));
    }
    if let Some(dir) = attempts_dir {
        lines.push(format!("[build] per-attempt logs: {}", dir.display()));
    }
    Some(lines.join("\n"))
}

/// `write_attempt_log`: best effort.
pub fn write_attempt_log(dir: &Path, r: &AttemptRecord) -> Option<PathBuf> {
    let fo = if r.fanout == 0 {
        "off".to_string()
    } else {
        r.fanout.to_string()
    };
    let path = dir.join(format!(
        "attempt_{:02}_cap{}_seed{}_maxfo{}.log",
        r.index, r.cap, r.seed, fo
    ));
    let text = format!(
        "# attempt {} cap={} seed={} fanout={} outcome={}\n\n{}",
        r.index,
        r.cap,
        r.seed,
        fo,
        r.outcome.tag(),
        r.log
    );
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// Any attempt hit its time limit.
pub fn any_timed_out(records: &[AttemptRecord]) -> bool {
    records.iter().any(|r| r.status.timed_out)
}

/// Placements HeAP tries per requested seed: the seed itself, then variants
/// with other random streams while a placement fails to route or to meet
/// its timing target.
pub const BASE_HEAP_VARIANTS: u64 = 12;
/// After the baseline variants, retry the first four random streams with
/// spatial routing feedback. Earlier successful placements keep their order.
pub const HEAP_VARIANTS: u64 = BASE_HEAP_VARIANTS + 4;

/// How many logic levels from a processor lane the packer keeps in the
/// lane's region when `AGRV2K_MCU_CONE_DEPTH` is unset (`constrain_mcu_regions`).
pub const MCU_CONE_DEPTH: i64 = 8;

/// HeAP could not legalise a placement whose processor-fed cones are held
/// in regions: narrower cones leave the cells room elsewhere.
pub fn mcu_cones_overfull(r: &AttemptRecord) -> bool {
    r.cap == 0
        && r.outcome == Outcome::NotRouted
        && (r.status.failure == Some(FailureKind::RegionCapacity)
            || (r.status.mcu_regions && r.status.failure == Some(FailureKind::PlacementLimit)))
}

/// HeAP's spreading target for the odd variants: emptier tiles leave more
/// routing per cell, which ends the congestion stalls of dense placements.
pub fn spread_beta(beta: f32) -> f32 {
    ((beta - 0.2) * 100.0).round().max(50.0) / 100.0
}

/// Whether another placement could succeed where `r` failed: it routed but
/// missed timing, or the router gave up on congestion.
pub fn another_placement_worthwhile(r: &AttemptRecord) -> bool {
    !r.status.timed_out
        && match r.outcome {
            Outcome::TimingFailed => !r.status.no_fmax,
            Outcome::NotRouted => r.status.stalled || r.status.failure == Some(FailureKind::Arc),
            _ => false,
        }
}

/// `_tile_compaction_fallback_allowed`.
pub fn tile_compaction_fallback_allowed(automatic: bool, records: &[AttemptRecord]) -> bool {
    if !automatic || records.is_empty() || any_timed_out(records) {
        return false;
    }
    records.iter().all(|r| {
        r.outcome == Outcome::RoutedUnsafe
            || (r.outcome == Outcome::NotRouted
                && !r.status.stalled
                && r.status
                    .failure
                    .is_some_and(|kind| kind.is_placement() || kind == FailureKind::Arc))
    })
}

fn has_dffe(document: &Value) -> bool {
    document["modules"].as_object().is_some_and(|mods| {
        mods.values().any(|m| {
            m["cells"]
                .as_object()
                .is_some_and(|cells| cells.values().any(|c| c["type"].as_str() == Some("DFFE")))
        })
    })
}

/// `_native_enable_fallback_allowed`.
pub fn native_enable_fallback_allowed(
    native_enable: bool,
    document: &Value,
    records: &[AttemptRecord],
) -> bool {
    if !native_enable || !has_dffe(document) || any_timed_out(records) {
        return false;
    }
    !records.is_empty()
        && records.iter().all(|r| {
            r.outcome == Outcome::NotRouted
                && !r.status.stalled
                && r.status.failure.is_some_and(FailureKind::is_placement)
        })
}

/// `_native_enable_selective_fallback_allowed`.
pub fn native_enable_selective_fallback_allowed(
    native_enable: bool,
    document: &Value,
    records: &[AttemptRecord],
    report: Option<&[String]>,
    fallback_stages: &[String],
) -> bool {
    if fallback_stages
        .iter()
        .any(|s| s == "selective_data_logic_enable")
        || report.is_none()
        || !native_enable
        || records.is_empty()
        || !has_dffe(document)
    {
        return false;
    }
    if any_timed_out(records) {
        return false;
    }
    records.iter().all(|r| r.outcome == Outcome::NotRouted)
}

const NATIVE_ENABLE_INFEASIBLE_SCHEMA: &str = "agrv2k.native-enable-infeasible.v1";

/// `_load_native_enable_infeasible_report`: the proven zero-assignment group keys, if any.
pub fn load_native_enable_infeasible_report(path: &Path) -> Result<Option<Vec<String>>> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path).map_err(|e| {
        anyhow::anyhow!(
            "cannot read native-enable infeasibility report {}: {e}",
            path.display()
        )
    })?;
    let report: Value = serde_json::from_str(&text).map_err(|e| {
        anyhow::anyhow!(
            "cannot read native-enable infeasibility report {}: {e}",
            path.display()
        )
    })?;
    if report["schema"].as_str() != Some(NATIVE_ENABLE_INFEASIBLE_SCHEMA) {
        bail!("native-enable infeasibility report has an unknown schema");
    }
    if report["stage"].as_str() != Some("prepare_control_placements") {
        bail!("native-enable infeasibility report has an invalid stage");
    }
    let Some(groups) = report["groups"].as_array().filter(|g| !g.is_empty()) else {
        bail!("native-enable infeasibility report has no groups");
    };
    static KEY: LazyLock<Regex> = LazyLock::new(|| re(r"^[0-9a-f]{16}$"));
    let mut selected = BTreeSet::new();
    for group in groups {
        if !group.is_object() {
            bail!("native-enable infeasibility report has a malformed group");
        }
        let Some(key) = group["key"].as_str().filter(|k| KEY.is_match(k)) else {
            bail!("native-enable infeasibility report group has no stable key");
        };
        let count = |name: &str| {
            group[name]
                .as_i64()
                .filter(|_| group[name].is_i64() || group[name].is_u64())
        };
        let (Some(ffs), Some(candidates), Some(legal), Some(rejected)) = (
            count("native_ff_count"),
            count("candidate_tiles"),
            count("legal_tiles"),
            count("rejected_enable_driver"),
        ) else {
            bail!("native-enable infeasibility report group has invalid counts");
        };
        if ffs <= 0 || candidates < 0 || legal < 0 || rejected < 0 {
            bail!("native-enable infeasibility report group has invalid counts");
        }
        if candidates > 0 && legal == 0 && rejected == candidates {
            selected.insert(key.to_string());
        }
    }
    Ok((!selected.is_empty()).then(|| selected.into_iter().collect()))
}

/// `_native_enable_infeasible_groups_from_reports`.
pub fn native_enable_infeasible_groups(paths: &[PathBuf]) -> Result<Option<Vec<String>>> {
    let mut groups = BTreeSet::new();
    for p in paths {
        if let Some(g) = load_native_enable_infeasible_report(p)? {
            groups.extend(g);
        }
    }
    Ok((!groups.is_empty()).then(|| groups.into_iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempt_order_matches_python() {
        // wadcs: cap 5, maxfo 2, heap first, memory lowered.
        let a = uarch_attempts(5, 2, false, true, true);
        assert_eq!(
            a,
            vec![
                (5, 16),
                (0, 0),
                (2, 0),
                (4, 0),
                (5, 0),
                (8, 0),
                (8, 16),
                (5, 8),
                (8, 8),
                (5, 4),
                (8, 4),
                (5, 2),
                (8, 2)
            ]
        );
    }

    #[test]
    fn signatures() {
        let rec = |outcome, log: &str| AttemptRecord {
            index: 1,
            cap: 5,
            seed: "1".into(),
            fanout: 0,
            outcome,
            status: crate::pnr::RouteStatus::from_log(log),
            log: log.into(),
        };
        let s = signature_for(&rec(
            Outcome::NotRouted,
            "Info: x\nERROR: agrv2k: compaction requires a legal initial placement (a)\n",
        ))
        .unwrap();
        assert_eq!(s.kind, "PLACEMENT");
        let s = signature_for(&rec(
            Outcome::NotRouted,
            "ERROR: agrv2k: CONDPLACE could not embed 5 cells\nERROR: Packing design failed.\n",
        ))
        .unwrap();
        assert_eq!(s.kind, "PACKING");
        assert_eq!(
            s.detail,
            "packing failed before routing: ERROR: agrv2k: CONDPLACE could not embed 5 cells"
        );
        let s = signature_for(&rec(
            Outcome::NotRouted,
            "ERROR: Failed to route arc 3.0 of net 'a.b', from X1 to X2.\n",
        ))
        .unwrap();
        assert_eq!(s.kind, "ARC_FAILURE");
        assert_eq!(s.detail, "net 'a.b' (X1 -> X2)");
        let s = signature_for(&rec(
            Outcome::TimingFailed,
            "ERROR: placement misses the timing target: clock 'clk' reaches 90.00 MHz\n",
        ))
        .unwrap();
        assert_eq!(s.kind, "PLACEMENT_TIMING");
        let s = signature_for(&rec(
            Outcome::NotRouted,
            "ERROR: router2 stalled: overuse 2 has not improved for 200 iterations\n",
        ))
        .unwrap();
        assert_eq!(s.kind, "ROUTE_STALL");
    }

    #[test]
    fn cone_fallback_requires_a_failed_native_region_placement() {
        let mut record = AttemptRecord {
            index: 1,
            cap: 0,
            seed: "1".into(),
            fanout: 0,
            outcome: Outcome::NotRouted,
            status: Default::default(),
            log:
                "native Region-constrained 2000 cells\nUnable to find legal placement for all cells"
                    .into(),
        };
        record.status = crate::pnr::RouteStatus::from_log(&record.log);
        assert!(mcu_cones_overfull(&record));
        record.outcome = Outcome::Aborted;
        assert!(!mcu_cones_overfull(&record));
        record.outcome = Outcome::NotRouted;
        record.cap = 4;
        assert!(!mcu_cones_overfull(&record));
        record.cap = 0;
        record.log = "Unable to find legal placement for all cells".into();
        record.status = crate::pnr::RouteStatus::from_log(&record.log);
        assert!(!mcu_cones_overfull(&record));
        record.log = "native Region-constrained 2000 cells\nrouter2 stalled".into();
        record.status = crate::pnr::RouteStatus::from_log(&record.log);
        assert!(!mcu_cones_overfull(&record));
        record.log = "ERROR: agrv2k: witnessed MCU Region X14..20 Y6..12 has only 781 free slice BELs for a 1189-cell cone".into();
        record.status = crate::pnr::RouteStatus::from_log(&record.log);
        assert!(mcu_cones_overfull(&record));
    }
}

#[test]
fn live_fallbacks_ignore_diagnostic_wording() {
    let mut record = AttemptRecord {
        index: 1,
        cap: 0,
        seed: "1".into(),
        fanout: 0,
        outcome: Outcome::NotRouted,
        log: format!("{TIME_LIMIT_MARKER}\nUnable to find legal placement for all cells"),
        status: crate::pnr::RouteStatus {
            failure: Some(FailureKind::Arc),
            ..Default::default()
        },
    };
    assert!(another_placement_worthwhile(&record));
    assert!(tile_compaction_fallback_allowed(
        true,
        std::slice::from_ref(&record)
    ));
    record.log.clear();
    record.status.failure = Some(FailureKind::PlacementLimit);
    record.status.mcu_regions = true;
    assert!(mcu_cones_overfull(&record));
    record.status.timed_out = true;
    assert!(!tile_compaction_fallback_allowed(true, &[record]));
}
