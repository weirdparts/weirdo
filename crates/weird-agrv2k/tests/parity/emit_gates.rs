//! Behaviour carried over from the reference engine's routing-admission, wire-timing and table-reader
//! unit tests: the gate predicates, closed forms, boundary ambiguity guard,
//! timing loaders, CSV quoting and the BRAM route resolver.

#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use weird_agrv2k::csv::Table;
use weird_agrv2k::emit::routing::EdgeRow;
use weird_agrv2k::emit::routing::gates;
use weird_agrv2k::routing::mesh::{Mesh, closed_form_selector};
use weird_agrv2k::routing::selectors::{CleanEdges, Relative, relative_edges};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn chipdb() -> PathBuf {
    data().join("chipdb")
}

fn clean() -> &'static CleanEdges {
    static C: OnceLock<CleanEdges> = OnceLock::new();
    C.get_or_init(|| CleanEdges::load(&chipdb()).unwrap())
}

fn relative() -> &'static Relative {
    static R: OnceLock<Relative> = OnceLock::new();
    R.get_or_init(|| relative_edges(clean(), false))
}

fn empty_relative() -> Relative {
    Relative {
        map: Default::default(),
        conflicts: Default::default(),
    }
}

fn certainty<'a>(
    clean: &CleanEdges,
    relative: &'a Relative,
    allow_closed_form: bool,
) -> gates::SelectorCertainty<'a> {
    gates::SelectorCertainty::new(
        clean,
        &chipdb().join("sel_edge_pairs.agdb"),
        relative,
        relative,
        allow_closed_form,
        false,
        false,
        Mesh::new(&data()),
    )
    .unwrap()
}

fn row<'a>(
    src: &'a str,
    sx: &'a str,
    sy: &'a str,
    dst: &'a str,
    dx: &'a str,
    dy: &'a str,
) -> EdgeRow<'a> {
    EdgeRow {
        src_res: src,
        src_x: sx,
        src_y: sy,
        dst_res: dst,
        dst_x: dx,
        dst_y: dy,
    }
}

// ---------------------------------------------------------------------------
// closed forms and the tier vocabulary
// ---------------------------------------------------------------------------

/// From test_routing_tiers.py::test_admitted_closed_forms_reproduce_every_observation_of_their_class
#[test]
fn admitted_closed_forms_reproduce_every_observation_of_their_class() {
    let clean = clean();
    let mut agree: HashMap<(String, String), usize> = HashMap::new();
    let mut disagree = Vec::new();
    for (&key, &(lo, hi)) in &clean.map {
        let (dx, dy, df, di, sf, sx, sy, si) = clean.unpack(key);
        let Some(predicted) = closed_form_selector(df, di, sf, si, dx - sx, dy - sy) else {
            continue;
        };
        if (i64::from(lo), i64::from(hi)) == predicted {
            *agree.entry((df.to_string(), sf.to_string())).or_default() += 1;
        } else {
            disagree.push(((dx, dy, df, di, sf, sx, sy, si), (lo, hi), predicted));
        }
    }
    assert!(
        disagree.is_empty(),
        "{:?}",
        &disagree[..disagree.len().min(10)]
    );
    assert!(agree[&("IMUX".into(), "OMUX".into())] > 60000, "{agree:?}");
    assert!(agree[&("RMUX".into(), "OMUX".into())] > 30000, "{agree:?}");
}

/// From test_routing_tiers.py::test_the_unadmitted_crossbar_closed_form_is_the_reason_this_is_measured
#[test]
fn the_unadmitted_crossbar_closed_form_disagrees_with_observation() {
    let clean = clean();
    let mut mismatches = 0;
    for (&key, &(lo, hi)) in &clean.map {
        let (dx, dy, df, _, sf, sx, sy, si) = clean.unpack(key);
        if df != "IMUX" || sf != "RMUX" || (dx, dy) != (sx, sy) {
            continue;
        }
        let index = (si / 6 + 11) % 27;
        if (i64::from(lo), i64::from(hi)) != (index % 9, 9 + index / 9) {
            mismatches += 1;
        }
    }
    assert!(mismatches > 0);
    assert_eq!(closed_form_selector("IMUX", 0, "RMUX", 0, 0, 0), None);
}

