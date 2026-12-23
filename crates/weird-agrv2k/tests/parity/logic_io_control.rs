//! Behaviour carried over from the reference engine's tile shared-control tests: `test_control_encode.py`,
//! `test_mixed_local_clock_emission.py`, `test_shared_control_graph.py` and
//! `test_shared_control_modes.py`.

use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use weird_agrv2k::canvas::Canvas;
use weird_agrv2k::cells::CellMap;
use weird_agrv2k::csv::Table;
use weird_agrv2k::data::Data;
use weird_agrv2k::emit::Arch;
use weird_agrv2k::emit::meta::bare_arch;
use weird_agrv2k::emit::shared_control_graph::add_architecture;
use weird_agrv2k::logic::control_encode as ce;
use weird_agrv2k::logic::core_logic::{self, CoreLogicInputs};
use weird_agrv2k::logic::shared_control::validate_module_shared_controls;
use weird_agrv2k::logic::shared_control_graph::{
    self as scg, SharedControlState, logic_tiles, ordinary_slice_sites_from_module,
    slice_lines_from_module, writable_bits,
};
use weird_agrv2k::options::Options;

const SHARED: &str = "AGRV2K_SHARED_CONTROL_GRAPH";
const ASYNC: &str = "AGRV2K_SHARED_CONTROL_ASYNC_CLEAR";
const DUAL: &str = "AGRV2K_DUAL_NATIVE_CONTROL";
const MIXED: &str = "AGRV2K_MIXED_NATIVE_CONTROL";
const TILE_CONTROL_BEL: &str = "AGRV2K_TILE_CONTROL";

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/data"))
}

fn data() -> Data {
    Data::new(root(), None)
}

fn table(path: &Path) -> Table {
    Table::read(path).unwrap()
}

fn err<T>(result: anyhow::Result<T>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(e) => format!("{e:#}"),
    }
}

fn assignment(x: i64, y: i64, family: &str, line: i64, source: &str) -> (usize, u8) {
    ce::assignment_bit(x, y, family, line, source).unwrap()
}

// ---------------------------------------------------------------------------
// control_encode
// ---------------------------------------------------------------------------

/// From test_control_encode.py::test_bit_base_stays_in_bits_so_odd_x_is_not_misaligned
#[test]
fn bit_base_x_stride_is_36_bits() {
    let even = ce::tile_bit_base(14, 8);
    let odd = ce::tile_bit_base(15, 8);
    assert_eq!(even - odd, 36);
    assert_ne!(odd % 8, even % 8);
}

/// From test_control_encode.py::test_odd_and_even_x_tiles_both_produce_a_live_bit
#[test]
fn odd_and_even_x_tiles_both_produce_a_live_bit() {
    for x in [14, 15, 16] {
        let (byte, mask) = assignment(x, 8, "clock_enable", 1, "ctrl_a");
        assert!(byte > 0);
        assert_eq!(mask.count_ones(), 1);
    }
}

/// From test_control_encode.py::test_family_and_line_select_the_documented_row
#[test]
fn family_and_line_select_the_documented_row() {
    let ck = assignment(14, 8, "clock_enable", 1, "ctrl_a");
    let sy = assignment(14, 8, "sync", 1, "ctrl_a");
    assert_eq!(sy.0 - ck.0, 116);
    let lo = assignment(14, 8, "clock_enable", 0, "ctrl_a");
    assert_eq!(lo.0 - ck.0, 3 * 116);
}

/// From test_control_encode.py::test_source_positions_are_adjacent_descending_bits
#[test]
fn source_positions_are_adjacent_descending_bits() {
    let index = |(byte, mask): (usize, u8)| byte * 8 + mask.leading_zeros() as usize;
    let a = index(assignment(14, 8, "clock_enable", 1, "ctrl_a"));
    let b = index(assignment(14, 8, "clock_enable", 1, "ctrl_b"));
    let c = index(assignment(14, 8, "clock_enable", 1, "constant"));
    assert_eq!(b, a + 1);
    assert_eq!(c, b + 1);
}

/// From test_control_encode.py::test_the_line_budget_is_structural_and_a_third_line_cannot_be_named
#[test]
fn only_lines_zero_and_one_exist() {
    for family in ["clock_enable", "sync", "async_clear"] {
        for line in [0, 1] {
            assert!(ce::assignment_bit(14, 8, family, line, "ctrl_a").is_ok());
        }
    }
    assert!(err(ce::assignment_bit(14, 8, "sync", 2, "ctrl_a")).contains("has no line"));
}

/// From test_control_encode.py::test_unknown_family_line_or_source_is_refused
#[test]
fn unknown_family_line_or_source_is_refused() {
    assert!(ce::assignment_bit(1, 1, "nope", 1, "ctrl_a").is_err());
    assert!(ce::assignment_bit(1, 1, "sync", 7, "ctrl_a").is_err());
    assert!(ce::assignment_bit(1, 1, "sync", 1, "nope").is_err());
}

fn source_table() -> HashMap<(i64, String), (i64, i64)> {
    ce::source_table(&data()).unwrap()
}

/// From test_control_encode.py::test_source_table_is_tile_invariant_and_two_hot
#[test]
fn source_table_is_two_hot_per_instance() {
    let table = source_table();
    assert_eq!(table.len(), 96);
    let instances: HashSet<i64> = table.keys().map(|k| k.0).collect();
    assert_eq!(instances, HashSet::from([0, 1, 2, 3]));
    for ((instance, _), (lo, hi)) in &table {
        let window = instance * 12..(instance + 1) * 12;
        assert!(window.contains(lo) && window.contains(hi));
        assert_ne!(lo, hi);
    }
}

/// From test_control_encode.py::test_every_instance_offers_the_same_offset_pairs
#[test]
fn every_instance_offers_the_same_offset_pairs() {
    let mut offsets: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
    for ((instance, _), (lo, hi)) in source_table() {
        offsets
            .entry(instance)
            .or_default()
            .push((lo - instance * 12, hi - instance * 12));
    }
    let sets: Vec<Vec<(i64, i64)>> = offsets
        .into_values()
        .map(|mut v| {
            v.sort();
            v.dedup();
            v
        })
        .collect();
    assert!(sets.iter().all(|s| s == &sets[0]));
    assert_eq!(sets[0].len(), 24);
}

/// From test_control_encode.py::test_a_known_source_resolves_to_its_recorded_pair
#[test]
fn known_ctrlmux_source_resolves_to_its_recorded_pair() {
    assert_eq!(
        ce::ctrlmux_source_sels(&source_table(), 0, "OMUX01").unwrap(),
        (0, 8)
    );
}

