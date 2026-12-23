//! Behaviour carried over from the reference engine's `qin_pack.py` tests (`test_qin_pack.py`) and the
//! cycle-level local-Qin checks (`test_local_qin.py`): registered feedback,
//! pad-input wrapping and permutation, and the BRAM input passes.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use weird_agrv2k::Options;
use weird_agrv2k::cells::CellMap;
use weird_agrv2k::data::Data;
use weird_agrv2k::front::checks::{DirectDEnv, admits_direct_d};
use weird_agrv2k::front::qin::{
    NARROW_WRITE_WINDOWS, QinEnv, REPLICATION_EXEMPT_WIDTH, expand_uniform_bram_init,
    lower_local_qin_feedback, permute_pad_inputs_high, permute_reads_to_input_d,
    permute_selffb_to_input_d, qin_pack, replicate_narrow_bram_write_datain,
    split_shared_qualified_bram_inputs, wrap_pad_dff_inputs,
};
use weird_agrv2k::logic::control_encode::slice_bypass_bit;
use weird_agrv2k::logic::register_input::validate_module_register_inputs;
use weird_agrv2k::logic::shared_control::validate_module_shared_controls;
use weird_agrv2k::logic::shared_control_graph::{prepare, slice_lines_from_module};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data");
const CHIPDB: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/chipdb");

/// Run one sub-pass the way its Python file-rewriting wrapper does: the
/// netlist only changes when the pass would have written it.
fn run(
    d: &mut Value,
    pass: impl FnOnce(&mut Value) -> anyhow::Result<(usize, bool)>,
) -> anyhow::Result<usize> {
    let backup = d.clone();
    let (count, write) = pass(d)?;
    if !write {
        *d = backup;
    }
    Ok(count)
}

fn env() -> QinEnv {
    QinEnv::default()
}

fn native_enable_env() -> QinEnv {
    QinEnv {
        native_enable_local_qin: Some("1".into()),
        shared_control_enable: Some("1".into()),
        ..QinEnv::default()
    }
}

fn lower(d: &mut Value, e: &QinEnv) -> anyhow::Result<usize> {
    run(d, |d| lower_local_qin_feedback(d, e))
}

fn selffb(d: &mut Value) -> usize {
    run(d, permute_selffb_to_input_d).unwrap()
}

fn reads(d: &mut Value) -> usize {
    run(d, permute_reads_to_input_d).unwrap()
}

fn pads_high(d: &mut Value, e: &QinEnv) -> anyhow::Result<usize> {
    run(d, |d| permute_pad_inputs_high(d, e))
}

fn cells(d: &Value) -> &Map<String, Value> {
    d["modules"]["top"]["cells"].as_object().unwrap()
}

fn cells_mut(d: &mut Value) -> &mut Map<String, Value> {
    d["modules"]["top"]["cells"].as_object_mut().unwrap()
}

#[track_caller]
fn err_text<T: std::fmt::Debug>(result: anyhow::Result<T>) -> String {
    format!("{:#}", result.expect_err("expected an error"))
}

fn init_of(cell: &Value) -> u32 {
    u32::from_str_radix(cell["parameters"]["INIT"].as_str().unwrap(), 2).unwrap()
}

fn self_feedback_netlist(extra_input: Value) -> Value {
    json!({"modules": {"top": {"cells": {
        "lut": {
            "type": "LUT", "parameters": {"INIT": "0101010101010101"},
            "attributes": {},
            "connections": {"I": [5, extra_input, "0", "0"], "Q": [6]},
        },
        "ff": {"type": "DFF", "connections": {"D": [6], "Q": [5]}},
    }}}})
}

fn add_feedback_cells(data: &mut Value, count: i64) {
    let cells = cells_mut(data);
    for ordinal in 2..=count {
        let (q, d) = (ordinal * 10 - 5, ordinal * 10 - 4);
        cells.insert(
            format!("lut{ordinal}"),
            json!({"type": "LUT", "parameters": {"INIT": "0101010101010101"},
                   "attributes": {}, "connections": {"I": [q, "0", "0", "0"], "Q": [d]}}),
        );
        cells.insert(
            format!("ff{ordinal}"),
            json!({"type": "DFF", "connections": {"D": [d], "Q": [q]}}),
        );
    }
}

fn dffe_feedback_netlist(extra_port: Option<&str>) -> Value {
    let mut data = self_feedback_netlist(json!("0"));
    cells_mut(&mut data).insert(
        "ff".into(),
        json!({
            "type": "DFFE",
            "attributes": {"AGRV2K_SHARED_CONTROL_MODE": "CLOCK_ENABLE_POS",
                           "AGRV2K_ENABLE_GROUP_ID": "0123456789abcdef"},
            "port_directions": {"CLK": "input", "EN": "input", "D": "input", "Q": "output"},
            "connections": {"CLK": [1], "EN": [7], "D": [6], "Q": [5]},
        }),
    );
    if let Some(port) = extra_port {
        cells_mut(&mut data)["ff"]["connections"][port] = json!([9]);
    }
    data
}

/// Evaluate a LUT's INIT at the row its inputs select.
fn lut_value(inputs: &[Value], init: u32, value_of: impl Fn(&Value) -> u32) -> u32 {
    let row: u32 = inputs
        .iter()
        .enumerate()
        .map(|(i, b)| value_of(b) << i)
        .sum();
    (init >> row) & 1
}

// ---------------------------------------------------------------------------
// lower_local_qin_feedback
// ---------------------------------------------------------------------------