/// From test_routing_tiers.py::test_closed_form_is_not_extrapolated_past_its_observed_geometry
#[test]
fn closed_form_is_not_extrapolated_past_its_observed_geometry() {
    assert_eq!(
        closed_form_selector("RMUX", 5, "OMUX", 6, 0, 0),
        Some((2, 7))
    );
    assert_eq!(
        closed_form_selector("RMUX", 5, "OMUX", 6, 1, 0),
        Some((2, 7))
    );
    assert_eq!(closed_form_selector("RMUX", 5, "OMUX", 6, 0, 1), None);
    assert_eq!(closed_form_selector("RMUX", 5, "OMUX", 6, -1, 0), None);
}

/// From test_routing_tiers.py::test_conflicting_relative_keys_are_never_rescued_by_a_closed_form
#[test]
fn conflicting_relative_keys_are_never_rescued_by_a_closed_form() {
    let clean = clean();
    let conflicts = Relative {
        map: Default::default(),
        conflicts: relative().conflicts.clone(),
    };
    assert!(!conflicts.conflicts.is_empty(), "the guard is untested");
    let permissive = certainty(clean, &conflicts, true);
    let mut rescued = Vec::new();
    for (&key, _) in clean.map.iter() {
        let (dx, dy, df, di, sf, sx, sy, si) = clean.unpack(key);
        let (ox, oy) = (dx - sx, dy - sy);
        let Some(rk) = clean.rel_key(df, di, sf, si, ox, oy) else {
            continue;
        };
        if !conflicts.conflicts.contains(&rk)
            || closed_form_selector(df, di, sf, si, ox, oy).is_none()
        {
            continue;
        }
        let (src, dst) = (format!("{sf}{si}"), format!("{df}{di}"));
        let (sx, sy) = ((5 - ox).to_string(), (5 - oy).to_string());
        let basis = permissive
            .classify(clean, &row(&src, &sx, &sy, &dst, "5", "5"))
            .unwrap();
        if basis.is_some_and(|b| b.basis == "byte-exact-closed-form") {
            rescued.push((df.to_string(), di, sf.to_string(), si, ox, oy));
        }
    }
    assert!(
        rescued.is_empty(),
        "{:?}",
        &rescued[..rescued.len().min(10)]
    );
}

/// From test_routing_tiers.py::test_certainty_prefers_the_most_specific_basis_available
#[test]
fn certainty_prefers_the_physical_observation() {
    let clean = clean();
    let c = certainty(clean, relative(), true);
    let (key, pair) = clean
        .map
        .iter()
        .find(|(k, _)| {
            let u = clean.unpack(**k);
            u.2 == "RMUX" && u.4 == "RMUX"
        })
        .unwrap();
    let (dx, dy, df, di, sf, sx, sy, si) = clean.unpack(*key);
    let (src, dst) = (format!("{sf}{si}"), format!("{df}{di}"));
    let (sx, sy, dx, dy) = (
        sx.to_string(),
        sy.to_string(),
        dx.to_string(),
        dy.to_string(),
    );
    let basis = c
        .classify(clean, &row(&src, &sx, &sy, &dst, &dx, &dy))
        .unwrap()
        .unwrap();
    assert_eq!(basis.basis, "clean-physical");
    assert_eq!(basis.sel, (i64::from(pair.0), i64::from(pair.1)));
}

/// From test_routing_tiers.py::test_a_shape_the_tables_are_silent_about_is_refused
#[test]
fn a_shape_the_tables_are_silent_about_is_refused() {
    let c = certainty(clean(), relative(), true);
    let basis = c
        .classify(clean(), &row("BufMUX03", "5", "5", "RMUX00", "5", "5"))
        .unwrap();
    assert!(basis.is_none());
}

/// From test_routing_tiers.py::test_tables_only_mode_withholds_the_closed_forms
#[test]
fn tables_only_mode_withholds_the_closed_forms() {
    let empty = CleanEdges::default();
    let relative = empty_relative();
    let r = row("OMUX01", "5", "5", "IMUX00", "5", "5");
    let tables_only = certainty(&empty, &relative, false);
    assert!(tables_only.classify(&empty, &r).unwrap().is_none());
    let full = certainty(&empty, &relative, true);
    let basis = full.classify(&empty, &r).unwrap().unwrap();
    assert_eq!(basis.basis, "byte-exact-closed-form");
}

// ---------------------------------------------------------------------------
// boundary-terminal codeword collision
// ---------------------------------------------------------------------------

