//! Behaviour carried over from the reference engine's shared clock and shared control legality tests:
//! `test_uarch_shared_clock_legality.py`, `test_uarch_shared_control_legality.py`,
//! `test_uarch_inactive_constant_clocks.py` and `test_uarch_tile_compaction.py`.

use crate::agrv2k_b_support as support;

use serde_json::{Map, Value, json};
use support::*;

fn b32(v: u32) -> String {
    format!("{v:032b}")
}

fn strict(design: &Value, extra: &[(&str, &str)], stages: Stages) -> Run {
    pnr(&devdb("strict"), design, env(extra), &stages)
}

fn placed(design: &Value, extra: &[(&str, &str)]) -> Run {
    strict(design, extra, Stages::no_route())
}

fn packed(design: &Value, extra: &[(&str, &str)]) -> Run {
    strict(design, extra, Stages::pack_only())
}

/// `--no-place --router router2`.
fn no_place(design: &Value, extra: &[(&str, &str)]) -> Run {
    strict(design, extra, Stages::full().no_place())
}

#[track_caller]
fn fails_before_router(run: &Run, texts: &[&str]) {
    assert!(!run.ok, "run succeeded:\n{}", run.tail());
    for t in texts {
        assert!(run.has(t), "expected '{t}' in:\n{}", run.tail());
    }
    assert!(!run.has("Running router2"), "{}", run.tail());
}

fn top(cells: Value, netnames: Value) -> Value {
    json!({"creator": "compiled fixture", "modules": {"top": {
        "attributes": {"top": 1}, "ports": {}, "cells": cells, "netnames": netnames}}})
}

fn net(bit: i64) -> Value {
    json!({"hide_name": 0, "bits": [bit], "attributes": {}})
}

// ---------------------------------------------------------------- shared clock

fn clock_source(bit: i64, hse: bool) -> Value {
    if hse {
        json!({"hide_name": 0, "type": "GENERIC_IOB", "parameters": {},
            "attributes": {"NEXTPNR_BEL": "CLKIN", "BEL_STRENGTH": b32(5)},
            "port_directions": {"O": "output"}, "connections": {"O": [bit]}})
    } else {
        json!({"hide_name": 0, "type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
            "port_directions": {"CLK": "output"}, "connections": {"CLK": [bit]}})
    }
}

fn typed_sources(cells: &mut Map<String, Value>, bits: &[i64]) {
    let mut unique = bits.to_vec();
    unique.sort();
    unique.dedup();
    for (i, bit) in unique.iter().enumerate() {
        cells.insert(
            format!("typed_clock_source_{i}"),
            clock_source(*bit, i == 1),
        );
    }
}

fn clock_slice(
    ff_used: bool,
    clock: i64,
    output: i64,
    bel: Option<&str>,
    clock_mode: &str,
) -> Value {
    let mut attributes =
        json!({"AGRV2K_REGISTER_INPUT_MODE": if ff_used {"LUT_COMPUTE_TO_FF"} else {"NONE"}});
    if let Some(bel) = bel {
        attributes["NEXTPNR_BEL"] = json!(bel);
        attributes["BEL_STRENGTH"] = json!(b32(5));
    }
    let mut dirs = json!({"Q": "output", "F": "output", "CLK": "input", "I": "input"});
    let mut conns = json!({
        "Q": if ff_used { json!([output]) } else { json!([]) },
        "F": if ff_used { json!([]) } else { json!([output]) },
        "CLK": if clock_mode == "bound" { json!([clock]) } else { json!(["x"]) },
        "I": ["x", "x", "x", "x"],
    });
    if clock_mode == "missing" {
        dirs.as_object_mut().unwrap().shift_remove("CLK");
        conns.as_object_mut().unwrap().shift_remove("CLK");
    }
    json!({"hide_name": 0, "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": b32(ff_used as u32), "INIT": format!("{:016b}", 0), "K": b32(4)},
        "attributes": attributes, "port_directions": dirs, "connections": conns})
}

struct SliceDesign<'a> {
    clock_a: i64,
    clock_b: i64,
    inactive_b: bool,
    bels: (Option<&'a str>, Option<&'a str>),
    names: [&'a str; 4],
    clock_modes: (&'a str, &'a str),
}

impl Default for SliceDesign<'_> {
    fn default() -> Self {
        SliceDesign {
            clock_a: 2,
            clock_b: 3,
            inactive_b: false,
            bels: (None, None),
            names: ["state_a", "state_b", "clock_a", "clock_b"],
            clock_modes: ("bound", "bound"),
        }
    }
}

