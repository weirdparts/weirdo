//! Experimental carry/reset fusion (`AGRV2K_CARRY_RESET_FUSION`) folds a
//! synchronous reset into the carry SUM bank while keeping the live COUT.

use crate::agrv2k_a_support as support;

use serde_json::{Map, Value, json};
use support::*;

/// `test_uarch_carry_drc.py::CarryJson`.
struct CarryJson {
    next_bit: u64,
    cells: Map<String, Value>,
    netnames: Map<String, Value>,
}

impl CarryJson {
    fn new() -> Self {
        CarryJson {
            next_bit: 2,
            cells: Map::new(),
            netnames: Map::new(),
        }
    }

    fn net(&mut self, name: &str) -> u64 {
        let bit = self.next_bit;
        self.next_bit += 1;
        self.netnames.insert(
            name.into(),
            json!({"hide_name": 0, "bits": [bit], "attributes": {}}),
        );
        bit
    }

    fn admitted_clock(&mut self) -> u64 {
        let name = "typed_mcu_bus_clock";
        if let Some(c) = self.cells.get(name) {
            return c["connections"]["CLK"][0].as_u64().unwrap();
        }
        let bit = self.net(name);
        self.cells.insert(
            name.into(),
            json!({
                "hide_name": 0, "type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
                "port_directions": {"CLK": "output"}, "connections": {"CLK": [bit]},
            }),
        );
        bit
    }

    fn chain(&mut self, length: usize, name: &str) -> Vec<String> {
        let mut carry = json!("0");
        let mut cells = Vec::new();
        for index in 0..length {
            let cout = self.net(&format!("{name}_cout_{index}"));
            let summ = self.net(&format!("{name}_sum_{index}"));
            let cell_name = format!("{name}_fa_{index}");
            self.cells.insert(
                cell_name.clone(),
                json!({
                    "hide_name": 0, "type": "AG32_FA", "parameters": {}, "attributes": {},
                    "port_directions": {
                        "A": "input", "B": "input", "CIN": "input",
                        "COUT": "output", "SUM": "output",
                    },
                    "connections": {
                        "A": ["0"], "B": ["1"], "CIN": [carry],
                        "COUT": [cout], "SUM": [summ],
                    },
                }),
            );
            cells.push(cell_name);
            carry = json!(cout);
        }
        cells
    }

    fn feedback_registered_chain(&mut self, length: usize, name: &str) -> Vec<String> {
        let cells = self.chain(length, name);
        let clock = self.admitted_clock();
        for (index, cell_name) in cells.iter().enumerate() {
            let q = self.net(&format!("{name}_q_{index}"));
            self.cells[cell_name]["connections"]["B"] = json!([q]);
            let sum = self.cells[cell_name]["connections"]["SUM"].clone();
            self.cells.insert(
                format!("{name}_ff_{index}"),
                json!({
                    "hide_name": 0, "type": "DFF", "parameters": {}, "attributes": {},
                    "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
                    "connections": {"CLK": [clock], "D": sum, "Q": [q]},
                }),
            );
        }
        cells
    }

    fn external_user(&mut self, bit: Value, name: &str) {
        let out = self.net(&format!("{name}_out"));
        self.cells.insert(
            name.into(),
            json!({
                "hide_name": 0, "type": "LUT",
                "parameters": {"INIT": "0000000000001010"}, "attributes": {},
                "port_directions": {"I": "input", "Q": "output"},
                "connections": {"I": [bit, "0", "0", "0"], "Q": [out]},
            }),
        );
    }

    fn document(&self) -> Value {
        json!({
            "creator": "compiled carry DRC fixture",
            "modules": {"top": {
                "attributes": {"top": "00000000000000000000000000000001"},
                "ports": {},
                "cells": self.cells,
                "netnames": self.netnames,
            }},
        })
    }
}

