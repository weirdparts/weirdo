//! Behaviour carried over from the reference engine's bitgen-level tests: bit ownership, the LZW codec, the from-scratch
//! default frame, per-feature emission contracts, archival pack refusals, the pinned
//! constant-slave image, silicon-negative registries, native line-1 clocks and the VP-AGM-007
//! clock-reach witness.

use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use weird_agrv2k::bitgen;
use weird_agrv2k::canvas::Canvas;
use weird_agrv2k::cells::{Bit, CellMap};
use weird_agrv2k::clockbram::{bram, clocks};
use weird_agrv2k::data::Data;
use weird_agrv2k::io::{mcu_ahb, mcu_gpio, physical_io};
use weird_agrv2k::logic::{carry, control_encode, core_logic};
use weird_agrv2k::options::Options;
use weird_agrv2k::ownership::{Ownership, Writer};
use weird_agrv2k::routing::{self, RoutingSelectorTables, RoutingState};
use weird_agrv2k::validate::{selector_injectivity, silicon_negatives as negatives};
use weird_agrv2k::{lzw, pll, q32};

const RAW_LEN: usize = 99936;

fn data_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn data() -> Data {
    Data::new(data_root(), None)
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/parity/bitstream/bitgen")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("parity_bitstream_bitgen")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A chipdb that is the shipped one minus `missing` (symlinks, no copies).
fn chipdb_without(missing: &str) -> PathBuf {
    let stub = scratch(&format!("without-{missing}"));
    for entry in std::fs::read_dir(data_root().join("chipdb")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() == missing {
            continue;
        }
        std::os::unix::fs::symlink(entry.path(), stub.join(entry.file_name())).unwrap();
    }
    stub
}

fn data_without(missing: &str) -> Data {
    let stub = chipdb_without(missing);
    Data::new(data_root(), Some(stub.to_str().unwrap()))
}

fn options(vars: &[(&str, &str)]) -> Options {
    Options::from_vars(vars.iter().copied())
}

fn err<T>(result: anyhow::Result<T>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(error) => format!("{error:#}"),
    }
}

fn assert_err<T>(result: anyhow::Result<T>, needle: &str) {
    let message = err(result);
    assert!(
        message.contains(needle),
        "error {message:?} does not contain {needle:?}"
    );
}

fn sha256(bytes: &[u8]) -> String {
    weird_agrv2k::py::sha256_hex(bytes)
}

/// A canvas whose writer may touch every byte (for per-feature emission checks).
fn open_canvas(image: Vec<u8>) -> (Canvas, Writer) {
    let mut canvas = Canvas::new(q32::header(), image);
    let len = canvas.image.len();
    let writer = canvas.ownership.bind("test", [], &[(0, len)]).unwrap();
    (canvas, writer)
}

// ---------------------------------------------------------------- bit ownership

/// From test_bit_ownership.py::test_trace_covers_every_bit_and_uses_last_writer
#[test]
fn ownership_trace_covers_every_bit_with_its_last_writer() {
    let mut trace = Ownership::new(2);
    trace.touch(0, 0x03, "PIP").unwrap();
    trace.touch(0, 0x02, "LUT").unwrap();
    trace.touch_bytes(1, 2, "clock").unwrap();
    let (runs, counts) = trace.runs();
    let counts: BTreeMap<&str, usize> = counts.into_iter().collect();
    assert_eq!(counts.values().sum::<usize>(), 16);
    assert_eq!(
        counts,
        BTreeMap::from([("LUT", 1), ("PIP", 1), ("clock", 8), ("baseline", 6)])
    );
    assert_eq!(runs[0], (0, 1, "PIP"));
    assert_eq!(runs[1], (1, 2, "LUT"));
    assert_eq!(*runs.last().unwrap(), (8, 16, "clock"));
}

/// From test_bit_ownership.py::test_bound_feature_rejects_undeclared_and_cross_feature_writes
#[test]
fn bound_features_refuse_undeclared_and_cross_feature_writes() {
    let mut trace = Ownership::new(2);
    let routing = trace.bind("routing", [(0, 0x03)], &[]).unwrap();
    let clocks = trace.bind("clocks", [(0, 0x02), (1, 0xFF)], &[]).unwrap();
    trace.touch_feature(&routing, 0, 0x02, "PIP").unwrap();
    assert_err(trace.touch_feature(&routing, 0, 0x04, "PIP"), "undeclared");
    assert_err(trace.touch_feature(&clocks, 0, 0x02, "clock"), "collision");
    trace.touch_feature_bytes(&clocks, 1, 2, "clock").unwrap();

    let mut initialization = Ownership::new(1);
    let first = initialization.bind("first", [(0, 0x01)], &[]).unwrap();
    let second = initialization.bind("second", [(0, 0x01)], &[]).unwrap();
    initialization
        .touch_feature(&first.clearing(), 0, 0x01, "default")
        .unwrap();
    initialization
        .touch_feature(&second, 0, 0x01, "second")
        .unwrap();
    assert_err(
        initialization.touch_feature(&first.clearing(), 0, 0x02, "default"),
        "undeclared",
    );
}

// ---------------------------------------------------------------- LZW codec

fn blinky() -> Vec<u8> {
    std::fs::read(fixture("blinky.bin")).unwrap()
}

/// From test_codec.py::test_header_constant
#[test]
fn bin_header_is_device_id_and_max_index() {
    let header = q32::header();
    assert_eq!(header, [0x40, 0x20, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xFF]);
    assert_eq!(header.len(), 8);
}

/// From test_codec.py::test_fixture_is_expected_size and test_decode_yields_fixed_raw_length
#[test]
fn lzw_decodes_the_real_bin_to_the_fixed_raw_length() {
    let bin = blinky();
    assert_eq!(bin.len(), 2921);
    assert_eq!(lzw::decode(&bin[8..]).unwrap().len(), RAW_LEN);
}

/// From test_codec.py::test_byte_exact_round_trip and test_encode_then_decode_is_identity
#[test]
fn lzw_round_trips_the_real_bin_byte_exactly() {
    let bin = blinky();
    let raw = lzw::decode(&bin[8..]).unwrap();
    let mut rebuilt = q32::header();
    rebuilt.extend(lzw::encode(&raw));
    assert_eq!(rebuilt, bin);
    assert_eq!(lzw::decode(&rebuilt[8..]).unwrap(), raw);
}

/// From test_codec.py::test_decode_fails_closed_on_an_invalid_code
#[test]
fn lzw_decode_fails_closed_on_an_invalid_code() {
    // 9-bit codes, MSB first: literal 65 then 300 (absent from the dictionary and != 258).
    let bits = (65u32 << 9) | 300;
    let payload = [
        (bits >> 10) as u8,
        (bits >> 2) as u8,
        ((bits & 0x3) << 6) as u8,
    ];
    assert_err(lzw::decode(&payload), "bad code 300 (nxt=258)");
}

// ---------------------------------------------------------------- default frame

fn feature_map() -> &'static q32::FeatureMap {
    static MAP: OnceLock<q32::FeatureMap> = OnceLock::new();
    MAP.get_or_init(|| q32::load_feature_map(&data()).unwrap())
}