impl SliceDesign<'_> {
    fn build(&self) -> Value {
        let [cell_a, cell_b, net_a, net_b] = self.names;
        let mut cells = Map::new();
        cells.insert(
            cell_a.into(),
            clock_slice(true, self.clock_a, 20, self.bels.0, self.clock_modes.0),
        );
        cells.insert(
            cell_b.into(),
            clock_slice(
                !self.inactive_b,
                self.clock_b,
                21,
                self.bels.1,
                self.clock_modes.1,
            ),
        );
        let mut bits = vec![self.clock_a];
        if !self.inactive_b {
            bits.push(self.clock_b);
        }
        typed_sources(&mut cells, &bits);
        let mut nets = Map::new();
        nets.insert(net_a.into(), net(self.clock_a));
        nets.insert(net_b.into(), net(self.clock_b));
        nets.insert("q_a".into(), net(20));
        nets.insert("q_b".into(), net(21));
        top(Value::Object(cells), Value::Object(nets))
    }
}

fn carry_clock_design(clock_bits: &[i64]) -> Value {
    let mut cells = Map::new();
    typed_sources(&mut cells, clock_bits);
    let mut nets = Map::new();
    let mut carry = json!("0");
    let mut next_bit = 10;
    for (index, clock) in clock_bits.iter().enumerate() {
        let (summ, cout, q) = (next_bit, next_bit + 1, next_bit + 2);
        next_bit += 3;
        cells.insert(format!("arithmetic_{index}"), json!({"hide_name": 0, "type": "AG32_FA",
            "parameters": {}, "attributes": {},
            "port_directions": {"A": "input", "B": "input", "CIN": "input", "COUT": "output", "SUM": "output"},
            "connections": {"A": ["0"], "B": ["1"], "CIN": [carry], "COUT": [cout], "SUM": [summ]}}));
        cells.insert(
            format!("register_{index}"),
            json!({"hide_name": 0, "type": "DFF",
            "parameters": {}, "attributes": {},
            "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
            "connections": {"CLK": [clock], "D": [summ], "Q": [q]}}),
        );
        nets.insert(format!("sum_{index}"), net(summ));
        nets.insert(format!("carry_{index}"), net(cout));
        nets.insert(format!("q_{index}"), net(q));
        carry = json!(cout);
    }
    let mut unique = clock_bits.to_vec();
    unique.sort();
    unique.dedup();
    for (index, clock) in unique.iter().enumerate() {
        nets.insert(format!("domain_{index}"), net(*clock));
    }
    top(Value::Object(cells), Value::Object(nets))
}