fn reset_counter(
    const_axis: &str,
    constant: u64,
    active: u64,
    reset_value: u64,
    sum_axis: usize,
    reset_axis: Option<usize>,
) -> (CarryJson, Vec<String>) {
    let mut d = CarryJson::new();
    let names = d.feedback_registered_chain(4, "fb");
    let reset = d.net("reset_signal");
    let clock = d.admitted_clock();
    d.cells.insert(
        "reset_source".into(),
        json!({
            "type": "LUT", "parameters": {"K": "100", "INIT": "1010101010101010"},
            "attributes": {}, "port_directions": {"I": "input", "Q": "output"},
            "connections": {"I": [clock, "0", "0", "0"], "Q": [reset]},
        }),
    );
    let reset_axis = reset_axis.unwrap_or_else(|| 1 - sum_axis);
    let truth: u64 = (0..16)
        .map(|i| {
            let v = if (i >> reset_axis) & 1 == active {
                reset_value
            } else {
                (i >> sum_axis) & 1
            };
            v << i
        })
        .sum();
    let other = if const_axis == "A" { "B" } else { "A" };
    for (index, name) in names.iter().enumerate() {
        let q = d.cells[name]["connections"]["B"].clone();
        let fa = &mut d.cells[name]["connections"];
        fa[const_axis] = json!([constant.to_string()]);
        fa[other] = q;
        let sum = fa["SUM"][0].clone();
        let mut inputs = vec![json!("0"); 4];
        inputs[sum_axis] = sum;
        inputs[reset_axis] = json!(reset);
        let out = d.net(&format!("reset_result_{index}"));
        d.cells.insert(
            format!("reset_lut_{index}"),
            json!({
                "type": "LUT", "parameters": {"K": "100", "INIT": bin(truth, 16)},
                "attributes": {}, "port_directions": {"I": "input", "Q": "output"},
                "connections": {"I": inputs, "Q": [out]},
            }),
        );
        d.cells[&format!("fb_ff_{index}")]["connections"]["D"] = json!([out]);
    }
    (d, names)
}

fn pack(d: &CarryJson, fusion: Option<&str>, place: bool) -> Outcome {
    let env: Vec<(&str, &str)> = fusion
        .map(|v| vec![("AGRV2K_CARRY_RESET_FUSION", v)])
        .unwrap_or_default();
    let how = if place {
        Invocation::no_route()
    } else {
        Invocation::pack_only()
    };
    run(&devdb("tiered"), &d.document(), &env, &how)
}

