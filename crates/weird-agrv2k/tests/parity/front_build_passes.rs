//! Parity tests for the front-end netlist passes (`src/front/{checks,buffers,enable,mod}.rs`)
//! carried over from the reference engine's Python suite.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use weird_agrv2k::front::buffers::{
    bram_pin_buffer, discard_unused_bus_buffers, fanout_split, pad_isolate,
};
use weird_agrv2k::front::checks::{
    BramAuto, DirectDEnv, admits_direct_d, bram_auto_features, direct_d_bels, has_live_bram_portb,
    physical_top_module, pin_uarch_single_slice, present_top_module, uarch_prefers_heap,
    uses_async_clear,
};
use weird_agrv2k::front::enable::{
    ENABLE_GROUP_ATTRIBUTE, enable_group_id, lower_enable_group_ids, stamp_enable_groups,
};
use weird_agrv2k::front::qin::{QinEnv, qin_pack};
use weird_agrv2k::front::{FrontEnv, FrontOptions, synth_vars};

const TOP_MARK: &str = "00000000000000000000000000000001";
const K4: &str = "00000000000000000000000000000100";

#[test]
fn unused_generated_bus_buffers_do_not_claim_ingress_corridors() {
    let lut = |bit, marked| {
        json!({
            "type": "LUT", "attributes": if marked {json!({"keep":"1", "agrv2k_bus_buffer":"1"})} else {json!({"keep":"1"})},
            "port_directions": {"I":"input", "Q":"output"},
            "connections": {"I":[2,"0","0","0"], "Q":[bit]}
        })
    };
    let mut d = json!({"modules":{"top":{
        "ports":{"out":{"direction":"output", "bits":[13]}},
        "cells":{
            "unused":lut(10,true), "used":lut(11,true),
            "user_keep":lut(12,false), "exported":lut(13,true),
            "fixed":lut(14,true),
            "sink":{"type":"DFF", "port_directions":{"D":"input"}, "connections":{"D":[11]}}
        }
    }}});
    d["modules"]["top"]["cells"]["fixed"]["attributes"]["BEL"] = json!("X14Y10_SLICE0");
    let before = d["modules"]["top"]["cells"].as_object().unwrap().clone();
    assert!(discard_unused_bus_buffers(&mut d).unwrap().written);
    let after = d["modules"]["top"]["cells"].as_object().unwrap();
    assert!(!after.contains_key("unused"));
    for name in ["used", "user_keep", "exported", "fixed", "sink"] {
        assert_eq!(after[name], before[name]);
    }
    assert!(!discard_unused_bus_buffers(&mut d).unwrap().written);
}

fn manifest(rel: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn cells_of(design: &Value) -> &Map<String, Value> {
    design["modules"]["top"]["cells"].as_object().unwrap()
}

/// `(added, examined)` from a buffer pass's summary line
/// (`... {examined} <noun>, inserted {added} ...`).
fn counts(stdout: &[String]) -> (usize, usize) {
    let line = &stdout[0];
    let words: Vec<&str> = line.split_whitespace().collect();
    let examined = words[1].parse().unwrap();
    let i = words.iter().position(|w| *w == "inserted").unwrap();
    (words[i + 1].parse().unwrap(), examined)
}

fn err_text<T: std::fmt::Debug>(r: anyhow::Result<T>) -> String {
    format!("{:#}", r.expect_err("expected an error"))
}

// ---------------------------------------------------------------- abc9 model

/// From test_abc9_models.py::test_abc9_model_has_only_recovered_lut_arcs_and_no_hardblock_claims
#[test]
fn abc9_model_carries_only_the_cell_timing_lut_arcs() {
    let model = manifest("data/synth/ag32_abc9_model.v");
    let hook = manifest("data/synth/abc9_ag32.tcl");
    assert!(model.contains("(* abc9_lut = 1, lib_whitebox *)"));
    assert!(!model.contains("abc9_box"));
    assert!(!model.contains("module AG32_FA"));
    assert!(model.contains("I[0]/I[1]/I[2]/I[3]"));
    assert!(hook.contains("yosys abc9\n"));
    assert!(hook.contains("AG32_FA") && hook.contains("DFFE"));
    // The picosecond arcs must be exactly the packer's LUT->F model.
    for (pin, ns) in weird_agrv2k::agrv2k::SLICE_LUT_TO_F_NS.iter().enumerate() {
        let ps = (ns * 1000.0).round() as i64;
        let arc = format!("(I{pin} => O) = {ps};");
        assert!(model.contains(&arc), "missing {arc}");
    }
}

// ---------------------------------------------------------------- async clear

fn async_doc(cells: Value) -> Value {
    json!({"modules": {"top": {"cells": cells}}})
}

/// From test_async_graph_selection.py::test_typed_async_graph_demand
#[test]
fn async_clear_demand_follows_typed_cells_not_names() {
    let cases = [
        (json!({}), false),
        (json!({"async_reset": {"type": "DFF"}}), false),
        (json!({"enabled": {"type": "DFFE"}}), false),
        (
            json!({"ordinary": {"type": "DFF"}, "clear": {"type": "$_DFF_PP0_"}}),
            true,
        ),
        (
            json!({"control": {"type": "AGRV2K_TILE_CONTROL", "attributes": {
                "AGRV2K_SHARED_CONTROL_MODE": "ASYNC_CLEAR_POS_ZERO"}}}),
            true,
        ),
        (
            json!({"control": {"type": "AGRV2K_TILE_CONTROL", "attributes": {
                "AGRV2K_SHARED_CONTROL_MODE": "CLOCK_ENABLE_POS"}}}),
            false,
        ),
    ];
    for (cells, expected) in cases {
        assert_eq!(
            uses_async_clear(&async_doc(cells.clone())).unwrap(),
            expected,
            "{cells}"
        );
    }
}

// ---------------------------------------------------------------- BRAM auto features

const NONE: BramAuto = BramAuto {
    reads: false,
    fabric_reads: false,
    byteen: false,
    narrow_write: false,
};

fn mcu_cell() -> Value {
    json!({"type": "MCU_AHB_HREADY", "connections": {"O": [9]}})
}

/// From test_bram_auto_enable.py::test_read_ported_bram_over_the_mcu_reports_reads
#[test]
fn bram_read_over_the_mcu_reports_reads() {
    let d = async_doc(json!({
        "mem": {"type": "ALTA_BRAM9K",
                "connections": {"DataOutA": [2, 3, "x"], "ByteEnA": ["1", "1"]}},
        "bus": mcu_cell(),
    }));
    assert_eq!(
        bram_auto_features(&d),
        BramAuto {
            reads: true,
            ..NONE
        }
    );
}

/// From test_bram_auto_enable.py::test_read_ported_bram_without_an_mcu_boundary_is_a_fabric_read
#[test]
fn bram_read_without_mcu_is_a_fabric_read() {
    let d = async_doc(json!({
        "rf": {"type": "ALTA_BRAM9K",
               "connections": {"DataOutA": [2, 3], "DataOutB": [5, 6],
                               "DataInA": [7, 8], "WeA": [10]}},
        "lut": {"type": "LUT", "connections": {"I": [2, 3, 5, 6], "F": [11]}},
    }));
    assert_eq!(
        bram_auto_features(&d),
        BramAuto {
            fabric_reads: true,
            ..NONE
        }
    );
}

/// From test_bram_auto_enable.py::test_grounded_byteen_lane_reports_byteen
#[test]
fn bram_grounded_byteen_lane_reports_byteen_and_constant_dataout_is_not_a_read() {
    let d = async_doc(json!({"mem": {"type": "ALTA_BRAM9K",
        "connections": {"DataOutA": ["0", "0"], "ByteEnA": ["0", "1"]}}}));
    assert_eq!(
        bram_auto_features(&d),
        BramAuto {
            byteen: true,
            ..NONE
        }
    );
}

/// From test_bram_auto_enable.py::test_bramless_design_reports_neither and
/// ::test_unreadable_netlist_reports_neither
#[test]
fn bramless_or_malformed_netlist_reports_no_bram_features() {
    let d = async_doc(json!({
        "ff": {"type": "ALTA_DFF", "connections": {"Q": [4]}},
        "bus": mcu_cell(),
    }));
    assert_eq!(bram_auto_features(&d), NONE);
    assert_eq!(bram_auto_features(&json!("not json")), NONE);
    assert_eq!(bram_auto_features(&Value::Null), NONE);
}

/// From test_bram_auto_enable.py::test_port_b_read_over_the_mcu_also_reports_reads
#[test]
fn bram_port_b_read_over_the_mcu_reports_reads() {
    let d = async_doc(json!({
        "mem": {"type": "ALTA_BRAM9K", "connections": {"DataOutB": [7]}},
        "bus": {"type": "MCU_SLAVE_AHB_HRDATA1_4", "connections": {"I": [7]}},
    }));
    assert!(bram_auto_features(&d).reads);
}

fn narrow_doc(code: &str, wea: Value) -> Value {
    async_doc(
        json!({"mem": {"type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": code},
        "connections": {"WeA": wea, "DataInA": vec![7; 18]}}}),
    )
}