fn boundary_clock_design(ff_used: bool, clock_mode: &str) -> Value {
    top(
        json!({
            "typed_clock_source_0": clock_source(2, false),
            "boundary_state": clock_slice(ff_used, 2, 20, None, clock_mode),
            "mcu_h0": {"hide_name": 0, "type": "MCU_DOUT", "parameters": {}, "attributes": {},
                "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [20]}},
        }),
        json!({"clock": net(2), "boundary_output": net(20)}),
    )
}

const MALFORMED_CLOCKS: [(&str, &str); 2] = [
    ("missing", "missing CLK port"),
    ("unbound", "CLK port has no bound net"),
];

/// From test_uarch_shared_clock_legality.py::test_same_clock_composes_in_one_tile
#[test]
fn same_clock_composes_in_one_tile() {
    let d = SliceDesign {
        clock_b: 2,
        bels: (Some("X14Y8_SLICE0"), Some("X14Y8_SLICE2")),
        ..Default::default()
    };
    placed(&d.build(), &[]).assert_ok();
}

/// From test_uarch_shared_clock_legality.py::test_same_clock_composes_across_tiles
#[test]
fn same_clock_composes_across_tiles() {
    let d = SliceDesign {
        clock_b: 2,
        bels: (Some("X14Y8_SLICE0"), Some("X15Y8_SLICE0")),
        ..Default::default()
    };
    placed(&d.build(), &[]).assert_ok();
}

/// From test_uarch_shared_clock_legality.py::test_different_clocks_are_rejected_across_tiles_by_whole_device_owner
#[test]
fn different_clocks_are_rejected_across_tiles() {
    let d = SliceDesign {
        bels: (Some("X14Y8_SLICE0"), Some("X15Y8_SLICE0")),
        ..Default::default()
    };
    fails_before_router(&placed(&d.build(), &[]), &["multiple whole-device clocks"]);
}

/// From test_uarch_shared_clock_legality.py::test_placer_occupancy_rejects_different_clocks_in_one_tile
#[test]
fn placer_occupancy_rejects_different_clocks_in_one_tile() {
    let d = SliceDesign::default();
    fails_before_router(
        &placed(&d.build(), &[("AGRV2K_DENSE_TILE", "14,8")]),
        &["multiple whole-device clocks"],
    );
}

/// From test_uarch_shared_clock_legality.py::test_inactive_slice_does_not_consume_a_shared_clock
#[test]
fn inactive_slice_does_not_consume_a_shared_clock() {
    let d = SliceDesign {
        inactive_b: true,
        bels: (Some("X14Y8_SLICE0"), Some("X14Y8_SLICE2")),
        ..Default::default()
    };
    placed(&d.build(), &[]).assert_ok();
}

/// From test_uarch_shared_clock_legality.py::test_placer_rejects_malformed_active_registered_slice
#[test]
fn placer_rejects_malformed_active_registered_slice() {
    for (mode, reason) in MALFORMED_CLOCKS {
        let d = SliceDesign {
            inactive_b: true,
            bels: (Some("X14Y8_SLICE0"), Some("X14Y8_SLICE2")),
            clock_modes: (mode, "bound"),
            ..Default::default()
        };
        fails_before_router(
            &placed(&d.build(), &[]),
            &["clock closure rejects active slice 'state_a'", reason],
        );
    }
}

/// From test_uarch_shared_clock_legality.py::test_inactive_slice_with_malformed_clock_shape_remains_inert
#[test]
fn inactive_slice_with_malformed_clock_shape_remains_inert() {
    for (mode, _) in MALFORMED_CLOCKS {
        let d = SliceDesign {
            inactive_b: true,
            bels: (Some("X14Y8_SLICE0"), Some("X14Y8_SLICE2")),
            clock_modes: ("bound", mode),
            ..Default::default()
        };
        placed(&d.build(), &[]).assert_ok();
    }
}

/// From test_uarch_shared_clock_legality.py::test_relative_cluster_rejects_malformed_active_registered_slice
#[test]
fn relative_cluster_rejects_malformed_active_registered_slice() {
    for (mode, reason) in MALFORMED_CLOCKS {
        let run = packed(&boundary_clock_design(true, mode), &[]);
        fails_before_router(
            &run,
            &[
                "clock closure rejects active slice 'boundary_state'",
                reason,
            ],
        );
        assert!(!run.has("Placing design"));
    }
}

/// From test_uarch_shared_clock_legality.py::test_relative_cluster_keeps_inactive_malformed_clock_shape_inert
#[test]
fn relative_cluster_keeps_inactive_malformed_clock_shape_inert() {
    for (mode, _) in MALFORMED_CLOCKS {
        let run = packed(&boundary_clock_design(false, mode), &[]);
        run.assert_ok();
        run.assert_log("formed 1 native MCU relative cluster");
    }
}

/// From test_uarch_shared_clock_legality.py::test_user_bel_constraints_fail_closed_under_renaming
#[test]
fn user_bel_clock_constraints_fail_closed_under_renaming() {
    for names in [
        ["state_a", "state_b", "clock_a", "clock_b"],
        ["renamed_left", "renamed_right", "alpha", "omega"],
    ] {
        let d = SliceDesign {
            bels: (Some("X14Y8_SLICE0"), Some("X14Y8_SLICE2")),
            names,
            ..Default::default()
        };
        fails_before_router(&placed(&d.build(), &[]), &["multiple whole-device clocks"]);
    }
}

/// From test_uarch_shared_clock_legality.py::test_relative_cluster_clock_compatibility_is_hard_at_pack_time
#[test]
fn relative_cluster_clock_compatibility_is_hard_at_pack_time() {
    let run = packed(&carry_clock_design(&[2, 2]), &[]);
    run.assert_ok();
    run.assert_log("carry placement: 1 chain(s), 3 cells");
    let run = packed(&carry_clock_design(&[2, 3]), &[]);
    run.assert_fails_with("relative cluster has incompatible shared CLOCK requirements");
}

/// From test_uarch_shared_clock_legality.py::test_final_pre_route_drc_rechecks_locked_occupants
#[test]
fn final_pre_route_drc_rechecks_locked_clock_occupants() {
    let d = SliceDesign {
        bels: (Some("X14Y8_SLICE0"), Some("X14Y8_SLICE2")),
        ..Default::default()
    };
    fails_before_router(
        &no_place(&d.build(), &[]),
        &["multiple whole-device clocks"],
    );
}

/// From test_uarch_shared_clock_legality.py::test_final_pre_route_drc_rejects_malformed_active_register
#[test]
fn final_pre_route_drc_rejects_malformed_active_register() {
    for (mode, reason) in MALFORMED_CLOCKS {
        let d = SliceDesign {
            inactive_b: true,
            bels: (Some("X14Y8_SLICE0"), Some("X14Y8_SLICE2")),
            clock_modes: (mode, "bound"),
            ..Default::default()
        };
        fails_before_router(
            &no_place(&d.build(), &[]),
            &["clock closure rejects active slice 'state_a'", reason],
        );
    }
}

// ---------------------------------------------------------------- shared control

const UNSUPPORTED: &str = "unsupported physical shared control ASYNC_CLEAR_POS_ZERO";

fn control_clock_source() -> Value {
    clock_source(2, false)
}

fn control_slice(mode: &str, control: &str, bel: Option<&str>, extra_ports: &[&str]) -> Value {
    let mut attrs = json!({"AGRV2K_REGISTER_INPUT_MODE": "LUT_FEEDTHROUGH_I0", "AGRV2K_SHARED_CONTROL_MODE": mode});
    if let Some(bel) = bel {
        attrs["NEXTPNR_BEL"] = json!(bel);
        attrs["BEL_STRENGTH"] = json!(b32(5));
    }
    if mode == "ASYNC_CLEAR_POS_ZERO" && control == "bound" {
        attrs["AGRV2K_ASYNC_CLEAR_NET"] = json!("reset");
    }
    let mut conns = json!({"I": [3, "x", "x", "x"], "CLK": [2], "Q": [4], "F": []});
    let mut dirs = json!({"I": "input", "CLK": "input", "Q": "output", "F": "output"});
    for port in extra_ports {
        conns[*port] = json!([6]);
        dirs[*port] = json!("input");
    }
    json!({"hide_name": 0, "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": b32(1), "INIT": format!("{:016b}", 0xAAAA), "K": b32(4)},
        "attributes": attrs, "port_directions": dirs, "connections": conns})
}