fn frame() -> &'static Vec<u8> {
    static FRAME: OnceLock<Vec<u8>> = OnceLock::new();
    FRAME.get_or_init(|| q32::build_frame(&data(), &Options::new(), feature_map()).unwrap())
}

/// From test_default_frame.py::test_build_is_a_deterministic_99936_byte_image
#[test]
fn default_frame_is_a_deterministic_99936_byte_image() {
    let first = frame();
    assert_eq!(first.len(), RAW_LEN);
    let again = q32::build_frame(&data(), &Options::new(), feature_map()).unwrap();
    assert_eq!(*first, again);
}

/// From test_default_frame.py::test_preamble_and_crc_are_regenerated_ours
#[test]
fn default_frame_preamble_is_idle_and_crc_is_freshly_computed() {
    let raw = frame();
    assert_eq!(raw[..pll::PREAMBLE_LENGTH], pll::idle_profile()[..]);
    let crc_offset = RAW_LEN - 4;
    let stored = u32::from_be_bytes(raw[crc_offset..].try_into().unwrap());
    let mut covered = q32::header();
    covered.extend_from_slice(&raw[..crc_offset]);
    assert_eq!(stored, pll::crc32_bzip2(&covered, 0x04C1_1DB7));
}

/// From test_default_frame.py::test_generator_reaches_full_byte_exact_body and
/// test_opt_in_swaps_in_from_scratch_base
#[test]
fn default_frame_matches_the_decoded_vendor_canvas_except_its_stale_crc() {
    let blob = std::fs::read(fixture("fabric_default.bin")).unwrap();
    let canvas = lzw::decode(&blob[8..]).unwrap();
    let raw = frame();
    let crc_offset = RAW_LEN - 4;
    let body = pll::PREAMBLE_LENGTH..crc_offset;
    assert_eq!(body.len(), 99768);
    assert_eq!(raw[body.clone()], canvas[body]);
    let differing: Vec<usize> = (0..RAW_LEN).filter(|&i| raw[i] != canvas[i]).collect();
    assert_eq!(differing, (crc_offset..RAW_LEN).collect::<Vec<_>>());
}

/// From test_default_frame.py::test_reserved_fill_is_bound_to_promoted_table
#[test]
fn reserved_fill_is_bound_to_the_promoted_logictile_template() {
    let (cells, families) = q32::frame::load_logictile_template(&data()).unwrap();
    assert_eq!(cells.len(), 2244);
    for family in ["CFG_RMUX", "CFG_IMUX", "CFG_SEAMMUX", "CFG_CTRLMUX"] {
        assert!(families.contains(family), "{family}");
    }
    let stub = scratch("logictile-stub");
    std::fs::write(
        stub.join("logictile_config_template.csv"),
        "netlist,B0\nW0,CFG_LUT[0]\n",
    )
    .unwrap();
    let stub_data = Data::new(data_root(), Some(stub.to_str().unwrap()));
    assert_err(
        q32::build_frame(&stub_data, &Options::new(), feature_map()),
        "does not decode reserved selector families",
    );
}

/// From test_default_frame.py::test_default_bitgen_base_image_is_from_scratch and
/// test_explicit_baseline_path_still_decodes_the_canvas
#[test]
fn bitgen_base_image_is_the_from_scratch_frame_unless_a_baseline_is_named() {
    let (header, image) = bitgen::base_image(&data(), &Options::new(), &mut None).unwrap();
    assert_eq!(header, q32::header());
    assert_eq!(image, *frame());

    let baseline = fixture("fabric_default.bin");
    let blob = std::fs::read(&baseline).unwrap();
    let with_path = options(&[("AGRV2K_BASELINE", baseline.to_str().unwrap())]);
    let (header, image) = bitgen::base_image(&data(), &with_path, &mut None).unwrap();
    assert_eq!(header, blob[..8]);
    assert_eq!(image, lzw::decode(&blob[8..]).unwrap());

    let forced = options(&[
        ("AGRV2K_BASELINE", baseline.to_str().unwrap()),
        ("AGRV2K_FROM_SCRATCH_BASE", "1"),
    ]);
    let (header, image) = bitgen::base_image(&data(), &forced, &mut None).unwrap();
    assert_eq!(header, q32::header());
    assert_eq!(image, *frame());
}

/// From test_default_frame.py::test_border_edge_fill_is_transform_and_template_bound
#[test]
fn border_edge_fill_is_transform_and_template_bound() {
    let data = data();
    let table = data.chipdb_table("border_edge_partial_cells.csv").unwrap();
    let rows: Vec<_> = table.rows().collect();
    assert_eq!(rows.len(), 423);
    let (cells, _) = q32::frame::load_logictile_template(&data).unwrap();
    let int = |text: &str| text.parse::<i64>().unwrap();
    let mut named = 0;
    for row in &rows {
        if row.req("resource").unwrap().is_empty() {
            let (word_row, bank_col) = (
                int(row.req("word_row").unwrap()),
                int(row.req("bank_col").unwrap()),
            );
            assert!(!cells.contains_key(&(word_row, bank_col)));
            assert_eq!(bank_col, 33);
            assert!(word_row == 9 || word_row == 57);
        } else {
            named += 1;
        }
    }
    assert_eq!(named, 408);
    assert_eq!(rows.len() - named, 15);

    let stub = scratch("border-edge-stub");
    std::fs::copy(
        data.chipdb_path("logictile_config_template.csv"),
        stub.join("logictile_config_template.csv"),
    )
    .unwrap();
    std::fs::write(
        stub.join("border_edge_partial_cells.csv"),
        "x,y,word_row,bank_col,bit,resource,raw_off,note\n\
         21,13,46,0,4,CFG_RMUX9[17],999,bogus offset\n",
    )
    .unwrap();
    let stub_data = Data::new(data_root(), Some(stub.to_str().unwrap()));
    assert_err(
        q32::build_frame(&stub_data, &Options::new(), feature_map()),
        "border/edge cell transform mismatch",
    );
}

// ---------------------------------------------------------------- feature emission contracts

/// From test_feature_protocol.py::test_mcu_ahb_feature_owns_exact_selector_loading
#[test]
fn mcu_ahb_exact_fields_and_routing_metadata_have_the_release_counts() {
    let data = data();
    assert_eq!(mcu_ahb::load_exact_pip_fields(&data).unwrap().len(), 277);
    let gpio = mcu_gpio::load_exact_pip_fields(&data).unwrap();
    let violations = selector_injectivity::audit(&data.chipdb).unwrap();
    let ambiguous = selector_injectivity::ambiguous_exact_pips(&data.chipdb, &violations).unwrap();
    let metadata =
        mcu_ahb::load_routing_metadata(&data, &Options::new(), &[&gpio], &ambiguous, None).unwrap();
    assert_eq!(metadata.exact_pips.len(), 907);
    assert_eq!(metadata.exit_pairs.len(), 168);
    let site = options(&[("AGRV2K_BRAM_SITE_READ_PATHS", "1")]);
    let site_metadata =
        mcu_ahb::load_routing_metadata(&data, &site, &[&gpio], &ambiguous, None).unwrap();
    assert_eq!(site_metadata.exact_pips.len(), 1299);
}

