//! Behaviour carried over from the reference engine's emitted-device-graph tests: what `emit::build`
//! puts in the graph under the release-strict profiles and their opt-ins.

#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use weird_agrv2k::csv::Table;
use weird_agrv2k::{Options, emit};

const STRICT: [&str; 6] = [
    "AGRV2K_CONDUCTION_GATE=1",
    "AGRV2K_HW_CARRY=1",
    "AGRV2K_LEDPADS=1",
    "AGRV2K_STRICT_GATE=1",
    "AGRV2K_XBAR_CONDUCT=1",
    "AGRV2K_CLEAN_SEL_GATE=1",
];
const PCF: [&str; 4] = [
    "AGRV2K_PHYSICAL_IO=1",
    "AGRV2K_PADFEED_TOP=1",
    "AGRV2K_HARDEN_PADFEED=1",
    "AGRV2K_LEFT_PAD_OUT=1",
];

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn chipdb() -> PathBuf {
    data().join("chipdb")
}

fn options(settings: &[&str]) -> Options {
    let mut o = Options::new();
    for s in settings {
        let (k, v) = s.split_once('=').unwrap();
        o.set(k, v);
    }
    o
}

fn strict_with(extra: &[&str]) -> Options {
    let all: Vec<&str> = STRICT.iter().chain(extra).copied().collect();
    options(&all)
}

/// The parts of an emitted graph the tests look at (thread-safe, unlike `Arch`).
struct Graph {
    /// name -> (type, src, dst, delay)
    pips: HashMap<String, (String, String, String, f64)>,
    /// (name, type, x, y, z)
    bels: Vec<(String, String, i64, i64, i64)>,
    /// (bel, pin, wire, dir)
    belpins: Vec<(String, String, String, &'static str)>,
    log: Vec<String>,
}

impl Graph {
    fn of(a: &emit::Arch) -> Graph {
        Graph {
            pips: a
                .rec
                .pips
                .iter()
                .map(|p| {
                    (
                        p.name.clone(),
                        (p.ty.clone(), p.src.clone(), p.dst.clone(), p.delay),
                    )
                })
                .collect(),
            bels: a.rec.bels.clone(),
            belpins: a.rec.belpins.clone(),
            log: a.log.clone(),
        }
    }

    fn build(opts: Options) -> Graph {
        Graph::of(&emit::build(opts, &data()).unwrap())
    }

    fn has(&self, name: &str) -> bool {
        self.pips.contains_key(name)
    }

    fn has_edge(&self, src: &str, dst: &str) -> bool {
        self.has(&format!("{src}.{dst}"))
    }

    fn count(&self, ty: &str) -> usize {
        self.pips.values().filter(|p| p.0 == ty).count()
    }
}

fn strict() -> &'static Graph {
    static G: OnceLock<Graph> = OnceLock::new();
    G.get_or_init(|| Graph::build(strict_with(&[])))
}

fn strict_pcf() -> &'static Graph {
    static G: OnceLock<Graph> = OnceLock::new();
    G.get_or_init(|| Graph::build(strict_with(&PCF)))
}

fn rows(name: &str) -> Vec<HashMap<String, String>> {
    let table = Table::read(&chipdb().join(name)).unwrap();
    table
        .rows()
        .map(|r| {
            table
                .header
                .iter()
                .map(|h| (h.clone(), r.s(h).to_string()))
                .collect()
        })
        .collect()
}

fn mcu_exact_fields(opts: &Options) -> weird_agrv2k::io::mcu_ahb::ExactFields {
    let data = weird_agrv2k::data::Data::new(data(), None);
    weird_agrv2k::io::mcu_ahb::load_routing_metadata(&data, opts, &[], &BTreeMap::new(), None)
        .unwrap()
        .exact_pips
}

fn exact_key(src: &str, dst: &str) -> weird_agrv2k::io::PipKey {
    (
        weird_agrv2k::io::exact_wire(src).unwrap(),
        weird_agrv2k::io::exact_wire(dst).unwrap(),
    )
}