fn control_design(cell: Value, name: &str, boundary: bool) -> Value {
    let mut cells = Map::new();
    cells.insert("typed_clock_source".into(), control_clock_source());
    cells.insert(name.into(), cell);
    if boundary {
        cells.insert(
            "mcu_h0".into(),
            json!({"hide_name": 0, "type": "MCU_DOUT", "parameters": {},
            "attributes": {}, "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [4]}}),
        );
    }
    top(
        Value::Object(cells),
        json!({"clock": net(2), "data": net(3), "q": net(4), "reset": net(5), "other_control": net(6)}),
    )
}

fn fixed_none() -> Value {
    control_design(
        control_slice("NONE", "missing", Some("X14Y8_SLICE0"), &[]),
        "state",
        false,
    )
}

/// From test_uarch_shared_control_legality.py::test_none_mode_keeps_existing_fixed_slice_behavior
#[test]
fn none_mode_keeps_existing_fixed_slice_behavior() {
    placed(&fixed_none(), &[]).assert_ok();
}

/// From test_uarch_shared_control_legality.py::test_fixed_bel_rejects_active_control_under_renaming
#[test]
fn fixed_bel_rejects_active_control_under_renaming() {
    for name in ["state", "renamed_without_control_hint"] {
        let d = control_design(
            control_slice("ASYNC_CLEAR_POS_ZERO", "bound", Some("X14Y8_SLICE0"), &[]),
            name,
            false,
        );
        fails_before_router(&placed(&d, &[]), &[UNSUPPORTED]);
    }
}

/// From test_uarch_shared_control_legality.py::test_no_place_preroute_rechecks_fixed_active_control
#[test]
fn no_place_preroute_rechecks_fixed_active_control() {
    let d = control_design(
        control_slice("ASYNC_CLEAR_POS_ZERO", "bound", Some("X14Y8_SLICE0"), &[]),
        "state",
        false,
    );
    fails_before_router(
        &no_place(&d, &[]),
        &["pre-route DRC rejects shared control", UNSUPPORTED],
    );
}

/// From test_uarch_shared_control_legality.py::test_unbound_active_control_rejects_before_ordinary_placement
#[test]
fn unbound_active_control_rejects_before_ordinary_placement() {
    let d = control_design(
        control_slice("ASYNC_CLEAR_POS_ZERO", "bound", None, &[]),
        "state",
        false,
    );
    let run = packed(&d, &[]);
    fails_before_router(
        &run,
        &[
            "pre-placement shared-control DRC rejects unbound slice",
            UNSUPPORTED,
        ],
    );
}

/// From test_uarch_shared_control_legality.py::test_fixed_and_no_place_malformed_attempts_fail_closed
#[test]
fn fixed_and_no_place_malformed_control_attempts_fail_closed() {
    let cases: [(&str, &str, &[&str], &str); 4] = [
        (
            "ASYNC_CLEAR_POS_ZERO",
            "missing",
            &[],
            "no recorded async-clear net",
        ),
        ("NONE", "missing", &["ARST"], "NONE attribute disagrees"),
        (
            "FORGED",
            "missing",
            &[],
            "unknown AGRV2K_SHARED_CONTROL_MODE",
        ),
        (
            "ASYNC_CLEAR_POS_ZERO",
            "bound",
            &["CE"],
            "combined control port CE",
        ),
    ];
    for (mode, control, extra, reason) in cases {
        let d = control_design(
            control_slice(mode, control, Some("X14Y8_SLICE0"), extra),
            "state",
            false,
        );
        fails_before_router(&placed(&d, &[]), &[reason]);
        fails_before_router(&no_place(&d, &[]), &[reason]);
    }
}

/// From test_uarch_shared_control_legality.py::test_relative_cluster_rejects_active_or_malformed_member
#[test]
fn relative_cluster_rejects_active_or_malformed_control_member() {
    let cases: [(&str, &str, &[&str], &str); 3] = [
        ("ASYNC_CLEAR_POS_ZERO", "bound", &[], UNSUPPORTED),
        (
            "ASYNC_CLEAR_POS_ZERO",
            "missing",
            &[],
            "no recorded async-clear net",
        ),
        ("NONE", "missing", &["ARST"], "NONE attribute disagrees"),
    ];
    for (mode, control, extra, reason) in cases {
        let d = control_design(control_slice(mode, control, None, extra), "state", true);
        fails_before_router(&packed(&d, &[]), &["relative cluster rejects", reason]);
    }
}

fn raw_register(ty: &str, attrs: Value, with_reset: bool) -> Value {
    let mut dirs = json!({"C": "input", "D": "input", "Q": "output"});
    let mut conns = json!({"C": [2], "D": [3], "Q": [4]});
    if with_reset {
        dirs["R"] = json!("input");
        conns["R"] = json!([5]);
    }
    json!({"hide_name": 0, "type": ty, "parameters": {}, "attributes": attrs,
        "port_directions": dirs, "connections": conns})
}

/// From test_uarch_shared_control_legality.py::test_exact_raw_frontend_oracle_rejects_at_nextpnr_ingress
#[test]
fn raw_async_clear_register_rejects_at_ingress() {
    let cell = raw_register(
        "$_DFF_PP0_",
        json!({"AGRV2K_SHARED_CONTROL_MODE": "ASYNC_CLEAR_POS_ZERO"}),
        true,
    );
    let run = packed(&control_design(cell, "state", false), &[]);
    fails_before_router(
        &run,
        &["shared-control ingress rejects register", UNSUPPORTED],
    );
    assert!(!run.has("Packing constants"));
}

/// From test_uarch_shared_control_legality.py::test_hand_injected_unsupported_frontend_types_fail_closed
#[test]
fn unsupported_frontend_register_types_fail_closed() {
    for ty in [
        "$_DFFE_PP_",
        "$_SDFF_PP0_",
        "$_DFF_PP1_",
        "$_DFF_PN0_",
        "$_ALDFF_PP_",
    ] {
        let run = packed(
            &control_design(raw_register(ty, json!({}), false), "state", false),
            &[],
        );
        fails_before_router(
            &run,
            &["shared-control ingress rejects unsupported frontend register type"],
        );
        assert!(!run.has("Packing constants"), "{ty}");
    }
}

fn many_async_clear(count: i64) -> Value {
    let mut cells = Map::new();
    cells.insert("typed_clock_source".into(), control_clock_source());
    let mut nets = Map::new();
    nets.insert("clock".into(), net(2));
    nets.insert("data".into(), net(3));
    nets.insert("reset".into(), net(5));
    for index in 0..count {
        cells.insert(
            format!("reg_{index}"),
            json!({"hide_name": 0, "type": "$_DFF_PP0_", "parameters": {},
            "attributes": {"AGRV2K_SHARED_CONTROL_MODE": "ASYNC_CLEAR_POS_ZERO"},
            "port_directions": {"C": "input", "D": "input", "Q": "output", "R": "input"},
            "connections": {"C": [2], "D": [3], "Q": [100 + index], "R": [5]}}),
        );
        nets.insert(format!("q_{index}"), net(100 + index));
    }
    top(Value::Object(cells), Value::Object(nets))
}

const ASYNC_CLEAR: (&str, &str) = ("AGRV2K_SHARED_CONTROL_ASYNC_CLEAR", "1");

fn by_type<'a>(run: &'a Run, ty: &str) -> Vec<&'a Value> {
    run.module()["cells"]
        .as_object()
        .unwrap()
        .values()
        .filter(|c| c["type"] == ty)
        .collect()
}