/// From test_feature_protocol.py::test_mcu_ahb_release_tables_fail_closed_when_missing
#[test]
fn mcu_ahb_release_tables_fail_closed_when_missing() {
    let empty = BTreeMap::new();
    let missing = mcu_ahb::EXACT_PIP_CFG_FILES[0];
    assert_err(
        mcu_ahb::load_exact_pip_fields(&data_without(missing)),
        &format!("requires chipdb/{missing}"),
    );
    for missing in [
        mcu_ahb::CORRIDOR_PIP_CFG_FILES[1],
        mcu_ahb::EXIT_PAIR_FILES[0],
    ] {
        assert_err(
            mcu_ahb::load_routing_metadata(
                &data_without(missing),
                &Options::new(),
                &[],
                &empty,
                None,
            ),
            &format!("requires chipdb/{missing}"),
        );
    }
}

/// From test_feature_protocol.py::test_disabled_bram_site_read_table_is_explicitly_optional
#[test]
fn bram_site_read_table_is_required_only_when_enabled() {
    let data = data_without("bram_site_read_pip_cfg.csv");
    let empty = BTreeMap::new();
    mcu_ahb::load_routing_metadata(&data, &Options::new(), &[], &empty, None).unwrap();
    assert_err(
        mcu_ahb::load_routing_metadata(
            &data,
            &options(&[("AGRV2K_BRAM_SITE_READ_PATHS", "1")]),
            &[],
            &empty,
            None,
        ),
        "requires chipdb/bram_site_read_pip_cfg.csv",
    );
}

/// From test_feature_protocol.py::test_bram_and_routing_features_load_their_shared_selector_cells
#[test]
fn bram_and_routing_load_their_shared_selector_cells() {
    let data = data();
    let mut cell_map = CellMap::load(&data).unwrap();
    let original = cell_map.cells.len();
    assert_eq!(
        bram::load_selector_cells(&data, &mut cell_map).unwrap(),
        8548
    );
    assert!(cell_map.cells.len() > original);
    assert!(!cell_map.groups.is_empty());
    assert_eq!(routing::load_mcu_cells(&data).unwrap().len(), 4440);
}

/// From test_feature_protocol.py::test_initialized_bram_porta_escape_modes_fail_closed
#[test]
fn initialized_bram_porta_escape_widths_fail_closed() {
    for width in ["00000", "01111"] {
        let module = json!({"cells": {
            "rom": {
                "type": "ALTA_BRAM9K",
                "attributes": {"NEXTPNR_BEL": "X13Y4_BRAM0"},
                "parameters": {"PORTA_WIDTH": width, "INIT_VAL": "10010110"},
                "connections": {"DataOutA": [17], "AddressA": [18]},
            },
            "sink": {
                "type": "GENERIC_SLICE", "parameters": {},
                "connections": {"I[0]": [17]},
            },
        }});
        assert_err(
            bram::prepare(&module, &data(), &Options::new()),
            "VP-AGM-006",
        );
    }
}

/// From test_feature_protocol.py::test_bram_transit_routing_loads_without_a_bram_cell
#[test]
fn bram_transit_routing_resolves_without_a_bram_cell() {
    let mut state = bram::prepare(&json!({"cells": {}}), &data(), &Options::new()).unwrap();
    assert!(state.cells.is_empty());
    let mut sets = Vec::new();
    let mut clears = Vec::new();
    let mapped = bram::resolve_route(
        &mut state,
        (14, 4, "RMUX", 20),
        (13, 4, "RMUX", 81),
        &CellMap::default(),
        &mut sets,
        Some(&mut clears),
        None,
    )
    .unwrap();
    assert_eq!(mapped, Some(true));
    assert_eq!(sets, [(73069, 64), (73185, 16)]);
}

/// From test_feature_protocol.py::test_bram_release_selector_cells_fail_closed
#[test]
fn bram_selector_cells_fail_closed_when_missing() {
    assert_err(
        bram::load_selector_cells(&data_without("bram_cell.csv"), &mut CellMap::default()),
        "bram requires chipdb/bram_cell.csv",
    );
}

/// From test_feature_protocol.py::test_carry_feature_owns_slice_selectors_and_emission
#[test]
fn carry_emits_qualified_seed_selectors_and_clears_unselected_inputs() {
    let data = data();
    let fields = carry::load_slice_config(&data).unwrap();
    let cell_map = CellMap::load(&data).unwrap();
    let module = json!({
        "ports": {},
        "cells": {
            "ordinary_vcc": {
                "type": "GENERIC_SLICE",
                "attributes": {"NEXTPNR_BEL": "X1Y1_SLICE0"},
                "parameters": {"K": "100", "FF_USED": "0", "INIT": "1111111111111111"},
                "port_directions": {"F": "output", "I": "input"},
                "connections": {"F": [20], "I": ["0", "0", "0", "0"]},
            },
            "seed": {
                "type": "GENERIC_SLICE",
                "attributes": {"NEXTPNR_BEL": "X20Y12_SLICE0"},
                "parameters": {"K": "100", "FF_USED": "0", "INIT": "0000000000000000"},
                "port_directions": {"COUT": "output", "I": "input"},
                "connections": {"COUT": [10], "I": ["0", "0", "0", "0"]},
            },
            "bit0": {
                "type": "GENERIC_SLICE",
                "attributes": {"NEXTPNR_BEL": "X20Y12_SLICE1"},
                "parameters": {
                    "K": "100", "FF_USED": "0", "INIT": "1001011011101000",
                    "BYPASSEN": "1",
                },
                "port_directions": {
                    "CIN": "input", "COUT": "output", "F": "output", "I": "input",
                },
                "connections": {
                    "CIN": [10], "COUT": [11], "F": [12],
                    "I": ["0", "0", "0", 20],
                },
            },
        },
        "netnames": {
            "ordinary_d_source": {"bits": [20]},
            "carry_link": {
                "bits": [10],
                "attributes": {
                    "ROUTING": "X20Y12_CARRYIN01;X20Y12_CARRYOUT00.X20Y12_CARRYIN01;1;X20Y12_CARRYOUT00;;1",
                },
            },
            "carry_tail": {"bits": [11]},
            "sum": {"bits": [12]},
        },
    });
    let state = carry::prepare(&module, &fields, &cell_map, &data, &Options::new()).unwrap();
    assert_eq!(state.clears.len(), 8);
    let field = |name: &str| fields[&(20, 12, name.to_string())];
    assert_eq!(
        state.sets,
        [
            field("CFG_LUTCMUX[1]"),
            field("CFG_LUTCMUX[3]"),
            field("CFG_BYPASSEN[1]"),
        ]
    );
    let len = state.clears.iter().map(|b| b.0).max().unwrap() + 1;
    let (mut canvas, writer) = open_canvas(vec![0xFF; len]);
    assert_eq!(
        carry::clear_bitstream(&mut canvas, &writer.clearing(), &state).unwrap(),
        8
    );
    assert_eq!(
        carry::emit_bitstream(&mut canvas, &writer, &state).unwrap(),
        3
    );
    let sets: HashSet<Bit> = state.sets.iter().copied().collect();
    for &(byte, mask) in state.clears.iter().filter(|b| !sets.contains(b)) {
        assert_eq!(canvas.image[byte] & mask, 0);
    }
    for &(byte, mask) in &state.sets {
        assert_eq!(canvas.image[byte] & mask, mask);
    }
}

