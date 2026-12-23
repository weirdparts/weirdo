//! Behaviour carried over from the reference engine's LUT/FF broadcast, source-typed crossbar, MCU and
//! soft-ripple Region, interconnect timing, congestion penalty and slice
//! timing tests.

use crate::agrv2k_b_support as support;

use serde_json::{Map, Value, json};
use std::path::Path;
use support::*;
use weird_agrv2k::agrv2k::Arch;
use weird_agrv2k::agrv2k::{
    LUT_INPUTS, SLICE_CARRY_TO_COUT_NS, SLICE_CIN_SETUP_NS, SLICE_CIN_TO_F_NS, SLICE_CLK_TO_Q_NS,
    SLICE_HOLD_NS, SLICE_LUT_TO_F_NS, SLICE_SETUP_NS,
};
use weird_agrv2k::id::ids;

fn b32(v: u32) -> String {
    format!("{v:032b}")
}

fn net(bit: i64) -> Value {
    json!({"hide_name": 0, "bits": [bit], "attributes": {}})
}

fn top(cells: Value, netnames: Value) -> Value {
    json!({"creator": "compiled fixture", "modules": {"top": {
        "attributes": {"top": 1}, "ports": {}, "cells": cells, "netnames": netnames}}})
}

fn int2(v: &Value) -> i64 {
    i64::from_str_radix(v.as_str().unwrap(), 2).unwrap()
}

fn cells_of(run: &Run) -> Map<String, Value> {
    run.module()["cells"].as_object().unwrap().clone()
}

fn arch(devdb: &Path, extra: &[(&str, &str)]) -> anyhow::Result<Arch> {
    let s = devdb.to_string_lossy().into_owned();
    let mut arch = Arch::new([("chipdb", s.as_str())], env(extra))?;
    arch.init()?;
    Ok(arch)
}

// ---------------------------------------------------------------- LUT/FF broadcast

fn lut(init: u32, inputs: Value, output: i64) -> Value {
    json!({"hide_name": 0, "type": "LUT",
        "parameters": {"INIT": format!("{init:016b}"), "K": b32(4)},
        "attributes": {}, "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": inputs, "Q": [output]}})
}

fn raw_dff(clock: i64, data: i64, q: i64) -> Value {
    json!({"hide_name": 0, "type": "DFF", "parameters": {}, "attributes": {},
        "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
        "connections": {"CLK": [clock], "D": [data], "Q": [q]}})
}

#[derive(Default)]
struct Broadcast {
    observer: bool,
    feedback: bool,
    locked: bool,
}

fn broadcast_design(count: i64, b: &Broadcast) -> Value {
    let mut cells = Map::new();
    cells.insert("driver".into(), raw_dff(2, 3, 10));
    let mut data = lut(
        0x5555,
        json!([if b.feedback { 20 } else { 10 }, "0", "0", "0"]),
        11,
    );
    data["attributes"]["module_not_derived"] = json!(b32(1));
    if b.locked {
        data["attributes"]["BEL"] = json!("X14Y8_SLICE0");
    }
    cells.insert("data".into(), data);
    for i in 0..count {
        cells.insert(format!("state{i}"), raw_dff(2, 11, 20 + i));
    }
    if b.observer {
        cells.insert(
            "observe".into(),
            lut(0xAAAA, json!([11, "0", "0", "0"]), 40),
        );
    }
    cells.insert("typed_mcu_bus_clock_0".into(), json!({"hide_name": 0, "type": "MCU_BUS_CLOCK",
        "parameters": {}, "attributes": {}, "port_directions": {"CLK": "output"}, "connections": {"CLK": [2]}}));
    top(
        Value::Object(cells),
        json!({"clock": net(2), "driver_d": net(3), "driver_q": net(10), "data": net(11)}),
    )
}

fn pack_strict(design: &Value, extra: &[(&str, &str)]) -> Run {
    pnr(&devdb("strict"), design, env(extra), &Stages::pack_only())
}

const BROADCAST: (&str, &str) = ("AGRV2K_LUT_FF_BROADCAST", "1");

