//! Behaviour carried over from the reference engine's escalation-ladder, router2-diagnostic and build
//! orchestration tests (`attempt_ladder.py`, `router2_diagnostics.py`, the
//! ladder helpers of `cli.py`), ported to `build::ladder` and the early
//! refusals of `build::build`.

use serde_json::json;
use std::path::{Path, PathBuf};
use weird_agrv2k::build::ladder::{self, AttemptRecord, Outcome};
use weird_agrv2k::build::{BuildFailure, BuildRequest, Project, build, validate_devdb};

fn rec(
    index: usize,
    cap: i64,
    seed: &str,
    fanout: i64,
    outcome: Outcome,
    log: &str,
) -> AttemptRecord {
    AttemptRecord {
        index,
        cap,
        seed: seed.into(),
        fanout,
        outcome,
        status: weird_agrv2k::pnr::RouteStatus::from_log(log),
        log: log.into(),
    }
}

fn arc_log(net: &str) -> String {
    format!(
        "Info: Packing constants..\nInfo: Routing..\n\
         ERROR: Failed to route arc 1.0 of net '{net}', from X15Y9_OMUX14 to X0Y5_SinkMUXPseudo199.\n\
         ERROR: place&route failed\n"
    )
}

const ROUTED_OK_LOG: &str = "Info: Routing..\nInfo: Routing complete.\nInfo: Max frequency ...\n";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("parity_front_build_ladder")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn summary_text(records: &[AttemptRecord], dir: Option<&Path>) -> Option<String> {
    ladder::format_summary(ladder::summarize(records).as_ref(), records, dir)
}

fn sig_attempts(s: &ladder::Summary, key: &str) -> Vec<usize> {
    s.signature_attempts
        .iter()
        .find(|(k, _)| k.key == key)
        .map(|(_, v)| v.clone())
        .unwrap()
}

// ---- attempt_ladder.py

/// From test_attempt_ladder.py::test_unsafe_route_is_retried_without_becoming_success_or_route_failure
#[test]
fn unsafe_route_is_neither_success_nor_route_failure() {
    let unsafe_ = rec(1, 0, "1", 0, Outcome::RoutedUnsafe, ROUTED_OK_LOG);
    let exhausted = ladder::summarize(std::slice::from_ref(&unsafe_)).unwrap();
    assert!(!exhausted.succeeded);
    assert_eq!(
        exhausted.representative_signature.unwrap().kind,
        "ROUTE_SAFETY"
    );
    let recovered =
        ladder::summarize(&[unsafe_, rec(2, 0, "2", 0, Outcome::Routed, ROUTED_OK_LOG)]).unwrap();
    assert!(recovered.succeeded);
    assert_eq!(recovered.signature_counts[0].0.kind, "ROUTE_SAFETY");
}

/// From test_attempt_ladder.py::test_attempt_filename_is_predictable_and_greppable and
/// test_attempt_filename_encodes_a_real_fanout_value
#[test]
fn attempt_log_names_encode_index_cap_seed_and_fanout() {
    let dir = scratch("names");
    let off = rec(7, 8, "7", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]"));
    let p = ladder::write_attempt_log(&dir, &off).unwrap();
    assert_eq!(p.file_name().unwrap(), "attempt_07_cap8_seed7_maxfooff.log");
    let fo = rec(12, 8, "4", 16, Outcome::NotRouted, &arc_log("dut.beat[0]"));
    let p = ladder::write_attempt_log(&dir, &fo).unwrap();
    assert_eq!(p.file_name().unwrap(), "attempt_12_cap8_seed4_maxfo16.log");
}

/// From test_attempt_ladder.py::test_attempt_header_records_cap_seed_fanout_and_outcome
#[test]
fn attempt_header_records_cap_seed_fanout_and_outcome() {
    let dir = scratch("header");
    let p = ladder::write_attempt_log(&dir, &rec(1, 2, "4", 0, Outcome::Routed, ROUTED_OK_LOG))
        .unwrap();
    let text = std::fs::read_to_string(p).unwrap();
    let header = text.lines().next().unwrap();
    for part in [
        "attempt 1",
        "cap=2",
        "seed=4",
        "fanout=off",
        "outcome=ROUTED",
    ] {
        assert!(header.contains(part), "{header}");
    }
}

/// From test_attempt_ladder.py::test_write_attempt_log_writes_header_then_full_log
#[test]
fn attempt_log_is_header_then_full_log() {
    let dir = scratch("full");
    let log = arc_log("s_hreadyout");
    let p = ladder::write_attempt_log(&dir, &rec(3, 4, "2", 0, Outcome::NotRouted, &log)).unwrap();
    assert_eq!(p, dir.join("attempt_03_cap4_seed2_maxfooff.log"));
    let text = std::fs::read_to_string(p).unwrap();
    assert!(text.starts_with("# attempt 3 cap=4 seed=2 fanout=off outcome=NOT_ROUTED\n"));
    assert!(text.contains(&log));
}

/// From test_attempt_ladder.py::test_write_attempt_log_creates_the_directory
#[test]
fn attempt_log_creates_its_directory() {
    let dir = scratch("nested").join("nested").join("attempts");
    let p = ladder::write_attempt_log(&dir, &rec(1, 2, "4", 0, Outcome::Routed, ROUTED_OK_LOG))
        .unwrap();
    assert!(p.is_file());
}

/// From test_attempt_ladder.py::test_write_attempt_log_does_not_raise_when_the_path_is_unwritable
#[test]
fn attempt_log_to_unwritable_path_is_none() {
    let blocker = scratch("blocker").join("blocker");
    std::fs::write(&blocker, "not a directory").unwrap();
    let r = rec(1, 2, "4", 0, Outcome::Routed, ROUTED_OK_LOG);
    assert!(ladder::write_attempt_log(&blocker, &r).is_none());
}

/// From test_attempt_ladder.py::test_zero_attempts_does_not_crash
#[test]
fn zero_attempts_summarise_to_nothing() {
    assert!(ladder::summarize(&[]).is_none());
    assert!(ladder::format_summary(None, &[], None).is_none());
}

/// From test_attempt_ladder.py::test_single_successful_attempt_does_not_crash_and_summarises_to_nothing
#[test]
fn single_success_summarises_to_nothing() {
    let records = [rec(1, 4, "4", 0, Outcome::Routed, ROUTED_OK_LOG)];
    let s = ladder::summarize(&records).unwrap();
    assert_eq!(s.total, 1);
    assert!(s.succeeded);
    assert!(s.representative.is_none());
    assert!(ladder::format_summary(Some(&s), &records, None).is_none());
}

