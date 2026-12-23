//! Behaviour carried over from the reference engine's register-input packing and legality tests:
//! `test_uarch_register_input_legality.py`, `test_uarch_direct_d_fusion.py`
//! and `test_uarch_local_qin.py`.

#![allow(clippy::needless_range_loop)]

use crate::agrv2k_b_support as support;

use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use support::*;

fn b32(v: u32) -> String {
    format!("{v:032b}")
}

fn int2(v: &Value) -> i64 {
    i64::from_str_radix(v.as_str().unwrap(), 2).unwrap()
}

fn raw_dff(clock: i64, data: Value, q: i64, bel: Option<&str>) -> Value {
    let attrs = match bel {
        Some(bel) => json!({"NEXTPNR_BEL": bel, "BEL_STRENGTH": b32(5)}),
        None => json!({}),
    };
    json!({"hide_name": 0, "type": "DFF", "parameters": {}, "attributes": attrs,
        "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
        "connections": {"CLK": [clock], "D": [data], "Q": [q]}})
}

fn lut(init: u32, inputs: Value, output: i64, tags: &[&str]) -> Value {
    let attrs: Map<String, Value> = tags.iter().map(|t| (t.to_string(), json!("1"))).collect();
    json!({"hide_name": 0, "type": "LUT",
        "parameters": {"INIT": format!("{init:016b}"), "K": b32(4)},
        "attributes": attrs, "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": inputs, "Q": [output]}})
}

/// `_generic`'s keyword arguments.
struct Generic<'a> {
    init: u32,
    inputs: &'a [usize],
    bel: Option<&'a str>,
    tags: &'a [&'a str],
    f_used: bool,
    carry: bool,
    own_q_i3: bool,
    base: i64,
}

impl Default for Generic<'_> {
    fn default() -> Self {
        Generic {
            init: 0,
            inputs: &[],
            bel: Some("X14Y8_SLICE0"),
            tags: &[],
            f_used: false,
            carry: false,
            own_q_i3: false,
            base: 20,
        }
    }
}

fn generic(mode: &str, g: Generic) -> Value {
    let (q, clk, f) = (g.base, 2, g.base + 10);
    let mut i: Vec<Value> = (0..4).map(|k| json!(g.base + 80 + k)).collect();
    let mut inputs: HashSet<usize> = g.inputs.iter().copied().collect();
    if g.own_q_i3 {
        i[3] = json!(q);
        inputs.insert(3);
    }
    let ii: Vec<Value> = (0..4)
        .map(|k| {
            if inputs.contains(&k) {
                i[k].clone()
            } else {
                json!("x")
            }
        })
        .collect();
    let mut conns = json!({"Q": [q], "CLK": [clk], "F": if g.f_used { json!([f]) } else { json!([]) }, "I": ii});
    let mut dirs = json!({"Q": "output", "CLK": "input", "F": "output", "I": "input"});
    if g.carry {
        conns["CIN"] = json!([40]);
        conns["COUT"] = json!([41]);
        dirs["CIN"] = json!("input");
        dirs["COUT"] = json!("output");
    }
    let mut attrs = json!({"AGRV2K_REGISTER_INPUT_MODE": mode});
    if let Some(bel) = g.bel {
        attrs["NEXTPNR_BEL"] = json!(bel);
        attrs["BEL_STRENGTH"] = json!(b32(5));
    }
    for t in g.tags {
        attrs[*t] = json!("1");
    }
    json!({"hide_name": 0, "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": b32(1), "INIT": format!("{:016b}", g.init), "K": b32(4)},
        "attributes": attrs, "port_directions": dirs, "connections": conns})
}

/// `_design`: adds one admitted bus clock per single-bit CLK net.
fn design(cells: Map<String, Value>, netnames: &[(&str, i64)]) -> Value {
    let mut cells = cells;
    let mut clocks: Vec<i64> = cells
        .values()
        .filter_map(|c| {
            let b = c["connections"].get("CLK")?.as_array()?;
            if b.len() == 1 { b[0].as_i64() } else { None }
        })
        .collect();
    clocks.sort();
    clocks.dedup();
    for (index, bit) in clocks.iter().enumerate() {
        cells.insert(format!("typed_mcu_bus_clock_{index}"), json!({"hide_name": 0, "type": "MCU_BUS_CLOCK",
            "parameters": {}, "attributes": {}, "port_directions": {"CLK": "output"}, "connections": {"CLK": [bit]}}));
    }
    let nn: Map<String, Value> = netnames
        .iter()
        .map(|(n, b)| {
            (
                n.to_string(),
                json!({"hide_name": 0, "bits": [b], "attributes": {}}),
            )
        })
        .collect();
    json!({"creator": "typed register-input compiled fixture", "modules": {"top": {
        "attributes": {"top": 1}, "ports": {}, "cells": cells, "netnames": nn}}})
}