/// From test_qin_pack.py::test_async_clear_feedback_preserves_truth_table_clock_and_reset
#[test]
fn async_clear_feedback_preserves_truth_table_clock_and_reset() {
    let e = QinEnv {
        shared_control_async_clear: Some("1".into()),
        ..QinEnv::default()
    };
    for axis in 0..4 {
        let mut inputs = vec![10, 11, 12, 13];
        inputs[axis] = 5;
        let init: u32 = 0x39A6;
        let mut data = self_feedback_netlist(json!("0"));
        let ff = json!({"type": "$_DFF_PP0_",
                        "connections": {"C": [1], "R": [2], "D": [6], "Q": [5]}});
        {
            let c = cells_mut(&mut data);
            c["lut"]["connections"]["I"] = json!(inputs);
            c["lut"]["parameters"]["INIT"] = json!(format!("{init:016b}"));
            c.insert("ff".into(), ff.clone());
        }
        assert_eq!(lower(&mut data, &e).unwrap(), 1, "axis {axis}");
        let transformed = cells(&data).clone();
        assert_eq!(transformed["ff"], ff);
        let lut = &transformed["lut"];
        assert_eq!(lut["connections"]["I"][2], 5);
        let new_init = init_of(lut);
        let new_inputs = lut["connections"]["I"].as_array().unwrap();
        for assignment in 0..16u32 {
            let value: HashMap<i64, u32> = inputs
                .iter()
                .enumerate()
                .map(|(i, n)| (*n, (assignment >> i) & 1))
                .collect();
            assert_eq!(
                (init >> assignment) & 1,
                lut_value(new_inputs, new_init, |b| value[&b.as_i64().unwrap()]),
            );
        }
        assert_eq!(lower(&mut data, &e).unwrap(), 1);
        assert_eq!(cells(&data), &transformed);
        reads(&mut data);
        pads_high(&mut data, &env()).unwrap();
        assert_eq!(cells(&data)["lut"], transformed["lut"]);
    }
}

/// From test_qin_pack.py::test_async_clear_feedback_requires_admitted_mode
#[test]
fn async_clear_feedback_requires_admitted_mode() {
    let mut data = self_feedback_netlist(json!("0"));
    cells_mut(&mut data).insert(
        "ff".into(),
        json!({"type": "$_DFF_PP0_", "connections": {"C": [1], "R": [2], "D": [6], "Q": [5]}}),
    );
    let original = data.clone();
    assert_eq!(lower(&mut data, &env()).unwrap(), 0);
    assert_eq!(data, original);
}

/// From test_qin_pack.py::test_native_enable_local_qin_is_default_off_and_preserves_dffe
#[test]
fn native_enable_local_qin_is_default_off_and_preserves_dffe() {
    let mut data = dffe_feedback_netlist(None);
    assert_eq!(lower(&mut data, &env()).unwrap(), 0);
    assert_eq!(cells(&data)["ff"]["type"], "DFFE");
}

/// From test_qin_pack.py::test_native_enable_local_qin_zero_flag_is_off
#[test]
fn native_enable_local_qin_zero_flag_is_off() {
    for which in 0..2 {
        let mut e = native_enable_env();
        if which == 0 {
            e.native_enable_local_qin = Some("0".into());
        } else {
            e.shared_control_enable = Some("0".into());
        }
        let mut data = dffe_feedback_netlist(None);
        assert_eq!(lower(&mut data, &e).unwrap(), 0);
    }
}

/// From test_qin_pack.py::test_native_enable_local_qin_rejects_non_boolean_flags
#[test]
fn native_enable_local_qin_rejects_non_boolean_flags() {
    for (which, name) in [
        (0, "AGRV2K_NATIVE_ENABLE_LOCAL_QIN"),
        (1, "AGRV2K_SHARED_CONTROL_ENABLE"),
    ] {
        let mut e = native_enable_env();
        if which == 0 {
            e.native_enable_local_qin = Some("yes".into());
        } else {
            e.shared_control_enable = Some("yes".into());
        }
        let mut data = dffe_feedback_netlist(None);
        let text = err_text(lower(&mut data, &e));
        assert!(text.contains("must be 0 or 1"), "{name}: {text}");
    }
}

/// From test_qin_pack.py::test_native_enable_local_qin_keeps_enable_and_external_lut_observer
#[test]
fn native_enable_local_qin_keeps_enable_and_external_lut_observer() {
    let mut data = dffe_feedback_netlist(None);
    cells_mut(&mut data).insert(
        "observer".into(),
        json!({"type": "MCU_DOUT", "port_directions": {"DOUT": "input"},
               "connections": {"DOUT": [6]}}),
    );
    assert_eq!(lower(&mut data, &native_enable_env()).unwrap(), 1);
    let c = cells(&data);
    let (state, lut) = (&c["ff"], &c["lut"]);
    assert_eq!(state["type"], "DFFE");
    assert_eq!(state["connections"]["EN"], json!([7]));
    assert_eq!(
        state["attributes"]["AGRV2K_ENABLE_GROUP_ID"],
        "0123456789abcdef"
    );
    assert_eq!(lut["connections"]["I"][2], 5);
    assert_eq!(lut["attributes"]["agrv2k_local_qin_feedback"], "1");
    assert_eq!(c["observer"]["connections"]["DOUT"], json!([6]));
    assert_ne!(state["connections"]["D"], json!([6]));
    let copies: Vec<&Value> = c
        .iter()
        .filter(|(n, _)| n.starts_with("$local_qin_observer$"))
        .map(|(_, v)| v)
        .collect();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0]["connections"]["Q"], json!([6]));
}

/// From test_qin_pack.py::test_native_enable_local_qin_leaves_unrelated_constant_d_dffe_untouched
#[test]
fn native_enable_local_qin_leaves_unrelated_constant_d_dffe_untouched() {
    let mut data = dffe_feedback_netlist(None);
    cells_mut(&mut data).insert(
        "constant".into(),
        json!({
            "type": "DFFE", "attributes": {"AGRV2K_SHARED_CONTROL_MODE": "CLOCK_ENABLE_POS"},
            "port_directions": {"CLK": "input", "EN": "input", "D": "input", "Q": "output"},
            "connections": {"CLK": [1], "EN": [7], "D": ["0"], "Q": [30]},
        }),
    );
    assert_eq!(lower(&mut data, &native_enable_env()).unwrap(), 1);
    let constant = &cells(&data)["constant"];
    assert_eq!(constant["connections"]["D"], json!(["0"]));
    assert_eq!(constant["connections"]["Q"], json!([30]));
}

/// From test_qin_pack.py::test_native_enable_local_qin_rejects_malformed_dffe
#[test]
fn native_enable_local_qin_rejects_malformed_dffe() {
    let mut data = dffe_feedback_netlist(None);
    cells_mut(&mut data)["ff"]["connections"]["EN"] = json!(["1"]);
    let text = err_text(lower(&mut data, &native_enable_env()));
    assert!(text.contains("scalar integer DFFE.EN"), "{text}");

    let mut data = dffe_feedback_netlist(Some("ARST"));
    let text = err_text(lower(&mut data, &native_enable_env()));
    assert!(text.contains("reset/control"), "{text}");
}

// ---------------------------------------------------------------------------
// permute_selffb_to_inputD
// ---------------------------------------------------------------------------