/// From test_control_encode.py::test_an_unrecorded_source_is_refused_rather_than_invented
#[test]
fn unrecorded_ctrlmux_source_is_refused() {
    assert!(
        err(ce::ctrlmux_source_sels(&source_table(), 0, "RMUX999")).contains("no recorded CtrlMUX")
    );
}

/// `CFG_NAME<i>` -> `(W row, B column)` from the decoded tile template.
fn template_positions() -> HashMap<String, (i64, i64)> {
    let text =
        std::fs::read_to_string(root().join("chipdb/logictile_config_template.csv")).unwrap();
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let columns: Vec<i64> = header
        .iter()
        .filter(|c| c.starts_with('B'))
        .map(|c| c[1..].parse().unwrap())
        .collect();
    let mut positions = HashMap::new();
    for line in lines {
        let row: Vec<&str> = line.split(',').collect();
        if !row[0].starts_with('W') {
            continue;
        }
        let w: i64 = row[0][1..].parse().unwrap();
        for (index, column) in columns.iter().enumerate() {
            let name = row.get(1 + index).copied().unwrap_or("");
            if !name.is_empty() && name != "XXXX" {
                positions.insert(name.to_string(), (w, *column));
            }
        }
    }
    positions
}

fn exact_slice_bits() -> Vec<(i64, i64, String, usize, u8)> {
    let t = table(&root().join("chipdb/slice_cfg.csv"));
    t.rows()
        .map(|r| {
            (
                r.s("x").parse().unwrap(),
                r.s("y").parse().unwrap(),
                r.s("feature").to_string(),
                r.s("byte").parse().unwrap(),
                r.s("mask").parse().unwrap(),
            )
        })
        .collect()
}

/// From test_control_encode.py::test_bit_position_reproduces_every_exact_per_slice_bit_that_ships
#[test]
fn bit_position_reproduces_every_shipped_slice_bit() {
    let positions = template_positions();
    let mut checked = 0;
    for (x, y, feature, byte, mask) in exact_slice_bits() {
        let (w, b) = positions[&feature.replace('[', "<").replace(']', ">")];
        assert_eq!(
            ce::bit_position(x, y, w, b).unwrap(),
            (byte, mask),
            "X{x}Y{y} {feature}"
        );
        checked += 1;
    }
    assert_eq!(checked, 8448);
}

/// From test_control_encode.py::test_tiles_left_of_the_bram_column_are_shifted_eighteen_bytes
#[test]
fn tiles_left_of_the_bram_column_are_shifted_eighteen_bytes() {
    let (w, b) = template_positions()["CFG_LUTCMUX<1>"];
    let left: Vec<_> = exact_slice_bits()
        .into_iter()
        .filter(|r| r.2 == "CFG_LUTCMUX[1]" && r.0 < 13)
        .collect();
    assert!(!left.is_empty());
    for (x, y, _, byte, mask) in left {
        assert_eq!(ce::bit_position(x, y, w, b).unwrap(), (byte, mask));
        let naive = 779736 - y * 63104 - x * 36 + w * 928 - (b - 31);
        assert_eq!(byte as i64 - naive / 8, 18);
    }
}