fn cells(list: Vec<(&str, Value)>) -> Map<String, Value> {
    list.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn run_env(doc: &Value, stages: Stages, extra: &[(&str, &str)]) -> Run {
    pnr(&devdb("strict"), doc, env(extra), &stages)
}

fn run(doc: &Value, stages: Stages) -> Run {
    run_env(doc, stages, &[])
}

fn place(doc: &Value) -> Run {
    run(doc, Stages::no_route())
}

fn no_place(doc: &Value) -> Run {
    run(doc, Stages::full().no_place())
}

#[track_caller]
fn fails_before_router(r: &Run, text: &str) {
    r.assert_fails_with(text);
    assert!(!r.has("Running router2"), "{}", r.tail());
}

fn slices(r: &Run) -> Vec<Value> {
    r.module()["cells"]
        .as_object()
        .unwrap()
        .values()
        .filter(|c| c["type"] == "GENERIC_SLICE")
        .cloned()
        .collect()
}

fn net_bits(r: &Run, name: &str) -> Value {
    r.module()["netnames"][name]["bits"].clone()
}

// ---------------------------------------------------------------- register-input packing

/// From test_uarch_register_input_legality.py::test_raw_dff_packs_to_exact_typed_i0_feedthrough
#[test]
fn raw_dff_packs_to_exact_typed_i0_feedthrough() {
    for name in ["state", "renamed_without_semantic_hint"] {
        let r = run(
            &design(
                cells(vec![(name, raw_dff(2, json!(3), 4, None))]),
                &[("clock", 2), ("data", 3), ("q", 4)],
            ),
            Stages::pack_only(),
        );
        r.assert_ok();
        let s = slices(&r);
        assert_eq!(s.len(), 1);
        let p = &s[0];
        assert_eq!(
            p["attributes"]["AGRV2K_REGISTER_INPUT_MODE"],
            "LUT_FEEDTHROUGH_I0"
        );
        assert_eq!(int2(&p["parameters"]["FF_USED"]), 1);
        assert_eq!(int2(&p["parameters"]["INIT"]), 0xAAAA);
        assert_eq!(p["connections"]["I"][0], net_bits(&r, "data")[0]);
        assert_eq!(p["connections"]["CLK"], net_bits(&r, "clock"));
        assert_eq!(p["connections"]["Q"], net_bits(&r, "q"));
        assert_eq!(p["connections"]["F"], json!([]));
    }
}

/// From test_uarch_register_input_legality.py::test_two_same_clock_raw_feedthroughs_place_together
#[test]
fn two_same_clock_raw_feedthroughs_place_together() {
    let d = design(
        cells(vec![
            ("left", raw_dff(2, json!(3), 4, Some("X14Y8_SLICE0"))),
            ("right", raw_dff(2, json!(5), 6, Some("X14Y8_SLICE2"))),
        ]),
        &[
            ("clock", 2),
            ("left_d", 3),
            ("left_q", 4),
            ("right_d", 5),
            ("right_q", 6),
        ],
    );
    let r = place(&d);
    r.assert_ok();
    let modes: HashSet<String> = slices(&r)
        .iter()
        .map(|c| c["attributes"]["AGRV2K_REGISTER_INPUT_MODE"].to_string())
        .collect();
    assert_eq!(modes, HashSet::from(["\"LUT_FEEDTHROUGH_I0\"".to_string()]));
}

/// From test_uarch_register_input_legality.py::test_lut_dff_fusion_preserves_distinct_typed_semantics
#[test]
fn lut_dff_fusion_preserves_distinct_typed_semantics() {
    for (init, inputs, tags, expected) in [
        (
            0xCCCC,
            json!(["x", 3, "x", "x"]),
            &[][..],
            "LUT_COMPUTE_TO_FF",
        ),
        (
            0xFF00,
            json!(["x", "x", "x", 3]),
            &["agrv2k_registered_pad_input"][..],
            "REGISTERED_PAD_I3",
        ),
        (
            0x00FF,
            json!(["x", "x", "x", 4]),
            &["agrv2k_direct_d_feedback"][..],
            "DIRECT_D_I3",
        ),
    ] {
        let d = design(
            cells(vec![
                ("logic", lut(init, inputs, 5, tags)),
                ("state", raw_dff(2, json!(5), 4, None)),
            ]),
            &[("clock", 2), ("data", 3), ("q", 4), ("lut_to_d", 5)],
        );
        let r = run(&d, Stages::pack_only());
        r.assert_ok();
        let s = slices(&r);
        assert_eq!(s.len(), 1, "{expected}");
        assert_eq!(s[0]["attributes"]["AGRV2K_REGISTER_INPUT_MODE"], expected);
        assert_eq!(int2(&s[0]["parameters"]["FF_USED"]), 1);
        assert_eq!(int2(&s[0]["parameters"]["INIT"]), init as i64);
    }
}

fn imported_zero_slice(init: u32, zero: &[usize], connected: &[usize]) -> Value {
    let mut cell = generic(
        "LUT_COMPUTE_TO_FF",
        Generic {
            init,
            inputs: connected,
            bel: None,
            ..Default::default()
        },
    );
    cell["attributes"]
        .as_object_mut()
        .unwrap()
        .shift_remove("AGRV2K_REGISTER_INPUT_MODE");
    for &i in zero {
        cell["connections"]["I"][i] = json!("0");
    }
    let names: Vec<(String, i64)> = connected
        .iter()
        .map(|&i| (format!("i{i}"), 100 + i as i64))
        .collect();
    let mut nets: Vec<(&str, i64)> = vec![("clock", 2), ("q", 20)];
    nets.extend(names.iter().map(|(n, b)| (n.as_str(), *b)));
    design(cells(vec![("imported_slice", cell)]), &nets)
}

/// From test_uarch_register_input_legality.py::test_defined_zero_slice_inputs_are_cofactored_before_disconnect
#[test]
fn defined_zero_slice_inputs_are_cofactored_before_disconnect() {
    for (init, zero, connected, expected) in [
        (0x0302u32, &[1usize, 2][..], &[0usize, 3][..], 0xFFAAi64),
        (0x0008, &[2], &[0, 1, 3], 0x0088),
        (0x0004, &[2], &[0, 1, 3], 0x0044),
        (0x00CA, &[3], &[0, 1, 2], 0xCACA),
    ] {
        let r = run(
            &imported_zero_slice(init, zero, connected),
            Stages::pack_only(),
        );
        r.assert_ok();
        let packed = r.cell("imported_slice");
        assert_eq!(int2(&packed["parameters"]["INIT"]), expected, "{init:#x}");
        let mut driven = HashSet::new();
        for c in r.module()["cells"].as_object().unwrap().values() {
            for (port, dir) in c["port_directions"].as_object().unwrap() {
                if dir == "output" {
                    for b in c["connections"]
                        .get(port)
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if b.is_i64() {
                            driven.insert(b.to_string());
                        }
                    }
                }
            }
        }
        for &i in zero {
            assert!(
                !driven.contains(&packed["connections"]["I"][i].to_string()),
                "{init:#x} I{i}"
            );
        }
        for row in 0..16 {
            let mut defined = row;
            for &i in zero {
                defined &= !(1 << i);
            }
            assert_eq!((init as i64 >> defined) & 1, (expected >> row) & 1);
        }
    }
}