/// From test_uarch_lut_ff_broadcast.py::test_broadcast_fuses_each_register_without_a_shared_data_slice
#[test]
fn broadcast_fuses_each_register_without_a_shared_data_slice() {
    for count in [2, 4, 16] {
        let d = broadcast_design(count, &Broadcast::default());
        let off = pack_strict(&d, &[]);
        off.assert_ok();
        let on = pack_strict(&d, &[BROADCAST]);
        on.assert_ok();
        let slices = |r: &Run| {
            cells_of(r)
                .values()
                .filter(|c| c["type"] == "GENERIC_SLICE")
                .count()
        };
        assert_eq!(slices(&on), slices(&off) - 1, "{count}");
        let after = cells_of(&on);
        let fused: Vec<_> = after
            .values()
            .filter(|c| c["attributes"]["AGRV2K_REGISTER_INPUT_MODE"] == "LUT_COMPUTE_TO_FF")
            .collect();
        assert_eq!(fused.len() as i64, count);
        assert!(
            fused
                .iter()
                .all(|c| int2(&c["parameters"]["INIT"]) == 0x5555)
        );
        let qs: std::collections::HashSet<String> = fused
            .iter()
            .map(|c| c["connections"]["Q"].to_string())
            .collect();
        assert_eq!(qs.len() as i64, count);
        let i0: std::collections::HashSet<String> = fused
            .iter()
            .map(|c| c["connections"]["I"][0].to_string())
            .collect();
        assert_eq!(i0.len(), 1);
        on.assert_log("duplicated 1 shared data LUT(s)");
    }
}

/// From test_uarch_lut_ff_broadcast.py::test_broadcast_preserves_noneligible_compositions
#[test]
fn broadcast_preserves_noneligible_compositions() {
    for b in [
        Broadcast {
            observer: true,
            ..Default::default()
        },
        Broadcast {
            feedback: true,
            ..Default::default()
        },
        Broadcast {
            locked: true,
            ..Default::default()
        },
    ] {
        let run = pack_strict(&broadcast_design(2, &b), &[BROADCAST]);
        run.assert_ok();
        run.assert_log("duplicated 0 shared data LUT(s)");
    }
}

/// From test_uarch_lut_ff_broadcast.py::test_broadcast_preserves_user_keep_constraints
#[test]
fn broadcast_preserves_user_keep_constraints() {
    for net_keep in [true, false] {
        let mut d = broadcast_design(2, &Broadcast::default());
        let module = &mut d["modules"]["top"];
        if net_keep {
            module["netnames"]["data"]["attributes"]["keep"] = json!("1");
        } else {
            module["cells"]["state0"]["attributes"]["keep"] = json!("1");
        }
        let run = pack_strict(&d, &[BROADCAST]);
        run.assert_ok();
        run.assert_log("duplicated 0 shared data LUT(s)");
    }
}

/// From test_uarch_lut_ff_broadcast.py::test_broadcast_switch_is_explicit
#[test]
fn broadcast_switch_is_explicit() {
    let d = broadcast_design(2, &Broadcast::default());
    let run = pack_strict(&d, &[("AGRV2K_LUT_FF_BROADCAST", "0")]);
    run.assert_ok();
    assert!(!run.has("additional copy/copies"));
    pack_strict(&d, &[("AGRV2K_LUT_FF_BROADCAST", "invalid")])
        .assert_fails_with("AGRV2K_LUT_FF_BROADCAST must be 0 or 1");
}

// ---------------------------------------------------------------- source-typed crossbar

/// `test_native_endpoint_legality._input_design(consumer_bel=...)`.
fn input_design(consumer_bel: &str) -> Value {
    json!({"creator": "N5.2 typed native-input endpoint compiled fixture", "modules": {"top": {
        "attributes": {"top": 1},
        "ports": {"pad": {"direction": "input", "bits": [10]}},
        "cells": {
            "consumer": {"hide_name": 0, "type": "GENERIC_SLICE",
                "parameters": {"FF_USED": b32(0), "INIT": format!("{:016b}", 0xAAAA), "K": b32(4)},
                "attributes": {"AGRV2K_REGISTER_INPUT_MODE": "NONE", "NEXTPNR_BEL": consumer_bel, "BEL_STRENGTH": b32(5)},
                "port_directions": {"I": "input", "F": "output", "Q": "output"},
                "connections": {"I": [2, "x", "x", "x"], "F": [], "Q": []}},
            "pad_iob": {"hide_name": 0, "type": "GENERIC_IOB", "parameters": {},
                "attributes": {"NEXTPNR_BEL": "X19Y13_IO22", "BEL_STRENGTH": b32(5)},
                "port_directions": {"PAD": "inout", "O": "output"},
                "connections": {"PAD": [10], "O": [2]}},
        },
        "netnames": {"pad": net(10), "pad_to_consumer": net(2)},
    }}})
}