/// From test_bram_auto_enable.py::test_narrow_port_a_write_reports_narrow_write
#[test]
fn bram_narrow_port_a_write_reports_narrow_write() {
    for code in ["01000", "01100", "01111"] {
        assert!(
            bram_auto_features(&narrow_doc(code, json!([10]))).narrow_write,
            "{code}"
        );
    }
}

/// From test_bram_auto_enable.py::test_x2_x18_and_read_only_narrow_brams_do_not_report_narrow_write
#[test]
fn bram_x2_x18_and_rom_narrow_brams_are_not_narrow_writes() {
    for (code, wea) in [
        ("01110", json!([10])),
        ("00000", json!([10])),
        ("01000", json!(["0"])),
        ("01100", json!([])),
    ] {
        assert!(
            !bram_auto_features(&narrow_doc(code, wea)).narrow_write,
            "{code}"
        );
    }
}

/// From test_large_flow_helpers.py::test_live_bram_portb_detection_ignores_dangling_output_bits
#[test]
fn live_bram_portb_ignores_dangling_output_bits() {
    let bram = json!({"type": "ALTA_BRAM9K", "connections": {"DataOutB": [10, 11]}});
    assert!(!has_live_bram_portb(&async_doc(json!({"ram": bram}))));
    let d = async_doc(json!({
        "ram": bram,
        "use": {"type": "GENERIC_SLICE", "connections": {"I": [11], "F": [12]}},
    }));
    assert!(has_live_bram_portb(&d));
}

// ---------------------------------------------------------------- BRAM pin buffer

fn bram_pin_design(driver: &str) -> Value {
    json!({"modules": {"top": {"attributes": {"top": "1"}, "netnames": {}, "cells": {
        "addr_ff": {
            "type": driver, "parameters": {}, "attributes": {},
            "port_directions": {"D": "input", "Q": "output", "I": "input"},
            "connections": {"D": [10], "I": [10, "0", "0", "0"], "Q": [20]},
        },
        "incr": {
            "type": "LUT", "parameters": {"INIT": "0101010101010101"}, "attributes": {},
            "port_directions": {"I": "input", "Q": "output"},
            "connections": {"I": [20, "0", "0", "0"], "Q": [30]},
        },
        "rom": {
            "type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": "01000"}, "attributes": {},
            "port_directions": {"AddressA": "input", "DataOutA": "output"},
            "connections": {
                "AddressA": ["0", "0", "0", 30, 20, 31, "0", "0", "0", "0", "0", "0", "0"],
                "DataOutA": [40, 41, 42, 43, 44, 45, 46, 47, 48]},
        },
    }}}})
}

/// From test_bram_pin_buffer.py::test_registered_addr4_driver_is_buffered_and_keeps_its_other_readers
#[test]
fn bram_registered_addr4_driver_gets_identity_lut() {
    let mut d = bram_pin_design("DFF");
    let r = bram_pin_buffer(&mut d).unwrap();
    assert_eq!(counts(&r.stdout), (1, 1));
    assert!(r.written);
    let cells = cells_of(&d);
    let buf = &cells["$bram_pin_buf$1"];
    assert_eq!(buf["type"], "LUT");
    assert_eq!(buf["parameters"]["INIT"], "1010101010101010");
    assert_eq!(buf["connections"]["I"], json!([20, "0", "0", "0"]));
    let new_bit = &buf["connections"]["Q"][0];
    let addr = &cells["rom"]["connections"]["AddressA"];
    assert_eq!(&addr[4], new_bit);
    assert_eq!(cells["incr"]["connections"]["I"][0], 20);
    assert_eq!(addr[3], 30);
    assert_eq!(addr[5], 31);
    assert_eq!(buf["attributes"]["agrv2k_bram_pin_buffer"], "AddressA[4]");
}

/// From test_bram_pin_buffer.py::test_lut_driven_addr4_is_byte_identical
#[test]
fn bram_lut_driven_addr4_is_untouched() {
    let mut d = bram_pin_design("LUT");
    let before = d.clone();
    let r = bram_pin_buffer(&mut d).unwrap();
    assert_eq!(counts(&r.stdout), (0, 1));
    assert!(!r.written);
    assert_eq!(d, before);
}

/// From test_bram_pin_buffer.py::test_constant_or_absent_addr4_is_ignored
#[test]
fn bram_constant_addr4_is_ignored() {
    let mut d = bram_pin_design("DFF");
    d["modules"]["top"]["cells"]["rom"]["connections"]["AddressA"][4] = json!("0");
    let r = bram_pin_buffer(&mut d).unwrap();
    assert_eq!(counts(&r.stdout), (0, 0));
}

// ---------------------------------------------------------------- top presentation

fn module(cells: Value, top: Option<&str>) -> Value {
    let mut m = json!({"attributes": {}, "ports": {}, "cells": cells, "netnames": {}});
    if let Some(t) = top {
        m["attributes"]["top"] = json!(t);
    }
    m
}

fn design(modules: Vec<(&str, Value)>) -> Value {
    let mut map = Map::new();
    for (k, v) in modules {
        map.insert(k.into(), v);
    }
    json!({"creator": "test", "modules": map})
}

fn module_names(d: &Value) -> Vec<String> {
    d["modules"].as_object().unwrap().keys().cloned().collect()
}

/// From test_cli_top_presentation.py::test_marked_top_module_is_presented_under_the_exact_key
#[test]
fn marked_top_module_is_presented_as_top_and_is_idempotent() {
    let cells = json!({"$auto$blinky$1": {"type": "LUT", "parameters": {"INIT": "0110"}}});
    let mut d = design(vec![("blinky", module(cells.clone(), Some(TOP_MARK)))]);
    assert_eq!(present_top_module(&mut d, None).as_deref(), Some("blinky"));
    assert_eq!(module_names(&d), ["top"]);
    assert_eq!(d["modules"]["top"]["cells"], cells);
    assert_eq!(d["modules"]["top"]["attributes"]["top"], TOP_MARK);
    let before = serde_json::to_string(&d).unwrap();
    assert_eq!(present_top_module(&mut d, None).as_deref(), Some("top"));
    assert_eq!(serde_json::to_string(&d).unwrap(), before);
}

/// From test_cli_top_presentation.py::test_design_already_named_top_is_left_byte_identical
#[test]
fn design_already_named_top_is_left_identical() {
    let mut d = design(vec![("top", module(json!({}), Some(TOP_MARK)))]);
    let before = serde_json::to_string(&d).unwrap();
    assert_eq!(
        present_top_module(&mut d, Some("top")).as_deref(),
        Some("top")
    );
    assert_eq!(serde_json::to_string(&d).unwrap(), before);
}

/// From test_cli_top_presentation.py::test_requested_top_wins_over_a_marker_and_other_modules_are_kept
#[test]
fn requested_top_wins_and_other_modules_are_kept() {
    let mut d = design(vec![
        ("helper", module(json!({"h": {"type": "LUT"}}), None)),
        (
            "serv_blinky",
            module(json!({"c": {"type": "DFF"}}), Some("1")),
        ),
    ]);
    assert_eq!(
        present_top_module(&mut d, Some("serv_blinky")).as_deref(),
        Some("serv_blinky")
    );
    assert_eq!(module_names(&d), ["top", "helper"]);
    assert_eq!(d["modules"]["top"]["cells"], json!({"c": {"type": "DFF"}}));
    assert_eq!(
        d["modules"]["helper"]["cells"],
        json!({"h": {"type": "LUT"}})
    );
}

/// From test_cli_top_presentation.py::test_sole_unmarked_module_is_presented
#[test]
fn sole_unmarked_module_is_presented_and_marked() {
    let mut d = design(vec![("lonely", module(json!({}), None))]);
    assert_eq!(present_top_module(&mut d, None).as_deref(), Some("lonely"));
    assert_eq!(module_names(&d), ["top"]);
    assert_eq!(d["modules"]["top"]["attributes"]["top"], TOP_MARK);
}