/// From test_control_encode.py::test_slice_line_selector_matches_the_template_for_every_slice_and_tile
#[test]
fn slice_line_selector_matches_the_template_for_every_slice_and_tile() {
    let positions = template_positions();
    let mut tiles: Vec<(i64, i64)> = logic_tiles(&data()).unwrap().into_iter().collect();
    tiles.sort();
    let mut checked = 0;
    for (family, prefix, offset) in [
        ("clock_enable", "CFG_CLKMUX", 1),
        ("sync", "CFG_ASYNCMUX", 0),
    ] {
        for z in 0..16 {
            let (w, b) = positions[&format!("{prefix}<{z}>")];
            let zblock = if z < 8 { z } else { z + 1 };
            assert_eq!(b, 32);
            assert_eq!(w, 4 * zblock + offset);
            for &(x, y) in &tiles {
                assert_eq!(
                    ce::slice_line_bit(x, y, z, family).unwrap(),
                    ce::bit_position(x, y, w, b).unwrap()
                );
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 132 * 16 * 2);
}

/// From test_control_encode.py::test_slice_line_bit_refuses_a_slice_outside_the_tile
#[test]
fn slice_line_bit_refuses_a_slice_outside_the_tile() {
    for z in [-1, 16, 99] {
        assert!(err(ce::slice_line_bit(14, 8, z, "clock_enable")).contains("outside 0..15"));
    }
}

/// From test_control_encode.py::test_sync_line_selection_is_flagged_undetermined
#[test]
fn sync_line_selection_is_flagged_undetermined() {
    assert_eq!(ce::slice_line_confidence("clock_enable"), "exact");
    assert_eq!(ce::slice_line_confidence("sync"), "undetermined");
}

/// From test_control_encode.py::test_async_clear_shares_syncs_rows_but_not_its_columns
#[test]
fn async_clear_shares_sync_rows_but_not_its_columns() {
    let a = assignment(19, 12, "async_clear", 1, "ctrl_a");
    let s = assignment(19, 12, "sync", 1, "ctrl_a");
    assert_eq!(a.0, s.0);
    assert_ne!(a.1, s.1);
}

/// From test_control_encode.py::test_async_clear_ctrl_a_line_one_matches_the_board_witnessed_bit
#[test]
fn async_clear_ctrl_a_line_one_matches_the_board_witnessed_bit() {
    assert_eq!(assignment(19, 12, "async_clear", 1, "ctrl_a"), (6553, 0x02));
}

/// From test_control_encode.py::test_async_clear_only_claims_one_source_and_stays_refused_elsewhere
#[test]
fn async_clear_refuses_unwitnessed_sources() {
    for source in ["ctrl_b", "constant"] {
        assert!(
            err(ce::assignment_bit(19, 12, "async_clear", 1, source)).contains("unknown source")
        );
    }
}

/// From test_control_encode.py::test_async_clear_line_zero_is_structurally_valid_but_unclaimed
#[test]
fn async_clear_line_zero_resolves_to_a_different_bit() {
    assert_ne!(
        assignment(19, 12, "async_clear", 0, "ctrl_a"),
        assignment(19, 12, "async_clear", 1, "ctrl_a")
    );
}

/// From test_control_encode.py::test_async_clear_bit_position_formula_matches_the_2026_09_03_override_sweep
#[test]
fn async_clear_bit_position_matches_the_override_sweep() {
    for (row, expected) in [(33, 22352), (34, 22468)] {
        for column in 27..=30 {
            assert_eq!(ce::bit_position(14, 10, row, column).unwrap().0, expected);
        }
    }
}

// ---------------------------------------------------------------------------
// shared_control_graph: architecture
// ---------------------------------------------------------------------------

type EdgeRow = HashMap<String, String>;

fn edges(name: &str) -> Vec<EdgeRow> {
    let t = table(&root().join("engine").join(name));
    t.rows()
        .map(|r| {
            t.header
                .iter()
                .map(|h| (h.clone(), r.s(h).to_string()))
                .collect()
        })
        .collect()
}

fn wire(row: &EdgeRow, end: &str) -> String {
    format!(
        "X{}Y{}_{}",
        row[&format!("{end}_x")],
        row[&format!("{end}_y")],
        row[&format!("{end}_res")]
    )
}

fn all_wires() -> HashSet<String> {
    let mut wires = HashSet::new();
    for row in edges("tile_control_edges.csv") {
        wires.insert(wire(&row, "src"));
        wires.insert(wire(&row, "dst"));
    }
    wires
}

fn all_control_wires() -> HashSet<String> {
    let mut wires = HashSet::new();
    for (x, y) in logic_tiles(&data()).unwrap() {
        for line in 0..2 {
            wires.insert(format!("X{x}Y{y}_TileClkEnMUX{line:02}"));
        }
    }
    wires
}

fn arch(vars: &[(&str, &str)], wires: HashSet<String>) -> Arch {
    let mut options = Options::new();
    for (k, v) in vars {
        options.set(*k, *v);
    }
    let mut a = bare_arch(options, &root()).unwrap();
    a.wires = wires;
    a
}

fn async_wires() -> HashSet<String> {
    let mut wires = all_wires();
    wires.insert("X14Y8_TileAsyncMUX00".into());
    wires.insert("X14Y8_TileAsyncMUX01".into());
    wires
}

fn bel_names(a: &Arch) -> HashSet<String> {
    a.rec.bels.iter().map(|b| b.0.clone()).collect()
}

/// From test_shared_control_graph.py::test_adds_nothing_when_the_flag_is_unset
#[test]
fn graph_adds_nothing_when_the_flag_is_unset() {
    let mut a = arch(
        &[],
        all_control_wires().into_iter().chain(all_wires()).collect(),
    );
    assert_eq!(add_architecture(&mut a).unwrap(), 0);
    assert!(a.rec.pips.is_empty());
    assert!(a.rec.bels.is_empty());
}

/// From test_shared_control_graph.py::test_adds_every_edge_when_enabled_and_all_wires_exist
#[test]
fn graph_adds_every_edge_when_enabled() {
    let mut a = arch(&[(SHARED, "1")], all_wires());
    let added = add_architecture(&mut a).unwrap();
    assert_eq!(added, edges("tile_control_edges.csv").len());
    assert_eq!(a.rec.pips.len(), added);
    assert_eq!(a.control.pips, added);
}

/// From test_shared_control_graph.py::test_an_edge_naming_an_absent_wire_is_skipped_not_invented
#[test]
fn graph_skips_an_edge_naming_an_absent_wire() {
    let rows = edges("tile_control_edges.csv");
    let keep = wire(&rows[0], "src");
    let mut wires = all_wires();
    wires.remove(&keep);
    let mut a = arch(&[(SHARED, "1")], wires);
    let added = add_architecture(&mut a).unwrap();
    assert!(added < rows.len());
    assert!(a.rec.pips.iter().all(|p| p.src != keep && p.dst != keep));
}

/// From test_shared_control_graph.py::test_every_pip_terminates_on_a_control_line,
/// test_no_pip_leaves_a_control_line, test_pips_are_located_at_their_destination_tile
#[test]
fn graph_pips_end_on_control_lines_at_their_destination_tile() {
    let sinks = ["TileClkEnMUX", "TileSyncMUX", "TileAsyncMUX"];
    let mut a = arch(&[(SHARED, "1")], all_wires());
    add_architecture(&mut a).unwrap();
    assert!(!a.rec.pips.is_empty());
    for p in &a.rec.pips {
        let dst = p.dst.split_once('_').unwrap().1;
        let src = p.src.split_once('_').unwrap().1;
        assert!(
            dst.starts_with("CtrlMUX") || sinks.iter().any(|s| dst.starts_with(s)),
            "{}",
            p.dst
        );
        assert!(!sinks.iter().any(|s| src.starts_with(s)), "{}", p.src);
        let (x, y, _) = p.loc.unwrap();
        assert!(p.dst.starts_with(&format!("X{x}Y{y}_")), "{}", p.name);
    }
}

/// From test_shared_control_graph.py::test_every_edge_row_carries_a_real_codeword,
/// test_codewords_name_only_the_decoded_families,
/// test_ctrlmux_sources_are_two_hot_and_line_selectors_are_one_hot
#[test]
fn edge_rows_carry_decoded_codewords() {
    let families = ["CFG_CTRLMUX", "CFG_TILECLKENMUX", "CFG_TILESYNCMUX"];
    for row in edges("tile_control_edges.csv") {
        let cfg = &row["cfg"];
        assert!(cfg.starts_with("CFG_"), "{cfg}");
        assert_eq!(row["tier"], "observed");
        assert!(families.contains(&cfg.split('[').next().unwrap()), "{cfg}");
        let sels = cfg
            .split_once('[')
            .map(|(_, s)| s.trim_end_matches(']').split(',').count())
            .unwrap_or(0);
        let want = if cfg.starts_with("CFG_CTRLMUX") { 2 } else { 1 };
        assert_eq!(sels, want, "{cfg}");
    }
}

/// From test_shared_control_graph.py::test_each_logic_tile_gets_two_clock_enable_sink_bels,
/// test_every_sink_bel_has_its_input_on_the_tile_line
#[test]
fn each_logic_tile_gets_two_clock_enable_sink_bels() {
    let mut a = arch(&[(SHARED, "1")], all_control_wires());
    add_architecture(&mut a).unwrap();
    let bels: Vec<_> = a
        .rec
        .bels
        .iter()
        .filter(|b| b.1 == TILE_CONTROL_BEL)
        .collect();
    assert_eq!(bels.len(), 132 * 2);
    assert_eq!(a.control.bels, bels.len());
    assert_eq!(
        bels.iter().map(|b| b.4).collect::<HashSet<_>>(),
        HashSet::from([16, 17])
    );
    assert_eq!(bel_names(&a).len(), bels.len());
    assert_eq!(a.rec.belpins.len(), 132 * 2);
    for (bel, pin, wire, _) in &a.rec.belpins {
        assert_eq!(pin, "I");
        let (tile, line) = bel.split_once("_CLKEN").unwrap();
        let line: i64 = line.parse().unwrap();
        assert_eq!(wire, &format!("{tile}_TileClkEnMUX{line:02}"));
    }
}

/// From test_shared_control_graph.py::test_no_sink_bel_is_added_for_sync
#[test]
fn no_sink_bel_is_added_for_sync() {
    let mut wires = all_control_wires();
    wires.insert("X14Y8_TileSyncMUX00".into());
    wires.insert("X14Y8_TileSyncMUX01".into());
    let mut a = arch(&[(SHARED, "1")], wires);
    add_architecture(&mut a).unwrap();
    assert!(!a.rec.belpins.iter().any(|p| p.2.contains("Sync")));
}

/// From test_shared_control_graph.py::test_a_tile_whose_line_wire_is_absent_gets_no_bel
#[test]
fn tile_whose_line_wire_is_absent_gets_no_bel() {
    let mut wires = all_control_wires();
    wires.remove("X14Y8_TileClkEnMUX01");
    let mut a = arch(&[(SHARED, "1")], wires);
    add_architecture(&mut a).unwrap();
    let names = bel_names(&a);
    assert!(!names.contains("X14Y8_CLKEN1"));
    assert!(names.contains("X14Y8_CLKEN0"));
}

/// From test_shared_control_graph.py::test_async_edge_table_is_the_one_evidenced_topology,
/// test_async_clear_line_zero_has_no_graph_offer_even_though_the_formula_resolves
#[test]
fn async_edge_table_is_the_one_evidenced_topology() {
    let rows = edges("async_control_edges.csv");
    assert_eq!(rows.len(), 132);
    for row in &rows {
        assert_eq!(row["src_res"], "CtrlMUX00");
        assert_eq!(row["dst_res"], "TileAsyncMUX01");
        assert_eq!(row["cfg"], "CFG_TILEASYNCMUX[1]");
        assert_eq!(row["tier"], "formula");
    }
    let tiles: HashSet<(i64, i64)> = rows
        .iter()
        .map(|r| (r["src_x"].parse().unwrap(), r["src_y"].parse().unwrap()))
        .collect();
    assert_eq!(tiles, logic_tiles(&data()).unwrap());
}

/// From test_shared_control_graph.py::test_async_edges_are_not_added_by_the_base_flag_alone,
/// test_clock_enable_works_standalone_without_the_async_clear_flag
#[test]
fn async_edges_are_not_added_by_the_base_flag_alone() {
    let mut a = arch(&[(SHARED, "1")], async_wires());
    add_architecture(&mut a).unwrap();
    assert!(!a.rec.pips.iter().any(|p| p.name.contains("TileAsyncMUX")));
    assert!(!a.rec.bels.iter().any(|b| b.0.contains("ASYNCCLR")));
}

/// From test_shared_control_graph.py::test_async_edges_and_sink_bel_appear_once_both_flags_are_set
#[test]
fn async_edges_and_sink_bel_appear_once_both_flags_are_set() {
    let mut a = arch(&[(SHARED, "1"), (ASYNC, "1")], async_wires());
    add_architecture(&mut a).unwrap();
    let pips: Vec<_> = a
        .rec
        .pips
        .iter()
        .filter(|p| p.src.ends_with("_CtrlMUX00") && p.dst.ends_with("_TileAsyncMUX01"))
        .collect();
    assert_eq!(pips.len(), 1);
    assert_eq!(pips[0].name, "X14Y8_CtrlMUX00.X14Y8_TileAsyncMUX01");
    let bels: Vec<_> = a
        .rec
        .bels
        .iter()
        .filter(|b| b.0 == "X14Y8_ASYNCCLR1")
        .collect();
    assert_eq!(bels.len(), 1);
    assert_eq!(bels[0].1, TILE_CONTROL_BEL);
    assert_eq!(bels[0].4, 18);
    let pin = a
        .rec
        .belpins
        .iter()
        .find(|p| p.0 == "X14Y8_ASYNCCLR1" && p.1 == "I")
        .unwrap();
    assert_eq!(pin.2, "X14Y8_TileAsyncMUX01");
    assert!(!bel_names(&a).contains("X14Y8_ASYNCCLR0"));
}

fn async_whitelist() -> HashSet<(String, String, String, String, String, String)> {
    edges("async_feeder_wl.csv")
        .into_iter()
        .map(|r| {
            (
                r["src_x"].clone(),
                r["src_y"].clone(),
                r["src_res"].clone(),
                r["dst_x"].clone(),
                r["dst_y"].clone(),
                r["dst_res"].clone(),
            )
        })
        .collect()
}

/// From test_shared_control_graph.py::test_async_clear_works_standalone_without_the_base_clock_enable_flag,
/// test_async_architecture_admits_only_whitelisted_feeders
#[test]
fn async_clear_standalone_admits_only_whitelisted_feeders() {
    let mut a = arch(&[(ASYNC, "1")], async_wires());
    let added = add_architecture(&mut a).unwrap();
    let whitelist = async_whitelist();
    let ctrlmux: Vec<_> = a
        .rec
        .pips
        .iter()
        .filter(|p| p.dst.contains("_CtrlMUX0"))
        .collect();
    assert!(!ctrlmux.is_empty() && ctrlmux.len() <= whitelist.len());
    assert!(ctrlmux.len() < 811);
    assert!(
        !a.rec
            .pips
            .iter()
            .any(|p| p.name == "X19Y12_RMUX94.X19Y12_CtrlMUX00")
    );
    assert_eq!(added, ctrlmux.len() + 1);
    assert!(bel_names(&a).contains("X14Y8_ASYNCCLR1"));
    assert!(
        !a.rec
            .bels
            .iter()
            .any(|b| b.0.ends_with("_CLKEN0") || b.0.ends_with("_CLKEN1"))
    );
    assert!(
        !a.rec.pips.iter().any(|p| p.dst.ends_with("_TileClkEnMUX00")
            || p.dst.ends_with("_TileClkEnMUX01")
            || p.dst.contains("_TileSyncMUX0"))
    );
    let split = |w: &str| {
        let (tile, res) = w.split_once('_').unwrap();
        let (x, y) = tile[1..].split_once('Y').unwrap();
        (x.to_string(), y.to_string(), res.to_string())
    };
    for p in a.rec.pips.iter().filter(|p| p.dst.ends_with("_CtrlMUX00")) {
        let (sx, sy, sres) = split(&p.src);
        let (dx, dy, dres) = split(&p.dst);
        assert!(
            whitelist.contains(&(sx, sy, sres, dx, dy, dres)),
            "unwhitelisted feeder {}",
            p.name
        );
    }
}

/// From test_shared_control_graph.py::test_async_feeder_whitelist_excludes_the_board_falsified_entry
#[test]
fn async_feeder_whitelist_excludes_the_board_falsified_entry() {
    let wl = async_whitelist();
    let key = |res: &str| {
        (
            "19".to_string(),
            "12".to_string(),
            res.to_string(),
            "19".to_string(),
            "12".to_string(),
            "CtrlMUX00".to_string(),
        )
    };
    assert!(!wl.contains(&key("RMUX94")));
    assert!(wl.contains(&key("RMUX10")));
    assert!(wl.len() >= 100);
}

// ---------------------------------------------------------------------------
// shared_control_graph: prepare / emit
// ---------------------------------------------------------------------------

fn prepare(pips: &[&str], cells: &CellMap) -> anyhow::Result<SharedControlState> {
    scg::prepare(
        pips.iter().copied(),
        cells,
        &data(),
        &HashMap::new(),
        &HashSet::new(),
    )
}

fn prepare_lines(
    pips: &[&str],
    lines: &HashMap<(i64, i64, i64), i64>,
    ordinary: &HashSet<(i64, i64, i64)>,
) -> anyhow::Result<SharedControlState> {
    scg::prepare(
        pips.iter().copied(),
        &CellMap::default(),
        &data(),
        lines,
        ordinary,
    )
}

fn prepare_err(pips: &[&str]) -> String {
    err(prepare(pips, &CellMap::default()))
}

fn harvested(name: &str) -> Vec<(EdgeRow, String)> {
    edges(name)
        .into_iter()
        .map(|r| {
            let pip = format!("{}.{}", wire(&r, "src"), wire(&r, "dst"));
            (r, pip)
        })
        .collect()
}

/// From test_shared_control_graph.py::test_every_harvested_edge_either_resolves_or_refuses_by_name,
/// test_every_q32_control_edge_resolves
#[test]
fn every_harvested_edge_resolves_or_refuses_by_name() {
    let d = data();
    let cells = CellMap::load(&d).unwrap();
    let none = HashMap::new();
    let no_ordinary = HashSet::new();
    let (mut resolved, mut refused_bram) = (0, 0);
    for (row, pip) in harvested("tile_control_edges.csv") {
        match scg::prepare([pip.as_str()], &cells, &d, &none, &no_ordinary) {
            Ok(state) => {
                assert!(!state.sets.is_empty(), "{pip}");
                resolved += 1;
            }
            Err(e) => {
                assert!(e.to_string().contains("not a LogicTile"), "{e}");
                assert_eq!(row["dst_tile"], "BramTILE");
                refused_bram += 1;
            }
        }
    }
    assert_eq!(resolved, 1068);
    assert_eq!(refused_bram, 6);
    let q32 = harvested("q32_control_edges.csv");
    assert_eq!(q32.len(), 12241);
    for (row, pip) in q32 {
        assert_eq!(row["dst_tile"], "LogicTILE");
        let state = scg::prepare([pip.as_str()], &cells, &d, &none, &no_ordinary).unwrap();
        assert!(!state.sets.is_empty(), "{pip}");
    }
}

/// From test_shared_control_graph.py::test_every_q32_control_edge_resolves (device-gated table)
#[test]
fn q32_control_edges_are_added_only_for_the_q32_device() {
    let mut wires = all_wires();
    for row in edges("q32_control_edges.csv") {
        wires.insert(wire(&row, "src"));
        wires.insert(wire(&row, "dst"));
    }
    let mut l48 = arch(&[(SHARED, "1")], wires.clone());
    let mut q32 = arch(&[(SHARED, "1"), ("AGRV2K_DEVICE", "AGRV2KQ32")], wires);
    let l48_added = add_architecture(&mut l48).unwrap();
    let q32_added = add_architecture(&mut q32).unwrap();
    assert_eq!(l48_added, 1074);
    let mut unique: HashSet<String> = HashSet::new();
    for (_, pip) in harvested("tile_control_edges.csv")
        .into_iter()
        .chain(harvested("q32_control_edges.csv"))
    {
        unique.insert(pip);
    }
    assert_eq!(q32_added, unique.len());
    assert!(q32_added > l48_added);
}

/// From test_shared_control_graph.py::test_logic_tiles_are_the_hundred_and_thirty_two
#[test]
fn logic_tiles_are_the_hundred_and_thirty_two() {
    let tiles = logic_tiles(&data()).unwrap();
    assert_eq!(tiles.len(), 132);
    assert!(!tiles.iter().any(|t| t.0 == 13));
}

/// From test_shared_control_graph.py prepare refusals (bram tile, wrong instance, non-CtrlMUX
/// driver, non-control destination, unparseable wire, double drive, missing selector bit)
#[test]
fn prepare_refuses_malformed_control_edges_by_name() {
    let cases: [(&[&str], &str); 8] = [
        (&["X13Y2_CtrlMUX02.X13Y2_TileClkEnMUX00"], "not a LogicTile"),
        (&["X14Y8_CtrlMUX00.X14Y8_TileClkEnMUX00"], "drives line"),
        (&["X14Y8_RMUX89.X14Y8_TileClkEnMUX01"], "takes only"),
        (&["X14Y8_RMUX89.X14Y8_IMUX04"], "not a control destination"),
        (&["GCLK0.X14Y8_TileClkEnMUX01"], "unparseable"),
        (
            &[
                "X14Y8_CtrlMUX02.X14Y8_TileClkEnMUX00",
                "X14Y8_CtrlMUX03.X14Y8_TileClkEnMUX00",
            ],
            "driven twice",
        ),
        (&["X14Y8_OMUX01.X14Y8_CtrlMUX00"], "no CFG_CTRLMUX bit"),
        (&["X19Y12_CtrlMUX02.X19Y12_TileAsyncMUX01"], "drives line"),
    ];
    for (pips, reason) in cases {
        let message = prepare_err(pips);
        assert!(message.contains(reason), "{pips:?}: {message}");
    }
}

/// From test_shared_control_graph.py::test_only_slices_taking_line_one_get_a_LINE_selector_bit,
/// test_native_enable_clears_the_erroneous_bypass_setting
#[test]
fn only_line_one_slices_get_a_line_selector_and_bypass_is_cleared() {
    let site = (14, 8, 3);
    let none = HashSet::new();
    let on = prepare_lines(&[], &HashMap::from([(site, 1)]), &none).unwrap();
    let off = prepare_lines(&[], &HashMap::from([(site, 0)]), &none).unwrap();
    let line_bit = ce::slice_line_bit(14, 8, 3, "clock_enable").unwrap();
    let bypass = ce::slice_bypass_bit(14, 8, 3).unwrap();
    assert_eq!(on.sets, vec![line_bit]);
    assert!(off.sets.is_empty());
    assert_eq!(on.clears, vec![bypass]);
    assert_eq!(off.clears, vec![bypass]);

    let (byte, mask) = bypass;
    let mut canvas = Canvas::new(vec![0; 8], vec![255; byte + 1]);
    let writer = canvas
        .ownership
        .bind("shared_control", writable_bits(&off), &[])
        .unwrap();
    scg::emit_bitstream(&mut canvas, &writer, &off).unwrap();
    assert_eq!(canvas.image[byte], !mask);
}

/// From test_shared_control_graph.py::test_a_slice_asking_for_a_line_that_does_not_exist_is_refused
#[test]
fn slice_asking_for_a_missing_line_is_refused() {
    let message = err(prepare_lines(
        &[],
        &HashMap::from([((14, 8, 3), 2)]),
        &HashSet::new(),
    ));
    assert!(message.contains("asks for line"), "{message}");
}

fn emit(state: &SharedControlState, len: usize) -> (usize, Vec<u8>) {
    let mut canvas = Canvas::new(vec![0; 8], vec![0; len]);
    let bits: Vec<_> = writable_bits(state)
        .into_iter()
        .filter(|b| b.0 < len)
        .collect();
    let writer = canvas.ownership.bind("shared_control", bits, &[]).unwrap();
    let count = scg::emit_bitstream(&mut canvas, &writer, state).unwrap();
    (count, canvas.image)
}

/// From test_shared_control_graph.py::test_emit_writes_the_prepared_bits_and_nothing_else,
/// test_emit_skips_a_bit_past_the_end_of_the_image, test_emit_with_no_prepared_state_writes_nothing
#[test]
fn emit_writes_exactly_the_prepared_bits() {
    let state = prepare(
        &["X14Y8_CtrlMUX02.X14Y8_TileClkEnMUX00"],
        &CellMap::default(),
    )
    .unwrap();
    assert_eq!(state.sets.len(), 1);
    let (byte, mask) = state.sets[0];
    let (count, image) = emit(&state, byte + 1);
    assert_eq!(count, 1);
    assert_eq!(image[byte], mask);
    assert_eq!(image.iter().map(|b| *b as u32).sum::<u32>(), mask as u32);
    assert_eq!(emit(&state, 4).0, 0);
    assert_eq!(emit(&SharedControlState::default(), 16), (0, vec![0; 16]));
}

/// From test_shared_control_graph.py::test_prepare_resolves_one_async_clear_edge_to_the_board_witnessed_bit
#[test]
fn prepare_resolves_the_board_witnessed_async_clear_edge() {
    let (lo, hi) = ce::ctrlmux_source_sels(&source_table(), 0, "RMUX10").unwrap();
    let mut cells = CellMap::default();
    cells
        .cells
        .insert((19, 12, "CFG_CTRLMUX0".into(), lo as i32), (1, 1));
    cells
        .cells
        .insert((19, 12, "CFG_CTRLMUX0".into(), hi as i32), (1, 2));
    let state = prepare(
        &[
            "X19Y12_RMUX10.X19Y12_CtrlMUX00",
            "X19Y12_CtrlMUX00.X19Y12_TileAsyncMUX01",
        ],
        &cells,
    )
    .unwrap();
    assert_eq!(state.routes, 1);
    assert_eq!(state.sources, 1);
    assert!(
        state
            .sets
            .contains(&assignment(19, 12, "async_clear", 1, "ctrl_a"))
    );
    assert!(state.slice_lines.is_empty());
}

// ---------------------------------------------------------------------------
// shared_control_graph: slice lines from the module
// ---------------------------------------------------------------------------

fn options(vars: &[(&str, &str)]) -> Options {
    let mut o = Options::new();
    for (k, v) in vars {
        o.set(*k, *v);
    }
    o
}

fn control_cell(bel: &str, net: &str) -> Value {
    json!({"type": TILE_CONTROL_BEL,
           "attributes": {"NEXTPNR_BEL": bel, "AGRV2K_CLOCK_ENABLE_NET": net}})
}

fn ff_slice(bel: &str, net: Option<&str>) -> Value {
    let mut attributes = json!({"NEXTPNR_BEL": bel});
    if let Some(net) = net {
        attributes["AGRV2K_CLOCK_ENABLE_NET"] = json!(net);
    }
    json!({"type": "GENERIC_SLICE", "parameters": {"FF_USED": "1"}, "attributes": attributes})
}

fn lines(module: &Value, vars: &[(&str, &str)]) -> anyhow::Result<HashMap<(i64, i64, i64), i64>> {
    slice_lines_from_module(module, &options(vars))
}

/// From test_shared_control_graph.py::test_experimental_enable_requires_separate_tiles_for_ordinary_registers
#[test]
fn ordinary_registers_need_a_separate_tile_from_native_enables() {
    let mut module = json!({"cells": {
        "control": control_cell("X14Y8_CLKEN0", "enable"),
        "active": ff_slice("X14Y8_SLICE3", Some("enable")),
        "ordinary": ff_slice("X14Y8_SLICE4", None),
    }});
    assert!(err(lines(&module, &[])).contains("mixed sequential control"));
    module["cells"]["ordinary"]["parameters"]["FF_USED"] = json!("0");
    assert_eq!(
        lines(&module, &[]).unwrap(),
        HashMap::from([((14, 8, 3), 0)])
    );
    module["cells"]["ordinary"]["parameters"]["FF_USED"] = json!("1");
    module["cells"]["ordinary"]["attributes"]["NEXTPNR_BEL"] = json!("X14Y9_SLICE4");
    assert_eq!(
        lines(&module, &[]).unwrap(),
        HashMap::from([((14, 8, 3), 0)])
    );
}

fn dual_native_module() -> Value {
    json!({"cells": {
        "root_a": control_cell("X14Y8_CLKEN0", "enable_a"),
        "root_b": control_cell("X14Y8_CLKEN1", "enable_b"),
        "a": ff_slice("X14Y8_SLICE3", Some("enable_a")),
        "b": ff_slice("X14Y8_SLICE7", Some("enable_b")),
    }})
}

/// From test_shared_control_graph.py::test_dual_native_line_one_is_strictly_opt_in
#[test]
fn dual_native_line_one_is_strictly_opt_in() {
    let module = dual_native_module();
    assert!(err(lines(&module, &[])).contains("DUAL_NATIVE_CONTROL=1"));
    assert!(err(lines(&module, &[(DUAL, "0")])).contains("DUAL_NATIVE_CONTROL=1"));
    assert_eq!(
        lines(&module, &[(DUAL, "1")]).unwrap(),
        HashMap::from([((14, 8, 3), 0), ((14, 8, 7), 1)])
    );
}

/// From test_shared_control_graph.py::test_dual_native_switch_rejects_non_boolean_values
#[test]
fn dual_native_switch_rejects_non_boolean_values() {
    for value in ["", "yes", "2", "-1"] {
        assert!(
            err(lines(&json!({"cells": {}}), &[(DUAL, value)])).contains("must be 0 or 1"),
            "{value:?}"
        );
    }
}

/// From test_shared_control_graph.py::test_dual_native_rejects_duplicate_line_and_enable_assignments
#[test]
fn dual_native_rejects_duplicate_line_and_enable_assignments() {
    let mut module = dual_native_module();
    module["cells"]["duplicate_line"] = control_cell("X14Y8_CLKEN1", "other");
    assert!(err(lines(&module, &[(DUAL, "1")])).contains("more than one native control root"));
    module["cells"]
        .as_object_mut()
        .unwrap()
        .remove("duplicate_line");
    module["cells"]["root_b"]["attributes"]["AGRV2K_CLOCK_ENABLE_NET"] = json!("enable_a");
    assert!(err(lines(&module, &[(DUAL, "1")])).contains("more than one control line"));
}

/// From test_shared_control_graph.py::test_dual_native_keeps_ordinary_ff_isolation
#[test]
fn dual_native_keeps_ordinary_ff_isolation() {
    let mut module = dual_native_module();
    module["cells"]["ordinary"] = ff_slice("X14Y8_SLICE9", None);
    assert!(err(lines(&module, &[(DUAL, "1")])).contains("mixed sequential control"));
}

/// From test_shared_control_graph.py::test_dual_native_emits_both_tile_lines_and_only_b_slices_select_line_one
#[test]
fn dual_native_emits_both_tile_lines() {
    let slice_lines = lines(&dual_native_module(), &[(DUAL, "1")]).unwrap();
    let state = prepare_lines(
        &[
            "X14Y8_CtrlMUX02.X14Y8_TileClkEnMUX00",
            "X14Y8_CtrlMUX00.X14Y8_TileClkEnMUX01",
        ],
        &slice_lines,
        &HashSet::new(),
    )
    .unwrap();
    assert!(
        state
            .sets
            .contains(&assignment(14, 8, "clock_enable", 0, "ctrl_a"))
    );
    assert!(
        state
            .sets
            .contains(&assignment(14, 8, "clock_enable", 1, "ctrl_a"))
    );
    assert!(
        state
            .sets
            .contains(&ce::slice_line_bit(14, 8, 7, "clock_enable").unwrap())
    );
    assert!(
        !state
            .sets
            .contains(&ce::slice_line_bit(14, 8, 3, "clock_enable").unwrap())
    );
    assert!(
        state
            .clears
            .contains(&ce::slice_bypass_bit(14, 8, 3).unwrap())
    );
    assert!(
        state
            .clears
            .contains(&ce::slice_bypass_bit(14, 8, 7).unwrap())
    );
}

/// From test_shared_control_graph.py::test_slice_lines_from_module_skips_async_control_cells
#[test]
fn slice_lines_skip_async_control_cells() {
    let module = json!({"cells": {"async_root": {
        "type": TILE_CONTROL_BEL,
        "attributes": {
            "NEXTPNR_BEL": "X14Y8_ASYNCCLR1",
            "AGRV2K_SHARED_CONTROL_MODE": "ASYNC_CLEAR_POS_ZERO",
            "AGRV2K_ASYNC_CLEAR_NET": "reset",
        },
    }}});
    assert!(lines(&module, &[]).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// test_mixed_local_clock_emission.py
// ---------------------------------------------------------------------------

fn mixed_module(line: i64) -> Value {
    json!({"cells": {
        "control": control_cell(&format!("X16Y10_CLKEN{line}"), "enable"),
        "native": ff_slice("X16Y10_SLICE0", Some("enable")),
        "ordinary": ff_slice("X16Y10_SLICE15", None),
    }})
}

/// From test_mixed_local_clock_emission.py::test_ordinary_register_uses_only_the_other_line
#[test]
fn mixed_ordinary_register_uses_only_the_other_line() {
    for line in [0, 1] {
        assert_eq!(
            lines(&mixed_module(line), &[(MIXED, "1"), (DUAL, "1")]).unwrap(),
            HashMap::from([((16, 10, 0), line), ((16, 10, 15), 1 - line)])
        );
    }
}

/// From test_mixed_local_clock_emission.py::test_mixed_requires_opt_in_and_idle_line
#[test]
fn mixed_requires_opt_in_and_an_idle_line() {
    assert!(err(lines(&mixed_module(0), &[])).contains("mixed sequential"));
    let mut module = mixed_module(0);
    module["cells"]["second"] = control_cell("X16Y10_CLKEN1", "other");
    assert!(
        err(lines(&module, &[(MIXED, "1"), (DUAL, "1")])).contains("one idle local clock line")
    );
}

/// From test_mixed_local_clock_emission.py::test_ordinary_bypass_mode_is_preserved
#[test]
fn mixed_ordinary_bypass_mode_is_preserved() {
    let module = mixed_module(0);
    let slice_lines = lines(&module, &[(MIXED, "1")]).unwrap();
    let ordinary = ordinary_slice_sites_from_module(&module).unwrap();
    let state = prepare_lines(&[], &slice_lines, &ordinary).unwrap();
    assert!(
        !state
            .clears
            .contains(&ce::slice_bypass_bit(16, 10, 15).unwrap())
    );
    assert!(
        state
            .clears
            .contains(&ce::slice_bypass_bit(16, 10, 0).unwrap())
    );
    assert!(
        state
            .sets
            .contains(&ce::slice_line_bit(16, 10, 15, "clock_enable").unwrap())
    );
}

/// From test_mixed_local_clock_emission.py::test_actual_routed_enable_on_idle_line_is_refused
#[test]
fn mixed_routed_enable_on_the_idle_line_is_refused() {
    let site = (16, 10, 15);
    let message = err(prepare_lines(
        &["X16Y10_CtrlMUX00.X16Y10_TileClkEnMUX01"],
        &HashMap::from([(site, 1)]),
        &HashSet::from([site]),
    ));
    assert!(message.contains("selects driven"), "{message}");
}

/// From test_mixed_local_clock_emission.py::test_mixed_option_is_strict
#[test]
fn mixed_option_is_strict() {
    for value in ["yes", "2", "-1"] {
        assert!(err(lines(&mixed_module(0), &[(MIXED, value)])).contains("must be 0 or 1"));
    }
}

// ---------------------------------------------------------------------------
// test_shared_control_modes.py
// ---------------------------------------------------------------------------

fn mode_slice(
    mode: Option<&str>,
    bound: bool,
    name: &str,
    extra_ports: &[&str],
    ff: bool,
) -> Value {
    let mut attributes = json!({
        "NEXTPNR_BEL": "X14Y8_SLICE0",
        "AGRV2K_REGISTER_INPUT_MODE": if ff { "LUT_FEEDTHROUGH_I0" } else { "NONE" },
    });
    if let Some(mode) = mode {
        attributes["AGRV2K_SHARED_CONTROL_MODE"] = json!(mode);
    }
    if mode == Some("ASYNC_CLEAR_POS_ZERO") && bound {
        attributes["AGRV2K_ASYNC_CLEAR_NET"] = json!("reset");
    }
    let mut connections = json!({
        "I": [3, "x", "x", "x"],
        "CLK": if ff { json!([2]) } else { json!([]) },
        "Q": if ff { json!([4]) } else { json!([]) },
        "F": [],
    });
    let mut netnames = json!({"clock": {"bits": [2]}, "data": {"bits": [3]}, "q": {"bits": [4]}});
    for port in extra_ports {
        connections[*port] = json!([6]);
        netnames[port.to_lowercase()] = json!({"bits": [6]});
    }
    let cell = json!({
        "type": "GENERIC_SLICE",
        "parameters": {
            "FF_USED": format!("{:032b}", ff as u32),
            "INIT": format!("{:016b}", if ff { 0xAAAAu32 } else { 0 }),
            "K": format!("{:032b}", 4),
        },
        "attributes": attributes,
        "connections": connections,
    });
    json!({"cells": {name: cell}, "netnames": netnames, "ports": {}})
}

/// From test_shared_control_modes.py::test_none_is_inert_and_legacy_compatible
#[test]
fn none_mode_is_inert_and_legacy_compatible() {
    for explicit in [Some("NONE"), None] {
        let reqs =
            validate_module_shared_controls(&mode_slice(explicit, false, "state", &[], true))
                .unwrap();
        let r = &reqs["state"];
        assert_eq!(r.mode, "NONE");
        assert_eq!(r.async_clear_net, None);
        assert_eq!(r.enable_net, None);
        assert_eq!(r.legacy_derived, explicit.is_none());
        assert!(!r.active(&Options::new()));
    }
}

/// From test_shared_control_modes.py::test_async_clear_requirement_carries_exact_semantics_and_bound_net,
/// test_async_clear_becomes_inactive_once_admitted
#[test]
fn async_clear_requirement_is_active_until_admitted() {
    let reqs = validate_module_shared_controls(&mode_slice(
        Some("ASYNC_CLEAR_POS_ZERO"),
        true,
        "state",
        &[],
        true,
    ))
    .unwrap();
    let r = &reqs["state"];
    assert_eq!(r.mode, "ASYNC_CLEAR_POS_ZERO");
    assert!(r.active(&Options::new()));
    assert_eq!(r.async_clear_net.as_deref(), Some("reset"));
    assert!(!r.legacy_derived);
    assert!(!r.active(&options(&[(ASYNC, "1")])));
}

/// From test_shared_control_modes.py::test_attr_port_and_active_shape_mismatch_fail_closed
#[test]
fn attr_port_and_active_shape_mismatches_fail_closed() {
    let a = Some("ASYNC_CLEAR_POS_ZERO");
    let cases = [
        (
            mode_slice(a, false, "state", &[], true),
            "requires a AGRV2K_ASYNC_CLEAR_NET",
        ),
        (
            mode_slice(Some("NONE"), false, "state", &["ARST"], true),
            "inactive attribute disagrees",
        ),
        (
            mode_slice(None, false, "state", &["ARST"], true),
            "inactive attribute disagrees",
        ),
        (mode_slice(a, true, "state", &[], false), "FF_USED=1"),
    ];
    for (module, reason) in cases {
        let message = err(validate_module_shared_controls(&module));
        assert!(message.contains(reason), "{message}");
    }
}

/// From test_shared_control_modes.py::test_unknown_or_unsupported_mode_tokens_fail_closed
#[test]
fn unknown_or_unsupported_mode_tokens_fail_closed() {
    for token in [
        "UNKNOWN",
        "MALFORMED",
        "FORGED",
        "ASYNC_SET_POS_ONE",
        "ASYNC_CLEAR_POS_ONE",
        "CLOCK_ENABLE",
        "SYNC_CLEAR",
        "SYNC_LOAD",
        "ASYNC_CLEAR_WITH_ENABLE",
    ] {
        let message = err(validate_module_shared_controls(&mode_slice(
            Some(token),
            false,
            "state",
            &[],
            true,
        )));
        assert!(message.contains("shared control"), "{token}: {message}");
    }
}

/// From test_shared_control_modes.py::test_unsupported_and_combined_control_ports_fail_closed
#[test]
fn bound_async_clear_with_any_control_port_fails_closed() {
    for port in [
        "R", "ARST", "ASET", "SET", "CE", "EN", "SRST", "SCLR", "SLOAD", "ALOAD",
    ] {
        let message = err(validate_module_shared_controls(&mode_slice(
            Some("ASYNC_CLEAR_POS_ZERO"),
            true,
            "state",
            &[port],
            true,
        )));
        assert!(
            message.contains("must carry no control port"),
            "{port}: {message}"
        );
    }
}

/// From test_shared_control_modes.py::test_strict_emitter_rejects_active_control_before_any_bit_claim
#[test]
fn strict_emitter_rejects_active_control_before_any_bit_claim() {
    let d = data();
    let re = regex::Regex::new("unsupported physically.*before any bit claim").unwrap();
    for name in ["state", "renamed_without_control_hint"] {
        let module = mode_slice(Some("ASYNC_CLEAR_POS_ZERO"), true, name, &[], true);
        let inputs = CoreLogicInputs {
            node_pinout: false,
            retained_replay: false,
            q32_endpoint_bels: None,
        };
        let message = err(core_logic::prepare(
            &module,
            &CellMap::default(),
            &Options::new(),
            &d,
            &inputs,
        ));
        assert!(re.is_match(&message), "{name}: {message}");
    }
}