/// From test_feature_protocol.py::test_carry_slice_selectors_fail_closed_when_missing
#[test]
fn carry_slice_selectors_fail_closed_when_missing() {
    assert_err(
        carry::load_slice_config(&data_without("slice_cfg.csv")),
        "carry requires chipdb/slice_cfg.csv",
    );
}

/// From test_feature_protocol.py::test_physical_io_feature_owns_pad_selectors_and_emission
#[test]
fn physical_io_owns_pad_selectors_and_emission() {
    let module = json!({"cells": {}, "netnames": {
        "left_pad": {"attributes": {"ROUTING": "X0Y4_RMUX30.X0Y4_IOMUX00"}}
    }});
    let mut state = physical_io::prepare(
        &data(),
        &module,
        &CellMap::default(),
        true,
        &Options::new(),
        None,
    )
    .unwrap();
    assert!(state.pips.contains("X0Y4_RMUX30.X0Y4_IOMUX00"));
    assert!(state.io_pad_hops.contains(&(0, 4, 0)));
    assert!(!state.sets.is_empty());
    assert!(!state.clears.is_empty());
    assert!(!state.padfeed_exact.is_empty());
    assert_eq!(
        state.pad_input_edge[&(20, 13, 2, 20, 12, 20)],
        ("CFG_RMUX3".to_string(), vec![23, 29], vec![(85, 1)], vec![])
    );
    assert_eq!(
        state.pad_input_edge[&(20, 13, 2, 20, 12, 15)],
        ("CFG_RMUX2".to_string(), vec![33, 39], vec![(85, 1)], vec![])
    );
    let last = state
        .sets
        .iter()
        .chain(&state.clears)
        .map(|b| b.0)
        .max()
        .unwrap();
    let (mut canvas, writer) = open_canvas(vec![0xFF; last + 1]);
    assert_eq!(
        physical_io::clear_bitstream(&mut canvas, &writer.clearing(), &state).unwrap(),
        state.clears.len()
    );
    assert_eq!(
        physical_io::emit_bitstream(&mut canvas, &writer, &state).unwrap(),
        state.sets.len()
    );
    for &(byte, mask) in &state.sets {
        assert_eq!(canvas.image[byte] & mask, mask);
    }

    state
        .pad_input_used
        .insert(((17, 13, 7, 17, 12, 61), vec![(1, 2)], vec![(2, 4)]));
    let (mut pad, writer) = open_canvas(vec![0xFF, 0x00, 0xFF]);
    assert_eq!(
        physical_io::emit_pad_inputs(&mut pad, &writer, &state).unwrap(),
        2
    );
    assert_ne!(pad.image[1] & 2, 0);
    assert_eq!(pad.image[2] & 4, 0);
}

/// From test_feature_protocol.py::test_physical_io_release_tables_fail_closed
#[test]
fn physical_io_pad_feed_table_fails_closed_when_missing() {
    assert_err(
        physical_io::prepare(
            &data_without("padfeed_L48_top.csv"),
            &json!({"cells": {}}),
            &CellMap::default(),
            false,
            &Options::new(),
            None,
        ),
        "physical_io requires chipdb/padfeed_L48_top.csv",
    );
}

/// From test_feature_protocol.py::test_physical_io_node_corridors_fail_closed
#[test]
fn physical_io_node_corridors_fail_closed_when_missing() {
    let missing = "pad_oe_L48_left_corridors.csv";
    assert_err(
        physical_io::load_exact_pip_fields(&data_without(missing)),
        &format!("node pinout requires chipdb/{missing}"),
    );
}

fn validated(
    tiles: &[(i32, i32)],
    leaves: &[&str],
    profile: &str,
    class: &str,
) -> clocks::ValidatedClock {
    clocks::ValidatedClock {
        owner_bit: Some(1),
        source_profile: Some(profile.into()),
        source_class: Some(class.into()),
        clocked_tiles: tiles.iter().copied().collect(),
        active_slice_leaves: leaves.iter().map(|s| s.to_string()).collect(),
        catalog_sha256: "0".repeat(64),
        topology_sha256: "0".repeat(64),
        ..Default::default()
    }
}

/// From test_feature_protocol.py::test_clock_feature_owns_distribution_and_global_emission
#[test]
fn clock_feature_emits_distribution_and_global_preamble() {
    let options = Options::new();
    let mut selectors = CellMap::default();
    selectors
        .cells
        .insert((10, 4, "CFG_SEAMMUX".into(), 5), (69603, 128));
    let tiles = BTreeSet::from([(10, 4)]);
    let state = clocks::prepare(
        &tiles,
        &[],
        &selectors,
        &data(),
        &options,
        &validated(&[(10, 4)], &["X10Y4_ClkMUX00"], "HSE_CLKIN", "HSE"),
        &[],
        &BTreeSet::new(),
        &BTreeSet::new(),
        false,
    )
    .unwrap();
    assert!(state.registered);
    assert!(state.sets.contains(&(69603, 128)));
    let mut canvas = Canvas::new(q32::header(), vec![0; RAW_LEN]);
    let writer = canvas
        .ownership
        .bind(
            "clocks",
            clocks::writable_bits(&state),
            &clocks::writable_byte_ranges(),
        )
        .unwrap();
    assert_eq!(
        clocks::emit_bitstream(&mut canvas, &writer, &state).unwrap(),
        state.sets.len()
    );
    assert_eq!(
        clocks::emit_global(&mut canvas, &writer, &state, &options).unwrap(),
        165
    );
    assert_ne!(canvas.image[71737] & 0x04, 0);
}

const VP_AGM_007_TILES: [(i32, i32); 5] = [(1, 1), (12, 4), (14, 5), (20, 1), (20, 12)];

/// From test_feature_protocol.py::test_clock_feature_refuses_exact_vp_agm_007_constellation_only
#[test]
fn clock_reach_refuses_only_the_exact_vp_agm_007_constellation() {
    let failing = options(&[("AGRV2K_SYSCLK", "100"), ("AGRV2K_HSE", "8")]);
    let mut superset: BTreeSet<_> = VP_AGM_007_TILES.into_iter().collect();
    superset.insert((14, 10));
    assert_err(
        clocks::refuse_silicon_negative_clock_reach(&superset, &failing),
        "VP-AGM-007",
    );
    let mut partial: BTreeSet<_> = VP_AGM_007_TILES.into_iter().collect();
    partial.remove(&(20, 12));
    clocks::refuse_silicon_negative_clock_reach(&partial, &failing).unwrap();
    clocks::refuse_silicon_negative_clock_reach(
        &VP_AGM_007_TILES.into_iter().collect(),
        &options(&[("AGRV2K_SYSCLK", "50"), ("AGRV2K_HSE", "8")]),
    )
    .unwrap();
}