fn exit_pair_rows(family: &str) -> Vec<HashMap<String, String>> {
    let mut out = Vec::new();
    for file in weird_agrv2k::routing::EXIT_PAIR_FILES {
        let path = chipdb().join(file);
        if !path.exists() {
            continue;
        }
        let table = Table::read(&path).unwrap();
        for r in table.rows() {
            if r.s("edge_res").starts_with(family) {
                out.push(
                    table
                        .header
                        .iter()
                        .map(|h| (h.clone(), r.s(h).to_string()))
                        .collect(),
                );
            }
        }
    }
    out
}

fn witnessed(family: &str) -> HashSet<i64> {
    let re = regex::Regex::new(r"^RMUX0*([0-9]+)$").unwrap();
    exit_pair_rows(family)
        .iter()
        .filter_map(|r| re.captures(&r["src_res"]).map(|c| c[1].parse().unwrap()))
        .collect()
}

fn selector_tables() -> weird_agrv2k::routing::RoutingSelectorTables {
    let data = weird_agrv2k::data::Data::new(data(), None);
    weird_agrv2k::routing::RoutingSelectorTables::load(&data, &weird_agrv2k::Options::new())
        .unwrap()
}

fn pairs(table: &[(i64, (i64, i64))]) -> BTreeMap<i64, (i64, i64)> {
    table.iter().copied().collect()
}

/// From test_routing_tiers.py::test_the_boundary_fallback_refuses_the_source_no_observation_backs
/// and test_a_witnessed_feeder_keeps_its_fallback_so_retained_artifacts_rebuild
#[test]
fn boundary_fallback_refuses_only_the_unbacked_colliding_sources() {
    let east = pairs(&weird_agrv2k::routing::BBMUXE_PAIR);
    let south = pairs(&weird_agrv2k::routing::BBMUXS_PAIR);
    let w = witnessed("BBMUXE");
    assert_eq!(w.len(), 12);
    assert_eq!(w.iter().map(|i| east[i]).collect::<HashSet<_>>().len(), 12);
    let tables = selector_tables();
    assert_eq!(tables.ambiguous_bbmuxe, HashSet::from([25, 92]));
    assert!(tables.ambiguous_bbmuxs.is_empty());
    assert_eq!(south[&25], east[&25]);
    assert_eq!(south[&92], east[&92]);
    assert!(!tables.ambiguous_bbmuxe.contains(&49));
    assert!(!tables.ambiguous_bbmuxe.contains(&20));
}

/// From test_routing_tiers.py::test_the_ambiguity_guard_is_derived_and_arbitrated_by_evidence
#[test]
fn ambiguity_guard_is_arbitrated_by_evidence() {
    use weird_agrv2k::routing::ambiguous_sources;
    let none = HashSet::new();
    assert!(ambiguous_sources(&[(1, (0, 4)), (2, (0, 5))], &none).is_empty());
    assert_eq!(
        ambiguous_sources(&[(1, (0, 4)), (2, (0, 4))], &none),
        HashSet::from([1, 2])
    );
    assert_eq!(
        ambiguous_sources(
            &[(1, (0, 4)), (2, (0, 4)), (3, (0, 4))],
            &HashSet::from([2])
        ),
        HashSet::from([1, 3])
    );
    assert_eq!(
        ambiguous_sources(&[(1, (0, 4)), (2, (0, 4))], &HashSet::from([1, 2])),
        HashSet::from([1, 2])
    );
}

/// From test_routing_tiers.py::test_no_shipped_boundary_edge_currently_depends_on_the_withdrawn_fallback
#[test]
fn no_observed_boundary_edge_depends_on_the_withdrawn_fallback() {
    let exact: HashSet<String> = exit_pair_rows("BBMUXE")
        .iter()
        .map(|r| {
            format!(
                "X{}Y{}_{}.X{}Y{}_{}",
                r["src_x"], r["src_y"], r["src_res"], r["edge_x"], r["edge_y"], r["edge_res"]
            )
        })
        .collect();
    let refused = selector_tables().ambiguous_bbmuxe;
    let re = regex::Regex::new(r"^RMUX0*([0-9]+)$").unwrap();
    let table = Table::read(&chipdb().join("rrg_edges_full.csv")).unwrap();
    let mut offenders = Vec::new();
    for r in table.rows() {
        if r.s("source") != "observed" || !r.s("dst_res").starts_with("BBMUXE") {
            continue;
        }
        let Some(c) = re.captures(r.s("src_res")) else {
            continue;
        };
        if !refused.contains(&c[1].parse::<i64>().unwrap()) {
            continue;
        }
        let edge = format!(
            "X{}Y{}_{}.X{}Y{}_{}",
            r.s("src_x"),
            r.s("src_y"),
            r.s("src_res"),
            r.s("dst_x"),
            r.s("dst_y"),
            r.s("dst_res")
        );
        if !exact.contains(&edge) {
            offenders.push(edge);
        }
    }
    assert!(offenders.is_empty(), "{offenders:?}");
}