/// From test_cli_top_presentation.py::test_ambiguous_tops_are_left_for_the_exact_downstream_refusal
#[test]
fn ambiguous_tops_are_left_unchanged() {
    let mut d = design(vec![
        ("a", module(json!({}), Some(TOP_MARK))),
        ("b", module(json!({}), Some(TOP_MARK))),
    ]);
    let before = d.clone();
    assert_eq!(present_top_module(&mut d, None), None);
    assert_eq!(d, before);
    let mut d = design(vec![
        ("a", module(json!({}), None)),
        ("b", module(json!({}), None)),
    ]);
    assert_eq!(present_top_module(&mut d, None), None);
}

// ---------------------------------------------------------------- fanout split

fn fb_lut(init: u32, inputs: Value, output: i64) -> Value {
    json!({
        "hide_name": 0, "type": "LUT",
        "parameters": {"INIT": format!("{init:016b}"), "K": K4},
        "attributes": {},
        "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": inputs, "Q": [output]},
    })
}

/// `test_uarch_direct_d_fusion._observed_feedback()` (count 1).
fn observed_feedback() -> Value {
    let mut lut = fb_lut(0x00ff, json!(["0", "0", "0", 10]), 11);
    lut["attributes"] = json!({
        "agrv2k_direct_d_feedback": "1",
        "agrv2k_direct_d_observe_f": "1",
        "agrv2k_direct_d_origin": "qin-pack-inferred-own-q",
        "AGRV2K_NATIVE_DIRECT_D_POOL": "X14Y11_SLICE4_7_V1",
        "AGRV2K_NATIVE_DIRECT_D_COUNT": "1",
    });
    json!({
        "creator": "typed register-input compiled fixture",
        "modules": {"top": {
            "attributes": {"top": 1}, "ports": {},
            "cells": {
                "feedback0": lut,
                "state0": {
                    "hide_name": 0, "type": "DFF", "parameters": {}, "attributes": {},
                    "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
                    "connections": {"CLK": [2], "D": [11], "Q": [10]},
                },
                "observer0": fb_lut(0xaaaa, json!([11, "0", "0", "0"]), 12),
                "typed_mcu_bus_clock_0": {
                    "hide_name": 0, "type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
                    "port_directions": {"CLK": "output"}, "connections": {"CLK": [2]},
                },
            },
            "netnames": {
                "q0": {"hide_name": 0, "bits": [10], "attributes": {}},
                "f0": {"hide_name": 0, "bits": [11], "attributes": {}},
                "observed0": {"hide_name": 0, "bits": [12], "attributes": {}},
            },
        }},
    })
}

/// From test_fanout_direct_d.py::test_both_feedback_edges_survive_high_fanout_and_repeat
#[test]
fn fanout_split_keeps_both_tagged_feedback_edges_and_is_idempotent() {
    for (axis, tag) in [
        (2usize, "agrv2k_local_qin_feedback"),
        (3, "agrv2k_direct_d_feedback"),
    ] {
        let mut d = observed_feedback();
        {
            let cells = d["modules"]["top"]["cells"].as_object_mut().unwrap();
            let lut = cells.get_mut("feedback0").unwrap();
            lut["attributes"] = json!({tag: "1"});
            let inputs = lut["connections"]["I"].as_array_mut().unwrap();
            inputs.swap(axis, 3);
            for bit in [10i64, 11] {
                for index in 0..12i64 {
                    cells.insert(
                        format!("observer_{bit}_{index}"),
                        json!({"type": "LUT", "parameters": {"INIT": format!("{:016b}", 0xaaaa)},
                            "port_directions": {"I": "input", "Q": "output"},
                            "connections": {"I": [bit, "0", "0", "0"], "Q": [100 + bit * 20 + index]}}),
                    );
                }
            }
        }
        fanout_split(&mut d, 2).unwrap();
        let cells = cells_of(&d);
        assert_eq!(cells["state0"]["connections"]["D"], json!([11]), "{tag}");
        assert_eq!(cells["feedback0"]["connections"]["I"][axis], 10, "{tag}");
        for bit in [10, 11] {
            for index in 0..12 {
                assert_ne!(
                    cells[&format!("observer_{bit}_{index}")]["connections"]["I"][0],
                    bit
                );
            }
        }
        let once = d.clone();
        fanout_split(&mut d, 2).unwrap();
        assert_eq!(d, once, "{tag}: second pass changed the netlist");
    }
}

/// From test_fanout_direct_d.py::test_fanout_preserves_only_tagged_own_q_register_edge
#[test]
fn fanout_split_preserves_only_the_tagged_own_q_edge() {
    for maxfo in [2usize, 4, 8] {
        for tagged in [true, false] {
            let mut d = observed_feedback();
            {
                let cells = d["modules"]["top"]["cells"].as_object_mut().unwrap();
                if !tagged {
                    cells["feedback0"]["attributes"] = json!({});
                }
                for index in 0..20 {
                    let mut obs = cells["observer0"].clone();
                    obs["connections"]["Q"] = json!([100 + index]);
                    cells.insert(format!("extra{index}"), obs);
                }
            }
            fanout_split(&mut d, maxfo).unwrap();
            let cells = cells_of(&d);
            assert_eq!(
                cells["state0"]["connections"]["D"] == json!([11]),
                tagged,
                "maxfo={maxfo} tagged={tagged}"
            );
            assert_eq!(cells["feedback0"]["connections"]["I"][3], 10);
            let drivers: HashMap<i64, &Value> = cells
                .values()
                .filter(|c| c["type"] == "LUT")
                .map(|c| (c["connections"]["Q"][0].as_i64().unwrap(), c))
                .collect();
            for i in 0..20 {
                let mut bit = cells[&format!("extra{i}")]["connections"]["I"][0]
                    .as_i64()
                    .unwrap();
                assert_ne!(bit, 11);
                let mut seen = HashSet::new();
                while bit != 11 {
                    assert!(seen.insert(bit), "buffer loop at {bit}");
                    let buffer = drivers[&bit];
                    assert_eq!(buffer["attributes"]["agrv2k_fanout_buffer"], "1");
                    assert_eq!(
                        u32::from_str_radix(buffer["parameters"]["INIT"].as_str().unwrap(), 2)
                            .unwrap(),
                        0xaaaa
                    );
                    bit = buffer["connections"]["I"][0].as_i64().unwrap();
                }
            }
        }
    }
}

/// From test_large_flow_helpers.py::test_fanout_split_is_linear_and_single_driver
#[test]
fn fanout_split_is_linear_and_single_driver() {
    let lut = |i: Value, q: i64| {
        json!({"type": "LUT", "parameters": {"INIT": "1010101010101010", "K": K4},
            "attributes": {}, "port_directions": {"I": "input", "Q": "output"},
            "connections": {"I": i, "Q": [q]}})
    };
    let mut cells = Map::new();
    cells.insert("src".into(), lut(json!(["0", "0", "0", "0"]), 2));
    for i in 0..40 {
        cells.insert(format!("sink{i}"), lut(json!([2, "0", "0", "0"]), 100 + i));
    }
    let mut d = json!({"modules": {"top": {"cells": cells, "ports": {}, "attributes": {},
        "netnames": {"wide": {"hide_name": 0, "bits": [2], "attributes": {}}}}}});
    fanout_split(&mut d, 8).unwrap();
    let cells = cells_of(&d);
    let buffers = cells
        .values()
        .filter(|c| c["attributes"]["agrv2k_fanout_buffer"] == "1")
        .count();
    assert!(buffers > 0 && buffers <= 40, "{buffers}");
    let mut drivers: HashMap<i64, usize> = HashMap::new();
    for c in cells.values() {
        for (port, dir) in c["port_directions"].as_object().unwrap() {
            if dir == "output" {
                for bit in c["connections"][port].as_array().unwrap() {
                    if let Some(b) = bit.as_i64() {
                        *drivers.entry(b).or_default() += 1;
                    }
                }
            }
        }
    }
    assert_eq!(drivers.values().max(), Some(&1));
}

// ---------------------------------------------------------------- pad isolation

fn pad_design(cells: Value) -> Value {
    json!({"creator": "test", "modules": {"top": {"attributes": {"top": TOP_MARK}, "cells": cells}}})
}

fn iob_out(bit: i64, pad: i64) -> Value {
    json!({"type": "GENERIC_IOB", "port_directions": {"I": "input", "PAD": "output"},
        "connections": {"I": [bit], "PAD": [pad]}})
}