/// From test_analog_adc0_db0.py / _db1.py / _eoc.py (`*_route_is_exact_typed_and_read_only`:
/// the arch exposes the typed bel and bitgen encodes every configurable hop)
#[test]
fn adc0_sources_are_typed_bels_on_fully_encoded_corridors() {
    let g = strict();
    let fields = mcu_exact_fields(&strict_with(&[]));
    for (stem, ty, root, z) in [
        (
            "analog_adc0_db0",
            "AGRV2K_ADC0_DB0",
            "X22Y7_ADCDBSOURCE00",
            0,
        ),
        (
            "analog_adc0_eoc",
            "AGRV2K_ADC0_EOC",
            "X22Y7_ADCEOCSOURCE00",
            1,
        ),
        (
            "analog_adc0_db1",
            "AGRV2K_ADC0_DB1",
            "X22Y7_ADCDBSOURCE01",
            2,
        ),
    ] {
        let bel = format!("X22Y7_{ty}00");
        assert!(
            g.bels.contains(&(bel.clone(), ty.to_string(), 22, 7, z)),
            "{ty}"
        );
        assert!(g.belpins.contains(&(bel, "DB".into(), root.into(), "out")) || ty.ends_with("EOC"));
        for r in rows(&format!("{stem}_path.csv")) {
            assert!(g.has_edge(&r["src_wire"], &r["dst_wire"]), "{stem}: {r:?}");
        }
        for r in rows(&format!("{stem}_pip_cfg.csv")) {
            assert!(
                fields.contains_key(&exact_key(&r["src_wire"], &r["dst_wire"])),
                "{stem}: {r:?} has no exact field"
            );
        }
    }
    let eoc = "X22Y7_AGRV2K_ADC0_EOC00".to_string();
    assert!(
        g.belpins
            .contains(&(eoc, "EOC".into(), "X22Y7_ADCEOCSOURCE00".into(), "out"))
    );
}

/// From test_mcu_stop.py, test_mcu_ahb_controls.py (resetn, local interrupts, control lanes),
/// test_mcu_slave_ahb_response.py, test_mcu_slave_ahb_hrdata.py and test_mcu_dma_*.py:
/// each typed MCU primitive is a bel at its documented bel bit.
#[test]
fn typed_mcu_primitives_are_bels_at_their_bel_bits() {
    let g = strict();
    let typed: HashMap<i64, &str> = g
        .bels
        .iter()
        .filter(|b| (b.2, b.3) == (10, 5))
        .map(|b| (b.4, b.1.as_str()))
        .collect();
    let mut want: Vec<(i64, String)> = vec![
        (102, "MCU_AHB_HREADY".into()),
        (110, "MCU_AHB_HREADYOUT".into()),
        (120, "MCU_RESETN".into()),
        (125, "MCU_SLAVE_AHB_HREADYOUT".into()),
        (126, "MCU_SLAVE_AHB_HRESP".into()),
        (127, "MCU_SLAVE_AHB_HRDATA0".into()),
        (128, "MCU_DMA_CLR0".into()),
        (129, "MCU_DMA_TC0".into()),
        (130, "MCU_DMA_BREQ0".into()),
        (258, "MCU_STOP".into()),
    ];
    for bit in 0..4 {
        want.push((121 + bit, format!("MCU_LOCAL_INT{bit}")));
    }
    for lane in 1..32 {
        want.push((133 + lane, format!("MCU_SLAVE_AHB_HRDATA{lane}")));
    }
    for (bit, name) in want {
        assert_eq!(
            typed.get(&bit).copied(),
            Some(name.as_str()),
            "bel bit {bit}"
        );
    }
    let resetn = g
        .belpins
        .iter()
        .find(|p| p.0 == "X10Y5_MCU_RESETN120")
        .unwrap();
    assert_eq!(
        (resetn.1.as_str(), resetn.2.as_str()),
        ("RESETN", "X13Y5_BufMUX19")
    );
}

/// From test_bram_async_reset.py::test_arch_emits_async_reset_as_a_scalar_bel_pin
#[test]
fn bram_async_reset_is_a_scalar_bel_pin() {
    let g = strict();
    let reset: Vec<_> = g.belpins.iter().filter(|p| p.1 == "AsyncReset0").collect();
    assert_eq!(reset.len(), 4);
    for y in 1..5 {
        assert!(reset.iter().any(|p| p.0 == format!("X13Y{y}_BRAM")
            && p.2 == format!("X13Y{y}_TileAsyncMUX00")
            && p.3 == "in"));
    }
    assert!(!g.belpins.iter().any(|p| p.1.starts_with("AsyncReset0[")));
}