/// From test_uarch_shared_control_legality.py::test_admitted_async_clear_packs_to_the_lifted_shape
#[test]
fn admitted_async_clear_packs_to_the_lifted_shape() {
    let run = packed(&many_async_clear(1), &[ASYNC_CLEAR]);
    run.assert_ok();
    let slices: Vec<_> = by_type(&run, "GENERIC_SLICE")
        .into_iter()
        .filter(|c| c["attributes"]["AGRV2K_SHARED_CONTROL_MODE"] == "ASYNC_CLEAR_POS_ZERO")
        .collect();
    assert_eq!(slices.len(), 1);
    let s = slices[0];
    assert!(s["connections"].get("ARST").is_none());
    assert!(s["connections"].get("R").is_none());
    assert_eq!(s["attributes"]["AGRV2K_ASYNC_CLEAR_NET"], "reset");
    let controls = by_type(&run, "AGRV2K_TILE_CONTROL");
    assert_eq!(controls.len(), 1);
    assert_eq!(controls[0]["attributes"]["AGRV2K_ASYNC_CLEAR_NET"], "reset");
}

/// From test_uarch_shared_control_legality.py::test_admitted_async_clear_without_the_flag_still_refuses
#[test]
fn async_clear_without_the_flag_still_refuses() {
    let run = packed(&many_async_clear(1), &[]);
    run.assert_fails_with("shared-control ingress rejects register");
    run.assert_log(UNSUPPORTED);
}