/// From test_feature_protocol.py::test_mcu_gpio_feature_owns_exact_fields_and_inactive_defaults
#[test]
fn mcu_gpio_owns_exact_fields_and_inactive_terminal_defaults() {
    assert_eq!(mcu_gpio::load_exact_pip_fields(&data()).unwrap().len(), 200);
    let module = json!({"cells": {"source": {"type": "MCU_GPIO5_OUT_DATA0"}}});
    let state = mcu_gpio::prepare(
        &module,
        |x, y, mux, sel| {
            let index: usize = mux.strip_prefix("BBMUXS")?.parse().ok()?;
            ((x, y, sel) == (9, 5, 8) && index != 2).then_some((100 + index, 1))
        },
        None,
    )
    .unwrap();
    assert_eq!(state.sets.len(), 7);
    let (mut canvas, writer) = open_canvas(vec![0; 120]);
    assert_eq!(
        mcu_gpio::emit_bitstream(&mut canvas, &writer, &state).unwrap(),
        7
    );
    for mux in [0, 1, 3, 4, 5, 6, 7] {
        assert_eq!(canvas.image[100 + mux], 1);
    }
}

/// From test_feature_protocol.py::test_mcu_gpio_release_selector_tables_fail_closed
#[test]
fn mcu_gpio_selector_tables_fail_closed_when_missing() {
    let missing = "mcu_gpio5_loop_pip_cfg.csv";
    assert_err(
        mcu_gpio::load_exact_pip_fields(&data_without(missing)),
        &format!("mcu_gpio requires chipdb/{missing}"),
    );
}

/// From test_feature_protocol.py::test_routing_release_selector_table_fails_closed
#[test]
fn routing_selector_table_fails_closed_when_missing() {
    assert_err(
        RoutingSelectorTables::load(&data_without("sel_edge_pairs.agdb"), &Options::new()),
        "routing requires chipdb/sel_edge_pairs.agdb",
    );
}

/// From test_feature_protocol.py::test_routing_feature_owns_resolution_and_physical_writes
#[test]
fn routing_loads_selector_tables_and_writes_only_its_bits() {
    let tables = RoutingSelectorTables::load(&data(), &Options::new()).unwrap();
    assert!(!tables.clean_edge.is_empty());
    assert!(!tables.relative_edge.map.is_empty());
    let state = RoutingState {
        sets: vec![(3, 0x10)],
        clears: vec![(2, 0x04)],
        ..Default::default()
    };
    let (mut canvas, writer) = open_canvas(vec![0xFF; 5]);
    assert_eq!(
        routing::clear_bitstream(&mut canvas, &writer.clearing(), &state).unwrap(),
        1
    );
    assert_eq!(
        routing::emit_bitstream(&mut canvas, &writer, &state).unwrap(),
        1
    );
    assert_eq!(canvas.image[2], 0xFB);
    assert_eq!(canvas.image[3], 0xFF);
}

/// From test_feature_protocol.py::test_core_logic_feature_owns_lut_and_register_emission
#[test]
fn core_logic_owns_lut_and_register_emission() {
    let module = json!({"cells": {"slice": {
        "type": "GENERIC_SLICE",
        "attributes": {
            "NEXTPNR_BEL": "X1Y4_SLICE0",
            "AGRV2K_REGISTER_INPUT_MODE": "LUT_COMPUTE_TO_FF",
        },
        "parameters": {"INIT": "0000000000000000", "FF_USED": "1"},
        "connections": {"CLK": [2], "Q": [3], "F": [], "I": []},
    }}, "netnames": {"clock": {"bits": [2]}, "q": {"bits": [3]}}});
    let mut selectors = CellMap::default();
    for selection in 0..3 {
        selectors.cells.insert(
            (1, 4, "CFG_OMUX0".into(), selection),
            (80000 + selection as usize, 1),
        );
    }
    let state = core_logic::prepare(
        &module,
        &selectors,
        &Options::new(),
        &data(),
        &core_logic::CoreLogicInputs {
            node_pinout: false,
            retained_replay: false,
            q32_endpoint_bels: None,
        },
    )
    .unwrap();
    assert_eq!(state.slices, [(1, 4, 0)]);
    assert_eq!(state.clocked_tiles, BTreeSet::from([(1, 4)]));
    assert_eq!(state.register_sets, [(80002, 1)]);
    assert_eq!(state.lut_sets.len(), 16);
    let (mut canvas, writer) = open_canvas(vec![0xFF; 90000]);
    assert_eq!(
        core_logic::clear_bitstream(&mut canvas, &writer.clearing(), &state).unwrap(),
        19
    );
    assert_eq!(
        core_logic::emit_bitstream(&mut canvas, &writer, &state).unwrap(),
        16
    );
    assert_eq!(
        core_logic::emit_register_modes(&mut canvas, &writer, &state).unwrap(),
        1
    );
    assert_ne!(canvas.image[80002] & 1, 0);
}

// ---------------------------------------------------------------- archival pack regression

/// From test_pack.py::test_pack_byte_exact[mcu_loop2_routed.json]
#[test]
fn mcu_loop2_packs_byte_exactly() {
    let output = bitgen::generate(
        &fixture("mcu_loop2_routed.json"),
        &data_root(),
        &Options::new(),
    )
    .unwrap();
    assert_eq!(output.image.len(), 99944);
    assert_eq!(
        sha256(&output.image),
        "96de4b9c0144963d96aedde1fc430e70500e53851f08e712c9a452a4e40eef8b"
    );
}

/// Pack `routed` to a scratch output that holds a stale image first; return the error.
fn refused_pack(routed: &str, vars: &[(&str, &str)]) -> String {
    let dir = scratch(&format!("pack-{routed}-{}", vars.len()));
    let out = dir.join("out.bin");
    std::fs::write(&out, b"stale output").unwrap();
    std::fs::write(dir.join("out.bin.comp"), b"stale output").unwrap();
    let message = err(bitgen::to_bin(
        &fixture(routed),
        &out,
        &data_root(),
        &options(vars),
    ));
    assert!(!out.exists(), "a refused pack left {}", out.display());
    assert!(!dir.join("out.bin.comp").exists());
    message
}

/// From test_pack.py::test_pack_byte_exact[comb_routed.json]
#[test]
fn legacy_partial_comb_route_is_refused_with_and_without_archival_override() {
    let message = refused_pack("comb_routed.json", &[]);
    assert!(
        message.contains(
            "withdrawn selector translation requires an exact retained checkpoint: \
             X14Y12_RMUX49.X14Y12_RMUX07"
        ),
        "{message}"
    );
    let message = refused_pack("comb_routed.json", &[("AGRV2K_ALLOW_UNMAPPED", "1")]);
    assert!(
        message.contains("archival/unmapped emission is incompatible"),
        "{message}"
    );
}

/// From test_pack.py::test_pack_byte_exact[tff_routed.json]
#[test]
fn legacy_untyped_clock_tff_route_is_refused_with_and_without_archival_override() {
    // The Python CLI prefixes "typed clock direct-pack validation failed"; the engine
    // refusal underneath is the routed clock validator's.
    let plain = refused_pack("tff_routed.json", &[]);
    let archival = refused_pack("tff_routed.json", &[("AGRV2K_ALLOW_UNMAPPED", "1")]);
    let refusal = "GCLK0 route: clock owner bit 21 must have exactly one typed source driver";
    assert!(plain.contains(refusal), "{plain}");
    assert!(archival.contains(refusal), "{archival}");
}