/// From test_bram_exit_cfg_admission.py::test_bram_exit_admission_is_unconditional_and_keyed_on_byte_exact_rows
/// and test_bram_parity_exits.py::test_every_parity_lane_has_an_admitted_exit_at_x13y4
#[test]
fn byte_exact_bram_exits_are_admitted_without_an_opt_in() {
    let g = strict();
    for (src, dst) in [
        ("X13Y4_BufMUX17", "X13Y4_RMUX15"),
        ("X13Y4_BufMUX18", "X13Y4_RMUX03"),
        ("X13Y4_BufMUX16", "X13Y4_RMUX08"),
        ("X13Y4_BufMUX17", "X13Y4_RMUX08"),
        ("X13Y4_BufMUX32", "X13Y4_RMUX01"),
        ("X13Y4_BufMUX33", "X13Y4_RMUX31"),
    ] {
        assert!(g.has_edge(src, dst), "{src} -> {dst}");
    }
    // every recovered lane wire has at least one admitted exit at X13Y4
    for r in rows("bram_vendor_recovered_exits.csv") {
        if r["dst_y"] == "4" {
            let src = format!("X13Y4_{}", r["src_res"]);
            assert!(
                g.pips
                    .values()
                    .any(|p| p.1 == src && p.2.starts_with("X13Y4_RMUX")),
                "{src} has no admitted exit"
            );
        }
    }
}

/// From test_boundary_mux_selectors.py::test_emitted_strict_devdb_excludes_unencodable_bbmuxw_edge
#[test]
fn strict_graph_excludes_unencodable_bbmuxw_edge() {
    let g = strict();
    assert_eq!(g.count("SLICE_QFB"), 2112);
    assert!(g.has("X14Y11_RMUX90.X13Y11_BBMUXW03"));
    assert!(!g.has("X14Y11_RMUX42.X13Y11_BBMUXW03"));
    assert!(g.has("X13Y10_BufMUX17.X14Y10_RMUX69"));
    assert!(!g.has("X13Y10_BufMUX17.X14Y10_RMUX50"));
    assert!(!g.has("X13Y10_InputMUX05.X16Y10_RMUX44"));
}

/// From test_bram_x9_haddr.py::test_x9_haddr_tables_are_consumed_by_arch_and_bitgen
#[test]
fn x9_full_address_corridor_is_gated_by_its_option() {
    let paths = rows("bram_x9_haddr_paths.csv");
    let cfg = rows("bram_x9_haddr_pip_cfg.csv");
    let narrow = strict();
    let full = Graph::build(strict_with(&["AGRV2K_X9_FULL_ADDRESS=1"]));
    assert!(
        narrow
            .log
            .contains(&"AGRV2K arch: loaded 21 x9 HADDR-to-BRAM hop(s) (0 skipped)".into())
    );
    assert!(
        full.log
            .contains(&"AGRV2K arch: loaded 53 x9 HADDR-to-BRAM hop(s) (0 skipped)".into())
    );
    for r in &paths {
        let name = format!("{}.{}", r["src_wire"], r["dst_wire"]);
        assert!(full.has(&name), "{name}");
        let low = r["logical_bit"].parse::<i64>().unwrap() <= 5;
        if low {
            assert!(narrow.has(&name), "{name}");
        } else {
            assert_ne!(
                narrow.pips.get(&name).map(|p| p.0.as_str()),
                Some("BRAMX9"),
                "{name} emitted without AGRV2K_X9_FULL_ADDRESS"
            );
        }
    }
    let narrow_fields = mcu_exact_fields(&strict_with(&[]));
    let full_fields = mcu_exact_fields(&strict_with(&["AGRV2K_X9_FULL_ADDRESS=1"]));
    for (i, r) in cfg.iter().enumerate() {
        let key = exact_key(&r["src_wire"], &r["dst_wire"]);
        assert!(full_fields.contains_key(&key), "{r:?}");
        if i < 21 {
            assert!(narrow_fields.contains_key(&key), "{r:?}");
        }
    }
    assert!(
        cfg[21..]
            .iter()
            .any(|r| !narrow_fields.contains_key(&exact_key(&r["src_wire"], &r["dst_wire"])))
    );
}