/// From test_qin_pack.py::test_self_feedback_is_lowered_to_direct_input_d
#[test]
fn self_feedback_is_lowered_to_direct_input_d() {
    let mut data = self_feedback_netlist(json!("0"));
    assert_eq!(selffb(&mut data), 1);
    let lut = &cells(&data)["lut"];
    assert_eq!(lut["connections"]["I"], json!(["0", "0", "0", 5]));
    assert_eq!(lut["parameters"]["INIT"], "0000000011111111");
    let a = &lut["attributes"];
    assert_eq!(a["agrv2k_direct_d_feedback"], "1");
    assert_eq!(a["agrv2k_direct_d_origin"], "qin-pack-inferred-own-q");
    assert!(a.get("BEL").is_none());
    assert_eq!(a["AGRV2K_NATIVE_DIRECT_D_POOL"], "X14Y11_SLICE4_7_V1");
    assert_eq!(a["AGRV2K_NATIVE_DIRECT_D_COUNT"], "1");
    assert_eq!(selffb(&mut data), 0);
}

/// From test_qin_pack.py::test_single_direct_d_feedback_observes_lut_f_but_keeps_q_local
#[test]
fn single_direct_d_feedback_observes_lut_f_but_keeps_q_local() {
    let mut data = self_feedback_netlist(json!("0"));
    cells_mut(&mut data).insert(
        "observer".into(),
        json!({"type": "MCU_DOUT", "port_directions": {"DOUT": "input"},
               "connections": {"DOUT": [5]}}),
    );
    assert_eq!(selffb(&mut data), 1);
    let c = cells(&data);
    assert_eq!(c["lut"]["connections"]["I"][3], 5);
    assert_eq!(c["observer"]["connections"]["DOUT"], json!([6]));
    assert_eq!(c["lut"]["attributes"]["agrv2k_direct_d_observe_f"], "1");
}

fn selffb_with_attrs(attrs: Value) -> Value {
    let mut data = self_feedback_netlist(json!("0"));
    cells_mut(&mut data)["lut"]["attributes"] = attrs;
    selffb(&mut data);
    cells(&data)["lut"]["attributes"].clone()
}

/// From test_qin_pack.py::test_existing_direct_d_provenance_is_preserved
#[test]
fn existing_direct_d_provenance_is_preserved() {
    let a = selffb_with_attrs(json!({
        "agrv2k_direct_d_feedback": "1",
        "agrv2k_direct_d_origin": "explicit-qualified-footprint",
        "BEL": "X14Y11_SLICE4",
    }));
    assert_eq!(a["agrv2k_direct_d_origin"], "explicit-qualified-footprint");
    assert_eq!(a["BEL"], "X14Y11_SLICE4");
}

/// From test_qin_pack.py::test_unbound_explicit_direct_d_provenance_cannot_gain_native_capability
#[test]
fn unbound_explicit_direct_d_provenance_cannot_gain_native_capability() {
    let a = selffb_with_attrs(json!({
        "agrv2k_direct_d_feedback": "1",
        "agrv2k_direct_d_origin": "explicit-qualified-footprint",
    }));
    assert_eq!(a["agrv2k_direct_d_origin"], "explicit-qualified-footprint");
    assert!(a.get("AGRV2K_NATIVE_DIRECT_D_POOL").is_none());
}

/// From test_qin_pack.py::test_original_user_direct_d_bel_is_preserved_without_internal_provenance
#[test]
fn original_user_direct_d_bel_is_preserved_without_internal_provenance() {
    let a = selffb_with_attrs(json!({"BEL": "X14Y11_SLICE6"}));
    assert_eq!(a["BEL"], "X14Y11_SLICE6");
    assert!(a.get("AGRV2K_NATIVE_DIRECT_D_POOL").is_none());
}

/// From test_qin_pack.py::test_n5_3_generated_singleton_lock_is_retired_on_idempotent_upgrade
#[test]
fn generated_singleton_lock_is_retired_on_idempotent_upgrade() {
    let a = selffb_with_attrs(json!({
        "agrv2k_direct_d_feedback": "1",
        "agrv2k_direct_d_origin": "qin-pack-inferred-own-q",
        "BEL": "X14Y11_SLICE7",
    }));
    assert!(a.get("BEL").is_none());
    assert_eq!(a["AGRV2K_NATIVE_DIRECT_D_COUNT"], "1");
}

/// From test_qin_pack.py::test_multiple_direct_d_feedback_cells_are_not_auto_placed
#[test]
fn multiple_direct_d_feedback_cells_are_not_auto_placed() {
    let mut data = self_feedback_netlist(json!("0"));
    add_feedback_cells(&mut data, 2);
    cells_mut(&mut data).insert(
        "observer".into(),
        json!({"type": "SINK", "port_directions": {"I": "input"}, "connections": {"I": [5, 15]}}),
    );
    assert_eq!(selffb(&mut data), 2);
    let c = cells(&data);
    for name in ["lut", "lut2"] {
        let a = &c[name]["attributes"];
        assert!(a.get("BEL").is_none(), "{name}");
        assert_eq!(a["agrv2k_direct_d_origin"], "qin-pack-inferred-own-q");
        assert_eq!(a["AGRV2K_NATIVE_DIRECT_D_POOL"], "X14Y11_SLICE4_7_V1");
        assert_eq!(a["AGRV2K_NATIVE_DIRECT_D_COUNT"], "2");
        assert_eq!(a["agrv2k_direct_d_observe_f"], "1");
    }
    assert_eq!(c["observer"]["connections"]["I"], json!([6, 16]));
}

/// From test_qin_pack.py::test_three_direct_d_feedback_cells_receive_one_native_composition
/// (the `externalize_multi_selffb` no-op assertion is skipped: no such Rust pass)
#[test]
fn three_direct_d_feedback_cells_receive_one_native_composition() {
    let mut data = self_feedback_netlist(json!("0"));
    add_feedback_cells(&mut data, 3);
    cells_mut(&mut data).insert(
        "observer".into(),
        json!({"type": "SINK", "port_directions": {"I": "input"},
               "connections": {"I": [5, 15, 25]}}),
    );
    assert_eq!(selffb(&mut data), 3);
    let c = cells(&data);
    assert_eq!(c["observer"]["connections"]["I"], json!([6, 16, 26]));
    for (name, q) in [("lut", 5), ("lut2", 15), ("lut3", 25)] {
        let a = &c[name]["attributes"];
        assert_eq!(c[name]["connections"]["I"][3], q);
        assert_eq!(a["AGRV2K_NATIVE_DIRECT_D_COUNT"], "3");
        assert_eq!(a["agrv2k_direct_d_observe_f"], "1");
        assert!(a.get("BEL").is_none());
    }
}