/// From test_uarch_shared_control_legality.py::test_seventeen_registers_on_one_net_split_across_two_tile_controls
#[test]
fn seventeen_async_clear_registers_split_across_two_tile_controls() {
    let run = packed(&many_async_clear(17), &[ASYNC_CLEAR]);
    run.assert_ok();
    let controls = by_type(&run, "AGRV2K_TILE_CONTROL");
    assert_eq!(controls.len(), 2);
    assert!(
        controls
            .iter()
            .all(|c| c["attributes"]["AGRV2K_ASYNC_CLEAR_NET"] == "reset")
    );
    let slices = by_type(&run, "GENERIC_SLICE")
        .into_iter()
        .filter(|c| c["attributes"]["AGRV2K_SHARED_CONTROL_MODE"] == "ASYNC_CLEAR_POS_ZERO")
        .count();
    assert_eq!(slices, 17);
}

// ---------------------------------------------------------------- tile compaction

/// From test_uarch_tile_compaction.py::test_compaction_preserves_locked_bel_and_register_function
#[test]
fn compaction_preserves_locked_bel_and_register_function() {
    let mut placements = vec![];
    for value in ["0", "1"] {
        let run = placed(&fixed_none(), &[("AGRV2K_TILE_COMPACT", value)]);
        run.assert_ok();
        let cell = run.cell("state");
        placements.push((
            cell["attributes"]["NEXTPNR_BEL"].clone(),
            cell["parameters"].clone(),
            cell["connections"].clone(),
        ));
        if value == "1" {
            run.assert_log("0 accepted cluster moves");
        }
    }
    assert_eq!(placements[0], placements[1]);
    assert_eq!(placements[0].0, "X14Y8_SLICE0");
}