/// From test_pack.py::test_pack_explicit_100_mhz_cannot_bypass_archival_policy
#[test]
fn explicit_100_mhz_cannot_bypass_archival_policy() {
    let message = refused_pack(
        "comb_routed.json",
        &[("AGRV2K_ALLOW_UNMAPPED", "1"), ("AGRV2K_SYSCLK", "100")],
    );
    assert!(
        message.contains("archival/unmapped emission is incompatible"),
        "{message}"
    );
}

// ---------------------------------------------------------------- MCU AHB constant slave

fn constant_slave_image() -> &'static Vec<u8> {
    static IMAGE: OnceLock<Vec<u8>> = OnceLock::new();
    IMAGE.get_or_init(|| {
        bitgen::generate(
            &fixture("mcu_ahb_constant_slave_routed.json"),
            &data_root(),
            &options(&[("AGRV2K_HSE", "8"), ("AGRV2K_SYSCLK", "10")]),
        )
        .unwrap()
        .image
    })
}

/// From test_mcu_ahb_constant_slave_regression.py::test_pinned_constant_slave_packs_to_the_board_verified_image
#[test]
fn constant_slave_packs_to_the_board_verified_image() {
    let image = constant_slave_image();
    assert_eq!(image.len(), 99_944);
    assert_eq!(
        sha256(image),
        "3ef719a08885b6eb6dba6dc25f08d9db79ad19399d8e18943b92929049e73bbc"
    );
}

/// From test_mcu_ahb_constant_slave_regression.py::test_constant_slave_bbmuxe09_selector_is_the_silicon_correct_encoding
#[test]
fn constant_slave_bbmuxe09_uses_the_silicon_correct_selectors() {
    let raw = &constant_slave_image()[8..];
    let mut selected = BTreeSet::new();
    for ((x, y, feature), &(byte, mask)) in &feature_map().by_feature {
        if (*x, *y) == (13, 11)
            && let Some(rest) = feature.strip_prefix("BBMUXE9[")
            && raw[byte] & mask != 0
        {
            selected.insert(rest.trim_end_matches(']').parse::<i32>().unwrap());
        }
    }
    assert_ne!(
        selected,
        BTreeSet::from([1, 6]),
        "refuted (1,6) encoding is back"
    );
    assert_eq!(selected, BTreeSet::from([2, 4]));
}

/// From test_mcu_ahb_constant_slave_regression.py::test_no_exact_tuple_overrides_the_fallback_for_this_edge
#[test]
fn no_exact_exit_pair_overrides_the_bbmuxe09_fallback() {
    let data = data();
    let edge_re = Regex::new(r"^BBMUX[A-Z]+0*([0-9]+)$").unwrap();
    let src_re = Regex::new(r"^RMUX0*([0-9]+)$").unwrap();
    let mut found = Vec::new();
    for filename in mcu_ahb::EXIT_PAIR_FILES {
        let path = data.chipdb_path(filename);
        if !path.exists() {
            continue;
        }
        let table = data.table(&path).unwrap();
        for row in table.rows() {
            let (Some(edge), Some(source)) = (
                edge_re.captures(row.req("edge_res").unwrap_or("")),
                src_re.captures(row.req("src_res").unwrap_or("")),
            ) else {
                continue;
            };
            let int = |name: &str| row.req(name).unwrap().parse::<i64>().unwrap();
            let key = (
                int("edge_x"),
                int("edge_y"),
                edge[1].parse::<i64>().unwrap(),
                int("src_x"),
                int("src_y"),
                source[1].parse::<i64>().unwrap(),
            );
            if key == (13, 11, 9, 14, 11, 3) {
                found.push(filename);
            }
        }
    }
    assert!(
        found.is_empty(),
        "exact X13Y11_BBMUXE09 tuple is back: {found:?}"
    );
}

// ---------------------------------------------------------------- silicon negatives

fn is_hex_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// From test_silicon_negative_images.py::test_registry_is_exact_and_covers_each_open_escape_defect
#[test]
fn image_registry_is_exact_and_covers_each_open_defect() {
    let images = negatives::KNOWN_SILICON_NEGATIVE_IMAGES;
    assert_eq!(images.len(), 44);
    let defects: BTreeSet<&str> = images.iter().map(|e| e.1).collect();
    let mut expected: BTreeSet<&str> = [
        "VP-AGM-001",
        "VP-AGM-003",
        "VP-AGM-004",
        "VP-AGM-005",
        "VP-AGM-006",
        "VP-AGM-007",
        "VP-AGM-008",
        "VP-AGM-009",
        "VP-AGM-012",
        "VP-AGM-013",
        "VP-AGM-014",
        "VP-AGM-015",
        "VP-AGM-016",
        "VP-AGM-017",
        "VP-AGM-018",
    ]
    .into();
    expected.extend(["VP-AGM-019", "VP-GPT6-001", "VP-GPT6-002"]);
    assert_eq!(defects, expected);
    assert!(images.iter().all(|e| is_hex_digest(e.0)));
}

/// From test_silicon_negative_images.py::test_logical_design_registry_is_narrow_and_covers_retained_graphs
#[test]
fn logical_design_registry_is_narrow_and_covers_retained_graphs() {
    assert_eq!(negatives::LOGICAL_DESIGN_DIGEST_SCHEMA, 1);
    let empty = json!({"ports": {}, "cells": {}, "netnames": {}});
    assert_eq!(
        negatives::logical_design_digest(empty.as_object().unwrap()),
        "b79840e1a78c0302c679a29b65512f3e20dfafe5a76f60a0824fa03861be8d37"
    );
    let designs = negatives::KNOWN_SILICON_NEGATIVE_DESIGNS;
    assert_eq!(designs.len(), 30);
    let defects: BTreeSet<&str> = designs.iter().map(|e| e.1).collect();
    let expected: BTreeSet<&str> = [
        "VP-AGM-001",
        "VP-AGM-003",
        "VP-AGM-004",
        "VP-AGM-005",
        "VP-AGM-008",
        "VP-AGM-009",
        "VP-AGM-012",
        "VP-AGM-013",
        "VP-AGM-014",
        "VP-AGM-015",
        "VP-AGM-016",
        "VP-AGM-017",
        "VP-AGM-018",
        "VP-AGM-019",
    ]
    .into();
    assert_eq!(defects, expected);
    assert!(designs.iter().all(|e| is_hex_digest(e.0)));
}

fn image_defect(digest: &str) -> Option<&'static str> {
    negatives::KNOWN_SILICON_NEGATIVE_IMAGES
        .iter()
        .find(|e| e.0 == digest)
        .map(|e| e.1)
}

fn design_defect(digest: &str) -> Option<&'static str> {
    negatives::KNOWN_SILICON_NEGATIVE_DESIGNS
        .iter()
        .find(|e| e.0 == digest)
        .map(|e| e.1)
}