/// From test_qin_pack.py::test_native_direct_d_feedback_moves_top_port_observation_to_f
#[test]
fn native_direct_d_feedback_moves_top_port_observation_to_f() {
    for direction in ["output", "inout"] {
        for count in 1..=3i64 {
            let mut data = self_feedback_netlist(json!("0"));
            add_feedback_cells(&mut data, count);
            let q_bits: Vec<i64> = std::iter::once(5)
                .chain((2..=count).map(|o| o * 10 - 5))
                .collect();
            let f_bits: Vec<i64> = std::iter::once(6)
                .chain((2..=count).map(|o| o * 10 - 4))
                .collect();
            data["modules"]["top"]["ports"] =
                json!({"observed_state": {"direction": direction, "bits": q_bits}});
            assert_eq!(selffb(&mut data), count as usize);
            let module = &data["modules"]["top"];
            assert_eq!(module["ports"]["observed_state"]["bits"], json!(f_bits));
            let members =
                std::iter::once("lut".to_string()).chain((2..=count).map(|o| format!("lut{o}")));
            for name in members {
                assert_eq!(
                    module["cells"][&name]["attributes"]["agrv2k_direct_d_observe_f"],
                    "1"
                );
            }
            assert!(
                admits_direct_d(&data, &DirectDEnv::default(), None).unwrap(),
                "{direction} {count}"
            );
        }
    }
}

/// From test_qin_pack.py::test_native_direct_d_feedback_does_not_rewrite_input_port_forgery
#[test]
fn native_direct_d_feedback_does_not_rewrite_input_port_forgery() {
    let mut data = self_feedback_netlist(json!("0"));
    data["modules"]["top"]["ports"] =
        json!({"contradictory_input": {"direction": "input", "bits": [5]}});
    assert_eq!(selffb(&mut data), 1);
    assert_eq!(
        data["modules"]["top"]["ports"]["contradictory_input"]["bits"],
        json!([5])
    );
    let text = err_text(admits_direct_d(&data, &DirectDEnv::default(), None));
    assert!(text.contains("registered Q must be local-only"), "{text}");
}

/// From test_qin_pack.py::test_qin_cli_uses_internal_c_feedback_without_native_pool_limit
#[test]
fn qin_pack_uses_internal_c_feedback_without_native_pool_limit() {
    for count in [1, 2, 3, 4, 16] {
        let mut data = self_feedback_netlist(json!("0"));
        add_feedback_cells(&mut data, count);
        qin_pack(&mut data, &env()).unwrap();
        let c = cells(&data);
        let members: Vec<&Value> = c.values().filter(|v| v["type"] == "LUT").collect();
        assert_eq!(members.len(), count as usize);
        for m in &members {
            assert_eq!(m["attributes"]["agrv2k_local_qin_feedback"], "1");
            assert_eq!(init_of(m), 0x0f0f);
        }
        assert!(
            c.values()
                .all(|v| v["attributes"].get("AGRV2K_NATIVE_DIRECT_D_POOL").is_none())
        );
    }
}

/// From test_qin_pack.py::test_other_cell_read_does_not_displace_direct_d_feedback
#[test]
fn other_cell_read_does_not_displace_direct_d_feedback() {
    let mut data = self_feedback_netlist(json!(8));
    cells_mut(&mut data).insert(
        "producer".into(),
        json!({"type": "LUT", "connections": {"I": ["0", "0", "0", "0"], "Q": [8]},
               "parameters": {"INIT": "0000000000000000"}}),
    );
    assert_eq!(selffb(&mut data), 1);
    assert_eq!(reads(&mut data), 0);
    assert_eq!(cells(&data)["lut"]["connections"]["I"][3], 5);
}

// ---------------------------------------------------------------------------
// Pad inputs and carry endpoints
// ---------------------------------------------------------------------------

/// From test_qin_pack.py::test_registered_pad_input_is_wrapped_and_moved_to_input_d
#[test]
fn registered_pad_input_is_wrapped_and_moved_to_input_d() {
    let mut data = json!({"modules": {"top": {"cells": {
        "pad": {
            "type": "GENERIC_IOB", "parameters": {}, "attributes": {},
            "port_directions": {"O": "output", "PAD": "inout"},
            "connections": {"O": [2], "PAD": [3]},
        },
        "ff": {
            "type": "DFF", "parameters": {}, "attributes": {},
            "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
            "connections": {"CLK": [4], "D": [2], "Q": [5]},
        },
    }}}});
    assert_eq!(run(&mut data, wrap_pad_dff_inputs).unwrap(), 1);
    assert_eq!(pads_high(&mut data, &env()).unwrap(), 1);
    let c = cells(&data);
    let lut = c
        .values()
        .find(|v| v["attributes"]["agrv2k_registered_pad_input"] == "1")
        .unwrap();
    assert_eq!(lut["connections"]["I"], json!(["0", "0", "0", 2]));
    assert_eq!(c["ff"]["connections"]["D"], lut["connections"]["Q"]);
    let init = init_of(lut);
    for row in 0..16 {
        assert_eq!((init >> row) & 1, (row >> 3) & 1);
    }
}

fn pcf_env(pcf: Value) -> QinEnv {
    QinEnv {
        pcf_json: Some(pcf.to_string()),
        data: Some(CHIPDB.into()),
        ..QinEnv::default()
    }
}