fn pad_dff(d: i64, q: i64) -> Value {
    json!({"type": "DFF", "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
        "connections": {"CLK": [1], "D": [d], "Q": [q]}})
}

fn pad_lut(inputs: Value, out: i64) -> Value {
    json!({"type": "LUT", "parameters": {"INIT": "0110100110010110", "K": K4},
        "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": inputs, "Q": [out]}})
}

/// From test_pad_isolate.py::test_fanned_out_pad_net_gets_a_dedicated_identity_lut
#[test]
fn pad_isolate_gives_fanned_out_pad_net_a_dedicated_lut() {
    let mut d = pad_design(json!({
        "count_ff": pad_dff(5, 7),
        "next_lut": pad_lut(json!([7, 2, 3, 4]), 5),
        "led_pad": iob_out(7, 90),
    }));
    let r = pad_isolate(&mut d).unwrap();
    assert_eq!(counts(&r.stdout), (1, 1));
    let cells = cells_of(&d);
    let buf = &cells["$pad_buf$1"];
    assert_eq!(buf["type"], "LUT");
    assert_eq!(buf["parameters"]["INIT"], "1010101010101010");
    assert_eq!(buf["attributes"]["agrv2k_pad_buffer"], "1");
    assert_eq!(buf["connections"]["I"], json!([7, "0", "0", "0"]));
    let new_bit = buf["connections"]["Q"][0].as_i64().unwrap();
    assert!(![1, 2, 3, 4, 5, 7, 90].contains(&new_bit));
    assert_eq!(cells["led_pad"]["connections"]["I"], json!([new_bit]));
    assert_eq!(cells["next_lut"]["connections"]["I"], json!([7, 2, 3, 4]));
    assert_eq!(cells["count_ff"]["connections"]["Q"], json!([7]));
}

/// From test_pad_isolate.py::test_register_driving_a_pad_directly_gets_a_buffer_too
#[test]
fn pad_isolate_buffers_a_register_driving_a_pad_directly() {
    let mut d = pad_design(json!({"led_ff": pad_dff(5, 7), "led_pad": iob_out(7, 90)}));
    assert_eq!(counts(&pad_isolate(&mut d).unwrap().stdout), (1, 1));
    let cells = cells_of(&d);
    assert_eq!(cells["$pad_buf$1"]["connections"]["I"][0], 7);
    assert_eq!(
        cells["led_pad"]["connections"]["I"],
        cells["$pad_buf$1"]["connections"]["Q"]
    );
    assert_eq!(cells["led_ff"]["connections"]["Q"], json!([7]));
}

/// From test_pad_isolate.py::test_single_sink_lut_driven_pad_and_input_pads_are_untouched
#[test]
fn pad_isolate_leaves_dedicated_lut_pads_and_input_pads_untouched() {
    let mut d = pad_design(json!({
        "copy_lut": pad_lut(json!([5, 2, 3, 4]), 7),
        "led_pad": iob_out(7, 90),
        "reset_pad": {"type": "GENERIC_IOB",
                      "port_directions": {"O": "output", "PAD": "input"},
                      "connections": {"O": [11], "PAD": [91]}},
        "sink_a": pad_lut(json!([11, 2, 3, 4]), 12),
        "sink_b": pad_lut(json!([11, 2, 3, 4]), 13),
    }));
    let before = d.clone();
    let r = pad_isolate(&mut d).unwrap();
    assert_eq!(counts(&r.stdout), (0, 1));
    assert!(!r.written);
    assert_eq!(d, before);
}

/// From test_pad_isolate.py::test_every_fanned_out_pad_gets_its_own_buffer_and_the_file_round_trips
#[test]
fn pad_isolate_buffers_every_fanned_out_pad_with_single_drivers() {
    let mut d = pad_design(json!({
        "ff": pad_dff(5, 7),
        "lut": pad_lut(json!([7, 2, 3, 4]), 5),
        "pad_a": iob_out(7, 90),
        "pad_b": iob_out(7, 91),
        "pad_c": iob_out(5, 92),
        "pad_d": iob_out(8, 93),
        "solo": pad_lut(json!([2, 3, 4, "0"]), 8),
    }));
    let r = pad_isolate(&mut d).unwrap();
    assert!(
        r.stdout[0].contains("4 output pad(s), inserted 3 dedicated identity LUT driver(s)"),
        "{:?}",
        r.stdout
    );
    // The file round trip of the Python test: the rewritten document reparses unchanged.
    let d: Value = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
    let cells = cells_of(&d);
    let buffers: Vec<&Value> = cells
        .values()
        .filter(|c| c["attributes"]["agrv2k_pad_buffer"] == "1")
        .collect();
    assert_eq!(buffers.len(), 3);
    let driven: BTreeSet<i64> = ["pad_a", "pad_b", "pad_c"]
        .iter()
        .map(|p| cells[*p]["connections"]["I"][0].as_i64().unwrap())
        .collect();
    let outs: BTreeSet<i64> = buffers
        .iter()
        .map(|b| b["connections"]["Q"][0].as_i64().unwrap())
        .collect();
    assert_eq!(driven, outs);
    assert_eq!(cells["pad_d"]["connections"]["I"], json!([8]));
    let mut outputs = Vec::new();
    for c in cells.values() {
        for (port, bits) in c["connections"].as_object().unwrap() {
            if c["port_directions"][port] == "output" {
                outputs.extend(bits.as_array().unwrap().iter().filter_map(Value::as_i64));
            }
        }
    }
    let unique: HashSet<&i64> = outputs.iter().collect();
    assert_eq!(outputs.len(), unique.len());
}

/// From test_pad_isolate.py::test_two_pads_on_one_lut_net_both_get_buffers
#[test]
fn pad_isolate_buffers_both_pads_on_one_lut_net() {
    let mut d = pad_design(json!({
        "dig0_lut": pad_lut(json!([2, 3, 4, 5]), 7),
        "dig0_pad": iob_out(7, 90),
        "led_pad": iob_out(7, 91),
    }));
    assert_eq!(counts(&pad_isolate(&mut d).unwrap().stdout), (2, 2));
    let cells = cells_of(&d);
    let fed: BTreeSet<i64> = ["dig0_pad", "led_pad"]
        .iter()
        .map(|n| cells[*n]["connections"]["I"][0].as_i64().unwrap())
        .collect();
    let bufs: Vec<&Value> = cells
        .iter()
        .filter(|(n, _)| n.starts_with("$pad_buf$"))
        .map(|(_, c)| c)
        .collect();
    assert_eq!(bufs.len(), 2);
    let outs: BTreeSet<i64> = bufs
        .iter()
        .map(|b| b["connections"]["Q"][0].as_i64().unwrap())
        .collect();
    assert_eq!(outs, fed);
    assert!(bufs.iter().all(|b| b["connections"]["I"][0] == 7));
}

// ---------------------------------------------------------------- selective enable

fn dffe(en: Value, d: Value, q: i64, attrs: Value) -> Value {
    json!({"type": "DFFE", "parameters": {"INIT": "0"}, "attributes": attrs,
        "connections": {"CLK": [1], "EN": en, "D": d, "Q": [q]}})
}

fn enable_document() -> Value {
    json!({"modules": {"top": {"ports": {}, "netnames": {}, "cells": {
        "keep": dffe(json!([10]), json!([20]), 30, json!({"USER": "kept"})),
        "lower": dffe(json!([11]), json!([21]), 31, json!({
            "AGRV2K_SHARED_CONTROL_MODE": "CLOCK_ENABLE_POS",
            "AGRV2K_CLOCK_ENABLE_NET": "en11",
        })),
    }}}})
}

/// From test_selective_enable.py::test_stamp_is_stable_exact_and_does_not_touch_non_dffe
#[test]
fn enable_stamp_is_stable_exact_and_skips_non_dffe() {
    // Pinned to Python's sha256("top\0<bit>")[:16].
    assert_eq!(enable_group_id("top", 10), "bdfe3717bebd2045");
    assert_eq!(enable_group_id("top", 11), "3a4151ff5e726405");
    let mut doc = enable_document();
    doc["modules"]["top"]["cells"]["other"] = json!({"type": "DFF", "attributes": {"X": "1"}});
    let counts = stamp_enable_groups(&mut doc).unwrap();
    let keep = enable_group_id("top", 10);
    let lower = enable_group_id("top", 11);
    assert_eq!(
        counts,
        BTreeMap::from([(keep.clone(), 1), (lower.clone(), 1)])
    );
    let cells = cells_of(&doc);
    assert_eq!(cells["keep"]["attributes"][ENABLE_GROUP_ATTRIBUTE], keep);
    assert_eq!(
        cells["other"],
        json!({"type": "DFF", "attributes": {"X": "1"}})
    );
}