/// From test_mcu_ahb_controls.py::test_pipelined_apply_candidate_graph_is_experiment_gated
#[test]
fn pipelined_apply_candidates_are_experiment_gated() {
    let off = strict();
    let on = Graph::build(strict_with(&["AGRV2K_PIPELINED_APPLY_EXPERIMENT=1"]));
    for (src, dst) in [
        ("X14Y11_OMUX19", "X14Y11_IMUX56"),
        ("X14Y11_OMUX43", "X14Y11_IMUX26"),
    ] {
        let name = format!("{src}.{dst}");
        assert_ne!(off.pips.get(&name).map(|p| p.0.as_str()), Some("MCUEDGE"));
        assert!(on.has(&name), "{name}");
    }
}

/// From test_mcu_ahb_controls.py::test_hard_mcu_entry_roots_are_source_specific_not_corpus_interchangeable
/// and test_mcu_ahb_hsize1_logic_probe.py::test_qualified_hsize1_logic_entry_survives_first_hop_admission
#[test]
fn hard_mcu_entry_roots_admit_only_their_qualified_first_hops() {
    let a = emit::build(strict_with(&[]), &data()).unwrap();
    assert!(a.log.contains(
        &"AGRV2K arch: qualified MCU entry first-hop constraints active for 76 hard roots".into()
    ));
    let denied = |s: &str, d: &str| a.routing.is_blacklisted_wires(s, d);
    for (src, allowed, refused) in [
        (
            "X13Y10_BufMUX03",
            &["X13Y10_InputMUX03"][..],
            &["X13Y10_InputMUX02"][..],
        ),
        ("X6Y5_BufMUX05", &["X6Y5_InputMUX05"], &["X6Y5_InputMUX04"]),
        ("X5Y5_BufMUX02", &["X5Y5_InputMUX02"], &["X5Y5_InputMUX03"]),
        (
            "X13Y12_BufMUX02",
            &["X13Y12_InputMUX02", "X13Y12_InputMUX03"],
            &["X13Y12_InputMUX04"],
        ),
        (
            "X13Y12_BufMUX03",
            &["X13Y12_InputMUX02", "X13Y12_InputMUX03"],
            &["X13Y12_InputMUX04"],
        ),
        (
            "X13Y12_BufMUX04",
            &["X13Y12_InputMUX04", "X13Y12_InputMUX05"],
            &["X13Y12_InputMUX03"],
        ),
    ] {
        for dst in allowed {
            assert!(!denied(src, dst), "{src} -> {dst} denied");
        }
        for dst in refused {
            assert!(denied(src, dst), "{src} -> {dst} admitted");
        }
    }
    // non-vacuous: the corpus does hold the refused HWDATA[1] selector
    let corpus = Table::read(&chipdb().join("corpus_conduction.csv")).unwrap();
    assert!(corpus.rows().any(|r| (
        r.s("src_res"),
        r.s("src_x"),
        r.s("src_y"),
        r.s("dst_res"),
        r.s("dst_x"),
        r.s("dst_y")
    ) == ("BufMUX03", "13", "10", "InputMUX02", "13", "10")));
}

/// From test_blacklist_covers_supplemental_pips.py::test_every_pip_adding_loop_consults_the_blacklist,
/// test_the_blacklist_key_is_normalised_for_zero_padding and
/// test_other_features_gate_every_pip_they_add (rewritten as behaviour: a ban on an edge
/// from each supplemental loader removes it, whichever zero padding the ban uses)
#[test]
fn edge_bans_reach_every_supplemental_loader_with_normalised_keys() {
    let base = strict_pcf();
    let banned = [
        // BRAM supplemental exits, unpadded and padded spellings
        ("BufMUX17@13,4->RMUX15@13,4", "X13Y4_BufMUX17.X13Y4_RMUX15"),
        ("BufMUX18@13,4->RMUX3@13,4", "X13Y4_BufMUX18.X13Y4_RMUX03"),
        ("BufMUX16@13,4->RMUX08@13,4", "X13Y4_BufMUX16.X13Y4_RMUX08"),
        // package pad-feed feeder and its IOMUX terminal
        ("RMUX20@4,4->RMUX30@0,4", "X4Y4_RMUX20.X0Y4_RMUX30"),
        ("RMUX30@0,4->IOMUX0@0,4", "X0Y4_RMUX30.X0Y4_IOMUX00"),
        // wire-keyed MCU/analog corridor tables
        ("RMUX21@21,7->RMUX93@21,4", "X21Y7_RMUX21.X21Y4_RMUX93"),
        (
            "RMUX90@14,11->BBMUXW3@13,11",
            "X14Y11_RMUX90.X13Y11_BBMUXW03",
        ),
    ];
    for (_, pip) in banned {
        assert!(base.has(pip), "{pip} is not in the unbanned graph");
    }
    let list: Vec<&str> = banned.iter().map(|b| b.0).collect();
    let ban = format!("AGRV2K_EDGE_BLACKLIST={}", list.join(";"));
    let mut settings: Vec<&str> = PCF.to_vec();
    settings.push(&ban);
    let cut = Graph::build(strict_with(&settings));
    for (edge, pip) in banned {
        assert!(!cut.has(pip), "ban {edge} left {pip} routable");
    }
}