/// From test_attempt_ladder.py::test_single_failing_attempt_reports_plainly_not_as_a_distribution
#[test]
fn single_failure_reports_plainly() {
    let records = [rec(
        1,
        4,
        "4",
        0,
        Outcome::NotRouted,
        &arc_log("s_hwdata[2]"),
    )];
    let s = ladder::summarize(&records).unwrap();
    assert_eq!(s.total, 1);
    assert!(!s.succeeded);
    assert_eq!(s.representative, Some(0));
    let text = ladder::format_summary(Some(&s), &records, None).unwrap();
    assert!(text.contains("1 attempt ran"));
    assert!(text.contains("not enough attempts"));
}

/// From test_attempt_ladder.py::test_counts_an_identical_recurring_signature_across_attempts
#[test]
fn recurring_signature_is_counted_most_common_first() {
    let records = [
        rec(1, 2, "4", 0, Outcome::NotRouted, &arc_log("s_hreadyout")),
        rec(2, 4, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(3, 8, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(4, 8, "2", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
    ];
    let s = ladder::summarize(&records).unwrap();
    assert_eq!(s.total, 4);
    assert!(!s.succeeded);
    assert!(!s.all_distinct);
    let (top, count) = &s.signature_counts[0];
    assert_eq!(top.kind, "ARC_FAILURE");
    assert_eq!(top.key, "s_hwdata[2]");
    assert_eq!(*count, 3);
    assert_eq!(sig_attempts(&s, "s_hwdata[2]"), vec![2, 3, 4]);
    assert_eq!(s.signature_counts[1].0.key, "s_hreadyout");
    assert_eq!(s.signature_counts[1].1, 1);
}

/// From test_attempt_ladder.py::test_representative_is_the_last_attempt_bearing_the_recurring_signature
#[test]
fn representative_is_last_attempt_with_recurring_signature() {
    let records = [
        rec(1, 2, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(2, 4, "4", 0, Outcome::NotRouted, &arc_log("dut.beat[0]")),
        rec(3, 8, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
    ];
    let s = ladder::summarize(&records).unwrap();
    let r = &records[s.representative.unwrap()];
    assert_eq!(r.index, 3);
    assert_eq!(r.cap, 8);
}

/// From test_attempt_ladder.py::test_format_ladder_summary_names_the_recurring_arc_and_attempt_counts
#[test]
fn summary_names_recurring_arc_counts_and_log_dir() {
    let dir = scratch("summary");
    let records = [
        rec(1, 2, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(2, 4, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(3, 8, "4", 0, Outcome::NotRouted, &arc_log("dut.beat[0]")),
    ];
    let text = summary_text(&records, Some(&dir)).unwrap();
    for part in ["3 attempts", "s_hwdata[2]", "2x", "attempts 1, 2"] {
        assert!(text.contains(part), "{text}");
    }
    assert!(text.contains(&dir.display().to_string()));
}

/// From test_attempt_ladder.py::test_every_attempt_disagreeing_is_reported_as_the_finding_not_papered_over
#[test]
fn all_disagreeing_attempts_are_reported_as_the_finding() {
    let records = [
        rec(1, 2, "4", 0, Outcome::NotRouted, &arc_log("s_hreadyout")),
        rec(2, 4, "4", 0, Outcome::NotRouted, &arc_log("dut.beat[0]")),
        rec(3, 8, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
    ];
    let s = ladder::summarize(&records).unwrap();
    assert!(s.all_distinct);
    assert!(s.signature_counts.iter().all(|(_, c)| *c == 1));
    assert_eq!(records[s.representative.unwrap()].index, 3);
    let text = ladder::format_summary(Some(&s), &records, None).unwrap();
    assert!(text.contains("DIFFERENT terminal signature"));
    assert!(text.contains("no single arc recurs"));
}

/// From test_attempt_ladder.py::test_representative_description_matches_the_representative_own_signature_not_the_mode
#[test]
fn representative_is_described_by_its_own_signature() {
    let records = [
        rec(1, 2, "4", 0, Outcome::NotRouted, &arc_log("s_hreadyout")),
        rec(2, 4, "4", 0, Outcome::NotRouted, &arc_log("dut.beat[0]")),
        rec(3, 8, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
    ];
    let s = ladder::summarize(&records).unwrap();
    assert_eq!(records[s.representative.unwrap()].index, 3);
    assert_eq!(
        s.representative_signature.as_ref().unwrap().key,
        "s_hwdata[2]"
    );
    let text = ladder::format_summary(Some(&s), &records, None).unwrap();
    let tail = text.split("most representative").nth(1).unwrap();
    assert!(tail.contains("s_hwdata[2]"));
    assert!(!tail.contains("s_hreadyout"));
    assert!(!tail.contains("dut.beat[0]"));
}

/// From test_attempt_ladder.py::test_recurs_fraction_counts_only_failing_attempts_not_the_whole_ladder
#[test]
fn recurs_fraction_counts_failing_attempts() {
    let records = [
        rec(1, 2, "4", 0, Outcome::NotRouted, &arc_log("s_hreadyout")),
        rec(2, 4, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(3, 8, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(4, 8, "2", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
    ];
    assert!(
        summary_text(&records, None)
            .unwrap()
            .contains("recurs 3/4 failing attempts")
    );
}

/// From test_attempt_ladder.py::test_a_successful_final_attempt_is_excluded_from_failure_signatures
#[test]
fn successful_attempt_is_excluded_from_failure_signatures() {
    let records = [
        rec(1, 2, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(2, 4, "4", 0, Outcome::NotRouted, &arc_log("s_hwdata[2]")),
        rec(3, 8, "4", 0, Outcome::Routed, ROUTED_OK_LOG),
    ];
    let s = ladder::summarize(&records).unwrap();
    assert_eq!(s.total, 3);
    assert!(s.succeeded);
    assert_eq!(s.signature_counts[0].1, 2);
}

/// From test_attempt_ladder.py::test_aborted_and_nonretryable_get_their_own_stable_signatures
#[test]
fn aborted_and_nonretryable_have_stable_signatures() {
    let records = [
        rec(
            1,
            2,
            "4",
            0,
            Outcome::Aborted,
            "terminate called after throwing an exception\n",
        ),
        rec(2, 4, "4", 0, Outcome::Aborted, "Assertion failure: bogus\n"),
        rec(
            3,
            8,
            "4",
            0,
            Outcome::Nonretryable,
            "dedicated carry requires ...\n",
        ),
    ];
    let s = ladder::summarize(&records).unwrap();
    assert_eq!(s.signature_counts[0].0.kind, "ABORTED");
    assert_eq!(s.signature_counts[0].1, 2);
    assert_eq!(s.signature_counts[1].0.kind, "NONRETRYABLE");
}

/// From test_attempt_ladder.py::test_timing_failure_without_a_parsable_arc_gets_a_timing_signature
#[test]
fn timing_failure_without_arc_is_timing() {
    let r = rec(
        1,
        4,
        "4",
        0,
        Outcome::TimingFailed,
        "Info: Routing complete.\nInfo: No Fmax available.\n",
    );
    let s = ladder::summarize(std::slice::from_ref(&r)).unwrap();
    assert_eq!(s.representative, Some(0));
    assert_eq!(ladder::signature_for(&r).unwrap().kind, "TIMING");
}

/// From test_attempt_ladder.py::test_garbage_log_with_no_recognisable_marker_falls_back_to_other_and_never_raises
#[test]
fn empty_log_is_other_and_still_formats() {
    let records = [rec(1, 4, "4", 0, Outcome::NotRouted, "")];
    let s = ladder::summarize(&records).unwrap();
    assert_eq!(s.representative_signature.as_ref().unwrap().kind, "OTHER");
    assert!(ladder::format_summary(Some(&s), &records, None).is_some());
}

/// From test_attempt_ladder.py::test_placement_failure_does_not_become_a_routing_diagnosis
#[test]
fn placement_failures_are_not_routing_diagnoses() {
    for failure in [
        "Placing design failed.",
        "Unable to find legal placement for all cells, design is probably at utilisation limit.",
        "Unable to find legal placement for cell 'enable' of type 'AGRV2K_TILE_CONTROL' after 10001 attempts",
        "agrv2k: clock-enable cluster 'enable' has no legal same-tile slot assignment",
        "agrv2k: compaction requires a legal initial placement (example_cell)",
    ] {
        let log = format!(
            "Info: agrv2k validity: consumer cannot conduct fixed input net 'hsize[1]'\nERROR: {failure}\n"
        );
        let records: Vec<_> = (1..=2)
            .map(|i| rec(i, 4, &i.to_string(), 0, Outcome::NotRouted, &log))
            .collect();
        let s = ladder::summarize(&records).unwrap();
        assert_eq!(s.signature_counts[0].0.kind, "PLACEMENT", "{failure}");
        let text = ladder::format_summary(Some(&s), &records, None).unwrap();
        assert!(
            text.contains("placement failed before routing"),
            "{failure}"
        );
        assert!(!text.contains("routing did not complete"));
    }
}

/// From test_attempt_ladder.py::test_packing_refusal_keeps_its_named_reason_in_ladder_summary
#[test]
fn packing_refusal_keeps_its_reason() {
    let reason =
        "agrv2k: shared BRAM driver 'zero_source' has no BEL reaching all of its terminals";
    let log = format!("ERROR: {reason}\nERROR: Packing design failed.\n");
    let records = [
        rec(1, 0, "1", 0, Outcome::NotRouted, &log),
        rec(2, 0, "2", 0, Outcome::NotRouted, &log),
    ];
    let s = ladder::summarize(&records).unwrap();
    assert_eq!(s.representative_signature.as_ref().unwrap().kind, "PACKING");
    let text = ladder::format_summary(Some(&s), &records, None).unwrap();
    assert!(text.contains(reason));
    assert!(!text.contains("stage undetermined"));
}

/// From test_attempt_ladder.py::test_loading_failure_is_not_an_unknown_routing_failure
#[test]
fn loading_failure_is_before_routing() {
    let s = ladder::signature_for(&rec(
        1,
        0,
        "1",
        0,
        Outcome::NotRouted,
        "ERROR: Loading design failed.\n",
    ))
    .unwrap();
    assert_eq!(s.kind, "LOADING");
    assert!(s.detail.contains("before routing"));
}

/// From test_attempt_ladder.py::test_unknown_failure_does_not_assert_a_graph_or_router_cause
#[test]
fn unknown_failure_is_stage_undetermined() {
    let s =
        ladder::signature_for(&rec(1, 4, "4", 0, Outcome::NotRouted, "process stopped")).unwrap();
    assert_eq!(s.kind, "OTHER");
    assert!(s.detail.contains("stage undetermined"));
}

/// From test_attempt_ladder.py::test_compaction_diagnostic_does_not_hide_other_or_ambiguous_failures
#[test]
fn compaction_diagnostic_does_not_hide_other_failures() {
    for log in [
        "Info: agrv2k: compaction requires a legal initial placement (example_cell)\n",
        "ERROR: agrv2k: compaction requires a legal initial placement (example_cell)\nERROR: unknown failure\n",
        "ERROR: agrv2k: compaction requires a legal initial placement (example_cell)\nInfo: Routing complete.\n",
    ] {
        let s = ladder::signature_for(&rec(1, 0, "1", 0, Outcome::NotRouted, log)).unwrap();
        assert_eq!(s.kind, "OTHER", "{log}");
    }
}

// ---- router2_diagnostics.py

const REAL_INCIDENT_LINE: &str = "ERROR: Failed to route arc 1.0 of net 'dma_breq', from X15Y9_OMUX14 to X0Y5_SinkMUXPseudo199.\n";

/// From test_router2_diagnostics.py::test_parses_the_real_incident_line_exactly
#[test]
fn parses_the_real_incident_line() {
    let f = ladder::last_route_arc_failure(REAL_INCIDENT_LINE).unwrap();
    assert_eq!(f.net, "dma_breq");
    assert_eq!(f.src, "X15Y9_OMUX14");
    assert_eq!(f.dst, "X0Y5_SinkMUXPseudo199");
}

/// From test_router2_diagnostics.py::test_parses_from_a_realistic_multiline_log_with_surrounding_noise
#[test]
fn parses_arc_failure_from_noisy_log() {
    let log = format!(
        "[build] place&route (cap=4, seed=4, fanout off): nextpnr-generic --uarch agrv2k ...\n\
         Info: Packing constants..\nInfo: Routing..\n{REAL_INCIDENT_LINE}ERROR: place&route failed\n"
    );
    let f = ladder::last_route_arc_failure(&log).unwrap();
    assert_eq!(
        (f.net.as_str(), f.src.as_str(), f.dst.as_str()),
        ("dma_breq", "X15Y9_OMUX14", "X0Y5_SinkMUXPseudo199")
    );
}

/// From test_router2_diagnostics.py::test_last_failure_wins_when_a_log_concatenates_several_attempts
#[test]
fn last_arc_failure_wins() {
    let log = "Failed to route arc 1.0 of net 'dma_breq', from X15Y9_OMUX14 to X0Y5_SinkMUXPseudo199.\n\
               Failed to route arc 2.1 of net 'other_net', from X1Y1_A to X2Y2_B.\n";
    let f = ladder::last_route_arc_failure(log).unwrap();
    assert_eq!(
        (f.net.as_str(), f.src.as_str(), f.dst.as_str()),
        ("other_net", "X1Y1_A", "X2Y2_B")
    );
}

/// From test_router2_diagnostics.py::test_dotted_hierarchical_net_name_and_bel_style_wire_names
#[test]
fn dotted_net_and_slash_wire_names_parse_whole() {
    let log = "Failed to route arc 0.0 of net 'mem_ahb_boundary.mcu_htrans1', from X13/Y12/BufMUX02 to X13/Y12/BufMUX13.\n";
    let f = ladder::last_route_arc_failure(log).unwrap();
    assert_eq!(f.net, "mem_ahb_boundary.mcu_htrans1");
    assert_eq!(f.src, "X13/Y12/BufMUX02");
    assert_eq!(f.dst, "X13/Y12/BufMUX13");
}

/// From test_router2_diagnostics.py::test_malformed_or_absent_messages_do_not_match
#[test]
fn malformed_arc_messages_do_not_match() {
    for malformed in [
        "",
        "Routing complete.\n",
        "Failed to route arc of net 'x', from A to B.\n",
        "Failed to route arc 1.0 of net dma_breq, from A to B.\n",
        "Failed to route arc 1.0 of net 'dma_breq' from A to B.\n",
        "Failed to route arc 1.0 of net 'dma_breq', from A to B\n",
        "something Failed to route arc 1.x of net 'dma_breq', from A to B.\n",
    ] {
        assert!(
            ladder::last_route_arc_failure(malformed).is_none(),
            "{malformed:?}"
        );
    }
}

const REAL_PRE_ROUTING_BLOCK: &str = "Info: agrv2k: STUCK detail: reanchors_left=0 ebudget=2665 assigned=232/2112 root=X13Y12_BufMUX02\n\
Info: agrv2k: STUCK contested wire idx 12939 owner-entry '$abc$2546$auto$blifparse.cc:557:parse_blif$2853_LC' root X13Y12_BufMUX13\n\
ERROR: agrv2k: entry-anchor negotiation stuck at MCU input consumer '$abc$2546$auto$blifparse.cc:557:parse_blif$2548_LC' (no remaining candidates on any side, fails=60)\n\
ERROR: Packing design failed.\n";

/// From test_router2_diagnostics.py::test_detects_the_real_w32_packing_failure_block_verbatim
#[test]
fn detects_packing_failure_with_its_reason() {
    let (stage, reason) = ladder::pre_routing_failure(REAL_PRE_ROUTING_BLOCK).unwrap();
    assert_eq!(stage, "packing");
    assert!(reason.starts_with("ERROR: agrv2k: entry-anchor negotiation stuck"));
}

/// From test_router2_diagnostics.py::test_detects_a_bare_placing_design_failed_with_no_preceding_reason
/// (the Rust reports the raw marker where the Python's reason is None)
#[test]
fn detects_bare_placing_failure() {
    let (stage, reason) =
        ladder::pre_routing_failure("Info: something\nERROR: Placing design failed.\n").unwrap();
    assert_eq!(stage, "placing");
    assert_eq!(reason, "Placing design failed.");
}

/// From test_router2_diagnostics.py::test_detects_loading_design_failed
#[test]
fn detects_loading_failure() {
    let (stage, _) = ladder::pre_routing_failure("ERROR: Loading design failed.\n").unwrap();
    assert_eq!(stage, "loading");
}

/// From test_router2_diagnostics.py::test_no_pre_routing_marker_returns_none
#[test]
fn no_pre_routing_marker_is_none() {
    for text in [
        "",
        "Info: Routing complete.\n",
        "ERROR: Failed to route arc 1.0 of net 'x', from A to B.\n",
        "ERROR: Packing design fail\n",
        "ERROR: packing design failed.\n",
    ] {
        assert!(ladder::pre_routing_failure(text).is_none(), "{text:?}");
    }
}

/// From test_router2_diagnostics.py::test_pre_routing_reason_does_not_reach_past_an_unrelated_line
#[test]
fn pre_routing_reason_stops_at_unrelated_line() {
    let log =
        "ERROR: some unrelated earlier error\nInfo: something\nERROR: Packing design failed.\n";
    let (stage, reason) = ladder::pre_routing_failure(log).unwrap();
    assert_eq!(stage, "packing");
    assert_eq!(reason, "Packing design failed.");
}

// ---- cli.py ladder helpers

/// From test_tile_compaction_default.py::test_compact_exhaustion_allows_uncompacted_retry
#[test]
fn compaction_exhaustion_allows_uncompacted_retry() {
    let placement = rec(
        1,
        16,
        "4",
        0,
        Outcome::NotRouted,
        "ERROR: Unable to place cell",
    );
    let routing = rec(
        1,
        16,
        "4",
        0,
        Outcome::NotRouted,
        "ERROR: Failed to route arc 1.0 of net 'state', from X1Y1_RMUX01 to X2Y1_IMUX00.\n",
    );
    let both = [placement, routing];
    assert!(ladder::tile_compaction_fallback_allowed(true, &both));
    assert!(!ladder::tile_compaction_fallback_allowed(false, &both));
    assert!(!ladder::tile_compaction_fallback_allowed(true, &[]));
}

/// From test_tile_compaction_default.py::test_known_unsafe_route_can_retry_placement_but_not_hide_timing_failure
#[test]
fn unsafe_route_allows_compaction_fallback_but_timing_failure_does_not() {
    let placement = rec(
        1,
        16,
        "4",
        0,
        Outcome::NotRouted,
        "ERROR: Unable to place cell",
    );
    let unsafe_ = rec(1, 16, "4", 0, Outcome::RoutedUnsafe, "Routing complete");
    assert!(ladder::tile_compaction_fallback_allowed(
        true,
        &[placement, unsafe_.clone()]
    ));
    let timing = rec(1, 16, "4", 0, Outcome::TimingFailed, "Timing failed");
    assert!(!ladder::tile_compaction_fallback_allowed(
        true,
        &[unsafe_, timing]
    ));
}

fn other_failure_classes() -> Vec<AttemptRecord> {
    let r = |log: &str, o| rec(1, 16, "4", 0, o, log);
    vec![
        r("unknown implementation failure", Outcome::NotRouted),
        r("timeout after 30 seconds", Outcome::NotRouted),
        r(
            "Unable to place cell\nplace&route time limit exceeded (30 seconds)",
            Outcome::NotRouted,
        ),
        r("Routing complete", Outcome::Routed),
        r("Routing complete", Outcome::TimingFailed),
        r("Unable to place cell", Outcome::Aborted),
        r("Unable to place cell", Outcome::Nonretryable),
    ]
}

/// From test_tile_compaction_default.py::test_fallback_does_not_hide_unclassified_or_fatal_failures
#[test]
fn compaction_fallback_does_not_hide_other_failures() {
    let placement = rec(
        1,
        16,
        "4",
        0,
        Outcome::NotRouted,
        "ERROR: Unable to place cell",
    );
    for other in other_failure_classes() {
        assert!(
            !ladder::tile_compaction_fallback_allowed(true, &[placement.clone(), other.clone()]),
            "{other:?}"
        );
    }
}

fn dffe_document() -> serde_json::Value {
    json!({"modules": {"top": {"cells": {"state": {"type": "DFFE"}}}}})
}

fn enable_placement() -> AttemptRecord {
    rec(
        1,
        16,
        "4",
        0,
        Outcome::NotRouted,
        "ERROR: clock-enable cluster has no legal same-tile slot assignment",
    )
}

/// From test_native_enable_fallback.py::test_native_placement_fallback_requires_live_native_population
#[test]
fn native_enable_fallback_needs_native_dffe_and_records() {
    let doc = dffe_document();
    let p = [enable_placement()];
    assert!(ladder::native_enable_fallback_allowed(true, &doc, &p));
    assert!(!ladder::native_enable_fallback_allowed(false, &doc, &p));
    assert!(!ladder::native_enable_fallback_allowed(
        true,
        &json!({}),
        &p
    ));
    assert!(!ladder::native_enable_fallback_allowed(true, &doc, &[]));
}

/// From test_native_enable_fallback.py::test_native_fallback_does_not_hide_other_failure_classes
#[test]
fn native_enable_fallback_does_not_hide_other_failures() {
    let doc = dffe_document();
    for other in other_failure_classes() {
        assert!(
            !ladder::native_enable_fallback_allowed(
                true,
                &doc,
                &[enable_placement(), other.clone()]
            ),
            "{other:?}"
        );
    }
}

fn infeasible_report(group: &str, candidate: i64, legal: i64, rejected: i64) -> serde_json::Value {
    json!({
        "schema": "agrv2k.native-enable-infeasible.v1",
        "stage": "prepare_control_placements",
        "groups": [{
            "key": group, "native_ff_count": 6,
            "candidate_tiles": candidate,
            "legal_tiles": legal, "rejected_enable_driver": rejected,
        }],
    })
}

fn write_json(dir: &Path, name: &str, v: &serde_json::Value) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, serde_json::to_string(v).unwrap()).unwrap();
    p
}

/// From test_native_enable_fallback.py::test_selective_fallback_accepts_only_explicit_zero_reachability_report
#[test]
fn selective_fallback_accepts_explicit_zero_reachability_report() {
    let dir = scratch("selective_accept");
    let p = write_json(
        &dir,
        "native-enable.json",
        &infeasible_report("000000000000ab12", 6, 0, 6),
    );
    let report = ladder::load_native_enable_infeasible_report(&p).unwrap();
    assert_eq!(
        report.as_deref(),
        Some(&["000000000000ab12".to_string()][..])
    );
    let doc = dffe_document();
    let records = [enable_placement()];
    assert!(ladder::native_enable_selective_fallback_allowed(
        true,
        &doc,
        &records,
        report.as_deref(),
        &[]
    ));
    assert!(!ladder::native_enable_selective_fallback_allowed(
        true,
        &doc,
        &records,
        report.as_deref(),
        &["selective_data_logic_enable".to_string()]
    ));
    assert!(!ladder::native_enable_selective_fallback_allowed(
        true,
        &doc,
        &records,
        None,
        &[]
    ));
}

/// From test_native_enable_fallback.py::test_selective_report_overrides_only_ambiguous_placement_signature
#[test]
fn selective_report_overrides_only_ambiguous_signatures() {
    let report = vec!["000000000000ab12".to_string()];
    let doc = dffe_document();
    let r = |log: &str, o| [rec(1, 16, "4", 0, o, log)];
    assert!(ladder::native_enable_selective_fallback_allowed(
        true,
        &doc,
        &r("unknown implementation failure", Outcome::NotRouted),
        Some(&report),
        &[]
    ));
    assert!(!ladder::native_enable_selective_fallback_allowed(
        true,
        &doc,
        &r(
            "place&route time limit exceeded (20 seconds)",
            Outcome::NotRouted
        ),
        Some(&report),
        &[]
    ));
    assert!(!ladder::native_enable_selective_fallback_allowed(
        true,
        &doc,
        &r("placed", Outcome::Aborted),
        Some(&report),
        &[]
    ));
}

/// From test_native_enable_fallback.py::test_selective_fallback_rejects_nonexact_or_partial_placement_failures
#[test]
fn partial_or_nonexact_infeasibility_selects_nothing() {
    let dir = scratch("selective_partial");
    for (candidate, legal, rejected) in [(0, 0, 6), (6, 1, 6), (6, 0, 5)] {
        let p = write_json(
            &dir,
            "r.json",
            &infeasible_report("000000000000ab12", candidate, legal, rejected),
        );
        assert_eq!(
            ladder::load_native_enable_infeasible_report(&p).unwrap(),
            None
        );
    }
}

/// From test_native_enable_fallback.py::test_selective_fallback_banks_stable_ids_from_multiple_attempts
#[test]
fn infeasible_groups_union_across_attempt_reports() {
    let dir = scratch("selective_union");
    let paths: Vec<_> = ["000000000000000a", "00000000000000ff"]
        .iter()
        .enumerate()
        .map(|(i, g)| {
            write_json(
                &dir,
                &format!("attempt{i}.json"),
                &infeasible_report(g, 6, 0, 6),
            )
        })
        .collect();
    assert_eq!(
        ladder::native_enable_infeasible_groups(&paths).unwrap(),
        Some(vec![
            "000000000000000a".to_string(),
            "00000000000000ff".to_string()
        ])
    );
}

/// From test_native_enable_fallback.py::test_selective_fallback_deduplicates_failed_chunks_of_one_enable_group
#[test]
fn infeasible_report_deduplicates_group_chunks() {
    let dir = scratch("selective_dedup");
    let mut report = infeasible_report("000000000000ab12", 6, 0, 6);
    let g = report["groups"][0].clone();
    report["groups"].as_array_mut().unwrap().push(g);
    let p = write_json(&dir, "r.json", &report);
    assert_eq!(
        ladder::load_native_enable_infeasible_report(&p).unwrap(),
        Some(vec!["000000000000ab12".to_string()])
    );
}

/// From test_native_enable_fallback.py::test_selective_fallback_rejects_invalid_report_counts
#[test]
fn infeasible_report_rejects_invalid_counts() {
    let dir = scratch("selective_counts");
    for (field, value) in [
        ("native_ff_count", json!(0)),
        ("native_ff_count", json!(true)),
        ("candidate_tiles", json!(true)),
        ("legal_tiles", json!(true)),
        ("rejected_enable_driver", json!(true)),
    ] {
        let mut report = infeasible_report("000000000000ab12", 6, 0, 6);
        report["groups"][0][field] = value;
        let p = write_json(&dir, "r.json", &report);
        let err = ladder::load_native_enable_infeasible_report(&p).unwrap_err();
        assert!(err.to_string().contains("invalid counts"), "{field}: {err}");
    }
}

/// From test_native_enable_fallback.py::test_selective_fallback_never_uses_display_names_or_unknown_schema
#[test]
fn infeasible_report_rejects_unknown_schema_and_display_names() {
    let dir = scratch("selective_schema");
    let mut bad = infeasible_report("$abc$auto$unstable", 6, 0, 6);
    bad["schema"] = json!("wrong");
    let p = write_json(&dir, "r.json", &bad);
    let err = ladder::load_native_enable_infeasible_report(&p).unwrap_err();
    assert!(err.to_string().contains("unknown schema"), "{err}");
    let display_name = write_json(
        &dir,
        "names.json",
        &infeasible_report("$abc$auto$unstable", 6, 0, 6),
    );
    let err = ladder::load_native_enable_infeasible_report(&display_name).unwrap_err();
    assert!(err.to_string().contains("no stable key"), "{err}");
}

/// From test_build_attempt_timeout.py::test_routing_marker_with_timeout_exit_cannot_be_accepted
/// and test_large_flow_helpers.py::test_timing_failure_is_not_accepted_as_route_success
#[test]
fn route_success_needs_exit_zero_routing_and_optional_fmax() {
    assert!(!ladder::route_and_timing_succeeded(
        "Routing complete",
        124,
        false
    ));
    let routed = "Info: Routing complete.\nInfo: Max frequency 24.0 MHz (FAIL at 48.0 MHz)";
    assert!(ladder::route_and_timing_succeeded(routed, 0, false));
    assert!(!ladder::route_and_timing_succeeded(routed, 1, false));
    assert!(!ladder::route_and_timing_succeeded(
        "route failed",
        0,
        false
    ));
    let no_paths = "Info: Routing complete.\nInfo: No Fmax available; no interior timing paths found in design.";
    assert!(ladder::route_and_timing_succeeded(no_paths, 0, false));
    assert!(!ladder::route_and_timing_succeeded(no_paths, 0, true));
    assert!(ladder::nonretryable_uarch_failure(
        "ERROR: agrv2k: dedicated carry requires 25 slices from slot 0"
    ));
    assert!(ladder::nonretryable_uarch_failure(
        "agrv2k: malformed or branched carry graph"
    ));
    assert!(!ladder::nonretryable_uarch_failure(
        "ERROR: Failed to route arc 3.0"
    ));
}

/// From test_large_flow_helpers.py::test_uarch_devdb_preflight_and_abort_detection (abort half)
#[test]
fn abort_detection_matches_crash_text_only() {
    assert!(ladder::aborted(
        "terminate called after throwing an instance"
    ));
    assert!(ladder::aborted("Assertion failure: x"));
    assert!(!ladder::aborted("ERROR: Failed to route arc"));
}

/// From test_large_flow_helpers.py::test_uarch_devdb_preflight_and_abort_detection (devdb half)
#[test]
fn devdb_preflight_needs_complete_tables_and_clkin() {
    let dir = scratch("devdb");
    for name in [
        "dev_meta.csv",
        "dev_wires.csv",
        "dev_belpins.csv",
        "dev_pips.csv",
    ] {
        std::fs::write(dir.join(name), "header\n").unwrap();
    }
    let err = validate_devdb(&dir).unwrap_err();
    assert!(err.contains("missing dev_bels.csv"), "{err}");
    std::fs::write(dir.join("dev_bels.csv"), "name,type,x,y,z\n").unwrap();
    let err = validate_devdb(&dir).unwrap_err();
    assert!(err.contains("no CLKIN bel"), "{err}");
    std::fs::write(
        dir.join("dev_bels.csv"),
        "name,type,x,y,z\nCLKIN,GENERIC_IOB,1,4,0\n",
    )
    .unwrap();
    validate_devdb(&dir).unwrap();
}

/// From test_large_flow_helpers.py::test_uarch_attempts_honor_requested_cap_after_fanout_split
#[test]
fn attempts_sweep_caps_then_heap_then_fanout_splits() {
    let a = ladder::uarch_attempts(5, 2, false, false, false);
    assert_eq!(&a[..5], &[(2, 0), (4, 0), (5, 0), (8, 0), (0, 0)]);
    assert_eq!(&a[5..7], &[(5, 16), (8, 16)]);
    assert_eq!(&a[a.len() - 2..], &[(5, 2), (8, 2)]);
    assert_unique(&a);
}

fn assert_unique(a: &[(i64, i64)]) {
    let set: std::collections::BTreeSet<_> = a.iter().collect();
    assert_eq!(set.len(), a.len(), "{a:?}");
}

/// From test_large_flow_helpers.py::test_uarch_attempts_can_prioritize_the_qualified_portb_shape
#[test]
fn portb_shape_is_tried_first() {
    let a = ladder::uarch_attempts(5, 2, true, false, false);
    assert_eq!(a[0], (5, 16));
    assert_unique(&a);
    assert!(a.contains(&(2, 0)));
    assert!(a.contains(&(8, 2)));
}

/// From test_uarch_placer_heap.py::test_heap_rung_is_first_except_for_qualified_portb_shape
#[test]
fn heap_rung_is_first_except_for_portb_shape() {
    let heap = ladder::uarch_attempts(5, 2, false, true, false);
    assert_eq!(heap[0], (0, 0));
    assert_unique(&heap);
    let portb = ladder::uarch_attempts(5, 2, true, true, false);
    assert_eq!(portb[0], (5, 16));
    assert_eq!(portb[1], (0, 0));
}

/// From test_uarch_placer_heap.py::test_logic_memory_prioritizes_buffering_without_losing_fallbacks
#[test]
fn logic_memory_puts_buffering_first_and_keeps_fallbacks() {
    for cap in [2, 5, 8] {
        for heap in [false, true] {
            let ordinary = ladder::uarch_attempts(cap, 2, false, heap, false);
            let memory = ladder::uarch_attempts(cap, 2, false, heap, true);
            assert_eq!(memory[0], (cap, 16));
            assert_unique(&memory);
            let a: std::collections::BTreeSet<_> = memory.iter().collect();
            let b: std::collections::BTreeSet<_> = ordinary.iter().collect();
            assert_eq!(a, b);
            let strip = |v: &[(i64, i64)]| -> Vec<(i64, i64)> {
                v.iter().copied().filter(|r| *r != (cap, 16)).collect()
            };
            assert_eq!(strip(&memory), strip(&ordinary));
            assert_eq!(ladder::uarch_attempts(cap, 2, true, heap, true), memory);
        }
    }
}

/// From test_placement_seed.py::test_explicit_seed_overrides_each_placement_family
#[test]
fn explicit_seed_overrides_each_placement_family() {
    for seed in [0, 7, u32::MAX] {
        for generic in [false, true] {
            assert_eq!(
                ladder::placement_seeds(generic, &["99".into()], Some(seed)),
                vec![seed.to_string()]
            );
        }
    }
}

/// From test_placement_seed.py::test_default_seed_sweeps_and_legacy_constructive_override_are_preserved
#[test]
fn default_seed_sweeps() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(
        ladder::placement_seeds(true, &s(&["99"]), None),
        s(&["1", "2", "3", "4"])
    );
    assert_eq!(
        ladder::placement_seeds(false, &s(&["4", "2", "7"]), None),
        s(&["4", "2", "7"])
    );
    assert_eq!(
        ladder::placement_seeds(false, &s(&["99"]), None),
        s(&["99"])
    );
}

/// From test_large_flow_helpers.py::test_carry_seed_unplaceable_signature
#[test]
fn carry_seed_unplaceable_matches_only_its_message() {
    let hit = "Info: agrv2k: carry graph preflight '$CARRY_SEED': 1 typed footprints\n\
               ERROR: Unable to find legal placement for cell '$CARRY_SEED' of type 'GENERIC_SLICE' after 10001 attempts, check constraints and utilisation.\n";
    assert!(ladder::carry_seed_unplaceable(hit));
    assert!(ladder::carry_seed_unplaceable(
        &hit.replace("$CARRY_SEED'", "$CARRY_SEED_1'")
    ));
    assert!(!ladder::carry_seed_unplaceable(
        "ERROR: Unable to find legal placement for cell 'foo' after 10001 attempts"
    ));
    assert!(!ladder::carry_seed_unplaceable("Info: Routing complete.\n"));
}

/// From test_large_flow_helpers.py::test_enable_cluster_unplaceable_signature
#[test]
fn enable_cluster_unplaceable_matches_only_its_message() {
    let hit = "Info: agrv2k: flexible enable cluster '$agrv2k_clken$$abc$1145$auto$opt_dff.cc:350:make_patterns_logic$1004$0': 10 register(s), 0 legal tile assignment(s)\n\
               ERROR: agrv2k: clock-enable cluster '$agrv2k_clken$$abc$1145$auto$opt_dff.cc:350:make_patterns_logic$1004$0' has no legal same-tile slot assignment\n";
    assert!(ladder::enable_cluster_unplaceable(hit));
    assert!(!ladder::enable_cluster_unplaceable(
        "ERROR: Unable to find legal placement for cell 'foo' after 10001 attempts"
    ));
    assert!(!ladder::enable_cluster_unplaceable(
        "Info: agrv2k: flexible enable cluster 'x': 4 register(s), 3 legal tile assignment(s)\n"
    ));
}

/// From test_large_flow_helpers.py::test_unmappable_cell_type_signature
#[test]
fn unmappable_cell_type_matches_only_its_message() {
    assert!(ladder::unmappable_cell_type(
        "ERROR: Unable to place cell '$auto$opt_share.cc:244:merge_operators$531', no BELs remaining to implement cell type '$mux'"
    ));
    assert!(!ladder::unmappable_cell_type(
        "ERROR: Unable to find legal placement for cell 'foo' after 10001 attempts"
    ));
}

/// From test_large_flow_helpers.py::test_malformed_register_input_signature
#[test]
fn malformed_register_input_matches_only_its_message() {
    assert!(ladder::malformed_register_input(
        "ERROR: agrv2k: relative cluster rejects malformed register input on '$abc$1325$auto$blifparse.cc:557:parse_blif$1386_LC' at tile offset X0Y0Z5: LOCAL_QIN_I2: requires own-Q feedback on I[2]"
    ));
    assert!(!ladder::malformed_register_input(
        "ERROR: agrv2k: no compatible free slice bel on assigned tile (14,4) for cell 'x'"
    ));
}

// ---- build refusals before any tool runs

type ProjectEdit = Box<dyn Fn(&mut Project)>;

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn project(root: &Path) -> Project {
    Project {
        root: root.to_path_buf(),
        device: "AGRV2KL48".into(),
        sources: vec![root.join("top.v")],
        top: Some("top".into()),
        output: root.join("build").join("fabric.bin"),
        pcf: None,
        uarch: true,
        mcu_bridge: false,
        leds: false,
        freq: None,
        seed: None,
        hard_carry: false,
        sysclk: None,
        hse: None,
        qualified_profile: None,
        external: false,
        mcu: false,
        flash: false,
    }
}

/// Run the build expecting a refusal; returns (message, log).
fn refuse(req: &BuildRequest) -> (String, Vec<String>) {
    let err = match build(req) {
        Ok(_) => panic!("build unexpectedly succeeded"),
        Err(e) => e,
    };
    let f = err
        .downcast_ref::<BuildFailure>()
        .unwrap_or_else(|| panic!("not a BuildFailure: {err:#}"));
    (f.message.clone(), f.report.log.clone())
}

fn request(name: &str, edit: impl FnOnce(&mut Project)) -> BuildRequest {
    let root = scratch(name);
    let mut p = project(&root);
    edit(&mut p);
    BuildRequest::new(p, data_dir(), root.join("work"))
}

/// A request whose build stops right after the environment setup: its PCF
/// does not exist, so setup's log lines are visible without running Yosys.
fn stops_after_setup(name: &str, edit: impl FnOnce(&mut Project)) -> BuildRequest {
    request(name, |p| {
        p.pcf = Some(p.root.join("missing.pcf"));
        edit(p);
    })
}

/// From test_build_attempt_timeout.py::test_invalid_attempt_limit_is_rejected_before_build_work
#[test]
fn invalid_attempt_limit_is_refused() {
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut req = request("timeout", |_| {});
        req.attempt_timeout = Some(t);
        let (message, _) = refuse(&req);
        assert_eq!(
            message,
            "--attempt-timeout must be a finite positive number of seconds"
        );
        assert!(!req.work_dir.exists(), "build work began for {t}");
    }
}

/// From test_placement_seed.py::test_project_seed_cannot_be_ignored_by_other_build_paths
/// and test_inapplicable_seed_is_rejected_before_tools
#[test]
fn seed_is_refused_outside_source_based_native_builds() {
    let cases: Vec<ProjectEdit> = vec![
        Box::new(|p| p.sources.clear()),
        Box::new(|p| {
            p.sources.clear();
            p.qualified_profile = Some("fixed".into());
        }),
        Box::new(|p| p.uarch = false),
        Box::new(|p| p.external = true),
        Box::new(|p| p.qualified_profile = Some("unused-profile".into())),
    ];
    for (i, edit) in cases.iter().enumerate() {
        let mut req = request("seed_paths", |p| {
            p.seed = Some(7);
            edit(p);
        });
        let (message, _) = refuse(&req);
        assert!(
            message.contains("source-based native FPGA project"),
            "case {i}: {message}"
        );
        req.project.seed = None;
        req.seed = Some(0);
        let (message, _) = refuse(&req);
        assert!(
            message.contains("source-based native FPGA project"),
            "case {i} (--seed): {message}"
        );
    }
}

/// From test_placement_seed.py::test_project_seed_cannot_be_ignored_by_other_build_paths
/// (`{'seed': True}` and out-of-range seeds)
#[test]
fn out_of_range_project_seed_is_refused() {
    for seed in [-1, 1 << 32] {
        // An invalid --top would refuse later; the seed must be refused first.
        let req = request("seed_range", |p| {
            p.seed = Some(seed);
            p.top = Some("1bad".into());
        });
        let (message, _) = refuse(&req);
        assert!(
            message.contains("--seed must be an integer between"),
            "{seed}: {message}"
        );
    }
}

/// From test_large_flow_helpers.py::test_cli_parses_frequency_target_and_rejects_nonpositive
/// and test_build_frequency_selects_the_same_qualified_pll
#[test]
fn frequency_refusals() {
    let cases: [(ProjectEdit, &str); 4] = [
        (
            Box::new(|p| p.freq = Some(0.0)),
            "--freq must be greater than zero",
        ),
        (
            Box::new(|p| p.freq = Some(48.5)),
            "--freq must be an integer MHz value supported by the emitted PLL",
        ),
        (
            Box::new(|p| {
                p.freq = Some(25.0);
                p.hse = Some("16".into());
            }),
            "unsupported PLL ratio SYSCLK/HSE=25/16 MHz",
        ),
        (
            Box::new(|p| p.uarch = false),
            "only uarch (source-based native FPGA) projects are supported",
        ),
    ];
    for (edit, expected) in cases {
        let (message, _) = refuse(&request("freq", edit));
        assert!(message.starts_with(expected), "{message}");
    }
}

fn clock_line(log: &[String]) -> String {
    log.iter()
        .find(|l| l.starts_with("[build] clock:"))
        .cloned()
        .unwrap_or_default()
}

/// From test_large_flow_helpers.py::test_build_frequency_selects_the_same_qualified_pll
#[test]
fn frequency_selects_the_pll_rate() {
    let mut req = stops_after_setup("freq_select", |p| p.freq = Some(10.0));
    req.env.insert("AGRV2K_HSE".into(), "8".into());
    req.env.insert("AGRV2K_SYSCLK".into(), "100".into());
    let (_, log) = refuse(&req);
    assert_eq!(
        clock_line(&log),
        "[build] clock: timing target and emitted PLL = 10 MHz"
    );
    let (_, log) = refuse(&stops_after_setup("freq_default", |_| {}));
    assert_eq!(
        clock_line(&log),
        "[build] clock: timing target and emitted PLL = 10 MHz"
    );
    let mut req = stops_after_setup("freq_env", |_| {});
    req.env.insert("AGRV2K_SYSCLK".into(), "25".into());
    let (_, log) = refuse(&req);
    assert_eq!(
        clock_line(&log),
        "[build] clock: timing target and emitted PLL = 25 MHz"
    );
}

const COMPACTION_LINE: &str =
    "[build] routing-aware tile compaction enabled; uncompacted placement remains a fallback";

/// From test_tile_compaction_default.py::test_ordinary_build_compacts_and_fallback_is_one_way
/// and test_explicit_or_replayed_placement_is_not_reinterpreted
#[test]
fn tile_compaction_is_default_unless_explicit_or_replayed() {
    let (_, log) = refuse(&stops_after_setup("compact_default", |_| {}));
    assert!(log.iter().any(|l| l == COMPACTION_LINE), "{log:#?}");
    for (k, v) in [
        ("AGRV2K_TILE_COMPACT", "0"),
        ("AGRV2K_TILE_COMPACT", "1"),
        ("AGRV2K_TILE_COMPACT", "invalid"),
        ("AGRV2K_REPLAY_BELS", "map.json"),
        ("AGRV2K_REPLAY_BELS_HARD", "map.json"),
    ] {
        let mut req = stops_after_setup("compact_explicit", |_| {});
        req.env.insert(k.into(), v.into());
        let (_, log) = refuse(&req);
        assert!(!log.iter().any(|l| l == COMPACTION_LINE), "{k}={v}");
    }
}