/// From test_silicon_negative_images.py::test_de6_shared_constant_escapes_are_fenced_both_ways
#[test]
fn de6_shared_constant_escapes_are_fenced_in_both_registries() {
    for (design, image) in [
        (
            "091d55a8274b135088e4ce4013ed2a43d670ac0e303acb331ed9bcadae7a3301",
            "818ff992fea304d11fd02ca9ec09d6c1f1edb6550fc75354003bb663a40e4999",
        ),
        (
            "feb8618c8d8a0aaee93d2f0ae7d753cd7a6f89ce5895037b693105e418dae6ca",
            "9ba3847c9e2170483eefaf71f287d0671a6e40ffe7ca8fea7d430c6bb7e2d02d",
        ),
        (
            "536d9d0c265b577b9515b56e97bc5c50738d87238f4d56cb2107e6d999b81c8c",
            "fbd0362495b0b1589171ee8774f2e1cb6da05867c37f719767a36a3bcda57f92",
        ),
        (
            "0bdc08a1dd69ef0c6a06943714918db58ed60179d35a3ccb92d91552dcc900be",
            "f82dda520a9b57b3164f61a2b1fc996c3a480d147f78ee962f0ac2112ae7ffd0",
        ),
        (
            "1bddb34fd0711a1f07c0ed88670e1c5fef12f42e0e2553d43cc81f929140ba64",
            "b8ab756dba05ff4f678cf70a15ce033164144ab7266407bf380d2ff3d725226a",
        ),
    ] {
        assert_eq!(design_defect(design), Some("VP-AGM-012"));
        assert_eq!(image_defect(image), Some("VP-AGM-012"));
    }
}

/// From test_silicon_negative_images.py::test_de6_silicon_correct_emits_are_not_fenced
#[test]
fn de6_silicon_correct_emits_are_not_fenced() {
    for (design, image) in [
        (
            "becf120f66861746872270cc60bfa5f1e4cbabf6588df64bd6a1d837bfb45480",
            "99be7039cb7388d2eb89e1c8637c10f701fb84b06c94ab5e5aedcf63beee5953",
        ),
        (
            "28086c97017515687075037514b24dfa31631bfe28e7223293d2cd700e3d8c76",
            "9e987cca6e1a09b6fd2831bceeaeb6028bea0d093402ddccd8eb043e35cd9892",
        ),
        (
            "59958ee3cdaa0a14ecc54e7785613c8d50b1373255f1d58e38c42d7c133caba8",
            "58134b2d86818cf51d300e0286e06249d318e6ed613eae3421881c9a4a556847",
        ),
    ] {
        assert_eq!(design_defect(design), None);
        assert_eq!(image_defect(image), None);
        negatives::refuse_known_silicon_negative_digest(image).unwrap();
    }
}

/// From test_silicon_negative_images.py::test_known_digest_refuses_and_unknown_digest_passes
#[test]
fn known_image_digest_refuses_case_insensitively_and_unknown_passes() {
    let (digest, defect, _) = negatives::KNOWN_SILICON_NEGATIVE_IMAGES[0];
    let upper = digest.to_uppercase();
    let message = err(negatives::refuse_known_silicon_negative_digest(&upper));
    assert!(message.contains(defect), "{message}");
    assert!(message.contains(&upper), "{message}");
    negatives::refuse_known_silicon_negative_digest(&"0".repeat(64)).unwrap();
}

/// From test_silicon_negative_images.py::test_addsub_route_failure_does_not_fence_requalified_logic
#[test]
fn addsub_route_failure_does_not_fence_requalified_logic() {
    assert_eq!(
        design_defect("2ee070547e17d44e1c59b4e359ff3cb7b792b48849d599f30f52d9e868a69e50"),
        None
    );
    for digest in [
        "05cdaacfe1d438be9b7d24e820e5c60942b42437bf823242df0aec37e03427fc",
        "35c975b0a38ed7252577c3d093f2bee6e5639bb26e2dddf7f2e422361e83deee",
    ] {
        assert_err(
            negatives::refuse_known_silicon_negative_digest(digest),
            "VP-AGM-019",
        );
    }
    negatives::refuse_known_silicon_negative_digest(
        "5acbcd2a7d155dccc77464381bb8f76f9096780ee51e097aeb1177d7af5eccd7",
    )
    .unwrap();
}

/// From test_silicon_negative_images.py::test_waitstate_carry_negative_does_not_fence_working_lut_carry_image
#[test]
fn waitstate_carry_negative_does_not_fence_the_working_lut_carry_image() {
    assert_err(
        negatives::refuse_known_silicon_negative_digest(
            "73c9826375b7c3261e52e766f9793e457350402d143406dc8de1e66d78b3bf2c",
        ),
        "VP-GPT6-001",
    );
    negatives::refuse_known_silicon_negative_digest(
        "ca34e4abb2285d56e1d4a0d33a60bf8424ec43d0efa311cef025c38cd19dc4db",
    )
    .unwrap();
}

/// From test_silicon_negative_images.py::test_logical_design_digest_ignores_physical_annotations_only
#[test]
fn logical_design_digest_ignores_physical_annotations_only() {
    let module = json!({
        "settings": {"seed": "1", "router": "router2"},
        "attributes": {"src": "private/source.v:1"},
        "ports": {},
        "cells": {"state": {
            "hide_name": 0,
            "type": "GENERIC_SLICE",
            "parameters": {"INIT": "1010", "FF_USED": "1"},
            "attributes": {"NEXTPNR_BEL": "X1Y1_SLICE0", "BEL_STRENGTH": "3"},
            "port_directions": {"I[0]": "input", "Q": "output"},
            "connections": {"I[0]": [10], "Q": [11]},
        }},
        "netnames": {"state_q": {
            "hide_name": 0,
            "bits": [11],
            "attributes": {"ROUTING": "first physical route"},
        }},
    });
    let mut rerouted = module.clone();
    rerouted["settings"] = json!({"seed": "99", "router": "router1"});
    rerouted["attributes"]["src"] = json!("another/source.v:9");
    rerouted["cells"]["state"]["attributes"] = json!({
        "NEXTPNR_BEL": "X20Y12_SLICE15",
        "BEL_STRENGTH": "3",
        "AGRV2K_MCU_ENTRY_ROW": "9",
    });
    rerouted["netnames"]["state_q"]["attributes"]["ROUTING"] = json!("changed physical route");
    let digest = |value: &Value| -> String {
        let map: &Map<String, Value> = value.as_object().unwrap();
        negatives::logical_design_digest(map)
    };
    assert_eq!(digest(&rerouted), digest(&module));
    let mut changed = rerouted.clone();
    changed["cells"]["state"]["parameters"]["INIT"] = json!("0101");
    assert_ne!(digest(&changed), digest(&module));
}

// ---------------------------------------------------------------- native line-1 clock

const TILE: (i32, i32) = (14, 8);

fn line1_selectors() -> CellMap {
    let mut cells = CellMap::default();
    cells
        .cells
        .insert((14, 8, "CFG_SEAMMUX".into(), 5), (5000, 1));
    cells
        .cells
        .insert((14, 8, "CFG_SEAMMUX".into(), 11), (5001, 2));
    cells
}

fn line1_validation() -> clocks::ValidatedClock {
    validated(
        &[TILE],
        &["X14Y8_ClkMUX03"],
        "MCU_BUS_DEFAULT_V1",
        "MCU_BUS",
    )
}