/// From test_qin_pack.py::test_left_pad_exact_pin_permutation_preserves_full_lut_truth
#[test]
fn left_pad_exact_pin_permutation_preserves_full_lut_truth() {
    for (pin, target) in [("PIN_25", 1), ("PIN_26", 2), ("PIN_27", 2), ("PIN_28", 3)] {
        let initial_inputs = [10i64, 11, 12, 13];
        let initial_init = "0110100110010110";
        let mut data = json!({"modules": {"top": {"cells": {
            "$iopadmap$top.left": {"type": "GENERIC_IOB", "connections": {"O": [10]}},
            "top1": {"type": "GENERIC_IOB", "connections": {"O": [11]}},
            "top2": {"type": "GENERIC_IOB", "connections": {"O": [12]}},
            "top3": {"type": "GENERIC_IOB", "connections": {"O": [13]}},
            "lut": {"type": "LUT", "parameters": {"INIT": initial_init},
                    "connections": {"I": initial_inputs, "Q": [14]}},
        }}}});
        let e = pcf_env(json!({"left": pin}));
        assert!(pads_high(&mut data, &e).unwrap() > 0, "{pin}");
        let lut = cells(&data)["lut"].clone();
        let inputs = lut["connections"]["I"].as_array().unwrap();
        assert_eq!(inputs[target], 10, "{pin}");
        let old_init = u32::from_str_radix(initial_init, 2).unwrap();
        let new_init = init_of(&lut);
        let old_inputs: Vec<Value> = initial_inputs.iter().map(|n| json!(n)).collect();
        for value in 0..16u32 {
            let of = |b: &Value| (value >> (b.as_i64().unwrap() - 10)) & 1;
            assert_eq!(
                lut_value(&old_inputs, old_init, of),
                lut_value(inputs, new_init, of),
                "{pin} row {value}"
            );
        }
        assert_eq!(pads_high(&mut data, &e).unwrap(), 0);
    }
}

/// From test_qin_pack.py::test_left_pad_exact_pin_collision_fails_closed
#[test]
fn left_pad_exact_pin_collision_fails_closed() {
    let mut data = json!({"modules": {"top": {"cells": {
        "$iopadmap$top.a": {"type": "GENERIC_IOB", "connections": {"O": [10]}},
        "$iopadmap$top.b": {"type": "GENERIC_IOB", "connections": {"O": [11]}},
        "lut": {"type": "LUT", "parameters": {"INIT": "0000000000000000"},
                "connections": {"I": [10, 11, "0", "0"], "Q": [12]}},
    }}}});
    let e = pcf_env(json!({"a": "PIN_26", "b": "PIN_27"}));
    let text = err_text(pads_high(&mut data, &e));
    assert!(text.contains("same LUT target pin"), "{text}");
}

/// From test_qin_pack.py::test_top_pad_exact_pin_permutation_uses_characterized_target
#[test]
fn top_pad_exact_pin_permutation_uses_characterized_target() {
    let mut data = json!({"modules": {"top": {"cells": {
        "$iopadmap$top.pin_in": {"type": "GENERIC_IOB", "connections": {"O": [10]}},
        "lut": {"type": "LUT", "parameters": {"INIT": "0101010101010101"},
                "connections": {"I": [10, "0", "0", "0"], "Q": [11]}},
    }}}});
    let e = pcf_env(json!({"pin_in": "PIN_12"}));
    assert_eq!(pads_high(&mut data, &e).unwrap(), 1);
    let lut = &cells(&data)["lut"];
    assert_eq!(lut["connections"]["I"][2], 10);
    let init = init_of(lut);
    for row in 0..16 {
        assert_eq!((init >> row) & 1, 1 - ((row >> 2) & 1));
    }
}

/// From test_qin_pack.py::test_non_pad_dff_is_unchanged
#[test]
fn non_pad_dff_is_unchanged() {
    let original = json!({"modules": {"top": {"cells": {
        "ff": {"type": "DFF", "connections": {"CLK": [2], "D": [3], "Q": [4]}}
    }}}});
    let mut data = original.clone();
    assert_eq!(run(&mut data, wrap_pad_dff_inputs).unwrap(), 0);
    assert_eq!(data, original);
}

/// From test_qin_pack.py::test_existing_pad_lut_gets_explicit_second_sync_stage
#[test]
fn existing_pad_lut_gets_explicit_second_sync_stage() {
    let mut data = json!({"modules": {"top": {"cells": {
        "pad": {"type": "GENERIC_IOB", "connections": {"O": [10]}},
        "pad_lut": {"type": "LUT", "attributes": {},
                    "parameters": {"INIT": "1010101010101010"},
                    "connections": {"I": [10, "0", "0", "0"], "Q": [11]}},
        "sync0": {"type": "DFF", "connections": {"D": [11], "Q": [12]}},
        "sync1": {"type": "DFF", "connections": {"D": [12], "Q": [13]}},
    }}}});
    assert_eq!(run(&mut data, wrap_pad_dff_inputs).unwrap(), 1);
    let c = cells(&data);
    assert_eq!(
        c["pad_lut"]["attributes"]["agrv2k_pad_sync_stage"],
        "stage1"
    );
    let stage2: Vec<&Value> = c
        .values()
        .filter(|v| v["attributes"]["agrv2k_pad_sync_stage"] == "stage2")
        .collect();
    assert_eq!(stage2.len(), 1);
    assert_eq!(
        c["sync1"]["connections"]["D"],
        stage2[0]["connections"]["Q"]
    );
}

fn carry() -> Value {
    json!({"type": "AG32_FA",
           "connections": {"A": [2], "B": [3], "CIN": [4], "SUM": [5], "COUT": [6]}})
}

/// From test_qin_pack.py::test_carry_endpoint_read_is_moved_to_input_d
#[test]
fn carry_endpoint_read_is_moved_to_input_d() {
    let mut data = json!({"modules": {"top": {"cells": {
        "carry": carry(),
        "consumer": {"type": "LUT", "parameters": {"INIT": "1010101010101010"},
                     "connections": {"I": [6, "0", "0", "0"], "Q": [7]}},
    }}}});
    assert_eq!(reads(&mut data), 1);
    assert_eq!(
        cells(&data)["consumer"]["connections"]["I"],
        json!(["0", "0", "0", 6])
    );
}

/// From test_qin_pack.py::test_carry_endpoint_direct_dff_is_wrapped_then_moved
#[test]
fn carry_endpoint_direct_dff_is_wrapped_then_moved() {
    let mut data = json!({"modules": {"top": {"cells": {
        "carry": carry(),
        "ff": {"type": "DFF", "connections": {"CLK": [7], "D": [6], "Q": [8]}},
    }}}});
    assert_eq!(run(&mut data, wrap_pad_dff_inputs).unwrap(), 1);
    assert_eq!(reads(&mut data), 1);
    let c = cells(&data);
    let lut = c.values().find(|v| v["type"] == "LUT").unwrap();
    assert_eq!(lut["connections"]["I"], json!(["0", "0", "0", 6]));
    assert_eq!(c["ff"]["connections"]["D"], lut["connections"]["Q"]);
}