fn xbar(value: Option<&str>) -> Run {
    let mut extra = vec![("AGRV2K_IO_PINPACK", "1"), ("AGRV2K_CONDPLACE", "1")];
    if let Some(v) = value {
        extra.push(("AGRV2K_SOURCE_TYPED_XBAR", v));
    }
    pnr(
        &devdb("strict"),
        &input_design("X19Y12_SLICE3"),
        env(&extra),
        &Stages::no_route(),
    )
}

/// From test_source_typed_xbar_default_native.py::test_unset_source_typed_mode_accepts_fixed_reachable_odd_slice
#[test]
fn unset_source_typed_mode_accepts_fixed_reachable_odd_slice() {
    let run = xbar(None);
    run.assert_ok();
    assert_eq!(
        run.cell("consumer")["attributes"]["NEXTPNR_BEL"],
        "X19Y12_SLICE3"
    );
}

/// From test_source_typed_xbar_default_native.py::test_explicit_zero_source_typed_mode_retains_legacy_odd_rejection
#[test]
fn explicit_zero_source_typed_mode_retains_legacy_odd_rejection() {
    xbar(Some("0")).assert_fails_with(
        "ordinary cell 'consumer' at X19Y12_SLICE3 uses an unqualified odd slice",
    );
}

/// From test_source_typed_xbar_default_native.py::test_malformed_source_typed_mode_value_fails_closed
#[test]
fn malformed_source_typed_mode_value_fails_closed() {
    xbar(Some("yes")).assert_fails_with("AGRV2K_SOURCE_TYPED_XBAR must be exactly 0 or 1");
}

// ---------------------------------------------------------------- witnessed Regions

/// From test_uarch_mcu_regions.py::test_region_bounds_are_the_retained_16_build_envelope
#[test]
fn mcu_region_witness_is_the_retained_16_build_envelope() {
    let text = std::fs::read_to_string(chipdb().join("mcu_region_witness.csv")).unwrap();
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "scope,x_min,x_max,y_min,y_max,decoded_builds,max_logic_slices,max_occupied_tiles,max_slices_per_tile,provenance",
            "wide_mcu_release,14,20,6,12,16,171,11,16,retained_four_design_four_seed_full_placement_decode",
        ]
    );
}

/// From test_uarch_soft_ripple_generality.py::test_witness_is_the_retained_four_seed_topology_envelope
#[test]
fn soft_ripple_witness_is_the_retained_four_seed_topology_envelope() {
    let text = std::fs::read_to_string(chipdb().join("soft_ripple_region_witness.csv")).unwrap();
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "scope,x_min,x_max,y_min,y_max,decoded_builds,chain_stages,max_slices_per_tile,provenance",
            "bounded_shared_fanin_soft_ripple,14,19,8,11,4,16,8,retained_four_seed_soft_ripple_endpoint_union",
        ]
    );
}

fn ripple_slice(ff_used: bool, inputs: Value, output: i64, init: u32, clock: Option<i64>) -> Value {
    json!({"hide_name": 0, "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": b32(ff_used as u32), "INIT": format!("{init:016b}"), "K": b32(4)},
        "attributes": {},
        "port_directions": {"Q": "output", "F": "output", "CLK": "input", "I": "input"},
        "connections": {
            "Q": if ff_used { json!([output]) } else { json!([]) },
            "F": if ff_used { json!([]) } else { json!([output]) },
            "CLK": match (ff_used, clock) { (true, Some(c)) => json!([c]), _ => json!([]) },
            "I": inputs}})
}