/// From test_selective_enable.py::test_lower_one_group_uses_packable_lut_and_preserves_other_dffe
#[test]
fn enable_lowering_one_group_uses_hold_lut_and_preserves_other_dffe() {
    let mut doc = enable_document();
    stamp_enable_groups(&mut doc).unwrap();
    let before = doc["modules"]["top"]["cells"]["keep"].clone();
    let group = enable_group_id("top", 11);
    let report = lower_enable_group_ids(&mut doc, std::slice::from_ref(&group)).unwrap();
    assert_eq!(report, BTreeMap::from([(group, 1)]));
    let cells = cells_of(&doc);
    assert_eq!(cells["keep"], before);
    let lower = &cells["lower"];
    assert_eq!(lower["type"], "DFF");
    assert_eq!(
        lower["connections"],
        json!({"CLK": [1], "D": [32], "Q": [31]})
    );
    assert_eq!(
        lower["port_directions"],
        json!({"CLK": "input", "D": "input", "Q": "output"})
    );
    assert_eq!(lower["parameters"], json!({"INIT": "0"}));
    let attrs = lower["attributes"].as_object().unwrap();
    for k in [
        ENABLE_GROUP_ATTRIBUTE,
        "AGRV2K_SHARED_CONTROL_MODE",
        "AGRV2K_CLOCK_ENABLE_NET",
    ] {
        assert!(!attrs.contains_key(k), "{k}");
    }
    let hold = &cells["lower$enable_hold"];
    assert_eq!(hold["type"], "LUT");
    assert_eq!(hold["parameters"]["INIT"], "1100101011001010");
    assert_eq!(
        hold["connections"],
        json!({"I": [31, 21, 11, "0"], "Q": [32]})
    );
    assert_eq!(
        hold["port_directions"],
        json!({"I": "input", "Q": "output"})
    );
}

/// From test_selective_enable.py::test_constant_d_is_stamped_lowered_and_has_the_same_temporal_relation
#[test]
fn enable_constant_d_is_stamped_and_lowered_with_the_same_transition() {
    for constant in ["0", "1"] {
        let mut doc = enable_document();
        doc["modules"]["top"]["cells"]["lower"]["connections"]["D"] = json!([constant]);
        doc["modules"]["top"]["cells"]["lower"]["attributes"]["src"] = json!("sticky.v:7");
        let group = enable_group_id("top", 11);
        assert_eq!(stamp_enable_groups(&mut doc).unwrap()[&group], 1);
        assert_eq!(
            lower_enable_group_ids(&mut doc, std::slice::from_ref(&group)).unwrap(),
            BTreeMap::from([(group, 1)])
        );
        let hold = &cells_of(&doc)["lower$enable_hold"];
        assert_eq!(hold["connections"]["I"], json!([31, constant, 11, "0"]));
        assert_eq!(hold["attributes"], json!({"src": "sticky.v:7"}));
        let init = u32::from_str_radix(hold["parameters"]["INIT"].as_str().unwrap(), 2).unwrap();
        let c = u32::from(constant == "1");
        for q in 0..2u32 {
            for en in 0..2u32 {
                let observed = (init >> (q | (c << 1) | (en << 2))) & 1;
                assert_eq!(observed, if en == 1 { c } else { q });
            }
        }
    }
}

/// From test_selective_enable.py::test_constant_enable_is_not_a_native_group_candidate
#[test]
fn enable_constant_en_is_not_a_group_candidate() {
    let mut doc = enable_document();
    doc["modules"]["top"]["cells"]["lower"]["connections"]["EN"] = json!(["1"]);
    let counts = stamp_enable_groups(&mut doc).unwrap();
    assert!(!counts.contains_key(&enable_group_id("top", 11)));
    assert!(
        cells_of(&doc)["lower"]["attributes"]
            .get(ENABLE_GROUP_ATTRIBUTE)
            .is_none()
    );
}

/// From test_selective_enable.py::test_hold_lut_is_temporally_equivalent_to_dffe_transition
#[test]
fn enable_hold_lut_matches_dffe_transition_exhaustively() {
    let mut doc = enable_document();
    stamp_enable_groups(&mut doc).unwrap();
    lower_enable_group_ids(&mut doc, &[enable_group_id("top", 11)]).unwrap();
    let init = cells_of(&doc)["lower$enable_hold"]["parameters"]["INIT"]
        .as_str()
        .unwrap()
        .to_string();
    let init = u32::from_str_radix(&init, 2).unwrap();
    for q in 0..2u32 {
        for d in 0..2u32 {
            for en in 0..2u32 {
                let lowered = (init >> (q | (d << 1) | (en << 2))) & 1;
                assert_eq!(lowered, if en == 1 { d } else { q }, "q={q} d={d} en={en}");
            }
        }
    }
}

/// From test_selective_enable.py::test_rejects_unmatched_or_stale_group_without_name_guessing
#[test]
fn enable_lowering_rejects_unknown_or_stale_group_ids() {
    let mut doc = enable_document();
    stamp_enable_groups(&mut doc).unwrap();
    let unknown = "0".repeat(16);
    let e = err_text(lower_enable_group_ids(&mut doc, &[unknown]));
    assert!(e.contains("not found"), "{e}");
    let stale = "1".repeat(16);
    doc["modules"]["top"]["cells"]["lower"]["attributes"][ENABLE_GROUP_ATTRIBUTE] =
        json!(stale.clone());
    let e = err_text(lower_enable_group_ids(&mut doc, &[stale]));
    assert!(e.contains("stale or conflicting"), "{e}");
    // An unstamped archive never matches by guessing.
    let mut fresh = enable_document();
    let e = err_text(lower_enable_group_ids(
        &mut fresh,
        &[enable_group_id("top", 11)],
    ));
    assert!(e.contains("not found"), "{e}");
}

/// From test_selective_enable.py::test_lowered_observed_d_path_survives_qin_pack
#[test]
fn enable_lowered_d_path_survives_qin_pack() {
    let mut doc = enable_document();
    stamp_enable_groups(&mut doc).unwrap();
    lower_enable_group_ids(&mut doc, &[enable_group_id("top", 11)]).unwrap();
    let mut doc: Value = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    qin_pack(&mut doc, &QinEnv::default()).unwrap();
    let cells = cells_of(&doc);
    assert_eq!(cells["lower"]["connections"]["D"], json!([32]));
    assert_eq!(
        cells["lower"]["port_directions"],
        json!({"CLK": "input", "D": "input", "Q": "output"})
    );
    assert_eq!(
        cells["lower$enable_hold"]["port_directions"],
        json!({"I": "input", "Q": "output"})
    );
}

/// From test_native_enable_fallback.py::test_cli_stamps_the_archived_preqin_snapshot_before_retry_selection
#[test]
fn enable_stamp_marks_snapshot_dffe_with_its_en_bit_group() {
    let mut doc = json!({"modules": {"top": {"cells": {
        "state": {"type": "DFFE", "attributes": {},
                  "connections": {"CLK": [1], "EN": [2], "D": [3], "Q": [4]}},
    }}}});
    stamp_enable_groups(&mut doc).unwrap();
    assert_eq!(
        cells_of(&doc)["state"]["attributes"][ENABLE_GROUP_ATTRIBUTE],
        "f6ced119961de81c"
    );
    assert_eq!(enable_group_id("top", 2), "f6ced119961de81c");
}

fn front_options(env: FrontEnv) -> FrontOptions {
    FrontOptions {
        sources: vec![],
        top: None,
        pcf: None,
        device: None,
        synth_dir: Default::default(),
        data_dir: Default::default(),
        work_dir: Default::default(),
        hard_carry: false,
        native_clock_enable: true,
        async_clear_reset: false,
        no_async_clear_reset: false,
        release_strict: true,
        pin: None,
        strict_memory_lowering: false,
        allow_memory_lowering: false,
        allow_unconstrained_pads: false,
        enable_snapshot: None,
        excluded_enable_groups: vec![],
        fallback_stages: vec![],
        env,
    }
}