/// From test_blacklist_covers_supplemental_pips.py::test_the_wire_keyed_predicate_normalises_and_parses_both_endpoints
#[test]
fn wire_keyed_ban_predicate_parses_and_normalises_both_endpoints() {
    let a = emit::build(
        strict_with(&["AGRV2K_EDGE_BLACKLIST=RMUX21@14,8->RMUX93@14,4"]),
        &data(),
    )
    .unwrap();
    let r = &a.routing;
    assert!(r.is_edge_blacklisted_wires("X14Y8_RMUX21", "X14Y4_RMUX93"));
    assert!(r.is_blacklisted_wires("X14Y8_RMUX21", "X14Y4_RMUX93"));
    assert!(r.is_blacklisted(&emit::routing::EdgeRow {
        src_res: "RMUX21",
        src_x: "14",
        src_y: "8",
        dst_res: "RMUX93",
        dst_x: "14",
        dst_y: "4",
    }));
    assert!(!r.is_edge_blacklisted_wires("X14Y8_RMUX21", "X14Y4_RMUX92"));
    assert!(!r.is_edge_blacklisted_wires("RMUX21", "X14Y4_RMUX93"));
}

/// A pad-feed table row: `(pad (x, y, z), source wire, feeder RMUX wire, IOMUX terminal wire,
/// passes the verified-terminal whitelist, matches the qualified composition)`.
struct PadFeed {
    src: String,
    feed: String,
    terminal: String,
    whitelisted: bool,
    qualified: bool,
}

fn pad_feeds() -> Vec<PadFeed> {
    let n = |s: &str| s.parse::<i64>().unwrap();
    let hop = std::fs::read_to_string(chipdb().join("iomux_hop_vendor.csv")).unwrap();
    let hop: String = hop
        .split_inclusive('\n')
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect();
    let hop = Table::parse(&hop);
    let mut verified: HashMap<(i64, i64, i64), HashSet<i64>> = HashMap::new();
    for r in hop.rows() {
        verified
            .entry((n(r.s("pad_x")), n(r.s("pad_y")), n(r.s("z"))))
            .or_default()
            .insert(n(r.s("feeder_R")));
    }
    let qualified: HashMap<(i64, i64, i64), (String, i64, i64, i64)> =
        rows("pad_output_qualified_L48.csv")
            .into_iter()
            .map(|q| {
                (
                    (n(&q["pad_x"]), n(&q["pad_y"]), n(&q["z"])),
                    (
                        q["src_res"].clone(),
                        n(&q["src_x"]),
                        n(&q["src_y"]),
                        n(&q["feeder_rmux"]),
                    ),
                )
            })
            .collect();
    let mut out = Vec::new();
    for name in ["padfeed_L48_top.csv", "padfeed_L48_left.csv"] {
        for r in rows(name) {
            let pad = (n(&r["padtile_x"]), n(&r["padtile_y"]), n(&r["iomux_z"]));
            let rmux = n(&r["padfeed_rmux"]);
            out.push(PadFeed {
                src: format!("X{}Y{}_{}", r["src_x"], r["src_y"], r["src_res"]),
                feed: format!("X{}Y{}_RMUX{rmux:02}", pad.0, pad.1),
                terminal: format!("X{}Y{}_IOMUX{:02}", pad.0, pad.1, pad.2),
                whitelisted: verified.get(&pad).is_none_or(|w| w.contains(&rmux)),
                qualified: qualified.get(&pad).is_none_or(|q| {
                    *q == (r["src_res"].clone(), n(&r["src_x"]), n(&r["src_y"]), rmux)
                }),
            });
        }
    }
    out
}