// ---------------------------------------------------------------------------
// refusal gates
// ---------------------------------------------------------------------------

/// From test_routing_tiers.py::test_codeword_ownership_refuses_only_what_observation_convicts
#[test]
fn codeword_ownership_refuses_only_what_observation_convicts() {
    let clean = clean();
    let owner = gates::CodewordOwnership::from_chipdb(&chipdb(), clean).unwrap();
    let refuses = |s, sx, sy, d, dx, dy, cfg| {
        owner.should_refuse(clean, &row(s, sx, sy, d, dx, dy), Some(cfg))
    };
    for (s, sx, sy, d, dx, dy, cfg) in [
        ("RMUX27", "18", "2", "RMUX20", "18", "5", "CFG_RMUX3[2,9]"),
        ("RMUX25", "15", "7", "RMUX00", "15", "4", "CFG_RMUX0[6,9]"),
        (
            "RMUX87",
            "14",
            "11",
            "RMUX59",
            "14",
            "12",
            "CFG_RMUX11[2,9]",
        ),
        ("RMUX07", "14", "11", "RMUX46", "14", "12", "CFG_RMUX7[2,9]"),
    ] {
        assert!(
            refuses(s, sx, sy, d, dx, dy, cfg),
            "{s}@{sx},{sy}->{d}@{dx},{dy}"
        );
    }
    for (s, sx, sy, d, dx, dy, cfg) in [
        ("RMUX07", "15", "8", "RMUX24", "15", "4", "CFG_RMUX4[6,9]"),
        ("RMUX75", "18", "1", "RMUX20", "18", "5", "CFG_RMUX3[2,9]"),
        ("RMUX27", "18", "3", "RMUX20", "18", "6", "CFG_RMUX3[2,9]"),
        ("RMUX33", "10", "3", "RMUX35", "10", "3", "CFG_RMUX5[4,8]"),
        (
            "RMUX80",
            "14",
            "12",
            "RMUX82",
            "14",
            "12",
            "CFG_RMUX13[1,9]",
        ),
        ("RMUX75", "19", "4", "RMUX77", "19", "4", "CFG_RMUX12[5,9]"),
        ("IMUX43", "18", "5", "RMUX20", "18", "5", "CFG_RMUX3[2,9]"),
    ] {
        assert!(
            !refuses(s, sx, sy, d, dx, dy, cfg),
            "{s}@{sx},{sy}->{d}@{dx},{dy}"
        );
    }
}

/// From test_routing_tiers.py::test_distance_encoding_flags_both_bram_defects_and_spares_the_owner
#[test]
fn distance_encoding_flags_both_bram_defects_and_spares_the_owner() {
    let refuses = |s, sx, sy, d, dx, dy| {
        gates::distance_should_refuse(clean(), relative(), &row(s, sx, sy, d, dx, dy))
    };
    assert!(refuses("RMUX25", "15", "7", "RMUX00", "15", "4"));
    assert!(refuses("RMUX55", "14", "6", "RMUX24", "14", "4"));
    assert!(!refuses("RMUX73", "15", "8", "RMUX00", "15", "4"));
    assert!(!refuses("RMUX87", "14", "11", "RMUX59", "14", "12"));
    assert!(!refuses("RMUX55", "19", "9", "RMUX08", "19", "13"));
}