/// From test_uarch_tile_compaction.py::test_compaction_rejects_malformed_option
#[test]
fn compaction_rejects_malformed_option() {
    for value in ["yes", "-1"] {
        placed(&fixed_none(), &[("AGRV2K_TILE_COMPACT", value)])
            .assert_fails_with("AGRV2K_TILE_COMPACT must be 0 or 1");
    }
}

#[test]
fn timed_compaction_preserves_locked_bel_and_parameters() {
    let original = placed(&fixed_none(), &[("AGRV2K_TILE_COMPACT", "1")]);
    original.assert_ok();
    let timed = placed(
        &fixed_none(),
        &[
            ("AGRV2K_TILE_COMPACT", "1"),
            ("AGRV2K_TILE_COMPACT_TIMING", "1"),
        ],
    );
    timed.assert_ok();
    timed.assert_log("compaction timing cost");
    assert_eq!(original.cell("state"), timed.cell("state"));
}

#[test]
fn timed_compaction_rejects_malformed_option() {
    placed(
        &fixed_none(),
        &[
            ("AGRV2K_TILE_COMPACT", "1"),
            ("AGRV2K_TILE_COMPACT_TIMING", "yes"),
        ],
    )
    .assert_fails_with("AGRV2K_TILE_COMPACT_TIMING must be 0 or 1");
}

#[test]
fn untimed_compaction_does_not_query_criticality_when_timing_mode_is_requested() {
    use weird_agrv2k::place::{PlaceArch, PlaceTiming};
    struct Untimed;
    impl PlaceTiming for Untimed {
        fn update<A: PlaceArch + ?Sized>(&mut self, _arch: &A) {}
        fn criticality(&self, _user: weird_agrv2k::ctx::PortRef) -> f32 {
            panic!("disabled timing queried criticality");
        }
    }
    let mut run = packed(
        &fixed_none(),
        &[
            ("AGRV2K_TILE_COMPACT", "1"),
            ("AGRV2K_TILE_COMPACT_TIMING", "1"),
        ],
    );
    run.assert_ok();
    let arch = run.arch.as_mut().unwrap();
    let key = arch.ctx.id("timing_driven");
    arch.ctx
        .settings
        .insert(key, weird_agrv2k::property::Property::int(0, 32));
    weird_agrv2k::place::place(arch, &mut Untimed).unwrap();
}

/// From test_uarch_tile_compaction.py::test_compaction_does_not_admit_unsupported_control
#[test]
fn compaction_does_not_admit_unsupported_control() {
    let d = control_design(
        control_slice("ASYNC_CLEAR_POS_ZERO", "bound", Some("X14Y8_SLICE0"), &[]),
        "state",
        false,
    );
    placed(&d, &[("AGRV2K_TILE_COMPACT", "1")]).assert_fails_with(UNSUPPORTED);
}

/// From test_uarch_tile_compaction.py::test_regrouping_rejects_malformed_option
#[test]
fn regrouping_rejects_malformed_option() {
    for value in ["yes", "-1", "2"] {
        placed(
            &fixed_none(),
            &[
                ("AGRV2K_SHARED_CONTROL_ENABLE", "1"),
                ("AGRV2K_CONTROL_REPARTITION", value),
            ],
        )
        .assert_fails_with("AGRV2K_CONTROL_REPARTITION must be 0 or 1");
    }
}

// ---------------------------------------------------------------- inactive constant clocks

/// `json.dumps(..., sort_keys=True)`: every object with sorted keys.
fn sorted(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut entries: Vec<_> = m.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted).collect()),
        other => other,
    }
}

fn primitive(kind: &str, port: &str, direction: &str, bit: i64) -> Value {
    json!({"hide_name": 0, "type": kind, "parameters": {}, "attributes": {},
        "port_directions": {port: direction}, "connections": {port: [bit]}})
}

fn inactive_slice(ff_used: bool, clock: Value, output: i64, init: u32, inputs: Value) -> Value {
    json!({"hide_name": 0, "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": b32(ff_used as u32), "INIT": format!("{init:016b}"), "K": b32(4)},
        "attributes": {"AGRV2K_REGISTER_INPUT_MODE": if ff_used {"LUT_COMPUTE_TO_FF"} else {"NONE"}},
        "port_directions": {"Q": "output", "F": "output", "CLK": "input", "I": "input"},
        "connections": {"Q": if ff_used { json!([output]) } else { json!([]) },
            "F": if ff_used { json!([]) } else { json!([output]) },
            "CLK": [clock], "I": inputs}})
}