/// From test_blacklist_covers_supplemental_pips.py::test_a_duplicate_pad_feed_does_not_suppress_its_distinct_terminal
#[test]
fn a_pad_feed_already_in_the_rrg_still_adds_its_terminal() {
    let g = strict_pcf();
    let mut checked = 0;
    for f in pad_feeds() {
        if !(f.whitelisted && f.qualified && g.has_edge(&f.src, &f.feed)) {
            continue;
        }
        checked += 1;
        assert!(
            g.has_edge(&f.feed, &f.terminal),
            "{} -> {} missing",
            f.feed,
            f.terminal
        );
    }
    assert!(checked > 0);
}

/// From test_blacklist_covers_supplemental_pips.py::test_supplemental_padfeed_rows_obey_the_physical_terminal_whitelist
#[test]
fn padfeed_rows_off_the_verified_terminal_whitelist_are_pruned() {
    let g = strict_pcf();
    let pruned: Vec<PadFeed> = pad_feeds().into_iter().filter(|f| !f.whitelisted).collect();
    assert!(!pruned.is_empty());
    for f in pruned {
        // An exact MCU GPIO corridor may own the same hop; the routing feature must not add it.
        let pip = g.pips.get(&format!("{}.{}", f.feed, f.terminal));
        assert_ne!(
            pip.map(|p| p.0.as_str()),
            Some("ROUTE"),
            "{} -> {} admitted",
            f.feed,
            f.terminal
        );
    }
}

/// From test_left_edge_padfeed.py::test_pin25_rrg_encoding_uses_the_canonical_special_padfeed_owner
/// and test_pad_output_approaches.py::test_routing_admits_the_table_beside_the_qualified_approach
#[test]
fn qualified_pad_feeds_and_witnessed_approaches_are_routable() {
    let g = strict_pcf();
    assert!(g.has("X4Y4_RMUX20.X0Y4_RMUX30"));
    for r in rows("pad_output_approaches_L48.csv") {
        let src = format!(
            "X{}Y{}_{}",
            r["approach_x"], r["approach_y"], r["approach_res"]
        );
        let dst = format!("X{}Y{}_{}", r["feed_x"], r["feed_y"], r["feed_res"]);
        assert!(g.has_edge(&src, &dst), "{src} -> {dst}");
    }
}

/// From test_wire_timing.py::test_checked_table_and_emitted_device_use_vendor_worst_delays
/// and test_emitted_strict_release_devdb_binds_only_certified_route_pips
#[test]
fn emitted_delays_use_measured_worst_case_and_certified_exact_timing() {
    let g = Graph::build(options(&[
        "AGRV2K_CONDUCTION_GATE=1",
        "AGRV2K_STRICT_GATE=1",
    ]));
    let worst: serde_json::Value =
        serde_json::from_slice(&std::fs::read(chipdb().join("wire_timing_worst.json")).unwrap())
            .unwrap();
    let omux_worst = ["OMUXI", "OMUXL", "OMUXR"]
        .iter()
        .map(|k| worst["source_max_ns"][*k].as_f64().unwrap())
        .fold(0.0, f64::max);
    let mut route: Vec<&(String, String, String, f64)> =
        g.pips.values().filter(|p| p.0 == "ROUTE").collect();
    route.sort_by(|a, b| (&a.1, &a.2).cmp(&(&b.1, &b.2)));
    let rmux = route.iter().find(|p| p.1.contains("_RMUX")).unwrap();
    assert_eq!(rmux.3, 0.336);
    assert!(rmux.3 < worst["source_max_ns"]["RMUX"].as_f64().unwrap());
    let exact = emit::routing::gates::load_safe_exact(&chipdb(), omux_worst).unwrap();
    let res = |w: &str| emit::routing::gates::normalize_resource(w.rsplit_once('_').unwrap().1);
    let omux = route
        .iter()
        .find(|p| p.1.contains("_OMUX") && !exact.contains_key(&(res(&p.1), res(&p.2))))
        .unwrap();
    assert_eq!(omux.3, omux_worst);

    let bound: Vec<f64> = route
        .iter()
        .filter(|p| exact.contains_key(&(res(&p.1), res(&p.2))))
        .map(|p| p.3)
        .collect();
    assert_eq!(bound.len(), 67893);
    assert!(bound.iter().all(|d| *d == 0.401));
    let feedback: Vec<f64> = g
        .pips
        .values()
        .filter(|p| p.0 == "DIRECT_D_FB")
        .map(|p| p.3)
        .collect();
    assert_eq!(feedback.len(), 2112);
    assert!(feedback.iter().all(|d| *d == 0.01));
}