/// From test_native_carry_reset_fusion.py::test_reset_folds_only_into_sum_bank
#[test]
fn reset_folds_only_into_sum_bank() {
    let mut cases = Vec::new();
    for const_axis in ["A", "B"] {
        for constant in [0, 1] {
            for active in [0, 1] {
                for reset_value in [0, 1] {
                    for (sum_axis, reset_axis) in [(0, 1), (1, 0), (2, 3), (3, 2)] {
                        cases.push((
                            const_axis,
                            constant,
                            active,
                            reset_value,
                            sum_axis,
                            reset_axis,
                        ));
                    }
                }
            }
        }
    }
    // The 64 independent packs run four at a time (the support driver's limit).
    std::thread::scope(|scope| {
        for &(const_axis, constant, active, reset_value, sum_axis, reset_axis) in &cases {
            scope.spawn(move || {
                        let case = format!(
                            "{const_axis} const={constant} active={active} reset={reset_value} sum={sum_axis} reset_axis={reset_axis}"
                        );
                        let (mut d, names) = reset_counter(
                            const_axis,
                            constant,
                            active,
                            reset_value,
                            sum_axis,
                            Some(reset_axis),
                        );
                        let cout = d.cells[names.last().unwrap()]["connections"]["COUT"][0].clone();
                        d.external_user(cout, "carry_observer");
                        let out = pack(&d, Some("1"), false);
                        assert!(out.ok, "{case}:\n{}", out.tail());
                        let last = names.last().unwrap();
                        let exporter = out.cell(&format!("{last}_CARRY_EXPORT"));
                        assert_eq!(
                            conn(exporter, "F"),
                            &conn(out.cell("carry_observer_LC"), "I")[..1],
                            "{case}"
                        );
                        assert_eq!(
                            conn(exporter, "CIN"),
                            conn(out.cell(&format!("{last}_CARRY")), "COUT"),
                            "{case}"
                        );
                        let reset_f = conn(out.cell("reset_source_LC"), "F")[0].clone();
                        for name in &names {
                            let packed = out.cell(&format!("{name}_CARRY"));
                            assert_eq!(param(packed, "FF_USED"), 1, "{case} {name}");
                            let axis = if const_axis == "A" { 0 } else { 1 };
                            let i = conn(packed, "I");
                            assert_eq!(i[axis], reset_f, "{case} {name}");
                            assert_eq!(i[1 - axis], conn(packed, "Q")[0], "{case} {name}");
                            let mask = param(packed, "INIT");
                            for row in 0..16u64 {
                                let (mut a, mut b, carry, bank) =
                                    (row & 1, (row >> 1) & 1, (row >> 2) & 1, (row >> 3) & 1);
                                let reset = if const_axis == "A" { a } else { b };
                                if const_axis == "A" {
                                    a = constant;
                                } else {
                                    b = constant;
                                }
                                let expected = if bank == 1 {
                                    if reset == active {
                                        reset_value
                                    } else {
                                        a ^ b ^ carry
                                    }
                                } else {
                                    u64::from(a + b + carry >= 2)
                                };
                                assert_eq!(
                                    (mask >> row) & 1,
                                    expected,
                                    "{case} {name} row {row} mask {mask:#x}"
                                );
                            }
                        }
                        assert!(
                            !out.cells()
                                .keys()
                                .any(|n| n.starts_with("reset_lut_") || n.starts_with("fb_ff_")),
                            "{case}"
                        );
            });
        }
    });
}

/// From test_native_carry_reset_fusion.py::test_reset_fusion_requires_explicit_opt_in
#[test]
fn reset_fusion_requires_explicit_opt_in() {
    for flag in [None, Some("0"), Some(""), Some("true")] {
        let (d, names) = reset_counter("A", 0, 1, 0, 1, None);
        let out = pack(&d, flag, false);
        assert!(out.ok, "{flag:?}:\n{}", out.tail());
        for name in &names {
            assert_eq!(
                param(out.cell(&format!("{name}_CARRY")), "FF_USED"),
                0,
                "{flag:?} {name}"
            );
        }
    }
}