/// From test_native_enable_fallback.py::test_native_mapping_defaults_keep_explicit_comparison_controls
/// (the synthesis half: MINCE default 8, explicit value kept)
#[test]
fn native_synth_vars_default_mince_and_keep_explicit_value() {
    let opts = front_options(FrontEnv::default());
    let vars = synth_vars(&opts, true);
    assert_eq!(vars["AGRV2K_SHARED_CONTROL_MINCE"], "8");
    assert_eq!(vars["AGRV2K_SHARED_CONTROL_ENABLE"], "1");
    assert!(!synth_vars(&opts, false).contains_key("AGRV2K_SHARED_CONTROL_MINCE"));
    let explicit = front_options(FrontEnv::from_vars([(
        "AGRV2K_SHARED_CONTROL_MINCE".to_string(),
        "4".to_string(),
    )]));
    assert_eq!(
        synth_vars(&explicit, true)["AGRV2K_SHARED_CONTROL_MINCE"],
        "4"
    );
}

// ---------------------------------------------------------------- uarch heap

fn typed_design(types: &[&str]) -> Value {
    let cells: Map<String, Value> = types
        .iter()
        .enumerate()
        .map(|(i, t)| (format!("cell_{i}"), json!({"type": t})))
        .collect();
    json!({"modules": {"top": {"cells": cells}}})
}

/// From test_uarch_placer_heap.py::test_mcu_boundary_design_selects_heap_first
#[test]
fn heap_first_for_mcu_boundary_design() {
    assert!(uarch_prefers_heap(&typed_design(&["LUT", "MCU_DIN"])));
}

/// From test_uarch_placer_heap.py::test_existing_more_than_sixteen_cell_dense_boundary_selects_heap
#[test]
fn heap_first_only_above_sixteen_fabric_cells() {
    assert!(!uarch_prefers_heap(&typed_design(&["LUT"; 16])));
    assert!(uarch_prefers_heap(&typed_design(&["LUT"; 17])));
}

// ---------------------------------------------------------------- --pin

fn netlist(cells: Value) -> Value {
    json!({"modules": {"top": {"cells": cells, "netnames": {}, "ports": {}, "attributes": {}}}})
}

/// From test_large_flow_helpers.py::test_uarch_single_slice_pin_sets_exact_bel_and_ignores_ground
#[test]
fn pin_sets_exact_bel_on_the_one_logic_cell_and_ignores_ground() {
    let mut d = netlist(json!({
        "logic": {"type": "LUT", "attributes": {}},
        "$PACKER_GND": {"type": "GENERIC_SLICE", "attributes": {}},
    }));
    assert_eq!(
        pin_uarch_single_slice(&mut d, "X19Y12_SLICE2").unwrap(),
        "logic"
    );
    let cells = cells_of(&d);
    assert_eq!(cells["logic"]["attributes"]["BEL"], "X19Y12_SLICE2");
    assert!(cells["$PACKER_GND"]["attributes"].get("BEL").is_none());
}

/// From test_large_flow_helpers.py::test_uarch_single_slice_pin_rejects_ambiguous_design
#[test]
fn pin_rejects_ambiguous_design() {
    let mut d = netlist(json!({
        "a": {"type": "LUT", "attributes": {}},
        "b": {"type": "LUT", "attributes": {}},
    }));
    let e = err_text(pin_uarch_single_slice(&mut d, "X19Y12_SLICE2"));
    assert!(e.contains("exactly one non-ground"), "{e}");
}

// ---------------------------------------------------------------- direct-D admission

fn admits(d: &Value) -> anyhow::Result<bool> {
    admits_direct_d(d, &DirectDEnv::default(), None)
}

fn tagged_slice(q: i64, bel: Option<&str>) -> Value {
    let mut attrs = json!({"agrv2k_direct_d_feedback": "1"});
    if let Some(b) = bel {
        attrs["BEL"] = json!(b);
    }
    json!({"type": "GENERIC_SLICE", "attributes": attrs,
        "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": ["x", "x", "x", q], "Q": [q]}})
}

fn explicit_cell(metadata: &[(&str, Value)]) -> Value {
    let mut c = tagged_slice(100, None);
    for (k, v) in metadata {
        c["attributes"][*k] = v.clone();
    }
    c
}

fn native_cells(count: usize, declared: usize, base: i64) -> Value {
    let mut cells = Map::new();
    for i in 0..count {
        let q = base + i as i64;
        cells.insert(
            format!("state{i}"),
            json!({"type": "GENERIC_SLICE", "attributes": {
                "agrv2k_direct_d_feedback": "1",
                "agrv2k_direct_d_origin": "qin-pack-inferred-own-q",
                "AGRV2K_NATIVE_DIRECT_D_POOL": "X14Y11_SLICE4_7_V1",
                "AGRV2K_NATIVE_DIRECT_D_COUNT": declared.to_string(),
            }, "port_directions": {"I": "input", "Q": "output"},
                "connections": {"I": ["x", "x", "x", q], "Q": [q]}}),
        );
    }
    Value::Object(cells)
}

fn dd_module(cells: Value, top: bool) -> Value {
    json!({"attributes": if top { json!({"top": 1}) } else { json!({}) },
        "ports": {}, "netnames": {}, "cells": cells})
}

fn modules(list: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in list {
        m.insert(k.into(), v);
    }
    json!({"modules": m})
}

const POOL: [&str; 4] = [
    "X14Y11_SLICE4",
    "X14Y11_SLICE5",
    "X14Y11_SLICE6",
    "X14Y11_SLICE7",
];

/// From test_large_flow_helpers.py::test_direct_d_admission_requires_exact_distinct_qualified_bels
#[test]
fn direct_d_admission_requires_exact_distinct_qualified_bels() {
    assert!(!admits(&netlist(json!({"comb": {"type": "LUT", "attributes": {}}}))).unwrap());
    assert!(
        admits(&netlist(
            json!({"state": tagged_slice(100, Some("X14Y11_SLICE7"))})
        ))
        .unwrap()
    );
    let four: Map<String, Value> = (4..8)
        .map(|i| {
            (
                format!("s{i}"),
                tagged_slice(100 + i, Some(&format!("X14Y11_SLICE{i}"))),
            )
        })
        .collect();
    assert!(admits(&netlist(Value::Object(four))).unwrap());
    for (cells, want) in [
        (json!({"state": tagged_slice(100, None)}), "unbound=state"),
        (
            json!({"a": tagged_slice(100, Some("X14Y11_SLICE4")),
                   "b": tagged_slice(101, Some("X14Y11_SLICE4"))}),
            "duplicate=X14Y11_SLICE4",
        ),
        (
            json!({"state": tagged_slice(100, Some("X15Y8_SLICE12"))}),
            "outside-pool",
        ),
        (
            json!({"state": {"type": "GENERIC_IOB", "attributes": {
                "agrv2k_direct_d_feedback": "1", "BEL": "X14Y11_SLICE7"}}}),
            "wrong-cell-type",
        ),
    ] {
        let e = err_text(admits(&netlist(cells)));
        assert!(e.contains(want), "{want}: {e}");
    }
    let env = DirectDEnv {
        x15y8_s12: true,
        ..Default::default()
    };
    let d = netlist(json!({"state": tagged_slice(100, Some("X15Y8_SLICE12"))}));
    assert!(admits_direct_d(&d, &env, None).unwrap());
}

/// From test_large_flow_helpers.py::test_direct_d_admission_can_use_exact_checkpoint_placements
#[test]
fn direct_d_admission_uses_exact_checkpoint_placements() {
    let source =
        netlist(json!({"state0": tagged_slice(100, None), "state1": tagged_slice(101, None)}));
    let checkpoint = netlist(json!({
        "state0": {"type": "GENERIC_SLICE", "attributes": {"NEXTPNR_BEL": "X14Y11_SLICE4"}},
        "state1": {"type": "GENERIC_SLICE", "attributes": {"NEXTPNR_BEL": "X14Y11_SLICE5"}},
    }));
    assert!(admits_direct_d(&source, &DirectDEnv::default(), Some(&checkpoint)).unwrap());
    assert_eq!(
        direct_d_bels(&source, Some(&checkpoint)).unwrap(),
        ["X14Y11_SLICE4", "X14Y11_SLICE5"]
    );
}