fn line1_prepare(
    lines: &[((i32, i32, i32), i64)],
    validation: &clocks::ValidatedClock,
    selectors: &CellMap,
    async_tiles: &[(i32, i32)],
) -> anyhow::Result<clocks::ClockState> {
    clocks::prepare(
        &BTreeSet::from([TILE]),
        &[],
        selectors,
        &data(),
        &options(&[("AGRV2K_SYSCLK", "100"), ("AGRV2K_HSE", "8")]),
        validation,
        lines,
        &async_tiles.iter().copied().collect(),
        &BTreeSet::new(),
        false,
    )
}

fn line1_default(
    lines: &[((i32, i32, i32), i64)],
    async_tiles: &[(i32, i32)],
) -> clocks::ClockState {
    line1_prepare(lines, &line1_validation(), &line1_selectors(), async_tiles).unwrap()
}

/// From test_native_line1_clock.py::test_native_line1_emits_template_clock4_and_observed_seam11_only_for_its_tile
#[test]
fn native_line1_emits_template_clock4_and_seam11_for_its_tile() {
    let state = line1_default(&[((14, 8, 3), 1)], &[]);
    let clock4 = control_encode::bit_position(14, 8, 35, 30).unwrap();
    assert!(state.sets.contains(&clock4));
    assert!(state.sets.contains(&(5001, 2)));
    assert!(state.sets.contains(&(5000, 1)));
}

/// From test_native_line1_clock.py::test_native_line0_preserves_the_existing_clock_byte_sequence
#[test]
fn native_line0_preserves_the_existing_clock_bytes() {
    let baseline = line1_default(&[], &[]);
    let line0 = line1_default(&[((14, 8, 3), 0)], &[]);
    assert_eq!(line0.sets, baseline.sets);
    let clock4 = control_encode::bit_position(14, 8, 35, 30).unwrap();
    assert!(!line0.sets.contains(&clock4));
    assert!(!line0.sets.contains(&(5001, 2)));
}

/// From test_native_line1_clock.py::test_async_clear_changes_only_the_selected_tile_polarity_field
#[test]
fn async_clear_changes_only_the_tile_polarity_field() {
    let baseline = line1_default(&[], &[]);
    let active = line1_default(&[], &[TILE]);
    let polarity = control_encode::bit_position(14, 8, 33, 27).unwrap();
    assert!(baseline.sets.contains(&polarity));
    assert!(!active.sets.contains(&polarity));
    assert_eq!(active.clears, [polarity]);
    assert_eq!(
        clocks::writable_bits(&active),
        clocks::writable_bits(&baseline)
    );
    let mut images = Vec::new();
    for state in [&baseline, &active] {
        let (mut canvas, writer) = open_canvas(vec![0xFF; RAW_LEN]);
        clocks::emit_bitstream(&mut canvas, &writer, state).unwrap();
        images.push(canvas.image);
    }
    let diff: Vec<(usize, u8)> = (0..RAW_LEN)
        .filter(|&i| images[0][i] != images[1][i])
        .map(|i| (i, images[0][i] ^ images[1][i]))
        .collect();
    assert_eq!(diff, [polarity]);
}

/// From test_native_line1_clock.py::test_async_clear_rejects_a_tile_without_a_validated_clock
#[test]
fn async_clear_rejects_a_tile_without_a_validated_clock() {
    assert_err(
        line1_prepare(&[], &line1_validation(), &line1_selectors(), &[(17, 11)]),
        "no validated register clock",
    );
}

/// From test_native_line1_clock.py::test_native_line1_rejects_malformed_unowned_or_unqualified_consumers
#[test]
fn native_line1_rejects_malformed_unowned_or_unqualified_consumers() {
    let selectors = line1_selectors();
    let hse = validated(&[TILE], &["X14Y8_ClkMUX03"], "HSE_PLL_CLKIN_V1", "HSE_PLL");
    for (lines, validation, needle) in [
        (((14, 8, 16), 1), line1_validation(), "invalid line"),
        (
            ((15, 8, 3), 1),
            line1_validation(),
            "outside the validated GCLK0",
        ),
        (
            ((14, 8, 2), 1),
            line1_validation(),
            "no validated GCLK0 active leaf",
        ),
        (((14, 8, 3), 1), hse, "requires qualified GCLK0 profile"),
    ] {
        assert_err(
            line1_prepare(&[lines], &validation, &selectors, &[]),
            needle,
        );
    }
}

/// From test_native_line1_clock.py::test_native_line1_requires_both_declared_companion_fields
#[test]
fn native_line1_requires_the_seam11_companion_field() {
    let mut selectors = line1_selectors();
    selectors
        .cells
        .shift_remove(&(14, 8, "CFG_SEAMMUX".to_string(), 11));
    assert_err(
        line1_prepare(&[((14, 8, 3), 1)], &line1_validation(), &selectors, &[]),
        "CFG_SEAMMUX sel 11",
    );
}

// ---------------------------------------------------------------- VP-AGM-007 witness

/// From test_uarch_clock_domains.py::test_clock_reach_table_is_exactly_the_four_witnessed_negative_sites
#[test]
fn clock_reach_witness_is_exactly_the_four_negative_sites() {
    let table = data()
        .chipdb_table("clock_reach_silicon_negative.csv")
        .unwrap();
    let rows: Vec<_> = table.rows().collect();
    assert_eq!(rows.len(), 4);
    let sites: BTreeSet<(i32, i32)> = rows
        .iter()
        .map(|r| {
            (
                r.req("x").unwrap().parse().unwrap(),
                r.req("y").unwrap().parse().unwrap(),
            )
        })
        .collect();
    assert_eq!(sites, BTreeSet::from([(12, 4), (14, 5), (20, 12), (20, 1)]));
    assert!(!sites.contains(&(1, 1)));
    for row in &rows {
        assert_eq!(row.req("clock_domain").unwrap(), "GCLK0");
        assert_eq!(row.req("sysclk_mhz").unwrap(), "100");
        assert_eq!(row.req("hse_mhz").unwrap(), "8");
        assert_eq!(row.req("defect").unwrap(), "VP-AGM-007");
        assert_eq!(row.req("observations").unwrap(), "3");
        assert_eq!(row.req("provenance").unwrap(), "retained_sram_zero_state");
    }
}

/// From test_uarch_clock_domains.py::test_clock_reach_witness_is_retained_as_evidence_not_runtime_legality
#[test]
fn clock_reach_witness_is_evidence_not_a_legality_rule() {
    // Clocking the four witnessed tiles is legal; only the exact retained constellation is
    // refused at bitgen.
    let failing = options(&[("AGRV2K_SYSCLK", "100"), ("AGRV2K_HSE", "8")]);
    let witnessed = BTreeSet::from([(12, 4), (14, 5), (20, 12), (20, 1)]);
    clocks::refuse_silicon_negative_clock_reach(&witnessed, &failing).unwrap();
    let mut constellation = witnessed;
    constellation.insert((1, 1));
    assert_err(
        clocks::refuse_silicon_negative_clock_reach(&constellation, &failing),
        "VP-AGM-007",
    );
}