/// From test_routing_tiers.py::test_unmodelled_adjacent_row_matches_the_standing_regression_set
#[test]
fn unmodelled_adjacent_row_matches_the_standing_regression_set() {
    let none = gates::MandatoryPips {
        pips: HashSet::new(),
    };
    let refuses = |sx: i64, sy: i64, dx: i64, dy: i64| {
        let (sx, sy, dx, dy) = (
            sx.to_string(),
            sy.to_string(),
            dx.to_string(),
            dy.to_string(),
        );
        gates::adjacent_row_should_refuse(&none, &row("RMUX01", &sx, &sy, "RMUX02", &dx, &dy))
    };
    assert!(refuses(15, 8, 15, 7));
    assert!(refuses(15, 7, 15, 6));
    assert!(refuses(14, 11, 14, 12));
    assert!(!refuses(15, 8, 15, 4));
    assert!(!refuses(15, 4, 14, 4));
    assert!(!refuses(18, 3, 18, 6));
    assert!(!refuses(10, 3, 10, 3));
    assert!(!refuses(14, 12, 14, 12));
    assert!(!refuses(19, 4, 19, 4));
}

/// From test_routing_tiers.py::test_unmodelled_adjacent_row_is_scoped_to_rmux_pairs
#[test]
fn unmodelled_adjacent_row_is_scoped_to_rmux_pairs() {
    let none = gates::MandatoryPips {
        pips: HashSet::new(),
    };
    let refuses = |s, d| gates::adjacent_row_should_refuse(&none, &row(s, "15", "8", d, "15", "7"));
    assert!(refuses("RMUX80", "RMUX27"));
    assert!(!refuses("OMUX02", "RMUX27"));
    assert!(!refuses("RMUX80", "IMUX03"));
    assert!(!gates::adjacent_row_should_refuse(
        &none,
        &row("RMUX80", "", "", "RMUX27", "", "")
    ));
}

fn mandatory() -> gates::MandatoryPips {
    gates::MandatoryPips::from_chipdb(&chipdb()).unwrap()
}

/// From test_routing_tiers.py::test_mandatory_pips_are_loaded_from_the_files_the_uarch_reads
#[test]
fn mandatory_pips_are_loaded_from_the_uarch_tables() {
    let m = mandatory();
    assert!(m.pips.len() > 500);
    assert!(
        m.pips
            .contains(&((15, 4, "RMUX02".into()), (15, 5, "RMUX08".into())))
    );
}

/// From test_routing_tiers.py::test_no_gate_may_refuse_an_architecture_mandated_pip
#[test]
fn adjacent_row_gate_never_refuses_a_mandated_pip() {
    let m = mandatory();
    for ((sx, sy, sres), (dx, dy, dres)) in &m.pips {
        let (sx, sy, dx, dy) = (
            sx.to_string(),
            sy.to_string(),
            dx.to_string(),
            dy.to_string(),
        );
        assert!(
            !gates::adjacent_row_should_refuse(&m, &row(sres, &sx, &sy, dres, &dx, &dy)),
            "X{sx}Y{sy}_{sres} -> X{dx}Y{dy}_{dres}"
        );
    }
}

/// From test_routing_tiers.py::test_shipped_alias_repair_refuses_no_mandatory_pip
#[test]
fn shipped_alias_repair_contests_no_mandatory_pip() {
    let m = mandatory();
    let table = Table::read(&chipdb().join("selector_alias_repair.csv")).unwrap();
    for r in table.rows() {
        let n = |k: &str| r.s(k).parse::<i64>();
        let (Ok(sx), Ok(sy), Ok(dx), Ok(dy)) = (n("src_x"), n("src_y"), n("dst_x"), n("dst_y"))
        else {
            continue;
        };
        let key = (
            (sx, sy, r.s("src_res").to_string()),
            (dx, dy, r.s("dst_res").to_string()),
        );
        assert!(!m.pips.contains(&key), "alias repair contests {key:?}");
    }
}

// ---------------------------------------------------------------------------
// wire timing loaders
// ---------------------------------------------------------------------------

fn worst() -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(chipdb().join("wire_timing_worst.json")).unwrap())
        .unwrap()
}