/// `test_uarch_soft_ripple_generality._synthetic_netlist`.
fn ripple(prefix: &str, chains: &[usize], second_order: bool, mcu: &[(&str, &str)]) -> Value {
    let mut cells = Map::new();
    let mut nets = Map::new();
    let mut next_bit = 2i64;
    let mut new_net = |nets: &mut Map<String, Value>, label: &str| {
        let bit = next_bit;
        next_bit += 1;
        nets.insert(format!("{prefix}_{label}"), net(bit));
        bit
    };
    let clock = new_net(&mut nets, "shared_clock");
    cells.insert(format!("{prefix}_clock_source"), json!({"hide_name": 0, "type": "MCU_BUS_CLOCK",
        "parameters": {}, "attributes": {}, "port_directions": {"CLK": "output"}, "connections": {"CLK": [clock]}}));
    let mut downstream_input = None;
    for (ci, &length) in chains.iter().enumerate() {
        let mut previous: Option<i64> = None;
        for stage in 0..length {
            let first = second_order && ci == 0 && stage == 0;
            let mut upstream = None;
            if first {
                let u = new_net(&mut nets, "second_order_upstream");
                cells.insert(
                    format!("{prefix}_second_order_upstream"),
                    ripple_slice(false, json!(["0", "0", "0", "0"]), u, 0x5A5A, None),
                );
                upstream = Some(u);
            }
            let left = new_net(&mut nets, &format!("c{ci}_r{stage}_left"));
            let right = new_net(&mut nets, &format!("c{ci}_r{stage}_right"));
            let up = upstream.map_or(json!("0"), |u| json!(u));
            cells.insert(
                format!("{prefix}_c{ci}_r{stage}_left"),
                ripple_slice(true, json!([up, "0", "0", "0"]), left, 0xCA00, Some(clock)),
            );
            cells.insert(
                format!("{prefix}_c{ci}_r{stage}_right"),
                ripple_slice(
                    true,
                    json!(["0", "0", "0", "0"]),
                    right,
                    0xAC00,
                    Some(clock),
                ),
            );
            let chain_output = new_net(&mut nets, &format!("c{ci}_s{stage}_link"));
            let side_output = new_net(&mut nets, &format!("c{ci}_s{stage}_side"));
            let prev = previous.map_or(json!("0"), |p| json!(p));
            let stage_inputs = json!([left, right, prev, "0"]);
            cells.insert(
                format!("{prefix}_c{ci}_s{stage}_alpha"),
                ripple_slice(false, stage_inputs.clone(), chain_output, 0xB2E8, None),
            );
            cells.insert(
                format!("{prefix}_c{ci}_s{stage}_beta"),
                ripple_slice(false, stage_inputs, side_output, 0x6996, None),
            );
            if first {
                downstream_input = Some(side_output);
            }
            previous = Some(chain_output);
        }
    }
    if second_order {
        let out = new_net(&mut nets, "second_order_downstream");
        cells.insert(
            format!("{prefix}_second_order_downstream"),
            ripple_slice(
                false,
                json!([downstream_input.unwrap(), "0", "0", "0"]),
                out,
                0x3C3C,
                None,
            ),
        );
    }
    for (label, primitive) in mcu {
        let source = new_net(&mut nets, &format!("{label}_mcu_source"));
        let output = new_net(&mut nets, &format!("{label}_logic_output"));
        cells.insert(format!("{prefix}_{label}_mcu"), json!({"hide_name": 0, "type": primitive,
            "parameters": {}, "attributes": {}, "port_directions": {"DIN": "output"}, "connections": {"DIN": [source]}}));
        cells.insert(
            format!("{prefix}_{label}_logic"),
            ripple_slice(false, json!([source, "0", "0", "0"]), output, 0x9669, None),
        );
    }
    top(Value::Object(cells), Value::Object(nets))
}

fn ripple_pack(design: &Value, devdb: &Path) -> String {
    let run = pnr(devdb, design, env(&[]), &Stages::pack_only());
    run.assert_ok();
    run.log
}

const CAPTURED: &str = "captured 16-stage soft-ripple topology";

/// From test_uarch_soft_ripple_generality.py::test_pack_capture_is_rename_invariant
#[test]
fn soft_ripple_capture_is_rename_invariant() {
    let message = "captured 16-stage soft-ripple topology as 8 paired-stage cluster(s)";
    for prefix in ["alpha", "zeta"] {
        let log = ripple_pack(&ripple(prefix, &[16], false, &[]), &devdb("strict"));
        assert!(log.contains(message), "{prefix}:\n{log}");
    }
}

/// From test_uarch_soft_ripple_generality.py::test_pack_capture_fails_closed_on_ambiguous_or_unrelated_shared_fanin
#[test]
fn soft_ripple_capture_fails_closed_on_ambiguous_or_unrelated_fanin() {
    let ambiguous = ripple_pack(&ripple("renamed", &[16, 16], false, &[]), &devdb("strict"));
    assert!(ambiguous.contains("ambiguous soft-ripple topology; leaving placement unchanged"));
    assert!(!ambiguous.contains(CAPTURED));
    let unrelated = ripple_pack(&ripple("independent", &[15], false, &[]), &devdb("strict"));
    assert!(!unrelated.contains(CAPTURED));
}