/// From test_uarch_register_input_legality.py::test_defined_zero_slice_cofactor_applies_without_any_opt_in
#[test]
fn defined_zero_slice_cofactor_applies_without_any_opt_in() {
    let r = run(
        &imported_zero_slice(0x0008, &[2], &[0, 1, 3]),
        Stages::pack_only(),
    );
    r.assert_ok();
    assert_eq!(
        int2(&r.cell("imported_slice")["parameters"]["INIT"]),
        0x0088
    );
}

/// From test_uarch_register_input_legality.py::test_combinational_slice_rejects_init_depending_on_a_disconnected_input
#[test]
fn combinational_slice_rejects_init_depending_on_a_disconnected_input() {
    let mut cell = generic(
        "NONE",
        Generic {
            init: 0xE4E4,
            inputs: &[0, 2],
            ..Default::default()
        },
    );
    cell["parameters"]["FF_USED"] = json!(b32(0));
    cell["connections"]["Q"] = json!([]);
    cell["connections"]["CLK"] = json!([]);
    cell["connections"]["F"] = json!([30]);
    let d = design(
        cells(vec![("comb_slice", cell)]),
        &[("clock", 2), ("f", 30), ("i0", 100), ("i2", 102)],
    );
    place(&d).assert_fails_with("INIT depends on an unconnected LUT input");
}