/// From test_native_carry_reset_fusion.py::test_unsupported_reset_shape_stays_on_existing_path
#[test]
fn unsupported_reset_shape_stays_on_existing_path() {
    for shape in [
        "sum_fanout",
        "reset_result_fanout",
        "lut_keep",
        "ff_keep",
        "fixed_lut",
        "extra_dependency",
        "dynamic_operands",
        "constant_operands",
        "ff_parameter",
        "constant_reset",
        "shared_carry_sums",
        "unknown_truth",
        "inverted_sum",
        "sum_only",
        "lut_parameter",
    ] {
        let (mut d, names) = reset_counter("A", 0, 1, 0, 1, None);
        let fa = names[0].clone();
        let sum0 = d.cells[&fa]["connections"]["SUM"][0].clone();
        match shape {
            "sum_fanout" => d.external_user(sum0, "external_lut"),
            "reset_result_fanout" => {
                let q = d.cells["reset_lut_0"]["connections"]["Q"][0].clone();
                d.external_user(q, "external_lut");
            }
            "lut_keep" => d.cells["reset_lut_0"]["attributes"]["keep"] = json!("1"),
            "ff_keep" => d.cells["fb_ff_0"]["attributes"]["keep"] = json!("1"),
            "fixed_lut" => d.cells["reset_lut_0"]["attributes"]["BEL"] = json!("X14Y10_SLICE0"),
            "extra_dependency" => {
                let clock = d.admitted_clock();
                let lut = &mut d.cells["reset_lut_0"];
                lut["connections"]["I"][2] = json!(clock);
                lut["parameters"]["INIT"] = json!(bin(0x4444 ^ 0xF0F0, 16));
            }
            "dynamic_operands" => {
                let clock = d.admitted_clock();
                d.cells[&fa]["connections"]["A"] = json!([clock]);
            }
            "constant_operands" => d.cells[&fa]["connections"]["B"] = json!(["1"]),
            "ff_parameter" => d.cells["fb_ff_0"]["parameters"]["INIT"] = json!("1"),
            "lut_parameter" => d.cells["reset_lut_0"]["parameters"]["user_parameter"] = json!("1"),
            "unknown_truth" => {
                d.cells["reset_lut_0"]["parameters"]["INIT"] = json!("xxxxxxxxxxxxxxxx")
            }
            "inverted_sum" => d.cells["reset_lut_0"]["parameters"]["INIT"] = json!(bin(0x1111, 16)),
            "sum_only" => d.cells["reset_lut_0"]["parameters"]["INIT"] = json!(bin(0xCCCC, 16)),
            "constant_reset" => d.cells["reset_lut_0"]["connections"]["I"][0] = json!("0"),
            "shared_carry_sums" => {
                let clock = d.admitted_clock();
                d.cells[&names[1]]["connections"]["B"] = json!([clock]);
                let sum1 = d.cells[&names[1]]["connections"]["SUM"][0].clone();
                let lut = &mut d.cells["reset_lut_0"];
                lut["connections"]["I"] = json!([sum0, sum1, "0", "0"]);
                lut["parameters"]["INIT"] = json!(bin(0x8888, 16));
                d.cells.remove("reset_lut_1");
                d.cells.remove("fb_ff_1");
            }
            _ => unreachable!(),
        }
        let out = pack(&d, Some("1"), false);
        assert!(out.ok, "{shape}:\n{}", out.tail());
        assert_eq!(
            param(out.cell(&format!("{fa}_CARRY")), "FF_USED"),
            0,
            "{shape}"
        );
    }
}

fn capture_bel_design(conflict: bool) -> (CarryJson, Vec<String>) {
    let (mut d, names) = reset_counter("A", 1, 1, 0, 1, None);
    let q = d.cells["fb_ff_0"]["connections"]["Q"][0].clone();
    d.cells["reset_source"]["connections"]["I"][0] = q;
    d.cells[&names[0]]["attributes"]["BEL"] = json!("X15Y1_SLICE5");
    d.cells["fb_ff_0"]["attributes"]["BEL"] = json!(if conflict {
        "X15Y1_SLICE6"
    } else {
        "X15Y1_SLICE5"
    });
    (d, names)
}

/// From test_native_carry_reset_fusion.py::test_reset_capture_register_bel_participates_in_preflight[True]
#[test]
fn conflicting_capture_register_bel_is_refused_before_fusion() {
    let (d, _) = capture_bel_design(true);
    let out = pack(&d, Some("1"), true);
    out.assert_failed_with("mutually inconsistent BEL constraints");
    assert!(!out.has("fused "), "{}", out.tail());
}

/// From test_native_carry_reset_fusion.py::test_reset_capture_register_bel_participates_in_preflight[False]
#[test]
fn matching_capture_register_bel_places_the_fused_carry_there() {
    let (d, names) = capture_bel_design(false);
    let out = pack(&d, Some("1"), true);
    out.assert_ok();
    let cell = out.cell(&format!("{}_CARRY", names[0]));
    assert_eq!(param(cell, "FF_USED"), 1);
    assert_eq!(attr(cell, "NEXTPNR_BEL"), Some(&json!("X15Y1_SLICE5")));
}