/// From test_uarch_soft_ripple_generality.py::test_pack_region_excludes_second_order_data_neighbors
#[test]
fn soft_ripple_region_excludes_second_order_data_neighbors() {
    let log = ripple_pack(&ripple("arbitrary", &[16], true, &[]), &devdb("strict"));
    assert!(
        log.contains("(64 semantic cells: 32 consumers, 32 direct registered producers)"),
        "{log}"
    );
}

/// From test_uarch_soft_ripple_generality.py::test_overlapping_broad_mcu_region_yields_to_active_topology_region
#[test]
fn overlapping_broad_mcu_region_yields_to_soft_ripple_region() {
    let log = ripple_pack(
        &ripple(
            "unlabelled",
            &[16],
            false,
            &[("mcu_only", "MCU_AHB_HSIZE0")],
        ),
        &devdb("strict"),
    );
    for text in [
        CAPTURED,
        "broad heuristic MCU Region yields for 1-cell cone",
        "overlapping 1 active prior Region(s)",
        "hard endpoint/site/pin legality remains active",
    ] {
        assert!(log.contains(text), "{text}:\n{log}");
    }
    assert!(!log.contains("native Region AGRV2K_MCU_CONE_0 constrains"));
}

/// From test_uarch_soft_ripple_generality.py::test_overlap_yields_only_that_component_and_nonoverlap_keeps_region
#[test]
fn overlap_yields_only_that_component_and_nonoverlap_keeps_region() {
    let split = DevdbVariant::new(
        &devdb("strict"),
        "split",
        &[(
            "soft_ripple_region_witness.csv",
            "scope,x_min,x_max,y_min,y_max,decoded_builds,chain_stages,max_slices_per_tile,provenance\n\
         bounded_shared_fanin_soft_ripple,14,19,6,8,4,16,8,synthetic_region_arbitration_geometry\n",
        )],
    );
    let log = ripple_pack(
        &ripple(
            "renamed",
            &[16],
            false,
            &[("a_low", "MCU_SPI1_MOSI_OE"), ("z_high", "MCU_AHB_HSIZE0")],
        ),
        &split.0,
    );
    for text in [
        "broad heuristic MCU Region yields for 1-cell cone at X14..15 Y6..8",
        "native Region AGRV2K_MCU_CONE_0 constrains 1-cell MCU-fed cone to X14..15 Y10..12",
        "native Region-constrained 1 MCU-fed cell(s) in 1 cone(s)",
    ] {
        assert!(log.contains(text), "{text}:\n{log}");
    }
}

/// From test_uarch_soft_ripple_generality.py::test_mcu_only_and_noncapture_designs_retain_broad_region_behavior
#[test]
fn mcu_only_and_noncapture_designs_retain_broad_region_behavior() {
    let cone = "native Region AGRV2K_MCU_CONE_0 constrains 1-cell MCU-fed cone";
    let mcu_only = ripple_pack(
        &ripple("standalone", &[], false, &[("cone", "MCU_AHB_HSIZE0")]),
        &devdb("strict"),
    );
    assert!(!mcu_only.contains("broad heuristic MCU Region yields"));
    assert!(mcu_only.contains(cone), "{mcu_only}");
    let noncapture = ripple_pack(
        &ripple("arbitrary", &[15], false, &[("cone", "MCU_AHB_HSIZE0")]),
        &devdb("strict"),
    );
    assert!(!noncapture.contains(CAPTURED));
    assert!(!noncapture.contains("broad heuristic MCU Region yields"));
    assert!(noncapture.contains(cone), "{noncapture}");
}

// ---------------------------------------------------------------- interconnect timing