fn mcu_dout(bit: i64) -> Value {
    json!({"hide_name": 0, "type": "MCU_DOUT", "parameters": {}, "attributes": {},
        "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [bit]}})
}

/// From test_uarch_register_input_legality.py::test_forged_unconnected_compute_slice_remains_fail_closed
#[test]
fn forged_unconnected_compute_slice_remains_fail_closed() {
    for (drop_init, reason) in [
        (
            false,
            "LUT_COMPUTE_TO_FF: INIT depends on an unconnected LUT input",
        ),
        (true, "missing INIT parameter"),
    ] {
        let mut bad = generic(
            "LUT_COMPUTE_TO_FF",
            Generic {
                init: 0x0008,
                inputs: &[0, 1, 3],
                bel: None,
                ..Default::default()
            },
        );
        if drop_init {
            bad["parameters"]
                .as_object_mut()
                .unwrap()
                .shift_remove("INIT");
        }
        let d = design(
            cells(vec![("boundary_state", bad), ("mcu_h0", mcu_dout(20))]),
            &[("clock", 2), ("boundary_output", 20)],
        );
        let r = run(&d, Stages::pack_only());
        r.assert_fails_with(reason);
        assert!(!r.has("Placing design"));
    }
}

/// From test_uarch_register_input_legality.py::test_fixed_bel_cannot_bypass_placer_or_preroute_drc
#[test]
fn fixed_bel_cannot_bypass_placer_or_preroute_drc() {
    let cases = [
        (
            generic("FORGED_MODE", Generic::default()),
            "unknown AGRV2K_REGISTER_INPUT_MODE",
        ),
        (
            generic(
                "LUT_FEEDTHROUGH_I0",
                Generic {
                    init: 0xCCCC,
                    inputs: &[0],
                    ..Default::default()
                },
            ),
            "requires INIT=0xAAAA",
        ),
        (
            generic(
                "LUT_FEEDTHROUGH_I0",
                Generic {
                    init: 0xAAAA,
                    inputs: &[3],
                    ..Default::default()
                },
            ),
            "data net on I[0] only",
        ),
        (
            generic(
                "LUT_FEEDTHROUGH_I0",
                Generic {
                    init: 0xAAAA,
                    inputs: &[0],
                    f_used: true,
                    ..Default::default()
                },
            ),
            "requires unused F",
        ),
        (
            generic(
                "LUT_FEEDTHROUGH_I0",
                Generic {
                    init: 0xAAAA,
                    inputs: &[0],
                    carry: true,
                    ..Default::default()
                },
            ),
            "carry closure rejects unbound or unauthenticated member",
        ),
        (
            generic(
                "LUT_COMPUTE_TO_FF",
                Generic {
                    init: 0x00FF,
                    own_q_i3: true,
                    tags: &["agrv2k_direct_d_feedback"],
                    ..Default::default()
                },
            ),
            "cannot inherit",
        ),
    ];
    for (cell, reason) in cases {
        let d = design(
            cells(vec![("forged", cell)]),
            &[
                ("clock", 2),
                ("q", 20),
                ("i0", 100),
                ("i3", 103),
                ("f", 30),
                ("cin", 40),
                ("cout", 41),
            ],
        );
        fails_before_router(&place(&d), reason);
        fails_before_router(&no_place(&d), reason);
    }
}

/// From test_uarch_register_input_legality.py::test_direct_d_site_policy_is_identical_at_heap_and_preroute_boundaries
#[test]
fn direct_d_site_policy_is_identical_at_heap_and_preroute() {
    let at = |bel: &str, explicit: bool, tagged: bool| {
        let tags: &[&str] = if tagged {
            &["agrv2k_direct_d_feedback"]
        } else {
            &[]
        };
        let mut cell = generic(
            "DIRECT_D_I3",
            Generic {
                init: 0x00FF,
                bel: Some(bel),
                own_q_i3: true,
                tags,
                ..Default::default()
            },
        );
        if !explicit {
            cell["attributes"]
                .as_object_mut()
                .unwrap()
                .shift_remove("AGRV2K_REGISTER_INPUT_MODE");
        }
        design(cells(vec![("state", cell)]), &[("clock", 2), ("q", 20)])
    };
    let outside = "outside the qualified direct-D site/presentation pool";
    fails_before_router(&place(&at("X14Y8_SLICE0", true, false)), outside);
    fails_before_router(&no_place(&at("X14Y8_SLICE0", true, false)), outside);
    place(&at("X14Y11_SLICE4", true, false)).assert_ok();
    let r = no_place(&at("X14Y11_SLICE4", true, false));
    r.assert_ok();
    r.assert_log("pre-route DRC verified 1 typed register-input requirement");
    place(&at("X14Y11_SLICE4", false, true)).assert_ok();
    no_place(&at("X14Y11_SLICE4", false, true)).assert_ok();
}

// ---------------------------------------------------------------- native direct-D pool

const POOL: [&str; 4] = [
    "X14Y11_SLICE4",
    "X14Y11_SLICE5",
    "X14Y11_SLICE6",
    "X14Y11_SLICE7",
];

fn native_direct(
    count: usize,
    occupied: &[&str],
    clocks: Option<&[i64]>,
    declared: Option<usize>,
) -> Value {
    let declared = declared.unwrap_or(count);
    let default_clocks = vec![2i64; count];
    let clocks = clocks.unwrap_or(&default_clocks);
    let mut cs = Map::new();
    let mut names: Vec<(String, i64)> = vec![];
    for index in 0..count {
        let base = 20 + 200 * index as i64;
        let mut cell = generic(
            "DIRECT_D_I3",
            Generic {
                init: 0x00FF,
                bel: None,
                own_q_i3: true,
                tags: &["agrv2k_direct_d_feedback"],
                base,
                ..Default::default()
            },
        );
        cell["connections"]["CLK"] = json!([clocks[index]]);
        let a = &mut cell["attributes"];
        a["agrv2k_direct_d_origin"] = json!("qin-pack-inferred-own-q");
        a["AGRV2K_NATIVE_DIRECT_D_POOL"] = json!("X14Y11_SLICE4_7_V1");
        a["AGRV2K_NATIVE_DIRECT_D_COUNT"] = json!(declared.to_string());
        cs.insert(format!("state{index}"), cell);
        names.push((format!("q{index}"), base));
        names.push((format!("clock{}", clocks[index]), clocks[index]));
    }
    for (index, bel) in occupied.iter().enumerate() {
        let base = 2000 + 200 * index as i64;
        cs.insert(
            format!("occupied{index}"),
            generic(
                "LUT_COMPUTE_TO_FF",
                Generic {
                    init: 0xAAAA,
                    inputs: &[0],
                    bel: Some(bel),
                    base,
                    ..Default::default()
                },
            ),
        );
        names.push((format!("occupied_q{index}"), base));
        names.push((format!("occupied_i{index}"), base + 80));
    }
    let nets: Vec<(&str, i64)> = names.iter().map(|(n, b)| (n.as_str(), *b)).collect();
    design(cs, &nets)
}

fn state_bels(r: &Run, count: usize) -> Vec<String> {
    (0..count)
        .map(|i| {
            r.cell(&format!("state{i}"))["attributes"]["NEXTPNR_BEL"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_heap_matches_distinct_qualified_sites
#[test]
fn native_direct_d_pool_heap_matches_distinct_qualified_sites() {
    for count in [1, 2, 3] {
        for seed in [1, 7, 29] {
            let r = run(
                &native_direct(count, &[], None, None),
                Stages::no_route().seed(seed),
            );
            r.assert_ok();
            let bels = state_bels(&r, count);
            let set: HashSet<&String> = bels.iter().collect();
            assert_eq!(set.len(), count, "{count} {seed}");
            assert!(bels.iter().all(|b| POOL.contains(&b.as_str())), "{bels:?}");
            assert!(!r.has(&format!("matched {count} native direct-D cell(s)")));
        }
    }
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_rejects_every_replay_bel_before_placement
#[test]
fn native_direct_d_pool_rejects_every_replay_bel_before_placement() {
    let replay = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("parity-agrv2k_b-replay-{}.csv", std::process::id()));
    std::fs::write(&replay, "state0,X14Y11_SLICE7\n").unwrap();
    let path = replay.to_string_lossy().into_owned();
    for hard in [false, true] {
        for stages in [Stages::no_route(), Stages::full()] {
            let mut extra = vec![("AGRV2K_REPLAY_BELS", path.as_str())];
            if hard {
                extra.push(("AGRV2K_REPLAY_BELS_HARD", "1"));
            }
            let r = run_env(&native_direct(1, &[], None, None), stages, &extra);
            fails_before_router(&r, "replay BEL map names native direct-D member 'state0'");
            r.assert_log("native members must be allocated only by HeAP");
            assert!(!r.has("bound 1 explicit direct-D") && !r.has("replay-bound 1 checkpoint BEL"));
        }
    }
    let _ = std::fs::remove_file(&replay);
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_allows_external_f_observers
#[test]
fn native_direct_d_pool_allows_external_f_observers() {
    for count in [1usize, 2, 3] {
        let mut d = native_direct(count, &[], None, None);
        let m = &mut d["modules"]["top"];
        for index in 0..count {
            let f = 20 + 200 * index as i64 + 10;
            m["cells"][format!("state{index}")]["connections"]["F"] = json!([f]);
            m["cells"][format!("observer{index}")] =
                lut(0xAAAA, json!([f, "x", "x", "x"]), 5000 + index as i64, &[]);
            m["netnames"][format!("f{index}")] =
                json!({"hide_name": 0, "bits": [f], "attributes": {}});
            m["netnames"][format!("observer{index}_q")] =
                json!({"hide_name": 0, "bits": [5000 + index], "attributes": {}});
        }
        run(&d, Stages::pack_only()).assert_ok();
    }
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_rejects_external_q_consumers_before_router
#[test]
fn native_direct_d_pool_rejects_external_q_consumers_before_router() {
    for hard in [false, true] {
        for stages in [Stages::pack_only(), Stages::full().no_place()] {
            let mut d = native_direct(1, &[], None, None);
            let m = &mut d["modules"]["top"];
            if hard {
                m["cells"]["observer"] = mcu_dout(20);
            } else {
                m["cells"]["observer"] = lut(0xAAAA, json!([20, "x", "x", "x"]), 5000, &[]);
                m["netnames"]["observer_q"] =
                    json!({"hide_name": 0, "bits": [5000], "attributes": {}});
            }
            fails_before_router(&run(&d, stages), "registered Q to be local-only");
        }
    }
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_uses_alternate_site_when_one_is_occupied
#[test]
fn native_direct_d_pool_uses_alternate_site_when_one_is_occupied() {
    let r = run(
        &native_direct(1, &["X14Y11_SLICE4"], None, None),
        Stages::no_route().seed(3),
    );
    r.assert_ok();
    assert!(POOL[1..].contains(&state_bels(&r, 1)[0].as_str()));
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_composes_with_explicit_member_and_occupancy
#[test]
fn native_direct_d_pool_composes_with_explicit_member_and_occupancy() {
    let mut mixed = native_direct(2, &[], None, None);
    let a = mixed["modules"]["top"]["cells"]["state1"]["attributes"]
        .as_object_mut()
        .unwrap();
    a.shift_remove("AGRV2K_NATIVE_DIRECT_D_POOL");
    a.shift_remove("AGRV2K_NATIVE_DIRECT_D_COUNT");
    a.insert(
        "agrv2k_direct_d_origin".into(),
        json!("explicit-qualified-footprint"),
    );
    a.insert("NEXTPNR_BEL".into(), json!("X14Y11_SLICE4"));
    a.insert("BEL_STRENGTH".into(), json!(b32(5)));
    let r = run(&mixed, Stages::no_route().seed(11));
    r.assert_ok();
    assert_eq!(
        r.cell("state1")["attributes"]["NEXTPNR_BEL"],
        "X14Y11_SLICE4"
    );
    assert!(POOL[1..].contains(&state_bels(&r, 1)[0].as_str()));

    let r = run(
        &native_direct(3, &["X14Y11_SLICE4"], None, None),
        Stages::no_route().seed(13),
    );
    r.assert_ok();
    let bels: HashSet<String> = state_bels(&r, 3).into_iter().collect();
    assert_eq!(bels, POOL[1..].iter().map(|s| s.to_string()).collect());
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_fails_closed_when_capacity_is_insufficient
#[test]
fn native_direct_d_pool_fails_closed_when_capacity_is_insufficient() {
    let r = run(
        &native_direct(3, &["X14Y11_SLICE4", "X14Y11_SLICE5"], None, None),
        Stages::no_route().seed(17),
    );
    assert!(!r.ok, "accepted");
    assert!(!r.has("Running router2"));
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_fails_closed_when_capacity_is_insufficient
/// (the HeAP diagnostic; nextpnr's also names its `--placer-heap-cell-placement-timeout`
/// flag, which this placer has no command line for)
#[test]
fn native_direct_d_pool_capacity_failure_is_a_heap_placement_failure() {
    let r = run(
        &native_direct(3, &["X14Y11_SLICE4", "X14Y11_SLICE5"], None, None),
        Stages::no_route().seed(17),
    );
    r.assert_fails_with("Unable to find legal placement for cell");
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_preroute_drc_and_no_place_closure
#[test]
fn native_direct_d_pool_preroute_drc_and_no_place_closure() {
    let r = run(&native_direct(1, &[], None, None), Stages::full().seed(5));
    r.assert_ok();
    r.assert_log("pre-route DRC matched 1 native direct-D cell(s)");
    let r = no_place(&native_direct(1, &[], None, None));
    assert!(!r.ok);
    assert!(
        r.has("has no bound BEL") || r.has("pre-route clock closure rejects unplaced active slice"),
        "{}",
        r.tail()
    );
    assert!(!r.has("Running router2"));
}

/// From test_uarch_register_input_legality.py::test_native_direct_d_pool_rejects_four_cells_and_clock_conflicts
#[test]
fn native_direct_d_pool_rejects_four_cells_and_clock_conflicts() {
    let r = run(&native_direct(4, &[], None, Some(3)), Stages::pack_only());
    r.assert_fails_with("only exact 1..3-cell compositions are qualified");
    let r = place(&native_direct(2, &[], Some(&[2, 3]), None));
    assert!(!r.ok);
    assert!(
        r.has("shared CLOCK")
            || r.has("placer-heap-cell-placement-timeout")
            || r.has("multiple whole-device clocks"),
        "{}",
        r.tail()
    );
}

/// From test_uarch_register_input_legality.py::test_malformed_native_direct_d_metadata_fails_before_no_place_router
#[test]
fn malformed_native_direct_d_metadata_fails_before_no_place_router() {
    for (key, value, reason) in [
        (
            "AGRV2K_NATIVE_DIRECT_D_POOL",
            "forged",
            "unknown AGRV2K_NATIVE_DIRECT_D_POOL",
        ),
        (
            "AGRV2K_NATIVE_DIRECT_D_COUNT",
            "4",
            "must be exactly 1, 2, or 3",
        ),
        (
            "agrv2k_direct_d_origin",
            "explicit",
            "lacks exact inferred own-Q provenance",
        ),
    ] {
        let mut d = native_direct(1, &[], None, None);
        d["modules"]["top"]["cells"]["state0"]["attributes"][key] = json!(value);
        fails_before_router(&no_place(&d), reason);
    }
}

/// From test_uarch_register_input_legality.py::test_bad_cluster_member_rejects_before_placement
#[test]
fn bad_cluster_member_rejects_before_placement() {
    let bad = generic(
        "FORGED_MODE",
        Generic {
            bel: None,
            ..Default::default()
        },
    );
    let d = design(
        cells(vec![("boundary_state", bad), ("mcu_h0", mcu_dout(20))]),
        &[("clock", 2), ("boundary_output", 20)],
    );
    let r = run(&d, Stages::pack_only());
    r.assert_fails_with("relative cluster rejects malformed register input on 'boundary_state'");
    r.assert_log("unknown AGRV2K_REGISTER_INPUT_MODE");
}

// ---------------------------------------------------------------- raw direct-D fusion

fn observed_feedback(count: i64) -> Value {
    let mut cs = Map::new();
    let mut names: Vec<(String, i64)> = vec![];
    for index in 0..count {
        let (q, f, observed) = (10 + index * 3, 11 + index * 3, 12 + index * 3);
        let mut l = lut(0x00ff, json!(["0", "0", "0", q]), f, &[]);
        let a = &mut l["attributes"];
        a["agrv2k_direct_d_feedback"] = json!("1");
        a["agrv2k_direct_d_observe_f"] = json!("1");
        a["agrv2k_direct_d_origin"] = json!("qin-pack-inferred-own-q");
        a["AGRV2K_NATIVE_DIRECT_D_POOL"] = json!("X14Y11_SLICE4_7_V1");
        a["AGRV2K_NATIVE_DIRECT_D_COUNT"] = json!(count.to_string());
        cs.insert(format!("feedback{index}"), l);
        cs.insert(format!("state{index}"), raw_dff(2, json!(f), q, None));
        cs.insert(
            format!("observer{index}"),
            lut(0xaaaa, json!([f, "0", "0", "0"]), observed, &[]),
        );
        names.push((format!("q{index}"), q));
        names.push((format!("f{index}"), f));
        names.push((format!("observed{index}"), observed));
    }
    let nets: Vec<(&str, i64)> = names.iter().map(|(n, b)| (n.as_str(), *b)).collect();
    design(cs, &nets)
}

/// From test_uarch_direct_d_fusion.py::test_raw_direct_d_fusion_preserves_registered_q_and_observed_f
#[test]
fn raw_direct_d_fusion_preserves_registered_q_and_observed_f() {
    for count in [1, 2, 3] {
        let r = run(&observed_feedback(count), Stages::pack_only());
        r.assert_ok();
        for index in 0..count {
            let fused = r.cell(&format!("feedback{index}_LC"));
            assert_eq!(int2(&fused["parameters"]["FF_USED"]), 1);
            assert_eq!(
                fused["attributes"]["AGRV2K_REGISTER_INPUT_MODE"],
                "DIRECT_D_I3"
            );
            assert_eq!(
                fused["connections"]["Q"],
                net_bits(&r, &format!("q{index}"))
            );
            assert_eq!(
                json!([fused["connections"]["I"][3]]),
                fused["connections"]["Q"]
            );
            assert_eq!(
                fused["connections"]["F"],
                net_bits(&r, &format!("f{index}"))
            );
            assert_eq!(
                json!([r.cell(&format!("observer{index}_LC"))["connections"]["I"][0]]),
                fused["connections"]["F"]
            );
            assert!(r.module()["cells"].get(format!("state{index}")).is_none());
        }
    }
}

/// From test_uarch_direct_d_fusion.py::test_raw_direct_d_fusion_rejects_ambiguous_or_wrong_feedback
#[test]
fn raw_direct_d_fusion_rejects_ambiguous_or_wrong_feedback() {
    for second_dff in [true, false] {
        let mut d = observed_feedback(1);
        let m = &mut d["modules"]["top"]["cells"];
        if second_dff {
            m["second"] = raw_dff(2, json!(11), 99, None);
        } else {
            m["feedback0"]["connections"]["I"][3] = json!("0");
        }
        let r = run(&d, Stages::pack_only());
        assert!(!r.ok, "accepted");
        assert!(r.has("direct-D") || r.has("DIRECT_D"), "{}", r.tail());
    }
}

/// From test_uarch_direct_d_fusion.py::test_native_direct_d_buffers_single_unreachable_mcu_input
#[test]
fn native_direct_d_buffers_single_unreachable_mcu_input() {
    let mut d = observed_feedback(1);
    let m = &mut d["modules"]["top"];
    m["cells"]["feedback0"]["parameters"]["INIT"] = json!(format!("{:016b}", 0x00cc));
    m["cells"]["feedback0"]["connections"]["I"][1] = json!(50);
    m["cells"]["mcu_hwrite"] = json!({"type": "MCU_DIN", "parameters": {}, "attributes": {},
        "port_directions": {"DIN": "output"}, "connections": {"DIN": [50]}});
    m["netnames"]["hwrite"] = json!({"bits": [50], "attributes": {}, "hide_name": 0});
    let r = run(&d, Stages::pack_only());
    r.assert_ok();
    let fused = r.cell("feedback0_LC");
    let hwrite = net_bits(&r, "hwrite")[0].clone();
    let i1 = fused["connections"]["I"][1].clone();
    assert_ne!(i1, hwrite);
    let bridge = r.module()["cells"]
        .as_object()
        .unwrap()
        .values()
        .find(|c| c["connections"].get("F") == Some(&json!([i1])))
        .expect("no bridge");
    assert!(
        bridge["connections"]["I"]
            .as_array()
            .unwrap()
            .contains(&hwrite)
    );
    assert_eq!(int2(&bridge["parameters"]["FF_USED"]), 0);
}

/// From test_uarch_direct_d_fusion.py::test_fanout_split_direct_d_still_fuses_with_observed_f
#[test]
fn fanout_split_direct_d_still_fuses_with_observed_f() {
    for maxfo in [2, 4] {
        let mut d = observed_feedback(1);
        let observer = d["modules"]["top"]["cells"]["observer0"].clone();
        for index in 0..12 {
            let mut o = observer.clone();
            o["connections"]["Q"] = json!([100 + index]);
            d["modules"]["top"]["cells"][format!("extra{index}")] = o;
        }
        weird_agrv2k::front::buffers::fanout_split(&mut d, maxfo).unwrap();
        assert_eq!(
            d["modules"]["top"]["cells"]["state0"]["connections"]["D"],
            json!([11])
        );
        let r = run(&d, Stages::pack_only());
        r.assert_ok();
        let fused = r.cell("feedback0_LC");
        assert_eq!(int2(&fused["parameters"]["FF_USED"]), 1);
        assert_eq!(
            json!([fused["connections"]["I"][3]]),
            fused["connections"]["Q"]
        );
        assert_eq!(fused["connections"]["F"].as_array().unwrap().len(), 1);
    }
}

// ---------------------------------------------------------------- local Qin

/// From test_uarch_local_qin.py::test_local_qin_fusion_preserves_registered_observer
#[test]
fn local_qin_fusion_preserves_registered_observer() {
    let d = design(
        cells(vec![
            (
                "state",
                lut(
                    0x0f0f,
                    json!(["0", "0", 5, "0"]),
                    6,
                    &["agrv2k_local_qin_feedback"],
                ),
            ),
            ("state_ff", raw_dff(2, json!(6), 5, None)),
            ("observer", raw_dff(2, json!(5), 8, None)),
        ]),
        &[("clock", 2), ("q", 5), ("next", 6), ("observed", 8)],
    );
    let r = run(&d, Stages::pack_only());
    r.assert_ok();
    let state = r.cell("state_LC");
    assert_eq!(
        state["attributes"]["AGRV2K_REGISTER_INPUT_MODE"],
        "LOCAL_QIN_I2"
    );
    let q = &state["connections"]["Q"][0];
    assert_eq!(&state["connections"]["I"][2], q);
    assert_eq!(state["connections"]["F"], json!([]));
    assert!(
        r.module()["cells"]
            .as_object()
            .unwrap()
            .iter()
            .any(|(n, c)| n != "state_LC"
                && c["connections"]
                    .get("I")
                    .and_then(Value::as_array)
                    .is_some_and(|i| i.contains(q)))
    );
}

/// From test_uarch_local_qin.py::test_native_enable_and_local_qin_pack_together
#[test]
fn native_enable_and_local_qin_pack_together() {
    let dffe = json!({"hide_name": 0, "type": "DFFE", "parameters": {},
        "attributes": {"AGRV2K_SHARED_CONTROL_MODE": "CLOCK_ENABLE_POS", "AGRV2K_ENABLE_GROUP_ID": "0123456789abcdef"},
        "port_directions": {"CLK": "input", "EN": "input", "D": "input", "Q": "output"},
        "connections": {"CLK": [2], "EN": [3], "D": [6], "Q": [5]}});
    let mut d = design(
        cells(vec![
            (
                "state",
                lut(
                    0x0f0f,
                    json!(["0", "0", 5, "0"]),
                    6,
                    &["agrv2k_local_qin_feedback"],
                ),
            ),
            ("state_ff", dffe),
            ("observer", raw_dff(2, json!(5), 8, None)),
        ]),
        &[
            ("clock", 2),
            ("enable", 3),
            ("q", 5),
            ("next", 6),
            ("observed", 8),
        ],
    );
    let qenv = weird_agrv2k::front::qin::QinEnv {
        native_enable_local_qin: Some("1".into()),
        shared_control_enable: Some("1".into()),
        ..Default::default()
    };
    let (count, _) = weird_agrv2k::front::qin::lower_local_qin_feedback(&mut d, &qenv).unwrap();
    assert_eq!(count, 1);
    let lowered = &d["modules"]["top"]["cells"];
    assert_eq!(lowered["state_ff"]["connections"]["EN"], json!([3]));
    assert_eq!(
        lowered["state"]["attributes"]["agrv2k_local_qin_feedback"],
        "1"
    );
    let r = run_env(
        &d,
        Stages::pack_only(),
        &[
            ("AGRV2K_SHARED_CONTROL_ENABLE", "1"),
            ("AGRV2K_NATIVE_ENABLE_LOCAL_QIN", "1"),
        ],
    );
    r.assert_ok();
    let state = r.cell("state_LC");
    let a = &state["attributes"];
    assert_eq!(a["AGRV2K_REGISTER_INPUT_MODE"], "LOCAL_QIN_I2");
    assert_eq!(a["AGRV2K_SHARED_CONTROL_MODE"], "CLOCK_ENABLE_POS");
    assert_eq!(a["AGRV2K_ENABLE_GROUP_ID"], "0123456789abcdef");
    assert_eq!(a["AGRV2K_CLOCK_ENABLE_NET"], "enable");
    assert_eq!(state["connections"]["I"][2], state["connections"]["Q"][0]);
    assert_eq!(state["connections"]["F"], json!([]));
    let q = &state["connections"]["Q"][0];
    assert!(
        r.module()["cells"]
            .as_object()
            .unwrap()
            .iter()
            .any(|(n, c)| n != "state_LC"
                && c["connections"]
                    .get("I")
                    .and_then(Value::as_array)
                    .is_some_and(|i| i.contains(q)))
    );
}

/// From test_uarch_local_qin.py::test_local_qin_routes_same_slice_feedback
#[test]
fn local_qin_routes_same_slice_feedback() {
    let db = devdb("strict");
    let text = std::fs::read_to_string(db.join("dev_belpins.csv")).unwrap();
    let pins: HashMap<(String, String), String> = text
        .lines()
        .skip(1)
        .map(|l| l.split(',').collect::<Vec<_>>())
        .map(|f| ((f[0].to_string(), f[1].to_string()), f[2].to_string()))
        .collect();
    let text = std::fs::read_to_string(db.join("dev_pips.csv")).unwrap();
    let admitted: HashSet<&str> = text
        .lines()
        .skip(1)
        .filter_map(|l| l.split(',').next())
        .collect();
    for site in ["X14Y11_SLICE4", "X10Y4_SLICE0", "X1Y4_SLICE2"] {
        let mut state = generic(
            "LOCAL_QIN_I2",
            Generic {
                init: 0x0f0f,
                bel: Some(site),
                tags: &["agrv2k_local_qin_feedback"],
                ..Default::default()
            },
        );
        state["connections"]["I"] = json!(["0", "0", 20, "0"]);
        let r = run(
            &design(cells(vec![("state", state)]), &[("clock", 2), ("q", 20)]),
            Stages::full(),
        );
        r.assert_ok();
        let q = r.cell("state")["connections"]["Q"][0].clone();
        let mut edges: HashSet<String> = HashSet::new();
        for n in r.module()["netnames"].as_object().unwrap().values() {
            if n["bits"] == json!([q]) {
                edges.extend(routing_pips(n));
            }
        }
        assert!(
            edges.iter().all(|e| admitted.contains(e.as_str())),
            "{site}: {edges:?}"
        );
        let source = &pins[&(site.to_string(), "Q".to_string())];
        let sink = &pins[&(site.to_string(), "I[2]".to_string())];
        let mut reached: HashSet<String> = HashSet::from([source.clone()]);
        loop {
            let next: HashSet<String> = edges
                .iter()
                .filter_map(|e| {
                    let (a, b) = e.split_once('.')?;
                    reached.contains(a).then(|| b.to_string())
                })
                .collect();
            let before = reached.len();
            reached.extend(next);
            if reached.len() == before {
                break;
            }
        }
        assert!(reached.contains(sink), "{site}: {edges:?}");
        assert_eq!(r.cell("state")["connections"]["I"][2], q);
        assert_eq!(
            r.cell("state")["attributes"]["AGRV2K_REGISTER_INPUT_MODE"],
            "LOCAL_QIN_I2"
        );
    }
}

/// From test_uarch_local_qin.py::test_local_qin_rejects_malformed_native_shape
#[test]
fn local_qin_rejects_malformed_native_shape() {
    for fault in ["wrong_q", "no_tag", "unused_c", "live_f"] {
        for stages in [Stages::no_route(), Stages::full().no_place()] {
            let mut c = generic(
                "LOCAL_QIN_I2",
                Generic {
                    init: 0x0f0f,
                    tags: &["agrv2k_local_qin_feedback"],
                    ..Default::default()
                },
            );
            c["connections"]["I"] = json!(["0", "0", 20, "0"]);
            match fault {
                "wrong_q" => c["connections"]["I"][2] = json!("1"),
                "no_tag" => {
                    c["attributes"]
                        .as_object_mut()
                        .unwrap()
                        .shift_remove("agrv2k_local_qin_feedback");
                }
                "unused_c" => c["parameters"]["INIT"] = json!(format!("{:016b}", 0xaaaa)),
                _ => c["connections"]["F"] = json!([30]),
            }
            let r = run(
                &design(
                    cells(vec![("state", c)]),
                    &[("clock", 2), ("q", 20), ("f", 30)],
                ),
                stages,
            );
            assert!(!r.ok && r.has("LOCAL_QIN_I2"), "{fault}:\n{}", r.tail());
        }
    }
}