fn worst_map(entries: &[(&str, f64)]) -> indexmap::IndexMap<String, f64> {
    entries.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

/// From test_wire_timing.py::test_certified_exact_table_is_hash_pinned_normalized_and_narrow (loader half)
#[test]
fn certified_exact_table_is_normalized_and_narrow() {
    let w = worst();
    let bound = ["OMUXI", "OMUXL", "OMUXR"]
        .iter()
        .map(|k| w["source_max_ns"][*k].as_f64().unwrap())
        .fold(0.0, f64::max);
    let exact = gates::load_safe_exact(&chipdb(), bound).unwrap();
    assert_eq!(exact.len(), 542);
    assert_eq!(gates::normalize_resource("OMUX1"), "OMUX01");
    let key = |s: &str, d: &str| (gates::normalize_resource(s), gates::normalize_resource(d));
    assert_eq!(exact.get(&key("OMUX1", "IMUX0")), Some(&0.401));
    assert_eq!(exact.get(&key("RMUX1", "IMUX0")), None);
    assert!(
        exact
            .keys()
            .all(|(s, d)| s.starts_with("OMUX") && d.starts_with("IMUX"))
    );
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("parity-emit-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// From test_wire_timing.py::test_exact_absence_and_unsafe_table_fail_to_conservative_behavior
#[test]
fn missing_exact_timing_table_is_refused() {
    let dir = scratch("exact-missing");
    let err = gates::load_safe_exact(&dir, 0.661).unwrap_err();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        err.to_string().contains("unavailable or malformed"),
        "{err}"
    );
}

/// From test_wire_timing.py::test_measured_table_matches_the_fitted_evidence_and_beats_worst_case
#[test]
fn measured_table_matches_the_fitted_evidence_and_beats_worst_case() {
    let w = worst();
    let worst: indexmap::IndexMap<String, f64> = w["source_max_ns"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_f64().unwrap()))
        .collect();
    let measured = gates::load_measured_families(&chipdb(), &worst).unwrap();
    let want: HashMap<String, f64> = [("RMUX", 0.336), ("ClkMUX", 0.133), ("BufMUX", 0.534)]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    assert_eq!(measured, want);
    for (family, value) in &measured {
        assert!(*value < worst[family]);
    }
}

fn measured_in(
    name: &str,
    json: &str,
    worst: &[(&str, f64)],
) -> anyhow::Result<HashMap<String, f64>> {
    let dir = scratch(name);
    std::fs::write(dir.join("wire_timing_measured.json"), json).unwrap();
    let out = gates::load_measured_families(&dir, &worst_map(worst));
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// From test_wire_timing.py::test_measured_table_absence_and_bad_schema_fail_to_conservative_behavior
#[test]
fn measured_table_absence_and_bad_schema_are_refused() {
    let dir = scratch("measured-missing");
    let err = gates::load_measured_families(&dir, &worst_map(&[("RMUX", 1.175)])).unwrap_err();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        err.to_string().contains("unavailable or malformed"),
        "{err}"
    );
    let err = measured_in(
        "measured-schema",
        r#"{"schema": 2, "units": "nanoseconds", "families_ns": {"RMUX": 0.336}}"#,
        &[("RMUX", 1.175)],
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("unsupported measured wire timing schema"),
        "{err}"
    );
    let err = measured_in(
        "measured-units",
        r#"{"schema": 1, "units": "picoseconds", "families_ns": {"RMUX": 336}}"#,
        &[("RMUX", 1.175)],
    )
    .unwrap_err();
    assert!(err.to_string().contains("not nanoseconds"), "{err}");
}

/// From test_wire_timing.py::test_measured_table_refuses_a_non_improving_or_invalid_value
#[test]
fn measured_table_refuses_a_non_improving_or_non_positive_value() {
    let err = measured_in(
        "measured-equal",
        r#"{"schema": 1, "units": "nanoseconds", "families_ns": {"RMUX": 1.175}}"#,
        &[("RMUX", 1.175)],
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("not below its worst-case"),
        "{err}"
    );
    for bad in ["0.0", "-0.336"] {
        let json =
            format!(r#"{{"schema": 1, "units": "nanoseconds", "families_ns": {{"RMUX": {bad}}}}}"#);
        let err = measured_in("measured-bad", &json, &[("RMUX", 1.175)]).unwrap_err();
        assert!(
            err.to_string().contains("not a positive finite number"),
            "{bad}: {err}"
        );
    }
}

/// From test_wire_timing.py::test_measured_table_refuses_a_non_improving_or_invalid_value
/// (the `inf`/`nan` values, which Python's json writes as `Infinity`/`NaN`;
/// they are not JSON, so the table is refused as malformed)
#[test]
fn measured_table_refuses_non_finite_values() {
    for bad in ["Infinity", "NaN"] {
        let json =
            format!(r#"{{"schema": 1, "units": "nanoseconds", "families_ns": {{"RMUX": {bad}}}}}"#);
        let err = measured_in("measured-nonfinite", &json, &[("RMUX", 1.175)]).unwrap_err();
        assert!(
            err.to_string().contains("unavailable or malformed"),
            "{bad}: {err}"
        );
    }
}

/// From test_wire_timing.py::test_measured_table_ignores_families_outside_the_evidenced_allowlist
/// and test_measured_table_is_scoped_to_exactly_the_evidenced_families
#[test]
fn measured_table_ignores_families_outside_the_allowlist() {
    let measured = measured_in(
        "measured-allowlist",
        r#"{"schema": 1, "units": "nanoseconds",
            "families_ns": {"RMUX": 0.336, "OMUX": 0.1, "SomeUnvettedFamily": 0.01}}"#,
        &[("RMUX", 1.175), ("OMUX", 0.661)],
    )
    .unwrap();
    assert_eq!(measured, HashMap::from([("RMUX".to_string(), 0.336)]));
    let all = measured_in(
        "measured-families",
        r#"{"schema": 1, "units": "nanoseconds",
            "families_ns": {"RMUX": 0.3, "ClkMUX": 0.1, "BufMUX": 0.5, "IMUX": 0.1}}"#,
        &[],
    )
    .unwrap();
    let mut families: Vec<&str> = all.keys().map(String::as_str).collect();
    families.sort();
    assert_eq!(families, ["BufMUX", "ClkMUX", "RMUX"]);
}

// ---------------------------------------------------------------------------
// CSV quoting
// ---------------------------------------------------------------------------

/// From test_uarch_csv_fields.py::test_python_emitter_quotes_vendor_output_slice_metadata
#[test]
fn emitter_quotes_comma_valued_metadata() {
    let mut out = String::new();
    weird_agrv2k::emit::csv_row(&mut out, &["agrv2k_env", "AGRV2K_VENDOR_OUT_SLICE=14,9,4"]);
    assert_eq!(out, "agrv2k_env,\"AGRV2K_VENDOR_OUT_SLICE=14,9,4\"\r\n");
    assert_eq!(
        weird_agrv2k::csv::parse_records(&out)[0],
        ["agrv2k_env", "AGRV2K_VENDOR_OUT_SLICE=14,9,4"]
    );
}

/// From test_uarch_csv_fields.py::test_uarch_csv_reader_honours_quotes_and_fails_closed
#[test]
fn uarch_csv_reader_honours_quotes_and_fails_closed() {
    use weird_agrv2k::agrv2k::csv::Csv;
    let dir = scratch("uarch-csv");
    let read = |text: &str| -> anyhow::Result<Vec<Vec<String>>> {
        let path = dir.join("t.csv");
        std::fs::write(&path, text).unwrap();
        let mut csv = Csv::open(&path)?;
        let mut rows = Vec::new();
        while csv.next()? {
            rows.push(csv.fields.clone());
        }
        Ok(rows)
    };
    assert_eq!(
        read("agrv2k_env,\"AGRV2K_VENDOR_OUT_SLICE=14,9,4\"\r\na,\"say \"\"hi\"\"\",\n").unwrap(),
        [
            vec!["agrv2k_env", "AGRV2K_VENDOR_OUT_SLICE=14,9,4"],
            vec!["a", "say \"hi\"", ""],
        ]
    );
    assert_eq!(
        read("a,\"open\n").unwrap_err().to_string(),
        "agrv2k: unterminated quoted CSV field"
    );
    assert_eq!(
        read("a,\"x\"y\n").unwrap_err().to_string(),
        "agrv2k: malformed quoted CSV field"
    );
    assert_eq!(
        read("a,x\"y\"\n").unwrap_err().to_string(),
        "agrv2k: malformed quoted CSV field"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// From test_mcu_ahb_controls.py::test_source_typed_xbar_is_default_with_strict_legacy_opt_out
/// (the exactly-0-or-1 refusal)
#[test]
fn source_typed_xbar_switch_must_be_exactly_0_or_1() {
    use weird_agrv2k::agrv2k::Arch;
    use weird_agrv2k::env::Env;
    let make = |value: &str| {
        let env = Env::from_vars([("AGRV2K_SOURCE_TYPED_XBAR".to_string(), value.to_string())]);
        Arch::new([("chipdb", "/nonexistent")], env)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
    };
    for bad in ["2", "yes", ""] {
        assert_eq!(
            make(bad),
            "agrv2k: AGRV2K_SOURCE_TYPED_XBAR must be exactly 0 or 1 when set",
            "{bad:?}"
        );
    }
    for good in ["0", "1"] {
        assert!(!make(good).contains("AGRV2K_SOURCE_TYPED_XBAR"), "{good}");
    }
}

// ---------------------------------------------------------------------------
// BRAM route resolver
// ---------------------------------------------------------------------------

/// From test_bram_async_reset.py::test_exact_reset_codeword_replaces_the_rom_blob_default
#[test]
fn exact_reset_codeword_replaces_the_rom_blob_default() {
    use weird_agrv2k::clockbram::bram::{BramState, resolve_route};
    let mut cells = weird_agrv2k::cells::CellMap::default();
    let field = |sel: i32| (100usize, 1u8 << sel);
    for sel in 0..8 {
        cells
            .cells
            .insert((13, 4, "CFG_TileAsyncMUX".to_string(), sel), field(sel));
    }
    let mut state = BramState {
        sets: vec![field(3), (200, 1)],
        ..Default::default()
    };
    state.exact_codewords.insert(
        ("TileAsyncMUX".into(), 0, "IMUX".into(), 32, 0, 0),
        ("CFG_TileAsyncMUX".into(), (0..8).collect(), vec![2, 7]),
    );
    let (mut sets, mut clears) = (Vec::new(), Vec::new());
    let mapped = resolve_route(
        &mut state,
        (13, 4, "IMUX", 32),
        (13, 4, "TileAsyncMUX", 0),
        &cells,
        &mut sets,
        Some(&mut clears),
        None,
    )
    .unwrap();
    assert_eq!(mapped, Some(true));
    assert_eq!(state.sets, [(200, 1)]);
    assert_eq!(clears, (0..8).map(field).collect::<Vec<_>>());
    assert_eq!(sets, [field(2), field(7)]);
}

/// From test_omux_presentation.py::test_fixed_bram_presentation_is_an_ordinary_omuxpres_pip_without_a_source_profile
/// and test_fixed_bram_presentation_stays_owned_under_a_source_profile
#[test]
fn fixed_bram_presentation_is_owned_only_under_a_qualified_profile() {
    use weird_agrv2k::clockbram::bram::{BRAM_FIXED_PRESENTATION, BramState, resolve_route};
    let resolve = |profile: Option<&str>| {
        let mut state = BramState {
            qualified_profile: profile.map(str::to_string),
            ..Default::default()
        };
        let (src, dst) = BRAM_FIXED_PRESENTATION;
        resolve_route(
            &mut state,
            src,
            dst,
            &Default::default(),
            &mut Vec::new(),
            None,
            None,
        )
        .unwrap()
    };
    assert_eq!(resolve(None), None);
    assert_eq!(resolve(Some("bram-tmux9-i0-d1-we0")), Some(true));
    assert_eq!(resolve(Some("not-a-qualified-profile")), Some(false));
}

/// From test_bram_parity_exits.py::test_bram_pip_cfg_rows_for_the_exits_sit_in_their_destination_block
#[test]
fn bram_parity_exit_rows_sit_in_their_destination_block() {
    use weird_agrv2k::clockbram::bram::inconsistent_exact_pips;
    let table = Table::read(&chipdb().join("bram_pip_cfg.csv")).unwrap();
    let mut exact: indexmap::IndexMap<(String, String, i32, i32), Vec<(usize, u8)>> =
        Default::default();
    for r in table.rows() {
        if ["BufMUX32", "BufMUX33", "BufMUX34", "BufMUX35"].contains(&r.s("src_res")) {
            exact
                .entry((
                    r.s("dst_res").to_string(),
                    r.s("src_res").to_string(),
                    r.s("ddx").parse().unwrap(),
                    r.s("ddy").parse().unwrap(),
                ))
                .or_default()
                .push((r.s("byte").parse().unwrap(), r.s("mask").parse().unwrap()));
        }
    }
    assert!(!exact.is_empty());
    let data = weird_agrv2k::data::Data::new(data(), None);
    let mut cells = weird_agrv2k::cells::CellMap::default();
    weird_agrv2k::clockbram::bram::load_selector_cells(&data, &mut cells).unwrap();
    let cells: indexmap::IndexMap<(i32, i32, String, i32), (usize, u8)> =
        cells.cells.into_iter().collect();
    assert!(inconsistent_exact_pips(&exact, &cells).is_empty());
}