/// From test_uarch_interconnect_timing.py::test_uarch_exposes_edge_lumped_delay_without_double_charging_wires
/// and ::test_uarch_consumes_the_generator_witness_column_without_a_formula
#[test]
fn pip_carries_the_witnessed_edge_delay_and_wires_are_free() {
    let db = devdb("strict");
    let a = arch(&db, &[]).unwrap();
    let text = std::fs::read_to_string(db.join("dev_pips.csv")).unwrap();
    let mut checked = 0;
    for line in text.lines().skip(1).step_by(997) {
        let f: Vec<&str> = line.split(',').collect();
        let pip = a.ctx.pip_by_name_str(f[0]);
        let expected = f[4].parse::<f64>().unwrap_or(0.05) as f32;
        assert_eq!(a.get_pip_delay(pip).max_delay, expected, "{}", f[0]);
        let p = a.ctx.dev.pip(pip);
        assert_eq!(a.get_wire_delay(p.src).max_delay, 0.0);
        assert_eq!(a.get_wire_delay(p.dst).max_delay, 0.0);
        checked += 1;
    }
    assert!(checked > 100);
}

/// From test_uarch_interconnect_timing.py::test_lookahead_uses_only_admitted_timed_graph_edges_not_hpwl
#[test]
fn lookahead_is_a_lower_bound_from_the_timed_graph() {
    let a = arch(&devdb("strict"), &[]).unwrap();
    let n = a.ctx.dev.pips.len();
    for i in (0..n).step_by(n / 500) {
        let p = a.ctx.dev.pips[i].clone();
        let estimate = a.estimate_delay(p.src, p.dst);
        assert!(estimate >= 0.0);
        assert!(
            estimate <= p.delay,
            "pip {i}: estimate {estimate} > delay {}",
            p.delay
        );
        assert_eq!(a.estimate_delay(p.dst, p.dst), 0.0);
    }
}

// ---------------------------------------------------------------- congestion penalty

/// A strict database whose congestion table names one pip present in the graph.
fn marginal_devdb() -> DevdbVariant {
    DevdbVariant::new(
        &devdb("strict"),
        &format!("marginal-{:?}", std::thread::current().id()).replace(['(', ')'], ""),
        &[(
            "congestion_marginal_edges.csv",
            "\"edge\",\"tile\",\"source\",\"evidence\",\"note\"\n\
         \"RMUX53@20,12->IMUX09@20,12\",\"X20Y12\",\"board_congestion_test\",\"test\",\"test\"\n",
        )],
    )
}

const MARGINAL_PIP: &str = "X20Y12_RMUX53.X20Y12_IMUX09";

/// From test_router_congestion_penalty.py::test_penalty_preserves_ordinary_costs_by_default
#[test]
fn congestion_penalty_defaults_to_zero_and_refuses_negative() {
    let db = marginal_devdb();
    let a = arch(&db.0, &[]).unwrap();
    let pip = a.ctx.pip_by_name_str(MARGINAL_PIP);
    assert_eq!(a.get_pip_delay(pip).max_delay, 0.336);
    assert!(a.ctx.log.lines().iter().any(|l| l.contains(
        "0/1 congestion-marginal pip(s) matched this graph and were router-penalised at 0.000 ns"
    )));
    let err = arch(&db.0, &[("AGRV2K_CONGESTION_PENALTY_NS", "-1")])
        .expect_err("negative penalty accepted");
    assert!(
        format!("{err:#}").contains("AGRV2K_CONGESTION_PENALTY_NS must be >= 0"),
        "{err:#}"
    );
}

/// From test_router_congestion_penalty.py::test_penalty_charges_the_routed_delay_not_the_lookahead_aggregate
#[test]
fn congestion_penalty_charges_the_routed_delay_not_the_lookahead() {
    let db = marginal_devdb();
    let a = arch(&db.0, &[("AGRV2K_CONGESTION_PENALTY_NS", "5")]).unwrap();
    let pip = a.ctx.pip_by_name_str(MARGINAL_PIP);
    assert_eq!(a.get_pip_delay(pip).max_delay, 5.0);
    let p = a.ctx.dev.pip(pip).clone();
    assert!(a.estimate_delay(p.src, p.dst) <= 0.336);
    let other = a.ctx.pip_by_name_str("X20Y12_RMUX53.X20Y12_IMUX39");
    assert_eq!(a.get_pip_delay(other).max_delay, 0.336);
    assert!(a.ctx.log.lines().iter().any(|l| l.contains(
        "1/1 congestion-marginal pip(s) matched this graph and were router-penalised at 5.000 ns"
    )));
}

