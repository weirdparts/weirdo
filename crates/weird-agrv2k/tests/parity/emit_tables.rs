//! Behaviour carried over from the reference engine's chipdb table tests: the shipped device tables the
//! emitter, bitgen and packer read are complete, exact and self-consistent.

#![allow(clippy::type_complexity)]

use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use weird_agrv2k::csv::Table;

fn chipdb() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/chipdb")
}

fn synth(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data/synth")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// `list(csv.DictReader(...))` as owned maps.
fn rows(name: &str) -> Vec<HashMap<String, String>> {
    let table = Table::read(&chipdb().join(name)).unwrap();
    table_rows(&table)
}

/// Like [`rows`], skipping `#` comment lines first.
fn rows_uncommented(name: &str) -> Vec<HashMap<String, String>> {
    let text = std::fs::read_to_string(chipdb().join(name)).unwrap();
    let kept: String = text
        .split_inclusive('\n')
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    table_rows(&Table::parse(&kept))
}

fn table_rows(table: &Table) -> Vec<HashMap<String, String>> {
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

fn int(s: &str) -> i64 {
    s.trim()
        .parse()
        .unwrap_or_else(|_| panic!("not an int: {s:?}"))
}

fn pairs(rows: &[HashMap<String, String>]) -> Vec<(String, String)> {
    rows.iter()
        .map(|r| (r["src_wire"].clone(), r["dst_wire"].clone()))
        .collect()
}

fn p(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

fn set<T: Ord + Clone>(items: &[T]) -> BTreeSet<T> {
    items.iter().cloned().collect()
}

fn strings(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

// ---------------------------------------------------------------------------
// analog ADC0 corridors
// ---------------------------------------------------------------------------

/// From test_analog_adc0_db0.py / test_analog_adc0_db1.py / test_analog_adc0_eoc.py
/// (`test_adc0_*_route_is_exact_typed_and_read_only`, table half).
#[test]
fn adc0_routes_are_exact_typed_corridors() {
    for (stem, n_path, n_cfg, src, first_dst, module) in [
        (
            "analog_adc0_db0",
            7,
            5,
            "X22Y7_ADCDBSOURCE00",
            "X22Y7_InputMUX100",
            "AGRV2K_ADC0_DB0",
        ),
        (
            "analog_adc0_db1",
            7,
            5,
            "X22Y7_ADCDBSOURCE01",
            "X22Y7_InputMUX101",
            "AGRV2K_ADC0_DB1",
        ),
        (
            "analog_adc0_eoc",
            8,
            6,
            "X22Y7_ADCEOCSOURCE00",
            "X22Y7_BufMUX100",
            "AGRV2K_ADC0_EOC",
        ),
    ] {
        let paths = rows(&format!("{stem}_path.csv"));
        let cfg = rows(&format!("{stem}_pip_cfg.csv"));
        assert_eq!(paths.len(), n_path, "{stem}");
        assert_eq!(cfg.len(), n_cfg, "{stem}");
        assert_eq!(paths[0]["src_wire"], src);
        assert_eq!(paths[0]["dst_wire"], first_dst);
        assert_eq!(paths.last().unwrap()["dst_wire"], "X0Y5_SinkMUXPseudo143");
        assert_eq!(cfg.last().unwrap()["cfg_group"], "BBMUXS2");
        assert!(synth("prims.v").contains(&format!("module {module}")));
    }
}

/// From test_analog_adc0_db0.py::test_adc0_db0_and_eoc_have_distinct_typed_source_roots
#[test]
fn adc0_db0_and_eoc_have_distinct_typed_source_roots() {
    let db0 = rows("analog_adc0_db0_path.csv");
    let eoc = rows("analog_adc0_eoc_path.csv");
    assert_eq!(db0[0]["src_wire"], "X22Y7_ADCDBSOURCE00");
    assert_eq!(eoc[0]["src_wire"], "X22Y7_ADCEOCSOURCE00");
    assert_ne!(db0[0]["src_wire"], eoc[0]["src_wire"]);
    assert_eq!(db0[0]["dst_wire"], "X22Y7_InputMUX100");
    assert_eq!(eoc[0]["dst_wire"], "X22Y7_BufMUX100");
}

// ---------------------------------------------------------------------------
// BRAM
// ---------------------------------------------------------------------------

/// From test_bram_async_reset.py::test_bram_primitive_exposes_async_reset_separately_from_gate_parameters
#[test]
fn bram_primitive_exposes_async_reset_separately_from_gate_parameters() {
    let prims = synth("prims.v");
    assert!(prims.contains("input AsyncReset0"));
    assert!(prims.contains("parameter PORTA_RSTIN_EN"));
    assert!(prims.contains("parameter PORTA_RSTOUT_EN"));
}

/// From test_bram_async_reset.py::test_bram_bel_maps_async_reset_to_every_observed_site_terminal
#[test]
fn bram_bel_maps_async_reset_to_every_site_terminal() {
    let reset: BTreeSet<(String, String, String)> = rows("bram9k_bel.csv")
        .into_iter()
        .filter(|r| r["port"] == "AsyncReset0")
        .map(|r| (r["x"].clone(), r["y"].clone(), r["res"].clone()))
        .collect();
    let expected: BTreeSet<_> = (1..5)
        .map(|y| {
            (
                "13".to_string(),
                y.to_string(),
                "TileAsyncMUX00".to_string(),
            )
        })
        .collect();
    assert_eq!(reset, expected);
}

/// From test_bram_async_reset.py::test_measured_reset_route_and_selector_codeword_remain_present
#[test]
fn measured_reset_route_and_selector_codeword_remain_present() {
    assert!(
        rows("bram9k_edges.csv")
            .iter()
            .any(|r| r["src_res"] == "IMUX32"
                && r["dst_res"] == "TileAsyncMUX00"
                && r["src_x"] == "13"
                && r["dst_x"] == "13"
                && r["src_y"] == "4"
                && r["dst_y"] == "4")
    );
    let resolver: serde_json::Value =
        serde_json::from_slice(&std::fs::read(chipdb().join("bram_resolver.json")).unwrap())
            .unwrap();
    assert_eq!(
        resolver["L0"]["TileAsyncMUX|0|IMUX|32|0|0"],
        serde_json::json!([2, 3, 7])
    );
}

/// From test_bram_async_reset.py::test_measured_reset_codeword_clears_the_inherited_default
#[test]
fn measured_reset_codeword_clears_the_inherited_default() {
    let table = rows("bram_route_codewords.csv");
    let row = table
        .iter()
        .find(|r| r["dst_family"] == "TileAsyncMUX")
        .unwrap();
    let key: Vec<&str> = [
        "dst_family",
        "dst_index",
        "src_family",
        "src_index",
        "ddx",
        "ddy",
        "config",
    ]
    .iter()
    .map(|k| row[*k].as_str())
    .collect();
    assert_eq!(
        key,
        [
            "TileAsyncMUX",
            "0",
            "IMUX",
            "32",
            "0",
            "0",
            "CFG_TileAsyncMUX"
        ]
    );
    assert_eq!(row["clear_selections"], "0;1;2;3;4;5;6;7");
    assert_eq!(row["set_selections"], "2;7");
}

/// From test_bram_exit_cfg_admission.py::test_port_b_lane_0_and_1_have_byte_exact_alternatives_to_the_shared_exit
#[test]
fn port_b_lanes_have_byte_exact_alternatives_to_the_shared_exit() {
    let mut exits: HashMap<String, HashSet<String>> = HashMap::new();
    for r in rows("bram_pip_cfg.csv") {
        if r["src_res"].starts_with("BufMUX")
            && r["dst_res"].starts_with("RMUX")
            && int(&r["ddx"]) == 0
            && int(&r["ddy"]) == 0
        {
            exits
                .entry(r["src_res"].clone())
                .or_default()
                .insert(r["dst_res"].clone());
        }
    }
    assert!(exits["BufMUX16"].contains("RMUX8") && exits["BufMUX17"].contains("RMUX8"));
    assert!(exits["BufMUX17"].contains("RMUX15"));
    assert!(exits["BufMUX18"].contains("RMUX3") && exits["BufMUX18"].contains("RMUX20"));
}

const PARITY_WIRES: [&str; 4] = ["BufMUX32", "BufMUX33", "BufMUX34", "BufMUX35"];

fn recovered_wires() -> HashSet<String> {
    PARITY_WIRES
        .iter()
        .map(|s| s.to_string())
        .chain((16..32).map(|n| format!("BufMUX{n:02}")))
        .collect()
}

/// `_recovered()` with its per-row invariants.
fn recovered_exits() -> Vec<HashMap<String, String>> {
    let rows = rows("bram_vendor_recovered_exits.csv");
    assert!(!rows.is_empty(), "the evidence table must not be empty");
    let wires = recovered_wires();
    for r in &rows {
        assert!(wires.contains(&r["src_res"]), "{r:?}");
        assert!(r["dst_res"].starts_with("RMUX"), "{r:?}");
        assert_eq!((r["src_x"].as_str(), r["dst_x"].as_str()), ("13", "13"));
        assert_eq!(r["src_y"], r["dst_y"]);
        assert_eq!(r["source"], "vendor_passing_image");
        assert!(int(&r["passing_images"]) >= 1);
        let (lo, hi) = (int(&r["sel_lo"]), int(&r["sel_hi"]));
        assert!(0 <= lo && lo < hi && hi < 60, "{r:?}");
    }
    rows
}

/// From test_bram_parity_exits.py::test_every_parity_lane_has_an_admitted_exit_at_x13y4
#[test]
fn every_parity_and_port_b_lane_has_a_recovered_exit_at_x13y4() {
    let at_y4: HashSet<(String, String)> = recovered_exits()
        .into_iter()
        .filter(|r| r["dst_y"] == "4")
        .map(|r| (r["src_res"].clone(), r["dst_res"].clone()))
        .collect();
    let sources: HashSet<String> = at_y4.iter().map(|(s, _)| s.clone()).collect();
    assert_eq!(sources, recovered_wires());
    assert!(at_y4.contains(&p("BufMUX32", "RMUX01")));
    assert!(at_y4.contains(&p("BufMUX33", "RMUX31")));
}

fn bram_exact_y4() -> HashMap<(String, String), Vec<(i64, i64)>> {
    let mut exact: HashMap<(String, String), Vec<(i64, i64)>> = HashMap::new();
    for r in rows("bram_pip_cfg.csv") {
        if (int(&r["ddx"]), int(&r["ddy"])) == (0, 0) {
            exact
                .entry((r["dst_res"].clone(), r["src_res"].clone()))
                .or_default()
                .push((int(&r["byte"]), int(&r["mask"])));
        }
    }
    exact
}

/// From test_bram_parity_exits.py::test_x13y4_rows_carry_topology_and_byte_exact_codewords
#[test]
fn x13y4_recovered_exits_carry_topology_and_byte_exact_codewords() {
    let topology: HashSet<(String, String)> = rows("bram9k_edges.csv")
        .into_iter()
        .filter(|r| {
            (&*r["src_x"], &*r["src_y"], &*r["dst_x"], &*r["dst_y"]) == ("13", "4", "13", "4")
        })
        .map(|r| (r["src_res"].clone(), r["dst_res"].clone()))
        .collect();
    let exact = bram_exact_y4();
    let cells: HashMap<(String, i64), (i64, i64)> = rows("bram_cell.csv")
        .into_iter()
        .filter(|r| (&*r["x"], &*r["y"]) == ("13", "4"))
        .map(|r| {
            (
                (r["mux"].clone(), int(&r["sel"])),
                (int(&r["byte"]), int(&r["mask"])),
            )
        })
        .collect();
    for r in recovered_exits() {
        if r["dst_y"] != "4" {
            continue;
        }
        let pair = (r["src_res"].clone(), r["dst_res"].clone());
        assert!(
            topology.contains(&pair),
            "{pair:?} has no bram9k_edges.csv row"
        );
        let index = int(&r["dst_res"][4..]);
        let key = (
            format!("RMUX{index}"),
            format!("BufMUX{}", int(&r["src_res"][6..])),
        );
        let bits = exact.get(&key).filter(|b| b.len() == 2);
        let bits = bits.unwrap_or_else(|| panic!("{pair:?} has no byte-exact pair"));
        let config = format!("CFG_RMUX{}", index / 6);
        let block = (index % 6) * 10;
        let sels = [int(&r["sel_lo"]), int(&r["sel_hi"])];
        assert!(
            sels.iter().all(|s| block <= *s && *s < block + 10),
            "{pair:?} {sels:?}"
        );
        let mut got: Vec<(i64, i64)> = sels.iter().map(|s| cells[&(config.clone(), *s)]).collect();
        got.sort();
        let mut want = bits.clone();
        want.sort();
        assert_eq!(got, want, "{pair:?}");
    }
}

/// From test_bram_parity_exits.py::test_other_sites_are_evidence_only_until_their_bytes_are_mapped
#[test]
fn other_bram_sites_are_evidence_only_until_their_bytes_are_mapped() {
    let exact: HashSet<(String, String)> = bram_exact_y4().into_keys().collect();
    for r in rows("bram9k_edges.csv") {
        if PARITY_WIRES.contains(&r["src_res"].as_str()) && r["src_x"] == "13" && r["src_y"] != "4"
        {
            let key = (
                format!("RMUX{}", int(&r["dst_res"][4..])),
                format!("BufMUX{}", int(&r["src_res"][6..])),
            );
            assert!(
                !exact.contains(&key),
                "{r:?} would be routable but unencodable"
            );
        }
    }
    let recovered = recovered_exits();
    assert!(recovered.iter().any(|r| r["dst_y"] != "4"));
    assert!(
        recovered
            .iter()
            .filter(|r| r["dst_y"] != "4")
            .all(|r| PARITY_WIRES.contains(&r["src_res"].as_str()))
    );
}

/// From test_bram_parity_exits.py::test_open_primitive_declares_every_experimental_field
#[test]
fn open_bram_primitive_declares_every_experimental_field() {
    let prims = synth("prims.v");
    let start = prims.find("module ALTA_BRAM9K").unwrap();
    let end = start + prims[start..].find(") (").unwrap();
    let header = &prims[start..end];
    let re = Regex::new(r"parameter(?:\s*\[[^\]]+\])?\s+(\w+)\s*=").unwrap();
    let declared: HashSet<&str> = re
        .captures_iter(header)
        .map(|c| c.get(1).unwrap().as_str())
        .collect();
    let missing: Vec<&str> = weird_agrv2k::clockbram::bram_emit::EXPERIMENTAL_FIELDS
        .iter()
        .map(|f| f.0)
        .filter(|f| !declared.contains(f))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// From test_bram_parity_exits.py::test_every_x13y4_address_terminal_has_a_board_proven_feeder_whitelist
#[test]
fn every_x13y4_address_terminal_has_a_feeder_whitelist() {
    let pins: HashSet<String> = rows("bram9k_pinmap.csv")
        .into_iter()
        .filter(|r| r["port"] == "AddressA" || r["port"] == "AddressB")
        .map(|r| r["wire"].clone())
        .collect();
    assert_eq!(pins.len(), 26);
    let mut allowed: HashMap<String, HashSet<String>> = HashMap::new();
    for r in rows("bram_wl.csv") {
        if (&*r["dst_x"], &*r["dst_y"]) == ("13", "4") && r["dst_res"].starts_with("IMUX") {
            let dst = format!("X13Y4_IMUX{:02}", int(&r["dst_res"][4..]));
            let fam = r["src_res"].trim_end_matches(|c: char| c.is_ascii_digit());
            let idx = int(&r["src_res"][fam.len()..]);
            allowed
                .entry(dst)
                .or_default()
                .insert(format!("X{}Y{}_{fam}{idx:02}", r["src_x"], r["src_y"]));
        }
    }
    let mut missing: Vec<&String> = pins.iter().filter(|w| !allowed.contains_key(*w)).collect();
    missing.sort();
    assert!(missing.is_empty(), "{missing:?}");
    assert!(allowed["X13Y4_IMUX52"].contains("X13Y4_RMUX22"));
    assert!(allowed["X13Y4_IMUX11"].contains("X13Y4_RMUX17"));
    assert!(allowed["X13Y4_IMUX11"].contains("X13Y4_RMUX23"));
    assert!(allowed["X13Y4_IMUX12"].contains("X13Y4_RMUX46"));
}

const EDGE_HEADER: [&str; 8] = [
    "src_tile", "src_x", "src_y", "src_res", "dst_tile", "dst_x", "dst_y", "dst_res",
];

fn edge_set(name: &str) -> HashSet<Vec<String>> {
    rows(name)
        .into_iter()
        .map(|r| EDGE_HEADER.iter().map(|c| r[*c].clone()).collect())
        .collect()
}

/// From test_bram_site_corpus.py::test_four_site_structural_tables_are_complete_and_balanced
#[test]
fn four_site_bram_structural_tables_are_complete_and_balanced() {
    let bels = rows("bram9k_bel.csv");
    let cells = rows("bram_cell.csv");
    assert_eq!(bels.len(), 4 * 111);
    assert_eq!(cells.len(), 4 * 2137);
    let sites: BTreeSet<(i64, i64)> = (1..5).map(|y| (13, y)).collect();
    let site = |r: &HashMap<String, String>| (int(&r["x"]), int(&r["y"]));
    assert_eq!(bels.iter().map(site).collect::<BTreeSet<_>>(), sites);
    assert_eq!(cells.iter().map(site).collect::<BTreeSet<_>>(), sites);
}

/// From test_bram_site_corpus.py::test_vendor_route_corpus_is_reference_only_not_production_admission
#[test]
fn bram_vendor_route_corpus_is_reference_only() {
    let corpus = edge_set("bram_site_route_corpus.csv");
    let production = edge_set("bram9k_edges.csv");
    let known_static: Vec<String> = ["Bram", "13", "4", "BufMUX13", "Logic", "14", "4", "RMUX75"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(corpus.len(), 7679);
    assert!(corpus.contains(&known_static));
    assert!(!production.contains(&known_static));
    assert!(production.is_subset(&corpus) && production.len() < corpus.len());
}

/// From test_bram_site_corpus.py::test_full_depth_read_corpus_has_all_sensitized_bus_trees
#[test]
fn full_depth_read_corpus_has_all_sensitized_bus_trees() {
    let paths = rows("bram_site_read_paths.csv");
    assert_eq!(paths.len(), 530);
    let mut classes: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &paths {
        *classes.entry(r["class"].as_str()).or_default() += 1;
    }
    assert_eq!(
        classes,
        BTreeMap::from([
            ("address", 227),
            ("data", 223),
            ("clock", 16),
            ("hready", 29),
            ("hwrite", 35)
        ])
    );
    let nets = |class: &str| -> BTreeSet<String> {
        paths
            .iter()
            .filter(|r| r["class"] == class)
            .map(|r| r["net"].clone())
            .collect()
    };
    assert_eq!(
        nets("address"),
        (2..11).map(|b| format!("mem_ahb_haddr[{b}]")).collect()
    );
    assert_eq!(
        nets("data"),
        (0..32).map(|b| format!("mem_ahb_hrdata[{b}]")).collect()
    );
}

/// From test_bram_site_corpus.py::test_full_depth_read_selector_table_owns_complete_fields
#[test]
fn full_depth_read_selector_table_owns_complete_fields() {
    let fields = rows("bram_site_read_pip_cfg.csv");
    assert_eq!(fields.len(), 408);
    assert_eq!(set(&pairs(&fields)).len(), 408);
    let fixed: Vec<_> = fields
        .iter()
        .filter(|r| r["clear_selectors"].is_empty())
        .collect();
    assert_eq!(fixed.len(), 8);
    assert!(fixed.iter().all(|r| r["cfg_group"] == "CFG_SeamMUX"));
    assert!(fixed.iter().all(|r| r["src_wire"] == "X13Y0_BufMUX05"));
    // tools/harvest_bram_site_read_pip_cfg.EXTRA_EDGES[0]
    let control = fields
        .iter()
        .find(|r| r["src_wire"] == "X14Y4_RMUX84" && r["dst_wire"] == "X13Y4_CtrlMUX02")
        .unwrap();
    assert_eq!(control["cfg_group"], "CFG_CTRLMUX");
    let clear: Vec<String> = (24..48).map(|s| s.to_string()).collect();
    assert_eq!(control["clear_selectors"], clear.join(";"));
    assert_eq!(control["set_selectors"], "31;32");
    // destination_field(): the CtrlMUX02 field at X13Y4 owns exactly selectors 24..47.
    let sels: BTreeSet<i64> = rows("pips_full.csv")
        .into_iter()
        .filter(|r| (&*r["x"], &*r["y"], &*r["mux"]) == ("13", "4", "CFG_CTRLMUX"))
        .map(|r| int(&r["sel"]))
        .filter(|s| (24..48).contains(s))
        .collect();
    assert_eq!(sels, (24..48).collect());
}

/// From test_bram_site_corpus.py::test_site_relative_rom_control_maps_the_same_11_fields_at_every_array
#[test]
fn site_relative_rom_control_maps_the_same_11_fields_at_every_array() {
    let fields = rows("bram_site_rom_ctrl.csv");
    assert_eq!(fields.len(), 11);
    let keys: BTreeSet<(String, i64)> = fields
        .iter()
        .map(|r| (r["mux"].clone(), int(&r["sel"])))
        .collect();
    for want in [
        ("CFG_TileAsyncMUX", 3),
        ("CFG_TileClkMUX", 0),
        ("CFG_SeamMUX", 5),
        ("CFG_KMUX", 8),
    ] {
        assert!(keys.contains(&(want.0.to_string(), want.1)));
    }
    let cells: HashSet<(i64, i64, String, i64)> = rows("bram_cell.csv")
        .into_iter()
        .map(|r| (int(&r["x"]), int(&r["y"]), r["mux"].clone(), int(&r["sel"])))
        .collect();
    for y in 1..5 {
        assert!(
            fields
                .iter()
                .all(|r| cells.contains(&(13, y, r["mux"].clone(), int(&r["sel"]))))
        );
    }
}

/// From test_bram_site_corpus.py::test_site_control_codewords_and_identity_slices_are_bounded
#[test]
fn site_control_codewords_and_identity_slices_are_bounded() {
    let codewords = rows("bram_site_control_route_codewords.csv");
    assert_eq!(codewords.len(), 4);
    let keys: BTreeSet<(String, i64, String, i64)> = codewords
        .iter()
        .map(|r| {
            (
                r["dst_family"].clone(),
                int(&r["dst_index"]),
                r["src_family"].clone(),
                int(&r["src_index"]),
            )
        })
        .collect();
    let want: BTreeSet<(String, i64, String, i64)> = [
        ("TMUX", 5, "RMUX", 30),
        ("TMUX", 8, "RMUX", 13),
        ("TileClkEnMUX", 0, "CtrlMUX", 3),
        ("TileClkEnMUX", 0, "CtrlMUX", 2),
    ]
    .iter()
    .map(|(a, b, c, d)| (a.to_string(), *b, c.to_string(), *d))
    .collect();
    assert_eq!(keys, want);
    let footprints = rows("bram_control_route_through_footprints.csv");
    assert_eq!(footprints.len(), 28);
    let mut counts: BTreeMap<(i64, i64, i64), usize> = BTreeMap::new();
    for r in &footprints {
        *counts
            .entry((int(&r["x"]), int(&r["y"]), int(&r["z"])))
            .or_default() += 1;
    }
    let want: BTreeMap<(i64, i64, i64), usize> = [
        (14, 9, 9),
        (14, 8, 14),
        (14, 8, 9),
        (14, 7, 14),
        (14, 5, 7),
        (14, 5, 4),
        (14, 4, 3),
    ]
    .into_iter()
    .map(|k| (k, 4))
    .collect();
    assert_eq!(counts, want);
    assert!(
        footprints
            .iter()
            .all(|r| r["sparse_policy"] == "fail_closed")
    );
}

/// From test_bram_x9_haddr.py::test_x9_haddr_corridor_and_fields_are_complete
#[test]
fn x9_haddr_corridor_and_fields_are_complete() {
    let paths = rows("bram_x9_haddr_paths.csv");
    let fields = rows("bram_x9_haddr_pip_cfg.csv");
    assert_eq!(paths.len(), 53);
    assert_eq!(fields.len(), 53);
    let bits: BTreeSet<i64> = paths.iter().map(|r| int(&r["logical_bit"])).collect();
    assert_eq!(bits, (2..12).collect());
    assert_eq!(paths[0]["src_wire"], "X13Y12_BufMUX12");
    assert_eq!(paths.last().unwrap()["dst_wire"], "X13Y4_IMUX00");
    assert_eq!(set(&pairs(&paths)), set(&pairs(&fields)));
    assert!(
        fields
            .iter()
            .filter(|r| r["cell_table"] == "fabric")
            .all(|r| r["set_selectors"].split(';').count() == 2)
    );
    let mcu: BTreeSet<(String, String, String)> = fields
        .iter()
        .filter(|r| r["cell_table"] == "mcu")
        .map(|r| {
            (
                r["cfg_group"].clone(),
                r["clear_selectors"].clone(),
                r["set_selectors"].clone(),
            )
        })
        .collect();
    let want: BTreeSet<(String, String, String)> =
        [("InputMUX1", "0", ""), ("InputMUX0", "0", "0")]
            .iter()
            .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
            .collect();
    assert_eq!(mcu, want);
}

/// From test_bram_x9_haddr.py::test_memory_libmap_address_alignment_is_preserved_for_narrow_modes
#[test]
fn memory_libmap_address_alignment_is_preserved_for_narrow_modes() {
    let mapping = synth("ag32_brams_map.v");
    assert!(mapping.contains("{PORT_A_ADDR[12:3], 3'b111}"));
    assert!(mapping.contains("{PORT_B_ADDR[12:3], 3'b111}"));
    assert!(!mapping.contains("{PORT_A_ADDR[9:0], 3'b111}"));
}

/// From test_bram_x9_haddr.py::test_inferred_bram_preserves_the_three_yosys_packing_choices
#[test]
fn inferred_bram_preserves_the_three_yosys_packing_choices() {
    let library = synth("ag32_brams.txt");
    for needle in ["rdwr old;", "rdwr new;", "rdwr no_change;", "read-first"] {
        assert!(library.contains(needle), "{needle}");
    }
}

// ---------------------------------------------------------------------------
// pads
// ---------------------------------------------------------------------------

/// From test_left_edge_padfeed.py::test_l48_left_bank_uses_vendor_observed_feeders
#[test]
fn l48_left_bank_uses_vendor_observed_feeders() {
    let observed: BTreeMap<i64, (i64, i64, i64, i64, Vec<i64>)> = rows("padfeed_L48_left.csv")
        .into_iter()
        .map(|r| {
            (
                int(&r["iomux_z"]),
                (
                    int(&r["padfeed_rmux"]),
                    int(&r["src_x"]),
                    int(&r["src_y"]),
                    int(r["src_res"].trim_start_matches("RMUX")),
                    r["codeword_sels"]
                        .split(',')
                        .filter(|v| !v.is_empty())
                        .map(int)
                        .collect(),
                ),
            )
        })
        .collect();
    assert_eq!(
        observed,
        BTreeMap::from([
            (0, (30, 4, 4, 20, vec![])),
            (1, (6, 4, 4, 79, vec![])),
            (2, (18, 4, 4, 13, vec![])),
            (3, (0, 4, 4, 26, vec![3, 5])),
        ])
    );
}

/// From test_left_edge_padfeed.py::test_l48_left_bank_corridors_match_silicon_positive_pintest2_sources
#[test]
fn l48_left_bank_corridors_match_silicon_positive_sources() {
    let mut endpoints: BTreeMap<i64, (String, String)> = BTreeMap::new();
    for r in rows("padout_L48_left_corridors.csv") {
        endpoints
            .entry(int(&r["iomux_z"]))
            .or_insert_with(|| (r["src_wire"].clone(), String::new()))
            .1 = r["dst_wire"].clone();
    }
    assert_eq!(
        endpoints,
        BTreeMap::from([
            (0, p("X14Y11_OMUX12", "X0Y4_IOMUX00")),
            (1, p("X14Y11_OMUX15", "X0Y4_IOMUX01")),
            (2, p("X14Y11_OMUX20", "X0Y4_IOMUX02")),
            (3, p("X14Y11_OMUX23", "X0Y4_IOMUX03")),
        ])
    );
}

/// From test_left_edge_padfeed.py::test_general_pad_inventory_matches_left_bank_feeders
#[test]
fn general_pad_inventory_matches_left_bank_feeders() {
    let pads: BTreeMap<i64, i64> = rows("io_pads.csv")
        .into_iter()
        .filter(|r| (int(&r["x"]), int(&r["y"])) == (0, 4) && int(&r["iomux"]) < 4)
        .map(|r| (int(&r["iomux"]), int(&r["rmux"])))
        .collect();
    let exact: BTreeMap<i64, i64> = rows("padfeed_L48_left.csv")
        .into_iter()
        .map(|r| (int(&r["iomux_z"]), int(&r["padfeed_rmux"])))
        .collect();
    assert_eq!(pads, exact);
}

/// From test_left_edge_padfeed.py::test_left_outputs_keep_silicon_isolated_pad_tile_companion_pairs
#[test]
fn left_outputs_keep_silicon_isolated_companion_pairs() {
    let table = rows("padfeed_L48_left.csv");
    let by_z = |z: i64| table.iter().find(|r| int(&r["iomux_z"]) == z).unwrap();
    for (z, cfg, sels) in [
        (0, "CFG_RMUX3", "45,46"),
        (1, "CFG_RMUX0", "45,47"),
        (2, "CFG_RMUX2", "17,18"),
    ] {
        assert_eq!(by_z(z)["companion_cfg"], cfg);
        assert_eq!(by_z(z)["companion_sels"], sels);
    }
}

/// From test_left_edge_padfeed.py::test_pin25_rrg_encoding_uses_the_canonical_special_padfeed_owner
#[test]
fn pin25_rrg_encoding_uses_the_canonical_padfeed_owner() {
    let padfeed = rows("padfeed_L48_left.csv")
        .into_iter()
        .find(|r| int(&r["iomux_z"]) == 0)
        .unwrap();
    let table = Table::read(&chipdb().join("rrg_edges_full.csv")).unwrap();
    let edge = table
        .rows()
        .find(|r| {
            (
                r.s("src_tile"),
                r.s("src_x"),
                r.s("src_y"),
                r.s("src_res"),
                r.s("dst_tile"),
                r.s("dst_x"),
                r.s("dst_y"),
                r.s("dst_res"),
            ) == (
                "LogicTILE",
                "4",
                "4",
                "RMUX20",
                "IOTILE",
                "0",
                "4",
                "RMUX30",
            )
        })
        .unwrap();
    assert_eq!(
        edge.s("cfg"),
        format!(
            "{}[{}]",
            padfeed["companion_cfg"], padfeed["companion_sels"]
        )
    );
    let clean = weird_agrv2k::routing::selectors::CleanEdges::load(&chipdb()).unwrap();
    assert!(!clean.contains(0, 4, "RMUX", 30, "RMUX", 4, 4, 20));
}

fn qualified() -> BTreeMap<String, HashMap<String, String>> {
    rows_uncommented("pad_output_qualified_L48.csv")
        .into_iter()
        .map(|r| (r["pin"].clone(), r))
        .collect()
}

fn site(r: &HashMap<String, String>) -> (i64, i64, i64) {
    (int(&r["pad_x"]), int(&r["pad_y"]), int(&r["z"]))
}

fn feed(r: &HashMap<String, String>) -> (String, i64, i64, i64) {
    (
        r["src_res"].clone(),
        int(&r["src_x"]),
        int(&r["src_y"]),
        int(&r["feeder_rmux"]),
    )
}

fn approach(r: &HashMap<String, String>) -> (String, i64, i64) {
    (
        r["approach_res"].clone(),
        int(&r["approach_x"]),
        int(&r["approach_y"]),
    )
}

/// From test_pad_output_qualified.py::test_only_silicon_witnessed_top_edge_pads_are_qualified
#[test]
fn only_silicon_witnessed_top_edge_pads_are_qualified() {
    let table = qualified();
    let pins: BTreeSet<String> = table.keys().cloned().collect();
    assert_eq!(pins, (10..20).map(|n| format!("PIN_{n}")).collect());
    for r in table.values() {
        assert_eq!(int(&r["pad_y"]), 13);
        assert!((0..=3).contains(&int(&r["z"])));
        assert!(r["evidence"].starts_with("silicon-"));
    }
}

/// From test_pad_output_qualified.py::test_adjacent_slots_of_pad_tile_19_13_are_both_qualified
#[test]
fn adjacent_slots_of_pad_tile_19_13_are_both_qualified() {
    let t = qualified();
    let (pin16, pin15) = (&t["PIN_16"], &t["PIN_15"]);
    assert_eq!((site(pin16).0, site(pin16).1), (19, 13));
    assert_eq!((site(pin15).0, site(pin15).1), (19, 13));
    assert_eq!(
        BTreeSet::from([site(pin16).2, site(pin15).2]),
        BTreeSet::from([0, 1])
    );
    assert_ne!(int(&pin16["feeder_rmux"]), int(&pin15["feeder_rmux"]));
}

/// From test_pad_output_qualified.py (the per-pin pinned compositions:
/// test_pin14_*, test_pin13_*, test_pin17_and_pin19_*, test_pin12_*,
/// test_pin10_and_pin11_*, test_the_measured_compositions_are_the_ones_that_drove)
#[test]
fn qualified_pad_compositions_are_pinned() {
    let t = qualified();
    let s = |v: &str| v.to_string();
    // (pin, site, feed, approach, vendor_out_slice, pico_gp)
    let expected: [(
        &str,
        (i64, i64, i64),
        (String, i64, i64, i64),
        (String, i64, i64),
        Option<&str>,
        Option<&str>,
    ); 9] = [
        (
            "PIN_14",
            (19, 13, 2),
            (s("RMUX19"), 19, 9, 24),
            (s("RMUX74"), 15, 9),
            Some("14,9,15"),
            None,
        ),
        (
            "PIN_17",
            (18, 13, 3),
            (s("RMUX85"), 18, 9, 16),
            (s("RMUX68"), 15, 9),
            Some("14,9,8"),
            Some("7"),
        ),
        (
            "PIN_19",
            (17, 13, 3),
            (s("RMUX85"), 17, 9, 16),
            (s("RMUX68"), 15, 9),
            Some("14,9,8"),
            Some("9"),
        ),
        (
            "PIN_12",
            (20, 13, 3),
            (s("RMUX25"), 20, 9, 0),
            (s("RMUX31"), 17, 9),
            Some("14,9,4"),
            Some("0"),
        ),
        (
            "PIN_10",
            (20, 13, 1),
            (s("RMUX55"), 20, 9, 8),
            (s("RMUX61"), 17, 9),
            Some("14,9,4"),
            Some("4"),
        ),
        (
            "PIN_11",
            (20, 13, 2),
            (s("RMUX75"), 20, 9, 4),
            (s("RMUX68"), 18, 9),
            Some("14,9,4"),
            Some("1"),
        ),
        (
            "PIN_18",
            (18, 13, 0),
            (s("RMUX69"), 18, 9, 28),
            (s("RMUX15"), 14, 9),
            None,
            None,
        ),
        (
            "PIN_16",
            (19, 13, 0),
            (s("RMUX55"), 19, 9, 8),
            (s("RMUX61"), 15, 9),
            None,
            None,
        ),
        (
            "PIN_13",
            (19, 13, 3),
            (s("RMUX55"), 19, 9, 8),
            (s("RMUX61"), 15, 9),
            Some("14,9,10"),
            None,
        ),
    ];
    for (pin, want_site, want_feed, want_approach, slice, gp) in expected {
        let r = &t[pin];
        assert_eq!(site(r), want_site, "{pin}");
        assert_eq!(feed(r), want_feed, "{pin}");
        assert_eq!(approach(r), want_approach, "{pin}");
        if let Some(slice) = slice {
            assert_eq!(r["vendor_out_slice"], slice, "{pin}");
        }
        if let Some(gp) = gp {
            assert_eq!(r["pico_gp"], gp, "{pin}");
        }
    }
    for field in [
        "feeder_rmux",
        "src_res",
        "src_x",
        "src_y",
        "approach_res",
        "approach_x",
        "approach_y",
    ] {
        assert_eq!(t["PIN_13"][field], t["PIN_16"][field]);
    }
}

/// From test_pad_output_qualified.py::test_each_qualified_pad_names_one_complete_composition
#[test]
fn each_qualified_pad_names_one_complete_composition() {
    for r in qualified().values() {
        for column in [
            "feeder_rmux",
            "src_res",
            "src_x",
            "src_y",
            "approach_res",
            "approach_x",
            "approach_y",
            "pico_gp",
        ] {
            assert!(!r[column].is_empty(), "{} has no {column}", r["pin"]);
        }
        assert_eq!(int(&r["src_y"]), 9);
        assert_ne!(
            (int(&r["approach_x"]), int(&r["approach_y"])),
            (int(&r["src_x"]), int(&r["src_y"]))
        );
    }
}

/// From test_pad_output_qualified.py::test_the_hop_table_is_keyed_on_the_source
#[test]
fn pad_hop_table_is_keyed_on_the_source() {
    let table = rows_uncommented("iomux_hop_vendor.csv");
    let keyed: Vec<_> = table
        .iter()
        .filter(|r| r.get("src_res").is_some_and(|v| !v.is_empty()))
        .collect();
    assert!(
        !keyed.is_empty(),
        "iomux_hop_vendor.csv lost its source columns"
    );
    let mut seen = HashSet::new();
    for r in keyed {
        let key: Vec<&str> = [
            "pad_x", "pad_y", "z", "feeder_R", "src_res", "src_x", "src_y",
        ]
        .iter()
        .map(|k| r[*k].as_str())
        .collect();
        assert!(
            seen.insert(key.clone()),
            "duplicate source-keyed hop row: {key:?}"
        );
    }
}

/// From test_pad_output_qualified.py::test_padfeed_rows_have_no_conflicting_duplicate_keys
#[test]
fn padfeed_rows_have_no_conflicting_duplicate_keys() {
    let mut seen: HashMap<Vec<String>, Vec<String>> = HashMap::new();
    for r in rows_uncommented("padfeed_L48_top.csv") {
        let key: Vec<String> = [
            "padtile_x",
            "padtile_y",
            "iomux_z",
            "src_res",
            "src_x",
            "src_y",
            "padfeed_rmux",
        ]
        .iter()
        .map(|k| r[*k].clone())
        .collect();
        let codeword: Vec<String> = ["codeword_sels", "codeword_bytes", "codeword_masks"]
            .iter()
            .map(|k| r[*k].clone())
            .collect();
        if let Some(prev) = seen.get(&key) {
            assert_eq!(prev, &codeword, "conflicting codewords for {key:?}");
        }
        seen.insert(key, codeword);
    }
}

/// From test_pad_output_qualified.py::test_the_qualified_pins_resolve_to_the_qualified_pad_tiles
#[test]
fn qualified_pins_resolve_to_the_qualified_pad_tiles() {
    let device = weird_agrv2k::emit::device::Device::get("AGRV2KL48", &chipdb()).unwrap();
    for r in qualified().values() {
        let pad = device.pin_to_pad(&r["pin"]).unwrap();
        assert_eq!((pad.0, pad.1, pad.2), site(r), "{}", r["pin"]);
        assert_eq!(pad.3, "TOP");
    }
}

/// From test_pad_output_approaches.py::test_every_approach_targets_a_qualified_feed_and_is_not_the_qualified_approach
#[test]
fn every_extra_approach_targets_a_qualified_feed() {
    let feeds: HashMap<(String, String, String), (String, String, String)> = qualified()
        .into_values()
        .map(|q| {
            (
                (q["src_res"].clone(), q["src_x"].clone(), q["src_y"].clone()),
                (
                    q["approach_res"].clone(),
                    q["approach_x"].clone(),
                    q["approach_y"].clone(),
                ),
            )
        })
        .collect();
    let table = rows("pad_output_approaches_L48.csv");
    assert!(!table.is_empty());
    let cfg = Regex::new(r"^CFG_RMUX\d+\[\d+,\d+\]$").unwrap();
    let mut seen = HashSet::new();
    for r in &table {
        let feed = (
            r["feed_res"].clone(),
            r["feed_x"].clone(),
            r["feed_y"].clone(),
        );
        let approach = (
            r["approach_res"].clone(),
            r["approach_x"].clone(),
            r["approach_y"].clone(),
        );
        assert!(feeds.contains_key(&feed), "{r:?}");
        assert_ne!(approach, feeds[&feed], "{r:?}");
        assert!(cfg.is_match(&r["cfg"]), "{r:?}");
        assert!(r["evidence"].starts_with("pipwit-pad/"), "{r:?}");
        assert!(seen.insert((feed, approach)), "{r:?}");
    }
}

/// From test_pad_output_approaches.py::test_every_approach_is_an_rrg_edge_with_that_codeword_and_not_convicted
#[test]
fn every_extra_approach_is_an_rrg_edge_with_that_codeword_and_not_convicted() {
    let approaches = rows("pad_output_approaches_L48.csv");
    let wanted: HashSet<Vec<String>> = approaches
        .iter()
        .map(|r| {
            [
                "approach_res",
                "approach_x",
                "approach_y",
                "feed_res",
                "feed_x",
                "feed_y",
            ]
            .iter()
            .map(|k| r[*k].clone())
            .collect()
        })
        .collect();
    let table = Table::read(&chipdb().join("rrg_edges_full.csv")).unwrap();
    let mut rrg: HashMap<Vec<String>, String> = HashMap::new();
    for r in table.rows() {
        let key: Vec<String> = ["src_res", "src_x", "src_y", "dst_res", "dst_x", "dst_y"]
            .iter()
            .map(|k| r.s(k).to_string())
            .collect();
        if wanted.contains(&key) {
            rrg.insert(key, r.s("cfg").to_string());
        }
    }
    let pat = Regex::new(r"^(\w+)@(-?\d+),(-?\d+)->(\w+)@(-?\d+),(-?\d+)$").unwrap();
    let dead: HashSet<Vec<String>> = rows("dead_edges_silicon.csv")
        .into_iter()
        .map(|r| {
            let c = pat.captures(&r["edge"]).unwrap();
            (1..7).map(|i| c[i].to_string()).collect()
        })
        .collect();
    for r in &approaches {
        let key: Vec<String> = [
            "approach_res",
            "approach_x",
            "approach_y",
            "feed_res",
            "feed_x",
            "feed_y",
        ]
        .iter()
        .map(|k| r[*k].clone())
        .collect();
        assert_eq!(rrg.get(&key), Some(&r["cfg"]), "{r:?}");
        assert!(!dead.contains(&key), "{r:?}");
    }
}

/// From test_pad_output_approaches.py::test_pin17_has_the_eight_witnessed_approaches
#[test]
fn pin17_has_the_eight_witnessed_approaches() {
    let pin17: HashSet<(String, String, String)> = rows("pad_output_approaches_L48.csv")
        .into_iter()
        .filter(|r| (&*r["feed_res"], &*r["feed_x"], &*r["feed_y"]) == ("RMUX85", "18", "9"))
        .map(|r| {
            (
                r["approach_res"].clone(),
                r["approach_x"].clone(),
                r["approach_y"].clone(),
            )
        })
        .collect();
    let t = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    for want in [
        t("RMUX92", "18", "5"),
        t("RMUX44", "18", "12"),
        t("RMUX20", "20", "9"),
        t("RMUX68", "17", "9"),
        t("RMUX92", "18", "8"),
        t("RMUX92", "18", "6"),
        t("RMUX92", "18", "7"),
        t("RMUX68", "14", "9"),
    ] {
        assert!(pin17.contains(&want), "{want:?}");
    }
    assert!(!pin17.contains(&t("RMUX68", "19", "9")));
    assert!(!pin17.contains(&t("RMUX44", "18", "9")));
}

/// From test_package_maps.py::test_all_package_maps_match_manifest_and_perimeter
/// (the Rust data carries no bondmaps.json; counts are the manifest's).
#[test]
fn all_package_maps_match_their_counts_and_lie_on_the_perimeter() {
    for (name, file, count) in [
        ("AGRV2KL100", "bondmap_L100.csv", 78),
        ("AGRV2KL64", "bondmap_L64.csv", 49),
        ("AGRV2KL48", "bondmap_L48.csv", 34),
        ("AGRV2KQ32", "bondmap_Q32.csv", 26),
    ] {
        let table = rows(file);
        assert_eq!(table.len(), count, "{name}");
        assert_eq!(
            table
                .iter()
                .map(|r| &r["pin"])
                .collect::<HashSet<_>>()
                .len(),
            count
        );
        assert_eq!(
            table
                .iter()
                .map(|r| (&r["x"], &r["y"], &r["z"]))
                .collect::<HashSet<_>>()
                .len(),
            count
        );
        for r in &table {
            let (x, y) = (int(&r["x"]), int(&r["y"]));
            assert!(x == 0 || x == 22 || y == 0 || y == 13, "{name} {r:?}");
        }
        let device = weird_agrv2k::emit::device::Device::get(name, &chipdb()).unwrap();
        assert_eq!(device.bond_map.len(), count);
        assert!(device.user_pin_count >= count);
        for (pin, pad) in &device.bond_map {
            assert_eq!(device.pin_to_pad(pin), Some(pad));
        }
    }
}

/// From test_package_maps.py::test_device_exposes_qualified_and_recovered_maps (PIN_73 half)
#[test]
fn l100_pin73_has_no_pad() {
    let l100 = weird_agrv2k::emit::device::Device::get("AGRV2KL100", &chipdb()).unwrap();
    assert_eq!(l100.user_pin_count, 79);
    assert!(l100.pin_to_pad("PIN_73").is_none());
}

/// From test_package_maps.py::test_qualified_l48_reference_coordinates_are_unchanged
#[test]
fn qualified_l48_reference_coordinates_are_unchanged() {
    let l48 = weird_agrv2k::emit::device::Device::get("AGRV2KL48", &chipdb()).unwrap();
    for (pin, pad) in [
        ("PIN_2", (22, 2, 3, "RIGHT")),
        ("PIN_10", (20, 13, 1, "TOP")),
        ("PIN_25", (0, 4, 0, "LEFT")),
        ("PIN_46", (19, 0, 3, "BOTTOM")),
    ] {
        assert_eq!(
            l48.pin_to_pad(pin),
            Some(&(pad.0, pad.1, pad.2, pad.3.to_string())),
            "{pin}"
        );
    }
}

/// From test_omux_presentation.py::test_evidence_table_gates_2061_default_pips
#[test]
fn omux_presentation_evidence_table_gates_2061_default_pips() {
    let table = Table::read(&chipdb().join("omux3z_presentation_evidence.csv")).unwrap();
    assert_eq!(table.header, ["x", "y", "z", "witnessed_pips"]);
    let rows = table_rows(&table);
    let slices: HashSet<(i32, i32, i32)> = rows
        .iter()
        .filter(|r| int(&r["witnessed_pips"]) > 0)
        .map(|r| {
            (
                int(&r["x"]) as i32,
                int(&r["y"]) as i32,
                int(&r["z"]) as i32,
            )
        })
        .collect();
    assert_eq!(rows.len(), 2068);
    assert_eq!(slices.len(), 2068);
    assert!(slices.iter().all(|s| (0..16).contains(&s.2)));
    let bridges: HashSet<(i32, i32, i32)> = weird_agrv2k::io::mcu_ahb::MCU_OUTPUT_BRIDGE_SITES
        .into_iter()
        .collect();
    assert!(bridges.is_subset(&slices));
    assert_eq!(slices.difference(&bridges).count(), 2061);
}

// ---------------------------------------------------------------------------
// MCU AHB / DMA / misc hard-boundary corridors
// ---------------------------------------------------------------------------

/// From test_mcu_ahb_controls.py::test_external_ahb_control_tables_are_complete_and_collision_free
#[test]
fn external_ahb_control_tables_are_complete_and_collision_free() {
    let request = rows("mcu_ahb_request_controls.csv");
    let response = rows("mcu_ahb_response_controls.csv");
    let exits = rows("mcu_ahb_control_exit_pairs.csv");
    assert_eq!(request.len(), 10);
    let signals: BTreeSet<(String, i64)> = request
        .iter()
        .map(|r| (r["signal"].clone(), int(&r["logical_bit"])))
        .collect();
    let mut want: BTreeSet<(String, i64)> = BTreeSet::new();
    want.insert(("mem_ahb_hready".into(), 0));
    want.insert(("mem_ahb_htrans".into(), 0));
    want.insert(("mem_ahb_htrans".into(), 1));
    for b in 0..3 {
        want.insert(("mem_ahb_hsize".into(), b));
        want.insert(("mem_ahb_hburst".into(), b));
    }
    want.insert(("mem_ahb_hwrite".into(), 0));
    assert_eq!(signals, want);
    let bel_bits: HashSet<i64> = request
        .iter()
        .chain(&response)
        .map(|r| int(&r["bel_bit"]))
        .collect();
    assert_eq!(bel_bits.len(), 12);
    let sinks: Vec<&str> = response.iter().map(|r| r["sink_res"].as_str()).collect();
    assert_eq!(sinks, ["SinkMUXPseudo00", "SinkMUXPseudo01"]);
    let sels: Vec<&str> = response.iter().map(|r| r["selectors"].as_str()).collect();
    assert_eq!(sels, ["3;5", "1;5"]);
    assert_eq!(exits.len(), 12);
    let edges: Vec<String> = exits.iter().map(|r| r["edge_res"].clone()).collect();
    let want: Vec<String> = (0..12).map(|b| format!("BBMUXE{b:02}")).collect();
    assert_eq!(edges, want);
    assert!(exits.iter().all(|r| r["selectors"].split(';').count() == 2));
}

/// From test_mcu_ahb_controls.py::test_control_oracle_has_exact_config_for_every_configurable_corridor_edge
#[test]
fn control_oracle_has_exact_config_for_every_configurable_edge() {
    let paths = rows("mcu_ahb_control_oracle_paths.csv");
    let config = rows("mcu_ahb_control_pip_cfg.csv");
    let exact = set(&pairs(&config));
    let configurable: BTreeSet<(String, String)> = paths
        .iter()
        .filter(|r| {
            let res = r["dst_wire"].split_once('_').unwrap().1;
            res.starts_with("RMUX") || res.starts_with("IMUX") || res.starts_with("InputMUX")
        })
        .map(|r| (r["src_wire"].clone(), r["dst_wire"].clone()))
        .collect();
    assert_eq!(exact, configurable);
    assert_eq!(config.len(), 34);
    assert_eq!(
        config
            .iter()
            .filter(|r| r["cell_table"] == "fabric")
            .count(),
        22
    );
    assert_eq!(
        config.iter().filter(|r| r["cell_table"] == "mcu").count(),
        12
    );
    assert!(config.iter().all(|r| !r["clear_selectors"].is_empty()));
    assert!(
        config
            .iter()
            .filter(|r| r["cell_table"] == "fabric")
            .all(|r| r["set_selectors"].split(';').count() == 2)
    );
}

/// From test_mcu_ahb_controls.py::test_all_external_ahb_address_lanes_are_exposed_with_exact_missing_paths
#[test]
fn all_external_ahb_address_lanes_are_exposed_with_exact_missing_paths() {
    let original = rows("mcu_haddr_lanes.csv");
    let missing = rows("mcu_haddr_missing_lanes.csv");
    let paths = rows("mcu_haddr_missing_paths.csv");
    let logical: BTreeSet<i64> = original
        .iter()
        .chain(&missing)
        .map(|r| int(&r["logical_bit"]))
        .collect();
    assert_eq!(logical, (0..32).collect());
    let bel: Vec<i64> = missing.iter().map(|r| int(&r["bel_bit"])).collect();
    assert_eq!(bel, (112..118).collect::<Vec<_>>());
    let bits: BTreeSet<i64> = paths.iter().map(|r| int(&r["logical_bit"])).collect();
    assert_eq!(bits, BTreeSet::from([0, 1, 28, 29, 30, 31]));
    assert_eq!(rows("mcu_haddr_missing_pip_cfg.csv").len(), 15);
    assert_eq!(rows("mcu_haddr_missing_exit_pairs.csv").len(), 6);
}

/// From test_mcu_ahb_controls.py::test_vendor_lut_buffers_are_not_promoted_as_free_routing_pips (table half)
#[test]
fn vendor_corridors_contain_identity_lut_arcs() {
    let corridor: Vec<_> = rows("mcu_ahb32_corridors.csv")
        .into_iter()
        .chain(rows("mcu_haddr_full_corridors.csv"))
        .collect();
    assert!(
        corridor
            .iter()
            .any(|r| r["src_wire"].contains("_alta_slice") || r["dst_wire"].contains("_alta_slice"))
    );
}

fn cfg_sets(rows: &[HashMap<String, String>]) -> Vec<(String, String)> {
    rows.iter()
        .map(|r| (r["cfg_group"].clone(), r["set_selectors"].clone()))
        .collect()
}

/// From test_mcu_ahb_controls.py::test_haddr5_has_a_qualified_logic_ingress_corridor
#[test]
fn haddr5_has_a_qualified_logic_ingress_corridor() {
    assert_eq!(
        pairs(&rows("mcu_haddr5_logic_paths.csv")),
        [
            p("X13Y12_BufMUX15", "X14Y12_RMUX28"),
            p("X14Y12_RMUX28", "X14Y12_IMUX02")
        ]
    );
    assert_eq!(
        cfg_sets(&rows("mcu_haddr5_logic_pip_cfg.csv")),
        [p("CFG_RMUX4", "42;47"), p("CFG_IMUX0", "30;34")]
    );
}

/// From test_mcu_ahb_controls.py::test_haddr3_has_a_qualified_logic_ingress_corridor
#[test]
fn haddr3_has_a_qualified_logic_ingress_corridor() {
    let paths = set(&pairs(&rows("mcu_haddr3_logic_paths.csv")));
    let first: BTreeSet<(String, String, String)> = rows("mcu_haddr3_logic_pip_cfg.csv")
        .into_iter()
        .filter(|r| r["src_wire"] == "X13Y12_BufMUX13")
        .map(|r| {
            (
                r["dst_wire"].clone(),
                r["cfg_group"].clone(),
                r["set_selectors"].clone(),
            )
        })
        .collect();
    let want: BTreeSet<(String, String, String)> = [
        ("X14Y12_RMUX04", "CFG_RMUX0", "42;47"),
        ("X14Y12_RMUX08", "CFG_RMUX1", "22;27"),
        ("X14Y12_RMUX10", "CFG_RMUX1", "42;47"),
        ("X14Y12_RMUX15", "CFG_RMUX2", "32;37"),
        ("X14Y12_RMUX17", "CFG_RMUX2", "52;57"),
        ("X14Y12_RMUX23", "CFG_RMUX3", "52;57"),
    ]
    .iter()
    .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
    .collect();
    assert_eq!(first, want);
    for (dst, _, _) in &want {
        assert!(paths.contains(&p("X13Y12_BufMUX13", dst)));
    }
    assert!(paths.contains(&p("X14Y12_RMUX23", "X14Y12_IMUX03")));
}

/// From test_mcu_ahb_controls.py::test_qualified_write_qualifier_footprint_is_complete_and_exact
#[test]
fn write_qualifier_footprint_is_complete_and_exact() {
    let paths = rows("mcu_ahb_write_qualifier_paths.csv");
    let config = rows("mcu_ahb_write_qualifier_pip_cfg.csv");
    assert_eq!(paths.len(), 10);
    assert_eq!(config.len(), 10);
    let signals: BTreeSet<(String, i64)> = paths
        .iter()
        .map(|r| (r["signal"].clone(), int(&r["logical_bit"])))
        .collect();
    assert_eq!(
        signals,
        BTreeSet::from([("mem_ahb_hwrite".into(), 0), ("mem_ahb_htrans".into(), 1)])
    );
    assert_eq!(set(&pairs(&paths)), set(&pairs(&config)));
    let imux: BTreeSet<String> = paths
        .iter()
        .filter(|r| r["dst_wire"].starts_with("X14Y12_IMUX"))
        .map(|r| r["dst_wire"].clone())
        .collect();
    assert_eq!(imux, strings(&["X14Y12_IMUX00", "X14Y12_IMUX01"]));
}

/// From test_mcu_ahb_controls.py::test_hwdata7_has_a_qualified_complete_consumer_footprint
#[test]
fn hwdata7_has_a_complete_consumer_footprint() {
    let paths = rows("mcu_hwdata7_logic_paths.csv");
    let config = rows("mcu_hwdata7_logic_pip_cfg.csv");
    assert_eq!(pairs(&paths), pairs(&config));
    assert_eq!(paths.last().unwrap()["dst_wire"], "X14Y11_IMUX01");
    assert_eq!(
        cfg_sets(&config)[1..],
        [
            p("CFG_RMUX10", "22;28"),
            p("CFG_RMUX11", "10;19"),
            p("CFG_RMUX14", "53;59"),
            p("CFG_IMUX0", "19;23"),
        ]
    );
}

/// From test_mcu_ahb_controls.py::test_hwdata0..3_has_a_qualified_registered_consumer_corridor,
/// test_haddr2_posted_tag_corridor_is_retained_from_the_qualified_atom and
/// test_pipelined_wait_hreadyout_corridor_is_exact_silicon_path
#[test]
fn registered_consumer_corridors_are_pinned() {
    let cases: [(&str, &[(&str, &str)]); 6] = [
        (
            "mcu_hwdata0_logic_paths.csv",
            &[
                ("X13Y10_BufMUX02", "X13Y10_InputMUX02"),
                ("X13Y10_InputMUX02", "X14Y10_RMUX14"),
                ("X14Y10_RMUX14", "X14Y8_RMUX50"),
                ("X14Y8_RMUX50", "X14Y7_RMUX19"),
                ("X14Y7_RMUX19", "X14Y11_RMUX95"),
                ("X14Y11_RMUX95", "X14Y11_IMUX21"),
            ],
        ),
        (
            "mcu_hwdata1_logic_paths.csv",
            &[
                ("X13Y10_BufMUX03", "X13Y10_InputMUX03"),
                ("X13Y10_InputMUX03", "X14Y10_RMUX47"),
                ("X14Y10_RMUX47", "X14Y10_IMUX13"),
            ],
        ),
        (
            "mcu_hwdata2_logic_paths.csv",
            &[
                ("X13Y10_BufMUX04", "X13Y10_InputMUX04"),
                ("X13Y10_InputMUX04", "X15Y10_RMUX32"),
                ("X15Y10_RMUX32", "X15Y12_RMUX43"),
                ("X15Y12_RMUX43", "X14Y12_RMUX73"),
                ("X14Y12_RMUX73", "X14Y11_RMUX22"),
                ("X14Y11_RMUX22", "X14Y11_IMUX16"),
                ("X14Y11_OMUX14", "X14Y11_RMUX32"),
                ("X14Y11_RMUX32", "X14Y12_RMUX33"),
                ("X14Y12_RMUX33", "X13Y12_BBMUXE04"),
                ("X13Y12_BBMUXE04", "X0Y5_SinkMUXPseudo04"),
            ],
        ),
        (
            "mcu_hwdata3_logic_paths.csv",
            &[
                ("X13Y10_BufMUX05", "X13Y10_InputMUX05"),
                ("X13Y10_InputMUX05", "X15Y10_RMUX44"),
                ("X15Y10_RMUX44", "X15Y9_RMUX85"),
                ("X15Y9_RMUX85", "X15Y12_RMUX71"),
                ("X15Y12_RMUX71", "X15Y12_IMUX01"),
                ("X15Y12_OMUX02", "X15Y12_RMUX13"),
                ("X15Y12_RMUX13", "X14Y12_RMUX49"),
                ("X14Y12_RMUX49", "X13Y12_BBMUXE05"),
                ("X13Y12_BBMUXE05", "X0Y5_SinkMUXPseudo05"),
            ],
        ),
        (
            "mcu_haddr2_logic_paths.csv",
            &[
                ("X13Y12_BufMUX12", "X14Y12_RMUX14"),
                ("X14Y12_RMUX14", "X14Y11_RMUX57"),
                ("X14Y11_RMUX57", "X14Y10_RMUX39"),
                ("X14Y10_RMUX39", "X14Y12_RMUX58"),
                ("X14Y12_RMUX58", "X14Y12_IMUX00"),
            ],
        ),
        (
            "mcu_ahb_pipelined_wait_paths.csv",
            &[
                ("X14Y11_OMUX18", "X15Y11_RMUX37"),
                ("X15Y11_RMUX37", "X15Y8_RMUX54"),
                ("X15Y8_RMUX54", "X14Y8_IMUX17"),
                ("X14Y8_IMUX17", "X14Y8_RMUX69"),
                ("X14Y8_RMUX69", "X14Y12_RMUX86"),
                ("X14Y12_RMUX86", "X13Y12_BBMUXE00"),
                ("X13Y12_BBMUXE00", "X0Y5_SinkMUXPseudo00"),
            ],
        ),
    ];
    for (file, want) in cases {
        let want: Vec<(String, String)> = want.iter().map(|(a, b)| p(a, b)).collect();
        assert_eq!(pairs(&rows(file)), want, "{file}");
    }
    let evidence: BTreeSet<String> = rows("mcu_hwdata3_logic_paths.csv")
        .into_iter()
        .map(|r| r["evidence"].clone())
        .collect();
    assert_eq!(evidence, strings(&["ahb-write-group0-silicon"]));
    let evidence: BTreeSet<String> = rows("mcu_ahb_pipelined_wait_paths.csv")
        .into_iter()
        .map(|r| r["evidence"].clone())
        .collect();
    assert_eq!(evidence, strings(&["silicon-scratch1-wait-2026-08-04"]));
}

/// The last `dst_wire` of each group, keyed by `column`, in file order.
fn last_dst_by(file: &str, column: &str) -> BTreeMap<String, Vec<(String, String)>> {
    let mut by: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for r in rows(file) {
        by.entry(r[column].clone())
            .or_default()
            .push((r["src_wire"].clone(), r["dst_wire"].clone()));
    }
    by
}

fn last(by: &BTreeMap<String, Vec<(String, String)>>, key: &str) -> String {
    by[key].last().unwrap().1.clone()
}

fn consumer(token: &str) -> (String, i64) {
    let r = rows("mcu_logic_consumer_footprints.csv")
        .into_iter()
        .find(|r| r["signal_token"] == token)
        .unwrap();
    (r["target_bel"].clone(), int(&r["target_pin"]))
}

/// From test_mcu_ahb_controls.py: test_three_bit_atom_*, test_four_bit_atom_*,
/// test_five_bit_atom_*, test_hwdata4_*, test_hwdata5_*, test_pipelined_write_token_*,
/// test_pipelined_scratch_internal_paths_*
#[test]
fn scratch_atom_and_pipelined_footprints_end_at_pinned_terminals() {
    let s3 = last_dst_by("mcu_scratch3_final_paths.csv", "net");
    assert_eq!(last(&s3, "scratch2_read"), "X14Y11_IMUX08");
    assert_eq!(last(&s3, "haddr2_read"), "X14Y11_IMUX09");
    assert_eq!(last(&s3, "hrdata2"), "X0Y5_SinkMUXPseudo04");
    let ev: BTreeSet<String> = rows("mcu_scratch3_final_paths.csv")
        .into_iter()
        .map(|r| r["evidence"].clone())
        .collect();
    assert_eq!(
        ev,
        strings(&["2026-08-04-l48-scratch3-posted-address-tag-pure-open"])
    );

    let s4 = last_dst_by("mcu_scratch4_final_paths.csv", "net");
    assert_eq!(last(&s4, "hrdata3"), "X0Y5_SinkMUXPseudo05");
    assert_eq!(last(&s4, "haddr2_read3"), "X14Y11_IMUX13");
    assert_eq!(last(&s4, "hwdata3_alt"), "X15Y12_IMUX01");
    assert_eq!(last(&s4, "scratch3_read"), "X14Y11_IMUX12");
    assert_eq!(last(&s4, "commit_storage3"), "X15Y12_IMUX00");
    let ev: BTreeSet<String> = rows("mcu_scratch4_final_paths.csv")
        .into_iter()
        .map(|r| r["evidence"].clone())
        .collect();
    assert_eq!(
        ev,
        strings(&[
            "2026-08-04-l48-scratch4-posted-address-tag-pure-open",
            "2026-08-04-l48-scratch4-haddr2-read-gate",
            "2026-08-04-l48-scratch4-hwdata3-alt-corridor",
            "2026-08-04-l48-scratch4-storage-to-read-gate",
            "2026-08-04-l48-scratch4-commit-to-storage",
        ])
    );

    let s5 = last_dst_by("mcu_scratch5_final_paths.csv", "net");
    assert_eq!(last(&s5, "hrdata4"), "X0Y5_SinkMUXPseudo06");
    assert_eq!(last(&s5, "haddr2_read4"), "X14Y11_IMUX05");
    assert_eq!(last(&s5, "scratch4_read"), "X14Y11_IMUX04");
    assert_eq!(last(&s5, "commit_storage4"), "X15Y12_IMUX08");

    let h4 = last_dst_by("mcu_hwdata4_logic_paths.csv", "terminal");
    assert_eq!(
        h4.keys().cloned().collect::<BTreeSet<_>>(),
        strings(&["i0", "i1", "i2", "i3"])
    );
    for (t, w) in [
        ("i0", "X15Y12_IMUX08"),
        ("i1", "X15Y12_IMUX09"),
        ("i2", "X15Y12_IMUX10"),
        ("i3", "X15Y12_IMUX11"),
    ] {
        assert_eq!(last(&h4, t), w);
    }
    assert_eq!(consumer("mcu_hwdata4"), ("X15Y12_SLICE2".into(), 1));

    let h5 = last_dst_by("mcu_hwdata5_logic_paths.csv", "terminal");
    assert_eq!(
        h5.keys().cloned().collect::<BTreeSet<_>>(),
        strings(&["i0", "i1", "i2", "i3"])
    );
    assert_eq!(last(&h5, "i1"), "X14Y11_IMUX21");
    assert_eq!(last(&h5, "i3"), "X14Y11_IMUX23");
    assert_eq!(
        rows("mcu_hwdata0_storage_paths.csv").last().unwrap()["dst_wire"],
        "X14Y11_IMUX29"
    );
    assert_eq!(consumer("mcu_hwdata5"), ("X14Y11_SLICE5".into(), 1));
    assert_eq!(consumer("mcu_haddr2"), ("X14Y12_SLICE0".into(), 0));

    let token = last_dst_by("mcu_ahb_pipelined_token_paths.csv", "signal");
    assert_eq!(last(&token, "mem_ahb_hwrite"), "X14Y12_IMUX01");
    assert_eq!(last(&token, "mem_ahb_htrans"), "X14Y12_IMUX00");
    assert!(
        rows("mcu_ahb_pipelined_token_paths.csv")
            .iter()
            .all(|r| r["evidence"] == "ahb-pipelined-token-pair-silicon")
    );

    let internal = last_dst_by("mcu_ahb_pipelined_internal_paths.csv", "net");
    assert_eq!(last(&internal, "write_data_q"), "X14Y11_IMUX29");
    assert_eq!(last(&internal, "write_pending_q"), "X14Y11_IMUX24");
    assert_eq!(
        internal["write_commit_q"],
        [p("X14Y11_OMUX19", "X14Y11_IMUX28")]
    );
    assert_eq!(
        internal["scratch_feedback"],
        [p("X14Y11_OMUX22", "X14Y11_IMUX31")]
    );
    assert_eq!(last(&internal, "scratch_readback"), "X0Y5_SinkMUXPseudo02");
    assert_eq!(
        last(&internal, "hreadyout_constant"),
        "X0Y5_SinkMUXPseudo00"
    );
    assert_eq!(last(&internal, "hresp_constant"), "X0Y5_SinkMUXPseudo01");
    let allowed = strings(&[
        "ahb-pipelined-data-projection-silicon",
        "ahb-pipelined-token-toggle-silicon",
        "ahb-pipelined-protocol-transfer-silicon",
        "direct-d-x14y11-slice7-silicon",
    ]);
    assert!(
        rows("mcu_ahb_pipelined_internal_paths.csv")
            .iter()
            .all(|r| allowed.contains(&r["evidence"]))
    );
}

/// From test_mcu_ahb_controls.py::test_mcu_consumer_pin_permutation_is_exact_footprint_only
#[test]
fn mcu_consumer_pin_permutation_is_exact() {
    let got: BTreeSet<(String, String, i64)> = rows("mcu_logic_consumer_footprints.csv")
        .into_iter()
        .map(|r| {
            (
                r["signal_token"].clone(),
                r["target_bel"].clone(),
                int(&r["target_pin"]),
            )
        })
        .collect();
    let want: BTreeSet<(String, String, i64)> = [
        ("mcu_hwrite", "X14Y12_SLICE0", 0),
        ("mcu_htrans1", "X14Y12_SLICE0", 1),
        ("mcu_haddr2", "X14Y12_SLICE0", 0),
        ("mcu_hwdata0", "X14Y11_SLICE5", 1),
        ("mcu_hwdata1", "X14Y10_SLICE3", 1),
        ("mcu_hwdata2", "X14Y11_SLICE4", 0),
        ("mcu_hwdata3", "X15Y12_SLICE0", 1),
        ("mcu_hwdata4", "X15Y12_SLICE2", 1),
        ("mcu_hwdata5", "X14Y11_SLICE5", 1),
        ("mcu_hwdata7", "X14Y11_SLICE0", 1),
    ]
    .iter()
    .map(|(a, b, c)| (a.to_string(), b.to_string(), *c))
    .collect();
    assert_eq!(got, want);
}

/// From test_mcu_ahb_controls.py::test_pipelined_apply_candidate_graph_is_experiment_gated (table half)
#[test]
fn pipelined_apply_candidate_paths_are_unqualified_candidates() {
    let table = rows("mcu_ahb_pipelined_apply_candidate_paths.csv");
    assert_eq!(
        pairs(&table),
        [
            p("X14Y11_OMUX19", "X14Y11_IMUX56"),
            p("X14Y11_OMUX43", "X14Y11_IMUX26")
        ]
    );
    let ev: BTreeSet<String> = table.iter().map(|r| r["evidence"].clone()).collect();
    assert_eq!(ev, strings(&["candidate-corpus-template-not-qualified"]));
}

/// From test_mcu_ahb_controls.py::test_mcu_resetn_is_exposed_on_an_exact_fabric_corridor (table half)
#[test]
fn mcu_resetn_fabric_corridor_is_exact() {
    let path = rows("mcu_resetn_fabric_path.csv");
    let config = rows("mcu_resetn_fabric_pip_cfg.csv");
    assert_eq!(path.len(), 4);
    assert_eq!(config.len(), 4);
    assert_eq!(path[0]["src_wire"], "X13Y5_BufMUX19");
    assert_eq!(path.last().unwrap()["dst_wire"], "X9Y4_IMUX03");
    assert!(synth("prims.v").contains("module MCU_RESETN"));
}

/// From test_mcu_ahb_controls.py::test_all_local_interrupt_lanes_are_exposed_on_exact_vendor_corridors (table half)
#[test]
fn local_interrupt_lanes_are_exact_vendor_corridors() {
    let prims = synth("prims.v");
    for bit in 0..4 {
        let path = rows(&format!("mcu_local_int{bit}_path.csv"));
        let config = rows(&format!("mcu_local_int{bit}_pip_cfg.csv"));
        assert!(path.len() >= 7);
        assert_eq!(config.len(), path.len() - 1);
        assert_eq!(
            path[path.len() - 2]["dst_wire"],
            format!("X1Y5_BBMUXS0{bit}")
        );
        assert_eq!(
            path.last().unwrap()["dst_wire"],
            format!("X0Y5_SinkMUXPseudo{}", 215 + bit)
        );
        assert_eq!(
            config.last().unwrap()["set_selectors"],
            ["3;6", "2;6", "2;4", "3;5"][bit]
        );
        assert!(prims.contains(&format!("module MCU_LOCAL_INT{bit}")));
    }
}

/// From test_mcu_ahb_hsize1_logic_probe.py::test_hsize1_logic_corridor_and_codewords_are_exact
#[test]
fn hsize1_logic_corridor_and_codewords_are_exact() {
    assert_eq!(
        pairs(&rows("mcu_hsize1_logic_paths.csv")),
        [
            p("X13Y12_BufMUX04", "X13Y12_InputMUX05"),
            p("X13Y12_InputMUX05", "X14Y12_RMUX34"),
            p("X14Y12_RMUX34", "X14Y12_IMUX14"),
        ]
    );
    let fields: Vec<Vec<String>> = rows("mcu_hsize1_logic_pip_cfg.csv")
        .into_iter()
        .map(|r| {
            [
                "src_wire",
                "dst_wire",
                "cell_table",
                "cfg_group",
                "clear_selectors",
                "set_selectors",
            ]
            .iter()
            .map(|k| r[*k].clone())
            .collect()
        })
        .collect();
    let want: Vec<Vec<String>> = [
        [
            "X13Y12_BufMUX04",
            "X13Y12_InputMUX05",
            "mcu",
            "InputMUX5",
            "0",
            "",
        ],
        [
            "X13Y12_InputMUX05",
            "X14Y12_RMUX34",
            "fabric",
            "CFG_RMUX5",
            "40;41;42;43;44;45;46;47;48;49",
            "42;48",
        ],
        [
            "X14Y12_RMUX34",
            "X14Y12_IMUX14",
            "fabric",
            "CFG_IMUX3",
            "24;25;26;27;28;29;30;31;32;33;34;35",
            "31;34",
        ],
    ]
    .iter()
    .map(|r| r.iter().map(|s| s.to_string()).collect())
    .collect();
    assert_eq!(fields, want);
}

/// From test_mcu_dma_request.py::test_dma_request_all_channels_shared_tree_is_exact_and_typed (table half)
#[test]
fn dma_request_shared_tree_is_exact_and_typed() {
    let paths = rows("mcu_dma_request_all_paths.csv");
    assert_eq!(paths.len(), 128);
    assert_eq!(rows("mcu_dma_request_all_pip_cfg.csv").len(), 23);
    let signals: BTreeSet<String> = paths.iter().map(|r| r["signal"].clone()).collect();
    let mut want = BTreeSet::new();
    let prims = synth("prims.v");
    for (kind, module) in [
        ("B", "BREQ"),
        ("LB", "LBREQ"),
        ("S", "SREQ"),
        ("LS", "LSREQ"),
    ] {
        for bit in 0..4 {
            want.insert(format!("ext_dma_DMAC{kind}REQ[{bit}]"));
            assert!(prims.contains(&format!("module MCU_DMA_{module}{bit}")));
        }
    }
    assert_eq!(signals, want);
}

/// From test_mcu_dma_response.py::test_dma_response_all_channels_are_exact_and_typed (table half)
#[test]
fn dma_response_all_channels_are_exact_and_typed() {
    let paths = rows("mcu_dma_response_all_paths.csv");
    assert_eq!(paths.len(), 26);
    assert_eq!(rows("mcu_dma_response_all_pip_cfg.csv").len(), 26);
    let signals: BTreeSet<String> = paths.iter().map(|r| r["signal"].clone()).collect();
    let mut want = BTreeSet::new();
    let prims = synth("prims.v");
    for kind in ["CLR", "TC"] {
        for bit in 0..4 {
            want.insert(format!("ext_dma_DMAC{kind}[{bit}]"));
            assert!(prims.contains(&format!("module MCU_DMA_{kind}{bit}")));
        }
    }
    assert_eq!(signals, want);
}

/// From test_mcu_hrdata_lanes.py::test_hrdata_lane_table_is_complete_unique_and_collision_free
#[test]
fn hrdata_lane_table_is_complete_unique_and_collision_free() {
    let table = rows("mcu_hrdata_lanes.csv");
    let logical: Vec<i64> = table.iter().map(|r| int(&r["logical_bit"])).collect();
    assert_eq!(logical, (0..32).collect::<Vec<_>>());
    let bels: HashSet<i64> = table.iter().map(|r| int(&r["bel_bit"])).collect();
    assert_eq!(bels.len(), 32);
    assert!(![20, 21, 22].iter().any(|b| bels.contains(b)));
    let sinks: Vec<String> = table.iter().map(|r| r["sink_res"].clone()).collect();
    let want: Vec<String> = (2..34).map(|k| format!("SinkMUXPseudo{k:02}")).collect();
    assert_eq!(sinks, want);
    assert!(table.iter().all(|r| r["selectors"].split(';').count() == 2));
}

/// From test_mcu_hrdata_lanes.py::test_hrdata_lane_endpoints_exist_in_the_physical_wire_table
#[test]
fn hrdata_lane_endpoints_exist_in_the_wire_table() {
    let wires_table = Table::read(&chipdb().join("wires.csv")).unwrap();
    let wires: HashSet<(i64, i64, String)> = wires_table
        .rows()
        .map(|r| (int(r.s("x")), int(r.s("y")), r.s("resource").to_string()))
        .collect();
    for r in rows("mcu_hrdata_lanes.csv") {
        assert!(wires.contains(&(int(&r["src_x"]), int(&r["src_y"]), r["src_res"].clone())));
        assert!(wires.contains(&(int(&r["edge_x"]), int(&r["edge_y"]), r["edge_res"].clone())));
        assert!(wires.contains(&(0, 5, r["sink_res"].clone())));
    }
}

/// From test_mcu_hrdata_lanes.py::test_all_hard_bus_lane_tables_are_complete
#[test]
fn all_hard_bus_lane_tables_are_complete() {
    let bits =
        |file: &str| -> Vec<i64> { rows(file).iter().map(|r| int(&r["logical_bit"])).collect() };
    assert_eq!(bits("mcu_hwdata_lanes.csv"), (0..32).collect::<Vec<_>>());
    assert_eq!(bits("mcu_haddr_lanes.csv"), (2..28).collect::<Vec<_>>());
    assert_eq!(
        bits("mcu_hrdata_addr_lanes.csv"),
        (0..32).collect::<Vec<_>>()
    );
    assert!(
        rows("mcu_hrdata_addr_lanes.csv")
            .iter()
            .all(|r| r["selectors"].split(';').count() == 2)
    );
}

fn sels(text: &str) -> Vec<i64> {
    text.split(';').filter(|s| !s.is_empty()).map(int).collect()
}

/// From test_mcu_hrdata_lanes.py::test_exact_ahb_corridor_fields_are_well_formed_and_nonconflicting
#[test]
fn exact_ahb_corridor_fields_are_well_formed_and_nonconflicting() {
    let mut tables = Vec::new();
    for (name, expected) in [
        ("mcu_ahb32_pip_cfg.csv", 111),
        ("mcu_ahb32_addr_pip_cfg.csv", 65),
    ] {
        let table = rows(name);
        assert_eq!(table.len(), expected, "{name}");
        for r in &table {
            let clear = sels(&r["clear_selectors"]);
            let selected = sels(&r["set_selectors"]);
            if r["cell_table"] == "fabric" {
                assert!(clear.len() == 10 || clear.len() == 12, "{r:?}");
                assert_eq!(selected.len(), 2);
                assert!(selected.iter().all(|s| clear.contains(s)));
            } else {
                assert_eq!(r["cell_table"], "mcu");
                assert_eq!(clear, [0]);
                assert!(selected.is_empty() || selected == [0]);
            }
        }
        tables.extend(table);
    }
    let mut observed: HashMap<(String, String), Vec<String>> = HashMap::new();
    for r in tables {
        let key = (r["src_wire"].clone(), r["dst_wire"].clone());
        let value: Vec<String> = [
            "cell_table",
            "cfg_group",
            "clear_selectors",
            "set_selectors",
        ]
        .iter()
        .map(|k| r[*k].clone())
        .collect();
        if let Some(prev) = observed.get(&key) {
            assert_eq!(prev, &value, "{key:?}");
        }
        observed.insert(key, value);
    }
}

/// From test_mcu_slave_ahb_hrdata.py (test_hrdata*_are_exact_typed*, test_all_32_hrdata_lanes_*,
/// test_simultaneous_full_width_hrdata_artifacts_are_promoted, table half)
#[test]
fn slave_ahb_hrdata_groups_are_exact_and_cover_every_lane() {
    for (group, n) in [
        ("1_4", 10),
        ("5_8", 12),
        ("9_12", 12),
        ("13_16", 12),
        ("17_20", 8),
    ] {
        assert_eq!(
            rows(&format!("mcu_slave_ahb_hrdata{group}_paths.csv")).len(),
            n
        );
        assert_eq!(
            rows(&format!("mcu_slave_ahb_hrdata{group}_pip_cfg.csv")).len(),
            n
        );
    }
    let mut recovered: BTreeSet<i64> = BTreeSet::from([0]);
    for group in [
        "1_4", "5_8", "9_12", "13_16", "17_20", "21_24", "25_28", "29_31",
    ] {
        for r in rows(&format!("mcu_slave_ahb_hrdata{group}_paths.csv")) {
            let bit = r["signal"].split('[').nth(1).unwrap().trim_end_matches(']');
            recovered.insert(int(bit));
        }
    }
    assert_eq!(recovered, (0..32).collect());
    let prims = synth("prims.v");
    for lane in 1..32 {
        assert!(prims.contains(&format!("module MCU_SLAVE_AHB_HRDATA{lane}")));
    }
    assert_eq!(
        rows("mcu_slave_ahb_hrdata_grouped_full_paths.csv").len(),
        102
    );
    assert_eq!(
        rows("mcu_slave_ahb_hrdata_grouped_full_pip_cfg.csv").len(),
        102
    );
}

/// From test_mcu_slave_ahb_response.py::test_first_fabric_master_response_slice_is_exact_and_typed (table half)
#[test]
fn first_fabric_master_response_slice_is_exact() {
    let path = rows("mcu_slave_ahb_response_paths.csv");
    let cfg = rows("mcu_slave_ahb_response_pip_cfg.csv");
    assert_eq!(path.len(), 6);
    assert_eq!(cfg.len(), 6);
    let step = |s: &str, col: &str| -> BTreeSet<String> {
        path.iter()
            .filter(|r| r["step"] == s)
            .map(|r| r[col].clone())
            .collect()
    };
    assert_eq!(
        step("0", "src_wire"),
        strings(&["X13Y9_BufMUX14", "X13Y9_BufMUX15", "X13Y9_BufMUX16"])
    );
    assert_eq!(
        step("1", "dst_wire"),
        strings(&["X14Y9_IMUX01", "X14Y9_IMUX02", "X14Y9_IMUX03"])
    );
    let prims = synth("prims.v");
    for name in ["HREADYOUT", "HRESP", "HRDATA0"] {
        assert!(prims.contains(&format!("module MCU_SLAVE_AHB_{name}")));
    }
}

/// From test_mcu_stop.py::test_stop_observation_route_is_exact_and_typed (table half)
#[test]
fn stop_observation_route_is_exact() {
    let paths = rows("mcu_stop_path.csv");
    assert_eq!(paths.len(), 6);
    assert_eq!(paths[0]["src_wire"], "X13Y5_BufMUX06");
    assert_eq!(paths.last().unwrap()["dst_wire"], "X0Y5_SinkMUXPseudo143");
    assert_eq!(rows("mcu_stop_pip_cfg.csv").len(), 5);
    assert!(synth("prims.v").contains("module MCU_STOP"));
}

// ---------------------------------------------------------------------------
// boundary-mux selectors
// ---------------------------------------------------------------------------

/// `witnessed_codewords()`: source RMUX index -> codewords over every exit-pair table.
fn witnessed_codewords() -> BTreeMap<i64, BTreeSet<Vec<i64>>> {
    let edge = Regex::new(r"^BBMUX[A-Z]+0*[0-9]+$").unwrap();
    let source = Regex::new(r"^RMUX0*([0-9]+)$").unwrap();
    let mut seen: BTreeMap<i64, BTreeSet<Vec<i64>>> = BTreeMap::new();
    for file in weird_agrv2k::routing::EXIT_PAIR_FILES {
        if !chipdb().join(file).exists() {
            continue;
        }
        for r in rows(file) {
            let Some(c) = source.captures(&r["src_res"]) else {
                continue;
            };
            if !edge.is_match(&r["edge_res"]) {
                continue;
            }
            seen.entry(int(&c[1]))
                .or_default()
                .insert(sels(&r["selectors"]));
        }
    }
    seen
}

/// From test_boundary_mux_selectors.py::test_the_selector_codeword_is_a_function_of_the_source_rmux_index
#[test]
fn boundary_codeword_is_a_function_of_the_source_rmux_index() {
    let seen = witnessed_codewords();
    assert!(seen.len() >= 24);
    let contradictions: Vec<_> = seen.iter().filter(|(_, c)| c.len() > 1).collect();
    assert!(contradictions.is_empty(), "{contradictions:?}");
    for codewords in seen.values() {
        let codeword = codewords.iter().next().unwrap();
        assert_eq!(codeword.len(), 2);
        assert!((0..4).contains(&codeword[0]));
        assert!((4..8).contains(&codeword[1]));
    }
}

/// From test_boundary_mux_selectors.py::test_every_fallback_entry_agrees_with_the_chipdb_witnesses
#[test]
fn every_boundary_fallback_entry_agrees_with_the_chipdb_witnesses() {
    let seen = witnessed_codewords();
    let mut wrong = Vec::new();
    for (name, table) in [
        ("BBMUXS_PAIR", &weird_agrv2k::routing::BBMUXS_PAIR[..]),
        ("BBMUXE_PAIR", &weird_agrv2k::routing::BBMUXE_PAIR[..]),
    ] {
        for &(index, (a, b)) in table {
            if let Some(witness) = seen.get(&index) {
                let witness = witness.iter().next().unwrap();
                if *witness != [a, b] {
                    wrong.push((name, index, (a, b), witness.clone()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

fn pair_map(table: &[(i64, (i64, i64))]) -> BTreeMap<i64, (i64, i64)> {
    table.iter().copied().collect()
}

/// From test_boundary_mux_selectors.py::test_the_south_and_east_boundaries_are_the_same_bank_offset_by_24
/// and test_routing_tiers.py::test_the_south_bank_is_complete_and_injective
#[test]
fn south_and_east_boundaries_are_the_same_bank_offset_by_24() {
    let south = pair_map(&weird_agrv2k::routing::BBMUXS_PAIR);
    let east = pair_map(&weird_agrv2k::routing::BBMUXE_PAIR);
    assert_eq!(south.len(), 12);
    assert_eq!(south.values().collect::<HashSet<_>>().len(), 12);
    assert_eq!(south[&75], (2, 4));
    assert_eq!(south[&85], (2, 5));
    for (index, codeword) in &south {
        assert_eq!(east.get(&((index + 24) % 96)), Some(codeword), "{index}");
    }
}

/// From test_boundary_mux_selectors.py::test_bbmuxe_pair_is_exactly_the_shipped_feeder_harvest
#[test]
fn bbmuxe_pair_is_exactly_the_shipped_feeder_harvest() {
    let table = rows("bbmuxe_fanin.csv");
    assert_eq!(table.len(), 14);
    let re = Regex::new(r"^RMUX0*([0-9]+)$").unwrap();
    let mut harvested = BTreeMap::new();
    for r in &table {
        assert_eq!(int(&r["n_variants"]), 1, "{r:?}");
        assert!(int(&r["n_obs"]) >= 1);
        let index = int(&re.captures(&r["feeder_res"]).unwrap()[1]);
        harvested.insert(index, (int(&r["lo"]), int(&r["hi"])));
    }
    assert_eq!(pair_map(&weird_agrv2k::routing::BBMUXE_PAIR), harvested);
}

/// From test_boundary_mux_selectors.py::test_the_unwitnessed_bbmuxs_residue_is_pinned_and_does_not_grow
#[test]
fn unwitnessed_bbmuxs_residue_is_pinned() {
    let seen = witnessed_codewords();
    let residue: BTreeSet<i64> = weird_agrv2k::routing::BBMUXS_PAIR
        .iter()
        .map(|(i, _)| *i)
        .filter(|i| !seen.contains_key(i))
        .collect();
    assert_eq!(
        residue,
        BTreeSet::from([2, 9, 19, 25, 32, 39, 55, 62, 75, 85, 92])
    );
}

// ---------------------------------------------------------------------------
// rank-1 *_pip_cfg tables write their own destination's field
// ---------------------------------------------------------------------------

const NPI: [(&str, i64, i64); 2] = [("RMUX", 6, 10), ("IMUX", 4, 12)];
const NPI_ALL: [(&str, i64); 6] = [
    ("RMUX", 6),
    ("IMUX", 4),
    ("BBMUXE", 1),
    ("BBMUXS", 1),
    ("BBMUXW", 1),
    ("InputMUX", 1),
];

struct Rank1Row {
    table: String,
    dst_wire: String,
    x: i64,
    y: i64,
    family: String,
    index: i64,
    cfg: String,
    selectors: Vec<i64>,
    cell_table: String,
}

fn rank1_sels(text: &str) -> Vec<i64> {
    text.split(';')
        .filter(|s| {
            let t = s.trim().trim_start_matches('-');
            !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
        })
        .map(|s| s.trim().parse().unwrap())
        .collect()
}

/// Every rank-1 table's rows whose `dst_wire` parses (`_rank1_tables()` + `WIRE.match`).
fn rank1_rows() -> (usize, Vec<Rank1Row>) {
    let wire = Regex::new(r"^X(\d+)Y(\d+)_([A-Za-z]+?)(\d+)$").unwrap();
    let mut names: Vec<String> = std::fs::read_dir(chipdb())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".csv"))
        .collect();
    names.sort();
    let mut tables = 0;
    let mut out = Vec::new();
    for name in names {
        let text = std::fs::read_to_string(chipdb().join(&name)).unwrap();
        let header = text.lines().next().unwrap_or("");
        if !(header.contains("set_selectors") && header.contains("dst_wire")) {
            continue;
        }
        tables += 1;
        for r in table_rows(&Table::parse(&text)) {
            let dst = r.get("dst_wire").cloned().unwrap_or_default();
            let Some(c) = wire.captures(&dst) else {
                continue;
            };
            let mut selectors = rank1_sels(r.get("set_selectors").map_or("", |s| s));
            selectors.extend(rank1_sels(r.get("clear_selectors").map_or("", |s| s)));
            let cell_table = match r.get("cell_table").map(String::as_str) {
                None | Some("") => "fabric".to_string(),
                Some(t) => t.to_string(),
            };
            out.push(Rank1Row {
                table: name.clone(),
                x: int(&c[1]),
                y: int(&c[2]),
                family: c[3].to_string(),
                index: int(&c[4]),
                dst_wire: dst.clone(),
                cfg: r.get("cfg_group").cloned().unwrap_or_default(),
                selectors,
                cell_table,
            });
        }
    }
    (tables, out)
}

fn cells(name: &str, selcol: &str) -> HashSet<(i64, i64, String, i64)> {
    let table = Table::read(&chipdb().join(name)).unwrap();
    table
        .rows()
        .filter(|r| r.get(selcol).is_some_and(|s| !s.trim().is_empty()))
        .map(|r| {
            (
                int(r.s("x")),
                int(r.s("y")),
                r.s("mux").to_string(),
                int(r.s(selcol)),
            )
        })
        .collect()
}

/// `_family`: the letter prefix of a mux / config-group name ending in digits.
fn cfg_family(name: &str) -> Option<String> {
    let core = name.strip_prefix("CFG_").unwrap_or(name);
    Regex::new(r"^([A-Za-z]+?)\d+$")
        .unwrap()
        .captures(core)
        .map(|c| c[1].to_string())
}

fn cfg_index(name: &str) -> Option<i64> {
    let core = name.strip_prefix("CFG_").unwrap_or(name);
    Regex::new(r"^[A-Za-z]+?(\d+)$")
        .unwrap()
        .captures(core)
        .map(|c| int(&c[1]))
}

/// From test_rank1_pip_cfg_wrongnode_consistency.py (all four layers)
#[test]
fn rank1_pip_cfg_rows_write_their_own_destination_field() {
    let (tables, all) = rank1_rows();
    assert!(tables >= 55, "only {tables} rank-1 tables");
    let fabric = cells("pips_full.csv", "sel");
    let maps: HashMap<&str, HashSet<(i64, i64, String, i64)>> = HashMap::from([
        ("fabric", fabric.clone()),
        ("bram", cells("bram_cell.csv", "sel")),
        ("mcu", cells("pips_mcuedge.csv", "sel_index")),
    ]);

    // 1. block check (standard-fabric RMUX/IMUX)
    let (mut checked, mut violations) = (0, Vec::new());
    for r in &all {
        if r.cfg.is_empty() && r.selectors.is_empty() {
            continue;
        }
        let Some(&(_, npi, bs)) = NPI.iter().find(|n| n.0 == r.family) else {
            continue;
        };
        if r.x == 0 || r.x == 22 || r.cell_table != "fabric" {
            continue;
        }
        checked += 1;
        let own = format!("CFG_{}{}", r.family, r.index / npi);
        let lo = (r.index % npi) * bs;
        if r.cfg != own {
            violations.push(format!(
                "{}: {} cfg {} != {own}",
                r.table, r.dst_wire, r.cfg
            ));
        } else if r.selectors.iter().any(|s| !(lo..lo + bs).contains(s)) {
            violations.push(format!(
                "{}: {} selectors outside block",
                r.table, r.dst_wire
            ));
        } else if r
            .selectors
            .iter()
            .any(|s| !fabric.contains(&(r.x, r.y, r.cfg.clone(), *s)))
        {
            violations.push(format!(
                "{}: {} selector without a cell",
                r.table, r.dst_wire
            ));
        }
    }
    assert!(checked >= 1000, "block-checked only {checked}");
    assert!(violations.is_empty(), "{violations:#?}");

    // 2. family match
    let cross: Vec<String> = all
        .iter()
        .filter(|r| !r.cfg.is_empty())
        .filter(|r| cfg_family(&r.cfg).is_some_and(|f| f != r.family))
        .map(|r| format!("{}: {} cfg={}", r.table, r.dst_wire, r.cfg))
        .collect();
    assert!(cross.is_empty(), "{cross:#?}");

    // 3. every selector has a cell
    let (mut checked, mut missing) = (0, Vec::new());
    for r in all.iter().filter(|r| !r.cfg.is_empty()) {
        let Some(cells) = maps.get(r.cell_table.as_str()) else {
            continue;
        };
        for s in &r.selectors {
            checked += 1;
            if !cells.contains(&(r.x, r.y, r.cfg.clone(), *s)) {
                missing.push(format!(
                    "{} [{}]: {} {} {s}",
                    r.table, r.cell_table, r.dst_wire, r.cfg
                ));
            }
        }
    }
    assert!(checked >= 1000, "cell-checked only {checked}");
    assert!(missing.is_empty(), "{missing:#?}");

    // 4. config-group index matches the destination index
    let (mut checked, mut wrong) = (0, Vec::new());
    for r in all.iter().filter(|r| !r.cfg.is_empty()) {
        let Some(&(_, npi)) = NPI_ALL.iter().find(|n| n.0 == r.family) else {
            continue;
        };
        if r.x == 0 || r.x == 22 {
            continue;
        }
        let Some(ci) = cfg_index(&r.cfg) else {
            continue;
        };
        checked += 1;
        if ci != r.index / npi {
            wrong.push(format!("{}: {} cfg={}", r.table, r.dst_wire, r.cfg));
        }
    }
    assert!(checked >= 1000, "index-checked only {checked}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// ---------------------------------------------------------------------------
// wire timing tables
// ---------------------------------------------------------------------------

fn json(name: &str) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(chipdb().join(name)).unwrap()).unwrap()
}

/// From test_wire_timing.py::test_checked_table_and_emitted_device_use_vendor_worst_delays (table half)
/// and test_measured_table_matches_the_fitted_evidence_and_beats_worst_case (table half)
#[test]
fn wire_timing_tables_hold_the_vendor_worst_and_measured_delays() {
    let worst = json("wire_timing_worst.json");
    assert_eq!(worst["inputs"].as_array().unwrap().len(), 7);
    assert_eq!(worst["source_max_ns"]["RMUX"], 1.175);
    assert_eq!(worst["fallback_max_ns"], 2.978);
    assert!(
        worst["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["sha256"].as_str().unwrap().len() == 64)
    );
    let measured = json("wire_timing_measured.json");
    assert_eq!(measured["schema"], 1);
    assert_eq!(measured["units"], "nanoseconds");
    assert_eq!(
        measured["families_ns"],
        serde_json::json!({"RMUX": 0.336, "ClkMUX": 0.133, "BufMUX": 0.534})
    );
}

/// From test_wire_timing.py::test_certified_exact_table_is_hash_pinned_normalized_and_narrow (manifest half)
#[test]
fn exact_wire_timing_manifest_records_its_certification_and_coverage() {
    let manifest = json("wire_timing_exact_safe_manifest.json");
    let cert = &manifest["certification"];
    assert_eq!(cert["direct_pattern_records"], 1152);
    assert_eq!(cert["direct_pattern_unique_pairs"], 576);
    assert_eq!(cert["public_matched_pairs"], 542);
    assert_eq!(cert["public_strict_release_concrete_route_pips"], 9375);
    assert_eq!(cert["under_conservative"], false);
    assert_eq!(
        cert["unmatched_annotated_pairs"].as_array().unwrap().len(),
        34
    );
    assert_eq!(manifest["excluded"]["four_node_records"], 896);
    assert!(
        manifest["excluded"]["reason"]
            .as_str()
            .unwrap()
            .contains("no proven per-pip decomposition")
    );
    let coverage = &manifest["strict_l48_release_coverage"];
    assert_eq!(coverage["source_families"], 20);
    assert_eq!(coverage["total_pips"], 242901);
    assert_eq!(coverage["ordinary_route_pips"], 235915);
    assert_eq!(coverage["exact_bound_route_pips"], 9375);
    assert_eq!(coverage["conservative_fallback_route_pips"], 226540);
    assert_eq!(coverage["non_route_pips_unchanged"], 6986);
    let families = coverage["families"].as_array().unwrap();
    assert_eq!(families.len(), 20);
    for f in families {
        let n = |k: &str| f[k].as_i64().unwrap();
        assert_eq!(
            n("exact_bound_route_pips") + n("conservative_fallback_route_pips"),
            n("ordinary_route_pips")
        );
        assert_eq!(
            n("ordinary_route_pips") + n("non_route_pips_unchanged"),
            n("total_strict_release_pips")
        );
    }
}