/// From test_wire_timing.py::test_exact_and_fallback_receive_the_same_clamped_margin
#[test]
fn exact_and_fallback_delays_receive_the_same_clamped_margin() {
    let res = |w: &str| emit::routing::gates::normalize_resource(w.rsplit_once('_').unwrap().1);
    let exact = emit::routing::gates::load_safe_exact(&chipdb(), 0.661).unwrap();
    // (exact OMUX01 -> IMUX00 delay, a non-certified OMUX route delay)
    let delays = |margin: &str| -> (f64, f64) {
        let setting = format!("AGRV2K_WIRE_TIMING_MARGIN={margin}");
        let g = Graph::build(options(&[
            "AGRV2K_CONDUCTION_GATE=1",
            "AGRV2K_STRICT_GATE=1",
            &setting,
        ]));
        let mut route: Vec<&(String, String, String, f64)> = g
            .pips
            .values()
            .filter(|p| p.0 == "ROUTE" && res(&p.1).starts_with("OMUX"))
            .collect();
        route.sort_by(|a, b| (&a.1, &a.2).cmp(&(&b.1, &b.2)));
        let certified = route
            .iter()
            .find(|p| (res(&p.1), res(&p.2)) == ("OMUX01".into(), "IMUX00".into()))
            .unwrap()
            .3;
        let fallback = route
            .iter()
            .find(|p| !exact.contains_key(&(res(&p.1), res(&p.2))))
            .unwrap()
            .3;
        (certified, fallback)
    };
    let (certified, fallback) = delays("1.5");
    assert!((certified - 0.6015).abs() < 1e-9, "{certified}");
    assert!((fallback - 0.9915).abs() < 1e-9, "{fallback}");
    let (certified, _) = delays("0.5");
    assert!((certified - 0.401).abs() < 1e-9, "{certified}");
}

/// From test_wire_timing.py::test_soft_preference_adds_to_the_characterized_base_delay
#[test]
fn soft_preference_only_adds_to_the_characterized_delay() {
    let base = Graph::build(options(&[]));
    let soft = Graph::build(options(&["AGRV2K_SOFT_PREFER=1"]));
    let mut raised = 0;
    for (name, p) in &soft.pips {
        if let Some(b) = base.pips.get(name) {
            assert!(p.3 >= b.3, "{name}: {} < {}", p.3, b.3);
            if p.3 > b.3 {
                raised += 1;
            }
        }
    }
    assert!(raised > 0, "soft preference penalised nothing");
}

fn sidecar(dir: &Path) -> (HashMap<String, HashMap<String, String>>, serde_json::Value) {
    let table = Table::read(&dir.join("routing_tier_manifest.csv")).unwrap();
    let rows = table
        .rows()
        .map(|r| {
            let row: HashMap<String, String> = table
                .header
                .iter()
                .map(|h| (h.clone(), r.s(h).to_string()))
                .collect();
            (row["pip"].clone(), row)
        })
        .collect();
    let meta =
        serde_json::from_slice(&std::fs::read(dir.join("routing_tier_manifest.json")).unwrap())
            .unwrap();
    (rows, meta)
}