/// From test_large_flow_helpers.py::test_direct_d_checkpoint_uses_only_its_unique_physical_top
#[test]
fn direct_d_checkpoint_uses_only_its_marked_top() {
    let source = modules(vec![
        (
            "source_top",
            dd_module(json!({"state": tagged_slice(100, None)}), true),
        ),
        ("source_template", dd_module(json!({}), false)),
    ]);
    let checkpoint = modules(vec![
        (
            "checkpoint_template",
            dd_module(
                json!({"state": {"type": "GENERIC_SLICE", "attributes": {"NEXTPNR_BEL": "X0Y0_SLICE0"}}}),
                false,
            ),
        ),
        (
            "checkpoint_top",
            dd_module(
                json!({"state": {"type": "GENERIC_SLICE", "attributes": {"NEXTPNR_BEL": "X14Y11_SLICE6"}}}),
                true,
            ),
        ),
    ]);
    assert!(admits_direct_d(&source, &DirectDEnv::default(), Some(&checkpoint)).unwrap());
    assert_eq!(
        direct_d_bels(&source, Some(&checkpoint)).unwrap(),
        ["X14Y11_SLICE6"]
    );
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_reject_multiple_checkpoint_tops
#[test]
fn direct_d_rejects_checkpoint_with_multiple_tops() {
    let source = netlist(json!({"state": tagged_slice(100, None)}));
    let placed =
        json!({"state": {"type": "GENERIC_SLICE", "attributes": {"NEXTPNR_BEL": "X14Y11_SLICE4"}}});
    let checkpoint = modules(vec![
        ("top_a", dd_module(placed.clone(), true)),
        ("top_b", dd_module(placed, true)),
    ]);
    for e in [
        err_text(admits_direct_d(
            &source,
            &DirectDEnv::default(),
            Some(&checkpoint),
        )),
        err_text(direct_d_bels(&source, Some(&checkpoint))),
    ] {
        assert!(e.contains("multiple physical top modules"), "{e}");
    }
}

/// From test_large_flow_helpers.py::test_direct_d_admission_accepts_exact_native_pool_compositions
#[test]
fn direct_d_admits_exact_native_pool_compositions() {
    for count in 1..=3 {
        let d = netlist(native_cells(count, count, 100));
        assert!(admits(&d).unwrap(), "{count}");
        assert_eq!(direct_d_bels(&d, None).unwrap(), POOL);
    }
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_reject_ambiguous_placement_metadata
#[test]
fn direct_d_rejects_ambiguous_placement_metadata_on_either_surface() {
    let cases: Vec<(Vec<(&str, Value)>, &str)> = vec![
        (
            vec![
                ("NEXTPNR_BEL", json!("X14Y11_SLICE4")),
                ("BEL", json!("X0Y0_SLICE0")),
            ],
            "conflicting placement metadata surfaces",
        ),
        (
            vec![
                ("BEL", json!("X0Y0_SLICE0")),
                ("NEXTPNR_BEL", json!("X14Y11_SLICE4")),
            ],
            "conflicting placement metadata surfaces",
        ),
        (
            vec![
                ("NEXTPNR_BEL", json!("X14Y11_SLICE4")),
                ("BEL", json!("X14Y11_SLICE5")),
            ],
            "conflicting placement metadata surfaces",
        ),
        (
            vec![
                ("NEXTPNR_BEL", json!(" x14y11_slice4 ")),
                ("BEL", json!("X14Y11_SLICE5")),
            ],
            "conflicting placement metadata surfaces",
        ),
        (
            vec![("NEXTPNR_BEL", json!("X14Y11_SLICE4")), ("BEL", json!(4))],
            "placement metadata BEL must be a string",
        ),
        (
            vec![
                ("NEXTPNR_BEL", json!("X14Y11_SLICE4")),
                ("bel", json!("X0Y0_SLICE0")),
            ],
            "must use exact casing BEL",
        ),
        (
            vec![
                ("NEXTPNR_BEL", json!("X14Y11_SLICE4")),
                ("BEL", json!("x14y11_slice4")),
            ],
            "multiple identical placement metadata surfaces",
        ),
    ];
    for (metadata, reason) in &cases {
        // Source surface.
        let source = netlist(json!({"state": explicit_cell(metadata)}));
        for e in [
            err_text(admits(&source)),
            err_text(direct_d_bels(&source, None)),
        ] {
            assert!(e.contains(reason), "source {reason}: {e}");
        }
        // Checkpoint surface.
        let source = netlist(json!({"state": explicit_cell(&[])}));
        let mut attrs = Map::new();
        for (k, v) in metadata {
            attrs.insert((*k).into(), v.clone());
        }
        let checkpoint = netlist(json!({"state": {"type": "GENERIC_SLICE", "attributes": attrs}}));
        for e in [
            err_text(admits_direct_d(
                &source,
                &DirectDEnv::default(),
                Some(&checkpoint),
            )),
            err_text(direct_d_bels(&source, Some(&checkpoint))),
        ] {
            assert!(e.contains(reason), "checkpoint {reason}: {e}");
        }
    }
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_normalize_one_unambiguous_placement_surface
#[test]
fn direct_d_normalizes_one_unambiguous_placement_surface() {
    let source = netlist(json!({"state": explicit_cell(&[("BEL", json!(" x14y11_slice4 "))])}));
    assert!(admits(&source).unwrap());
    assert_eq!(direct_d_bels(&source, None).unwrap(), ["X14Y11_SLICE4"]);
    let source = netlist(json!({"state": explicit_cell(&[])}));
    let checkpoint = netlist(json!({"state": {"type": "GENERIC_SLICE",
        "attributes": {"NEXTPNR_BEL": " x14y11_slice4 "}}}));
    assert!(admits_direct_d(&source, &DirectDEnv::default(), Some(&checkpoint)).unwrap());
    assert_eq!(
        direct_d_bels(&source, Some(&checkpoint)).unwrap(),
        ["X14Y11_SLICE4"]
    );
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_reject_cross_surface_placement_conflicts
/// and ::test_direct_d_helpers_reject_matching_cross_surface_placement
#[test]
fn direct_d_rejects_any_source_and_checkpoint_placement_pair() {
    let keys = ["BEL", "NEXTPNR_BEL"];
    for sk in keys {
        for ck in keys {
            let mut pairs = vec![
                (
                    "X14Y11_SLICE4",
                    "X14Y11_SLICE5",
                    "conflicting source/checkpoint placement metadata",
                ),
                (
                    "X14Y11_SLICE4",
                    "X0Y0_SLICE0",
                    "conflicting source/checkpoint placement metadata",
                ),
                (
                    "X0Y0_SLICE0",
                    "X14Y11_SLICE4",
                    "conflicting source/checkpoint placement metadata",
                ),
            ];
            pairs.push((
                " x14y11_slice4 ",
                "X14Y11_SLICE4",
                "multiple identical source/checkpoint placement metadata surfaces",
            ));
            for (sb, cb, want) in pairs {
                let source = netlist(json!({"state": explicit_cell(&[(sk, json!(sb))])}));
                let checkpoint =
                    netlist(json!({"state": {"type": "GENERIC_SLICE", "attributes": {ck: cb}}}));
                for e in [
                    err_text(admits_direct_d(
                        &source,
                        &DirectDEnv::default(),
                        Some(&checkpoint),
                    )),
                    err_text(direct_d_bels(&source, Some(&checkpoint))),
                ] {
                    assert!(e.contains(want), "{sk}={sb} {ck}={cb}: {e}");
                }
            }
        }
    }
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_use_unique_physical_top_and_ignore_templates
#[test]
fn direct_d_counts_only_the_marked_top_not_templates() {
    let d = modules(vec![
        (
            "parameterized_template",
            dd_module(native_cells(4, 3, 1000), false),
        ),
        ("physical_top", dd_module(native_cells(2, 2, 100), true)),
    ]);
    assert!(admits(&d).unwrap());
    assert_eq!(direct_d_bels(&d, None).unwrap(), POOL);
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_retain_unique_largest_module_fallback
#[test]
fn direct_d_falls_back_to_the_unique_largest_module() {
    for reverse in [false, true] {
        let mut list = vec![
            ("small_template", dd_module(native_cells(1, 1, 1000), false)),
            (
                "flattened_physical",
                dd_module(native_cells(2, 2, 100), false),
            ),
        ];
        if reverse {
            list.reverse();
        }
        let d = modules(list);
        assert!(admits(&d).unwrap());
        assert_eq!(direct_d_bels(&d, None).unwrap().len(), 4);
    }
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_use_unique_marked_top_across_equal_size_order
#[test]
fn direct_d_marked_top_wins_an_equal_size_tie() {
    let ordinary =
        json!({"ordinary": {"type": "GENERIC_SLICE", "attributes": {}, "connections": {}}});
    for reverse in [false, true] {
        let mut list = vec![
            ("physical_top", dd_module(native_cells(1, 1, 100), true)),
            ("equal_template", dd_module(ordinary.clone(), false)),
        ];
        if reverse {
            list.reverse();
        }
        let d = modules(list);
        assert!(admits(&d).unwrap());
        assert_eq!(direct_d_bels(&d, None).unwrap().len(), 4);
    }
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_reject_unmarked_qualified_unqualified_size_tie
/// and ::test_direct_d_helpers_reject_multiple_equal_unmarked_qualified_modules
#[test]
fn direct_d_rejects_unmarked_largest_module_ties() {
    let ordinary =
        json!({"ordinary": {"type": "GENERIC_SLICE", "attributes": {}, "connections": {}}});
    for other in [ordinary, native_cells(1, 1, 1000)] {
        for reverse in [false, true] {
            let mut list = vec![
                ("qualified", dd_module(native_cells(1, 1, 100), false)),
                ("other", dd_module(other.clone(), false)),
            ];
            if reverse {
                list.reverse();
            }
            let d = modules(list);
            for e in [err_text(admits(&d)), err_text(direct_d_bels(&d, None))] {
                assert!(e.contains("largest-module tie at 1 cells"), "{e}");
            }
        }
    }
}

/// From test_large_flow_helpers.py::test_direct_d_helpers_reject_multiple_marked_physical_tops
#[test]
fn direct_d_rejects_multiple_marked_tops() {
    let d = modules(vec![
        ("top_a", dd_module(native_cells(1, 1, 100), true)),
        ("top_b", dd_module(native_cells(1, 1, 1000), true)),
    ]);
    for e in [err_text(admits(&d)), err_text(direct_d_bels(&d, None))] {
        assert!(e.contains("multiple physical top modules"), "{e}");
    }
    let e = err_text(physical_top_module(&d, "x").map(|(n, _)| n.clone()));
    assert!(e.contains("multiple physical top modules"), "{e}");
}

/// From test_large_flow_helpers.py::test_direct_d_admission_counts_every_flattened_top_member
#[test]
fn direct_d_counts_every_flattened_top_member() {
    let d = modules(vec![
        ("physical_top", dd_module(native_cells(4, 3, 100), true)),
        ("small_template", dd_module(native_cells(1, 1, 1000), false)),
    ]);
    let e = err_text(admits(&d));
    assert!(e.contains("actual=4"), "{e}");
}

/// From test_large_flow_helpers.py::test_direct_d_admission_accepts_mixed_native_and_explicit_composition
#[test]
fn direct_d_admits_mixed_native_and_explicit_composition() {
    let d = netlist(json!({
        "native": {"type": "GENERIC_SLICE", "attributes": {
            "agrv2k_direct_d_feedback": "1",
            "agrv2k_direct_d_origin": "qin-pack-inferred-own-q",
            "AGRV2K_NATIVE_DIRECT_D_POOL": "X14Y11_SLICE4_7_V1",
            "AGRV2K_NATIVE_DIRECT_D_COUNT": "2"},
            "port_directions": {"I": "input", "Q": "output"},
            "connections": {"I": ["x", "x", "x", 100], "Q": [100]}},
        "explicit": {"type": "GENERIC_SLICE", "attributes": {
            "agrv2k_direct_d_feedback": "1",
            "agrv2k_direct_d_origin": "explicit-qualified-footprint",
            "BEL": "X14Y11_SLICE4"},
            "port_directions": {"I": "input", "Q": "output"},
            "connections": {"I": ["x", "x", "x", 101], "Q": [101]}},
    }));
    assert!(admits(&d).unwrap());
}

fn native_state_with_f() -> Value {
    json!({"type": "GENERIC_SLICE", "attributes": {
        "agrv2k_direct_d_feedback": "1",
        "agrv2k_direct_d_origin": "qin-pack-inferred-own-q",
        "AGRV2K_NATIVE_DIRECT_D_POOL": "X14Y11_SLICE4_7_V1",
        "AGRV2K_NATIVE_DIRECT_D_COUNT": "1"},
        "port_directions": {"I": "input", "Q": "output", "F": "output"},
        "connections": {"I": ["x", "x", "x", 100], "Q": [100], "F": [101]}})
}

/// From test_large_flow_helpers.py::test_direct_d_admission_rejects_forged_external_registered_q_consumer
#[test]
fn direct_d_rejects_any_external_registered_q_consumer() {
    for (ty, port, dir) in [
        ("GENERIC_SLICE", "I", Some("input")),
        ("MCU_DOUT", "DOUT", Some("input")),
        ("FORGED_OBSERVER", "DIN", None),
        ("FORGED_OBSERVER", "DIN", Some("output")),
    ] {
        let mut observer = json!({"type": ty, "attributes": {}, "port_directions": {},
            "connections": {port: [100]}});
        if let Some(dir) = dir {
            observer["port_directions"][port] = json!(dir);
        }
        let d = netlist(json!({"state": native_state_with_f(), "observer": observer.clone()}));
        let e = err_text(admits(&d));
        assert!(e.contains("registered Q must be local-only"), "{ty}: {e}");
        observer["connections"][port] = json!([101]);
        let d = netlist(json!({"state": native_state_with_f(), "observer": observer}));
        assert!(admits(&d).unwrap(), "{ty}");
    }
}

/// From test_large_flow_helpers.py::test_direct_d_admission_rejects_registered_q_top_port
#[test]
fn direct_d_rejects_registered_q_on_a_top_port() {
    for dir in [Some("input"), Some("output"), Some("inout"), None] {
        let mut d = netlist(json!({"state": native_state_with_f()}));
        let mut port = json!({"bits": [100]});
        if let Some(dir) = dir {
            port["direction"] = json!(dir);
        }
        d["modules"]["top"]["ports"]["observed_q"] = port;
        let e = err_text(admits(&d));
        assert!(
            e.contains("registered Q must be local-only"),
            "{dir:?}: {e}"
        );
        d["modules"]["top"]["ports"]["observed_q"]["bits"] = json!([101]);
        assert!(admits(&d).unwrap(), "{dir:?}");
    }
}

/// From test_large_flow_helpers.py::test_direct_d_admission_rejects_malformed_native_pool_metadata
#[test]
fn direct_d_rejects_malformed_native_pool_metadata() {
    for (key, value, want) in [
        ("AGRV2K_NATIVE_DIRECT_D_COUNT", "4", "bad-count"),
        ("AGRV2K_NATIVE_DIRECT_D_POOL", "forged", "unknown-pool"),
        ("agrv2k_direct_d_origin", "explicit", "bad-origin"),
        ("BEL", "X14Y11_SLICE7", "fixed-native"),
    ] {
        let mut cells = native_cells(1, 1, 100);
        cells["state0"]["attributes"][key] = json!(value);
        let e = err_text(admits(&netlist(cells)));
        assert!(e.contains(want), "{want}: {e}");
    }
}

// ---------------------------------------------------------------- PLL ratio

/// From test_large_flow_helpers.py::test_build_frequency_selects_the_same_qualified_pll
/// (the PLL half: 10/8 is qualified, 25/16 is refused)
#[test]
fn pll_ratio_admission_matches_the_build_frequency_contract() {
    use weird_agrv2k::options::Options;
    use weird_agrv2k::pll::require_supported_ratio;
    let opts = Options::new();
    require_supported_ratio(10, 8, &opts).unwrap();
    require_supported_ratio(25, 8, &opts).unwrap();
    let e = err_text(require_supported_ratio(25, 16, &opts));
    assert!(e.contains("unsupported PLL ratio"), "{e}");
}

/// From test_large_flow_helpers.py::test_direct_d_top_selection_matches_flat_public_build_structure
/// (one of the four qualification checkpoints)
#[test]
fn direct_d_top_selection_matches_a_flat_public_build() {
    let text =
        manifest("tests/fixtures/parity/front_build/passes/mcu_ahb_public16_exact_map_routed.json");
    let d: Value = serde_json::from_str(&text).unwrap();
    let (name, module) = physical_top_module(&d, "mcu_ahb_public16").unwrap();
    assert_eq!(name, "top");
    let mark = match &module["attributes"]["top"] {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    assert!(mark == "1" || mark == TOP_MARK, "{mark}");
    for cell in module["cells"].as_object().unwrap().values() {
        let surfaces: Vec<&String> = cell["attributes"]
            .as_object()
            .into_iter()
            .flat_map(|a| a.keys())
            .filter(|k| matches!(k.to_uppercase().as_str(), "BEL" | "NEXTPNR_BEL"))
            .collect();
        assert!(surfaces.len() <= 1);
        assert!(surfaces.iter().all(|k| *k == "BEL" || *k == "NEXTPNR_BEL"));
    }
}