/// From test_router_congestion_penalty.py::test_uarch_loads_the_congestion_marginal_table
#[test]
fn uarch_loads_the_congestion_marginal_table() {
    let a = arch(&devdb("strict"), &[]).unwrap();
    let rows = std::fs::read_to_string(chipdb().join("congestion_marginal_edges.csv"))
        .unwrap()
        .lines()
        .count()
        - 1;
    let line = format!(
        "agrv2k: loaded {rows} congestion-marginal pip(s) for router avoidance (congestion_marginal_edges.csv)"
    );
    assert!(
        a.ctx.log.lines().contains(&format!("Info: {line}"))
            || a.ctx.log.lines().iter().any(|l| l.ends_with(&line))
    );
    let bare = DevdbVariant::new(&devdb("strict"), "nomarginal", &[]);
    std::fs::remove_file(bare.0.join("congestion_marginal_edges.csv")).unwrap();
    let a = arch(&bare.0, &[]).unwrap();
    assert!(
        a.ctx
            .log
            .lines()
            .iter()
            .any(|l| l.contains("router avoidance DISABLED"))
    );
}

/// From test_router_congestion_penalty.py::test_post_route_refusal_remains_wired_as_the_last_resort
#[test]
fn post_route_refusal_classifies_a_marginal_pip_as_unsafe() {
    let doc = top(
        json!({}),
        json!({"n": {"bits": [2], "attributes": {
        "ROUTING": "X20Y12_RMUX53;;1;X20Y12_IMUX05;X20Y12_RMUX53.X20Y12_IMUX05;1"}}}),
    );
    let err =
        weird_agrv2k::validate::congestion::validate_document(&doc, &chipdb(), None).unwrap_err();
    assert!(
        format!("{err:#}").contains("X20Y12_RMUX53.X20Y12_IMUX05"),
        "{err:#}"
    );
    let clean = top(
        json!({}),
        json!({"n": {"bits": [2], "attributes": {
        "ROUTING": "X20Y12_RMUX53;;1;X20Y12_IMUX09;X20Y12_RMUX53.X20Y12_IMUX09;1"}}}),
    );
    weird_agrv2k::validate::congestion::validate_document(&clean, &chipdb(), None).unwrap();
}

// ---------------------------------------------------------------- slice timing

/// From test_slice_timing.py::test_slice_timing_constants_are_vendor_worst_case_maxima
#[test]
fn slice_timing_constants_are_vendor_worst_case_maxima() {
    assert_eq!(SLICE_LUT_TO_F_NS, [0.608, 0.565, 0.474, 0.149]);
    assert_eq!(SLICE_SETUP_NS, [1.040, 0.998, 0.904, 0.582]);
    assert_eq!(SLICE_HOLD_NS, 0.0);
    assert_eq!(SLICE_CLK_TO_Q_NS, 0.312);
    assert_eq!(SLICE_CIN_TO_F_NS, 0.631);
    assert_eq!(SLICE_CARRY_TO_COUT_NS, [0.635, 0.551, 0.153]);
    assert_eq!(SLICE_CIN_SETUP_NS, 1.063);
}

/// From test_slice_timing.py::test_slice_timing_is_registered_after_packing_with_nextpnr_apis
#[test]
fn slice_timing_is_registered_after_packing() {
    let mut design = CarryJson::new();
    design.feedback_registered_chain(2, "fb");
    let run = pnr(
        &devdb("strict"),
        &design.document(),
        env(&[]),
        &Stages::pack_only(),
    );
    run.assert_ok();
    run.assert_log("registered conservative cell timing for");
    let a = run.arch.as_ref().unwrap();
    let carry = a.ctx.find_id("fb_fa_0_CARRY").unwrap();
    let t = a
        .ctx
        .cell_timing
        .get(&carry)
        .expect("no timing on the packed carry slice");
    for (i, input) in LUT_INPUTS.into_iter().enumerate() {
        let d = t
            .comb_delays
            .get(&(input, ids::F))
            .expect("LUT arc")
            .max_delay();
        assert!(
            (f64::from(d) - SLICE_LUT_TO_F_NS[i]).abs() < 1e-6,
            "I{i}: {d}"
        );
    }
    let cout = t
        .comb_delays
        .get(&(ids::I0, ids::COUT))
        .expect("carry arc")
        .max_delay();
    assert!((f64::from(cout) - SLICE_CARRY_TO_COUT_NS[0]).abs() < 1e-6);
    let clocking = t.clocking_info.get(&ids::Q).expect("Q clock-to-out");
    assert!((f64::from(clocking[0].clock_to_q.max_delay()) - SLICE_CLK_TO_Q_NS).abs() < 1e-6);
}