/// From test_routing_tiers.py::test_release_strict_graph_is_unchanged_and_tiered_is_a_strict_superset,
/// test_supplemental_corridors_do_not_restore_nonportable_selector and
/// test_exact_request_control_paths_reach_prior_tiered_only_wires
#[test]
fn tiered_graph_is_a_recorded_strict_superset_of_release_strict() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity-emit-tiered");
    let _ = std::fs::remove_dir_all(&dir);
    let sidecar_dir = format!("AGRV2K_TIER_SIDECAR={}", dir.display());
    let strict_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity-emit-strict-sidecar");
    let _ = std::fs::remove_dir_all(&strict_dir);
    let strict_sidecar = format!("AGRV2K_TIER_SIDECAR={}", strict_dir.display());
    let strict = Graph::build(strict_with(&[&strict_sidecar]));
    let tiered = Graph::build(strict_with(&[
        "AGRV2K_ROUTING_ADMISSION=tiered",
        &sidecar_dir,
    ]));
    assert!(!strict_dir.join("routing_tier_manifest.csv").exists());

    let s: HashSet<&String> = strict.pips.keys().collect();
    let t: HashSet<&String> = tiered.pips.keys().collect();
    assert!(s.is_subset(&t));
    assert!(t.len() > s.len());
    let (rows, meta) = sidecar(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let added: HashSet<&String> = t.difference(&s).copied().collect();
    assert_eq!(rows.keys().collect::<HashSet<_>>(), added);
    assert!(rows.values().all(|r| r["tier"] == "encoding-certain"));
    assert_eq!(meta["tier_2_admitted"].as_u64(), Some(rows.len() as u64));
    assert!(meta["tier_3_refused"].as_i64().unwrap() > 0);

    for g in [&strict, &tiered] {
        for (src, dst, present) in [
            ("X14Y11_RMUX07", "X14Y12_RMUX46", false),
            ("X19Y12_RMUX03", "X20Y12_RMUX14", false),
            ("X15Y12_RMUX03", "X16Y12_RMUX14", true),
            ("X18Y12_RMUX51", "X20Y12_RMUX14", true),
            ("X17Y9_RMUX50", "X17Y10_RMUX08", false),
            ("X17Y2_RMUX50", "X17Y3_RMUX08", true),
            ("X17Y11_RMUX50", "X17Y10_RMUX08", true),
            ("X17Y10_RMUX69", "X17Y10_RMUX86", false),
            ("X12Y3_RMUX69", "X12Y3_RMUX86", true),
            ("X16Y10_RMUX45", "X17Y10_RMUX86", true),
            ("X17Y10_RMUX86", "X17Y10_RMUX57", false),
            ("X15Y10_RMUX86", "X15Y10_RMUX57", true),
            ("X16Y10_RMUX38", "X17Y10_RMUX57", true),
            ("X15Y9_RMUX87", "X15Y9_RMUX68", false),
            ("X15Y2_RMUX87", "X15Y2_RMUX68", true),
            ("X15Y5_RMUX39", "X15Y9_RMUX68", true),
        ] {
            assert_eq!(g.has_edge(src, dst), present, "{src} -> {dst}");
        }
    }

    let uphill = |g: &Graph| {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for p in g.pips.values() {
            *counts.entry(p.2.clone()).or_default() += 1;
        }
        counts
    };
    let (before, after) = (uphill(&strict), uphill(&tiered));
    for wire in ["X14Y10_RMUX49", "X14Y10_RMUX20"] {
        assert_eq!(before.get(wire), Some(&1), "{wire}");
    }
    assert!(
        before
            .iter()
            .all(|(w, n)| after.get(w).copied().unwrap_or(0) >= *n)
    );
}

/// From test_routing_tiers.py::test_admission_option_rejects_an_unknown_model
#[test]
fn unknown_admission_model_is_refused() {
    let err = emit::build(options(&["AGRV2K_ROUTING_ADMISSION=lenient"]), &data())
        .err()
        .unwrap();
    assert!(
        format!("{err:#}").contains("AGRV2K_ROUTING_ADMISSION"),
        "{err:#}"
    );
}

/// From test_routing_tiers.py::test_tiered_without_the_gates_it_is_defined_against_is_refused
#[test]
fn tiered_admission_without_its_gates_is_refused() {
    let err = emit::build(options(&["AGRV2K_ROUTING_ADMISSION=tiered"]), &data())
        .err()
        .unwrap();
    assert!(format!("{err:#}").contains("AGRV2K_STRICT_GATE"), "{err:#}");
}

/// From test_routing_tiers.py::test_ownership_gate_emits_a_graph and test_distance_gate_emits_a_graph
#[test]
fn ownership_and_distance_gates_emit_a_graph() {
    for gate in ["AGRV2K_OWNERSHIP_GATE=1", "AGRV2K_DISTANCE_GATE=1"] {
        let g = Graph::build(strict_with(&["AGRV2K_ROUTING_ADMISSION=tiered", gate]));
        assert!(g.count("ROUTE") > 0, "{gate}");
    }
}