// ---------------------------------------------------------------------------
// BRAM input passes
// ---------------------------------------------------------------------------

/// From test_qin_pack.py::test_uniform_narrow_bram_init_fills_only_unambiguous_physical_bits
#[test]
fn uniform_narrow_bram_init_fills_only_unambiguous_physical_bits() {
    let mut data = json!({"modules": {"top": {"cells": {
        "ones": {"type": "ALTA_BRAM9K", "parameters": {"INIT_VAL": "1x1x"}},
        "zeros": {"type": "ALTA_BRAM9K", "parameters": {"INIT_VAL": "x00x"}},
        "pattern": {"type": "ALTA_BRAM9K", "parameters": {"INIT_VAL": "10xx"}},
    }}}});
    assert_eq!(run(&mut data, expand_uniform_bram_init).unwrap(), 4);
    let c = cells(&data);
    assert_eq!(c["ones"]["parameters"]["INIT_VAL"], "1111");
    assert_eq!(c["zeros"]["parameters"]["INIT_VAL"], "0000");
    assert_eq!(c["pattern"]["parameters"]["INIT_VAL"], "10xx");
    assert_eq!(run(&mut data, expand_uniform_bram_init).unwrap(), 0);
}

/// From test_qin_pack.py::test_shared_qualified_bram_inputs_receive_distinct_identity_drivers
#[test]
fn shared_qualified_bram_inputs_receive_distinct_identity_drivers() {
    let mut data = json!({"modules": {"top": {"cells": {
        "source": {"type": "DFF", "port_directions": {"D": "input", "Q": "output"},
                   "connections": {"D": [4], "Q": [5]}},
        "mem": {"type": "ALTA_BRAM9K",
                "port_directions": {"AddressA": "input", "DataInA": "input"},
                "connections": {"AddressA": ["0", "0", "0", "0", 5], "DataInA": ["0", 5, 5]}},
    }}}});
    assert_eq!(
        run(&mut data, split_shared_qualified_bram_inputs).unwrap(),
        1
    );
    let c = cells(&data);
    let memory = &c["mem"]["connections"];
    assert_eq!(memory["AddressA"][4], 5);
    assert_eq!(memory["DataInA"][2], 5);
    assert_ne!(memory["DataInA"][1], 5);
    let buffer = c
        .values()
        .find(|v| v["attributes"]["agrv2k_bram_terminal_buffer"] == "1")
        .unwrap();
    assert_eq!(buffer["parameters"]["INIT"], "1010101010101010");
    assert_eq!(
        buffer["connections"],
        json!({"I": [5, "0", "0", "0"], "Q": [memory["DataInA"][1].clone()]})
    );
    assert_eq!(
        run(&mut data, split_shared_qualified_bram_inputs).unwrap(),
        0
    );
}

fn narrow_write_bram(width: &str, wea: Value, datain: Vec<Value>) -> Value {
    json!({"modules": {"top": {"cells": {
        "mem": {"type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": width},
                "connections": {"WeA": wea, "DataInA": datain}},
    }}}})
}

fn replicate(data: &mut Value, e: &QinEnv) -> usize {
    run(data, |d| replicate_narrow_bram_write_datain(d, e)).unwrap()
}

fn datain_of(data: &Value) -> Vec<Value> {
    cells(data)["mem"]["connections"]["DataInA"]
        .as_array()
        .unwrap()
        .clone()
}

fn logical(width: usize, lanes: usize) -> Vec<Value> {
    (0..lanes)
        .map(|j| {
            if j < width {
                json!(200 + j)
            } else {
                json!("0")
            }
        })
        .collect()
}

/// From test_qin_pack.py::test_replicate_populates_every_window_all_widths
#[test]
fn replicate_populates_every_window_all_widths() {
    for (code, w, windows) in NARROW_WRITE_WINDOWS {
        if code == REPLICATION_EXEMPT_WIDTH {
            continue;
        }
        let code_str = format!("{code:05b}");
        let mut data = narrow_write_bram(&code_str, json!([7]), logical(w, 18));
        replicate(&mut data, &env());
        let di = datain_of(&data);
        for j in 0..w {
            for base in windows {
                assert_eq!(di[base + j], json!(200 + j), "{code_str} {j} {base}");
            }
        }
    }
}

/// From test_qin_pack.py::test_replicate_leaves_x2_alone
#[test]
fn replicate_leaves_x2_alone() {
    assert_eq!(REPLICATION_EXEMPT_WIDTH, 0b01110);
    let datain = logical(2, 18);
    let mut data = narrow_write_bram("01110", json!([7]), datain.clone());
    assert_eq!(replicate(&mut data, &env()), 0);
    assert_eq!(datain_of(&data), datain);
}

/// From test_qin_pack.py::test_replicate_is_noop_under_the_kill_switch
#[test]
fn replicate_is_noop_under_the_kill_switch() {
    let e = QinEnv {
        no_bram_narrow_write: Some("1".into()),
        ..QinEnv::default()
    };
    let mut data = narrow_write_bram("01000", json!([7]), logical(9, 18));
    assert_eq!(replicate(&mut data, &e), 0);
    assert_eq!(datain_of(&data)[9..], vec![json!("0"); 9][..]);
}

/// From test_qin_pack.py::test_replicate_skips_read_only_bram
#[test]
fn replicate_skips_read_only_bram() {
    let mut data = narrow_write_bram("01000", json!(["0"]), logical(9, 18));
    assert_eq!(replicate(&mut data, &env()), 0);
}

/// From test_qin_pack.py::test_replicate_skips_constant_logical_lane
#[test]
fn replicate_skips_constant_logical_lane() {
    let mut datain = logical(9, 18);
    datain[0] = json!("0");
    let mut data = narrow_write_bram("01000", json!([7]), datain);
    replicate(&mut data, &env());
    let di = datain_of(&data);
    assert_eq!(di[9], "0");
    assert_eq!(di[10], 201);
}

/// From test_qin_pack.py::test_replicate_skips_wide_x18
#[test]
fn replicate_skips_wide_x18() {
    let mut data = narrow_write_bram("00000", json!([7]), logical(18, 18));
    assert_eq!(replicate(&mut data, &env()), 0);
}

// ---------------------------------------------------------------------------
// test_local_qin.py
// ---------------------------------------------------------------------------