fn netlist(cells: Value, nets: &[(&str, i64)]) -> Value {
    let mut nn = Map::new();
    for (name, bit) in nets {
        nn.insert(name.to_string(), net(*bit));
    }
    sorted(top(cells, Value::Object(nn)))
}

fn without_output_bit(cell: &Value) -> Value {
    let mut c = cell.clone();
    c["connections"]["F"] = json!([]);
    c["connections"]["Q"] = json!([]);
    c
}

/// From test_uarch_inactive_constant_clocks.py::test_combinational_constant_clock_is_removed_and_hard_gnd_survives
#[test]
fn combinational_constant_clock_is_removed_and_hard_gnd_survives() {
    let shared = json!([10, 11, 12, 13]);
    let d = netlist(
        json!({
            "gnd_source": primitive("GND", "Y", "output", 2),
            "comb_constant_clock": inactive_slice(false, json!(2), 3, 0x6996, shared.clone()),
            "comb_no_clock": inactive_slice(false, json!("x"), 4, 0x6996, shared),
            "mcu_hresp": primitive("MCU_AHB_HRESP", "DOUT", "input", 2),
        }),
        &[
            ("gnd", 2),
            ("trimmed_out", 3),
            ("control_out", 4),
            ("shared_input_0", 10),
            ("shared_input_1", 11),
            ("shared_input_2", 12),
            ("shared_input_3", 13),
        ],
    );
    let run = packed(&d, &[]);
    run.assert_ok();
    run.assert_log("canonicalized 1 inactive slice clock connection(s)");
    let cells = run.module()["cells"].as_object().unwrap();
    assert_eq!(
        cells["comb_constant_clock"]["connections"]["CLK"],
        json!([])
    );
    assert_eq!(cells["comb_no_clock"]["connections"]["CLK"], json!([]));
    assert_eq!(
        without_output_bit(&cells["comb_constant_clock"]),
        without_output_bit(&cells["comb_no_clock"])
    );
    let gnd = &cells["$PACKER_GND"]["connections"]["F"][0];
    assert_eq!(cells["mcu_hresp"]["connections"]["DOUT"], json!([gnd]));
    for c in cells.values() {
        let clk = c["connections"]
            .get("CLK")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert!(
            !clk.contains(gnd),
            "an inactive GND clock would emit an impossible fabric-to-ClkMUX arc"
        );
    }
}

/// From test_uarch_inactive_constant_clocks.py::test_registered_admitted_clock_remains_connected
#[test]
fn registered_admitted_clock_remains_connected() {
    let x = json!(["x", "x", "x", "x"]);
    let d = netlist(
        json!({
            "clock_source": primitive("MCU_BUS_CLOCK", "CLK", "output", 2),
            "registered_a": inactive_slice(true, json!(2), 6, 0x6996, x.clone()),
            "registered_b": inactive_slice(true, json!(2), 7, 0x6996, x.clone()),
            "registered_c": inactive_slice(true, json!(2), 8, 0x6996, x),
        }),
        &[
            ("clock", 2),
            ("ff_a_out", 6),
            ("ff_b_out", 7),
            ("ff_c_out", 8),
        ],
    );
    let run = packed(&d, &[]);
    run.assert_ok();
    assert!(!run.has("canonicalized"));
    let cells = run.module()["cells"].as_object().unwrap();
    let clock = &cells["clock_source"]["connections"]["CLK"][0];
    for name in ["registered_a", "registered_b", "registered_c"] {
        assert_eq!(cells[name]["connections"]["CLK"], json!([clock]), "{name}");
    }
}

/// From test_uarch_inactive_constant_clocks.py::test_registered_untyped_clock_sources_fail_closed
#[test]
fn registered_untyped_clock_sources_fail_closed() {
    for kind in ["GND", "VCC", "fabric"] {
        let source = if kind == "fabric" {
            inactive_slice(false, json!("x"), 2, 0xAAAA, json!(["x", "x", "x", "x"]))
        } else {
            primitive(kind, "Y", "output", 2)
        };
        let d = netlist(
            json!({"clock_source": source,
                "registered_state": inactive_slice(true, json!(2), 3, 0x6996, json!(["x", "x", "x", "x"]))}),
            &[("clock", 2), ("output", 3)],
        );
        let run = packed(&d, &[]);
        run.assert_fails_with("clock closure rejects unclassified source");
        assert!(!run.has("canonicalized"), "{kind}");
    }
}