/// `test_local_qin.settle`: evaluate every LUT of `module` from register
/// state plus enable (net 2) and data (net 3).
fn settle(module: &Value, state: &BTreeMap<i64, u32>, enable: u32, data: u32) -> HashMap<i64, u32> {
    let mut values: HashMap<i64, u32> = HashMap::from([(2, enable), (3, data)]);
    values.extend(state.iter().map(|(k, v)| (*k, *v)));
    let mut pending: Vec<&Value> = module["cells"]
        .as_object()
        .unwrap()
        .values()
        .filter(|c| c["type"] == "LUT")
        .collect();
    while !pending.is_empty() {
        let before = pending.len();
        pending.retain(|cell| {
            let bits = cell["connections"]["I"].as_array().unwrap();
            if bits
                .iter()
                .any(|b| b.as_i64().is_some_and(|n| !values.contains_key(&n)))
            {
                return true;
            }
            let out = lut_value(bits, init_of(cell), |b| match b.as_i64() {
                Some(n) => values[&n],
                None => b.as_str().unwrap().parse().unwrap(),
            });
            values.insert(cell["connections"]["Q"][0].as_i64().unwrap(), out);
            false
        });
        assert!(
            pending.len() < before,
            "Combinational cycle or missing input"
        );
    }
    values
}

fn dffs(module: &Value) -> impl Iterator<Item = &Value> {
    module["cells"]
        .as_object()
        .unwrap()
        .values()
        .filter(|c| c["type"] == "DFF")
}

fn net(v: &Value) -> i64 {
    v.as_i64().unwrap()
}

/// INIT of `I0=old state, I1=enable, I2=data`: enable ? data : old.
fn enable_mux_init() -> u32 {
    (0..16u32)
        .map(|row| {
            let bit = if row & 2 != 0 {
                (row >> 2) & 1
            } else {
                row & 1
            };
            bit << row
        })
        .sum()
}

/// From test_local_qin.py::test_enabled_state_preserves_preedge_output_and_downstream_latency
#[test]
fn enabled_state_preserves_preedge_output_and_downstream_latency() {
    let init = enable_mux_init();
    for observer in ["top", "register"] {
        for count in 1..=4i64 {
            let mut cells = Map::new();
            let mut outputs = Vec::new();
            for i in 0..count {
                let (q, d, captured) = (10 + i * 3, 11 + i * 3, 12 + i * 3);
                cells.insert(
                    format!("state_lut{i}"),
                    json!({"type": "LUT", "parameters": {"INIT": format!("{init:016b}")},
                           "attributes": {}, "port_directions": {"I": "input", "Q": "output"},
                           "connections": {"I": [q, 2, 3, "0"], "Q": [d]}}),
                );
                cells.insert(
                    format!("state_ff{i}"),
                    json!({"type": "DFF", "port_directions": {"D": "input", "Q": "output"},
                           "connections": {"D": [d], "Q": [q]}}),
                );
                if observer == "register" {
                    cells.insert(
                        format!("observer{i}"),
                        json!({"type": "DFF", "port_directions": {"D": "input", "Q": "output"},
                               "connections": {"D": [q], "Q": [captured]}}),
                    );
                }
                outputs.push(if observer == "top" { q } else { captured });
            }
            let original = json!({"cells": cells,
                                  "ports": {"out": {"direction": "output", "bits": outputs}}});
            let mut design = json!({"modules": {"top": original.clone()}});
            lower(&mut design, &env()).unwrap();
            selffb(&mut design);
            let lowered = design["modules"]["top"].clone();
            let modules = [&original, &lowered];
            let mut states: Vec<BTreeMap<i64, u32>> = modules
                .iter()
                .map(|m| {
                    dffs(m)
                        .map(|c| (net(&c["connections"]["Q"][0]), 0))
                        .collect()
                })
                .collect();
            for (enable, data) in [(0, 0), (1, 1), (0, 0), (0, 1), (1, 0), (0, 1), (1, 1)] {
                let settled: Vec<HashMap<i64, u32>> = modules
                    .iter()
                    .zip(&states)
                    .map(|(m, s)| settle(m, s, enable, data))
                    .collect();
                let observed: Vec<Vec<u32>> = modules
                    .iter()
                    .zip(&settled)
                    .map(|(m, v)| {
                        m["ports"]["out"]["bits"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|b| v[&net(b)])
                            .collect()
                    })
                    .collect();
                assert_eq!(
                    observed[0], observed[1],
                    "{observer} x{count}: lowering changed a pre-edge register observation"
                );
                states = modules
                    .iter()
                    .zip(&settled)
                    .map(|(m, v)| {
                        dffs(m)
                            .map(|c| {
                                (
                                    net(&c["connections"]["Q"][0]),
                                    v[&net(&c["connections"]["D"][0])],
                                )
                            })
                            .collect()
                    })
                    .collect();
                assert_eq!(
                    states[0], states[1],
                    "{observer} x{count}: lowering changed downstream register latency"
                );
            }
        }
    }
}

/// From test_local_qin.py::test_local_qin_all_lut_axes_and_consumers_survive_permutation
#[test]
fn local_qin_all_lut_axes_and_consumers_survive_permutation() {
    for pin in 0..4i64 {
        let ports = json!({"q": {"direction": "output", "bits": [10 + pin]}});
        let mut data = json!({"modules": {"top": {"cells": {
            "lut": {"type": "LUT", "parameters": {"INIT": format!("{:016b}", 0xb7e2)},
                    "connections": {"I": [10, 11, 12, 13], "Q": [20]}},
            "ff": {"type": "DFF", "connections": {"Q": [10 + pin], "D": [20]}},
        }, "ports": ports.clone()}}});
        lower(&mut data, &env()).unwrap();
        let lowered = &data["modules"]["top"];
        assert_eq!(lowered["ports"], ports);
        let lut = &lowered["cells"]["lut"];
        let inputs = lut["connections"]["I"].as_array().unwrap();
        assert_eq!(inputs[2], 10 + pin);
        let init = init_of(lut);
        for assignment in 0..16u32 {
            assert_eq!(
                lut_value(inputs, init, |b| (assignment >> (net(b) - 10)) & 1),
                (0xb7e2 >> assignment) & 1,
                "pin {pin} row {assignment}"
            );
        }
    }
}

/// From test_local_qin.py::test_shared_next_state_preserves_combinational_and_registered_values
#[test]
fn shared_next_state_preserves_combinational_and_registered_values() {
    let init = enable_mux_init();
    for observer in ["port", "lut"] {
        let mut cells = json!({
            "state": {"type": "LUT", "parameters": {"INIT": format!("{init:016b}")},
                      "attributes": {}, "port_directions": {"I": "input", "Q": "output"},
                      "connections": {"I": [10, 2, 3, "0"], "Q": [11]}},
            "ff": {"type": "DFF", "port_directions": {"D": "input", "Q": "output"},
                   "connections": {"D": [11], "Q": [10]}},
        });
        if observer == "lut" {
            cells["observe"] = json!({"type": "LUT", "parameters": {"INIT": format!("{:016b}", 0xaaaa)},
                "port_directions": {"I": "input", "Q": "output"},
                "connections": {"I": [11, "0", "0", "0"], "Q": [12]}});
        }
        let n_cells = cells.as_object().unwrap().len();
        let out = if observer == "port" { 11 } else { 12 };
        let original = json!({"cells": cells,
                              "ports": {"out": {"direction": "output", "bits": [out]}}});
        let mut design = json!({"modules": {"top": original.clone()}});
        lower(&mut design, &env()).unwrap();
        let lowered = design["modules"]["top"].clone();
        assert_eq!(lowered["cells"].as_object().unwrap().len(), n_cells + 1);
        assert_eq!(
            lowered["cells"]["state"]["connections"]["Q"],
            lowered["cells"]["ff"]["connections"]["D"]
        );
        assert_ne!(lowered["cells"]["ff"]["connections"]["D"], json!([11]));
        lower(&mut design, &env()).unwrap();
        assert_eq!(
            design["modules"]["top"], lowered,
            "{observer}: not idempotent"
        );
        let new_d = net(&lowered["cells"]["ff"]["connections"]["D"][0]);
        for q in 0..2 {
            for enable in 0..2 {
                for data in 0..2 {
                    let state = BTreeMap::from([(10, q)]);
                    let before = settle(&original, &state, enable, data);
                    let after = settle(&lowered, &state, enable, data);
                    assert_eq!(before[&11], after[&11]);
                    assert_eq!(before[&11], after[&new_d]);
                }
            }
        }
    }
}

/// From test_local_qin.py::test_local_qin_routed_protocol_rejects_wrong_physical_shapes
#[test]
fn local_qin_routed_protocol_rejects_wrong_physical_shapes() {
    for fault in [
        None,
        Some("wrong_q"),
        Some("wrong_pin"),
        Some("no_tag"),
        Some("unused_c"),
        Some("live_f"),
    ] {
        let mut cell = json!({"type": "GENERIC_SLICE",
            "parameters": {"FF_USED": "1", "INIT": format!("{:016b}", 0x0f0f)},
            "attributes": {"AGRV2K_REGISTER_INPUT_MODE": "LOCAL_QIN_I2",
                           "agrv2k_local_qin_feedback": "1"},
            "connections": {"CLK": [2], "Q": [10], "F": [], "I": ["0", "0", 10, "0"]}});
        match fault {
            Some("wrong_q") => cell["connections"]["I"][2] = json!("1"),
            Some("wrong_pin") => cell["connections"]["I"] = json!(["0", "0", "0", 10]),
            Some("no_tag") => {
                cell["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("agrv2k_local_qin_feedback");
            }
            Some("unused_c") => cell["parameters"]["INIT"] = json!(format!("{:016b}", 0xaaaa)),
            Some("live_f") => cell["connections"]["F"] = json!([11]),
            _ => {}
        }
        let module = json!({"cells": {"state": cell},
            "netnames": {"clock": {"bits": [2]}, "q": {"bits": [10]}, "f": {"bits": [11]}}});
        let result = validate_module_register_inputs(&module);
        match fault {
            Some(f) => assert!(result.is_err(), "{f} was accepted"),
            None => assert_eq!(result.unwrap()["state"].mode, "LOCAL_QIN_I2"),
        }
    }
}

/// From test_local_qin.py::test_native_enable_local_qin_composes_register_and_control_protocols
#[test]
fn native_enable_local_qin_composes_register_and_control_protocols() {
    let module = json!({"cells": {
        "state": {
            "type": "GENERIC_SLICE",
            "parameters": {"FF_USED": "1", "INIT": format!("{:016b}", 0x0f0f), "K": "4"},
            "attributes": {
                "NEXTPNR_BEL": "X14Y8_SLICE3",
                "AGRV2K_REGISTER_INPUT_MODE": "LOCAL_QIN_I2",
                "agrv2k_local_qin_feedback": "1",
                "AGRV2K_SHARED_CONTROL_MODE": "CLOCK_ENABLE_POS",
                "AGRV2K_CLOCK_ENABLE_NET": "enable",
                "AGRV2K_ENABLE_GROUP_ID": "0123456789abcdef",
            },
            "port_directions": {"CLK": "input", "I": "input", "Q": "output", "F": "output"},
            "connections": {"CLK": [2], "I": ["0", "0", 5, "0"], "Q": [5], "F": []},
        },
        "control": {
            "type": "AGRV2K_TILE_CONTROL",
            "attributes": {"NEXTPNR_BEL": "X14Y8_CLKEN0", "AGRV2K_CLOCK_ENABLE_NET": "enable"},
            "connections": {},
        },
        "observer": {"type": "MCU_DOUT", "port_directions": {"DOUT": "input"},
                     "connections": {"DOUT": [5]}},
    }, "netnames": {"clock": {"bits": [2]}, "q": {"bits": [5]}, "enable": {"bits": [7]}}});

    assert_eq!(
        validate_module_register_inputs(&module).unwrap()["state"].mode,
        "LOCAL_QIN_I2"
    );
    assert_eq!(
        validate_module_shared_controls(&module).unwrap()["state"].mode,
        "CLOCK_ENABLE_POS"
    );
    let lines = slice_lines_from_module(&module, &Options::new()).unwrap();
    assert_eq!(lines, HashMap::from([((14, 8, 3), 0)]));
    let data = Data::new(DATA, None);
    let cell_map = CellMap::load(&data).unwrap();
    let emitted = prepare([], &cell_map, &data, &lines, &HashSet::new()).unwrap();
    assert_eq!(emitted.clears, vec![slice_bypass_bit(14, 8, 3).unwrap()]);
    assert!(emitted.sets.is_empty());
    assert_eq!(module["cells"]["state"]["connections"]["F"], json!([]));
    assert_eq!(
        module["cells"]["observer"]["connections"]["DOUT"],
        json!([5])
    );
}
