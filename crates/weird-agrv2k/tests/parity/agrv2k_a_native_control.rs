//! Native shared-control (clock-enable) legality: one native group plus
//! ordinary state per tile, and unpairing infeasible dual-line groups.

use crate::agrv2k_a_support as support;

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use support::*;

/// `test_uarch_register_input_legality._generic` (the options used here).
fn generic(mode: &str, init: u64, inputs: &[usize], bel: &str, base: u64) -> Value {
    let i: Vec<Value> = (0..4)
        .map(|k| {
            if inputs.contains(&k) {
                json!(base + 80 + k as u64)
            } else {
                json!("x")
            }
        })
        .collect();
    json!({
        "hide_name": 0,
        "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": bin(1, 32), "INIT": bin(init, 16), "K": bin(4, 32)},
        "attributes": {
            "AGRV2K_REGISTER_INPUT_MODE": mode,
            "NEXTPNR_BEL": bel,
            "BEL_STRENGTH": bin(5, 32),
        },
        "port_directions": {"Q": "output", "CLK": "input", "F": "output", "I": "input"},
        "connections": {"Q": [base], "CLK": [2], "F": [], "I": i},
    })
}

/// `test_uarch_register_input_legality._lut`.
fn lut(init: u64, inputs: [Value; 4], output: u64, tags: &[&str]) -> Value {
    let attrs: Map<String, Value> = tags.iter().map(|t| (t.to_string(), json!("1"))).collect();
    json!({
        "hide_name": 0, "type": "LUT",
        "parameters": {"INIT": bin(init, 16), "K": bin(4, 32)},
        "attributes": attrs,
        "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": inputs, "Q": [output]},
    })
}

/// `test_uarch_register_input_legality._design`: adds one typed MCU bus
/// clock per distinct integer clock bit.
fn design(mut cells: Map<String, Value>, netnames: &BTreeMap<String, u64>) -> Value {
    let clocks: BTreeSet<u64> = cells
        .values()
        .filter_map(|c| {
            let clk = c["connections"].get("CLK")?.as_array()?;
            (clk.len() == 1).then(|| clk[0].as_u64()).flatten()
        })
        .collect();
    for (index, bit) in clocks.iter().enumerate() {
        cells.insert(
            format!("typed_mcu_bus_clock_{index}"),
            json!({
                "hide_name": 0, "type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
                "port_directions": {"CLK": "output"}, "connections": {"CLK": [bit]},
            }),
        );
    }
    let nets: Map<String, Value> = netnames
        .iter()
        .map(|(n, b)| {
            (
                n.clone(),
                json!({"hide_name": 0, "bits": [b], "attributes": {}}),
            )
        })
        .collect();
    document(Value::Object(cells), Value::Object(nets))
}

// ---- test_mixed_native_control.py

const TILE: &str = "X14Y8";

fn native_slice(enable: &str, z: u64) -> Value {
    let mut cell = generic(
        "LUT_FEEDTHROUGH_I0",
        0xAAAA,
        &[0],
        &format!("{TILE}_SLICE{z}"),
        100 + z * 20,
    );
    cell["attributes"]["AGRV2K_SHARED_CONTROL_MODE"] = json!("CLOCK_ENABLE_POS");
    cell["attributes"]["AGRV2K_CLOCK_ENABLE_NET"] = json!(enable);
    cell
}

fn ordinary_slice(z: u64) -> Value {
    generic(
        "LUT_FEEDTHROUGH_I0",
        0xAAAA,
        &[0],
        &format!("{TILE}_SLICE{z}"),
        1000 + z * 20,
    )
}

fn control(enable: &str, line: u64) -> Value {
    json!({
        "hide_name": 0, "type": "AGRV2K_TILE_CONTROL", "parameters": {},
        "attributes": {
            "NEXTPNR_BEL": format!("{TILE}_CLKEN{line}"),
            "BEL_STRENGTH": bin(5, 32),
            "AGRV2K_CLOCK_ENABLE_NET": enable,
        },
        "port_directions": {"I": "input"},
        "connections": {"I": [30 + line]},
    })
}

fn mixed_design(roots: &[&str], natives: &[&str], ordinary: bool) -> Value {
    let mut cells = Map::new();
    let mut nets = BTreeMap::new();
    for (line, enable) in roots.iter().enumerate() {
        cells.insert(format!("root_{line}"), control(enable, line as u64));
        nets.entry(enable.to_string()).or_insert(30 + line as u64);
    }
    for (z, enable) in natives.iter().enumerate() {
        cells.insert(format!("native_{z}"), native_slice(enable, z as u64));
        nets.entry(enable.to_string()).or_insert(50 + z as u64);
    }
    if ordinary {
        cells.insert("ordinary".into(), ordinary_slice(natives.len() as u64 + 1));
    }
    design(cells, &nets)
}

fn mixed(roots: &[&str], natives: Option<&[&str]>, ordinary: bool, value: &str) -> Outcome {
    run(
        &devdb("strict_control"),
        &mixed_design(roots, natives.unwrap_or(roots), ordinary),
        &[
            ("AGRV2K_SHARED_CONTROL_ENABLE", "1"),
            ("AGRV2K_DUAL_NATIVE_CONTROL", "1"),
            ("AGRV2K_MIXED_NATIVE_CONTROL", value),
        ],
        &Invocation::no_route().no_pack().heap(),
    )
}

/// From test_mixed_native_control.py::test_mixed_native_control_is_off_by_default
#[test]
fn mixed_native_control_is_off_by_default() {
    mixed(&["enable_a"], None, true, "0")
        .assert_failed_with("ordinary register requires AGRV2K_MIXED_NATIVE_CONTROL=1");
}

/// From test_mixed_native_control.py::test_mixed_native_control_allows_one_group_and_ordinary_state
#[test]
fn mixed_native_control_allows_one_group_and_ordinary_state() {
    mixed(&["enable_a"], None, true, "1").assert_ok();
}

/// From test_mixed_native_control.py::test_mixed_native_control_rejects_two_native_groups_symmetrically
#[test]
fn mixed_native_control_rejects_two_native_groups_symmetrically() {
    for groups in [["enable_a", "enable_b"], ["enable_b", "enable_a"]] {
        mixed(&groups, None, true, "1")
            .assert_failed_with("mixed tile requires exactly one native enable group");
    }
}

/// From test_mixed_native_control.py::test_mixed_native_control_rejects_non_boolean_switch
#[test]
fn mixed_native_control_rejects_non_boolean_switch() {
    for value in ["", "yes", "2", "-1"] {
        mixed(&["enable_a"], None, true, value)
            .assert_failed_with("AGRV2K_MIXED_NATIVE_CONTROL must be exactly 0 or 1");
    }
}

/// From test_mixed_native_control.py::test_native_only_rejects_unmatched_enable_group
#[test]
fn native_only_rejects_unmatched_enable_group() {
    for value in ["0", "1"] {
        mixed(&["enable_a"], Some(&["enable_b"]), false, value)
            .assert_failed_with("control-group mismatch");
    }
}

/// From test_mixed_native_control.py::test_mixed_control_rejects_two_occupied_lines_with_same_group
#[test]
fn mixed_control_rejects_two_occupied_lines_with_same_group() {
    mixed(&["enable_a", "enable_a"], None, true, "0")
        .assert_failed_with("AGRV2K_MIXED_NATIVE_CONTROL=1");
    mixed(&["enable_a", "enable_a"], None, true, "1")
        .assert_failed_with("mixed tile reserves the other local clock line");
}

/// From test_mixed_native_control.py::test_ordinary_only_register_tile_remains_legal
#[test]
fn ordinary_only_register_tile_remains_legal() {
    for value in ["0", "1"] {
        mixed(&[], None, true, value).assert_ok();
    }
}

/// From test_mixed_native_control.py::test_native_only_register_tile_preserves_legacy_legality
#[test]
fn native_only_register_tile_preserves_legacy_legality() {
    for value in ["0", "1"] {
        mixed(&["enable_a"], None, false, value).assert_ok();
    }
}

// ---- test_dual_control_repartition.py

fn dffe(enable: u64, data: u64, q: u64) -> Value {
    json!({
        "hide_name": 0, "type": "DFFE", "parameters": {},
        "attributes": {"AGRV2K_SHARED_CONTROL_MODE": "CLOCK_ENABLE_POS"},
        "port_directions": {"CLK": "input", "EN": "input", "D": "input", "Q": "output"},
        "connections": {"CLK": [2], "EN": [enable], "D": [data], "Q": [q]},
    })
}

/// A 3-FF direct-D group (`X14Y11_SLICE4..7` only) and an 8-FF feedthrough
/// group; fixed LUT-only occupants take the other twelve X14Y11 slots, so
/// the two cannot pair there.
fn dual_pair_with_one_feasible_group_per_tile() -> Value {
    let x = || json!("x");
    let zero = || json!("0");
    let mut cells = Map::new();
    let mut nets = BTreeMap::from([("enable_a".to_string(), 3), ("enable_b".to_string(), 4)]);
    cells.insert(
        "enable_a_driver".into(),
        lut(0, [x(), x(), x(), x()], 3, &[]),
    );
    cells.insert(
        "enable_b_driver".into(),
        lut(0, [x(), x(), x(), x()], 4, &[]),
    );
    for index in 0..3u64 {
        let (q, data) = (300 + index, 100 + index);
        cells.insert(
            format!("logic_a_{index}"),
            lut(
                0x00FF,
                [zero(), zero(), zero(), json!(q)],
                data,
                &["agrv2k_direct_d_feedback"],
            ),
        );
        cells.insert(format!("state_a_{index}"), dffe(3, data, q));
        nets.insert(format!("data_a_{index}"), data);
        nets.insert(format!("q_a_{index}"), q);
    }
    for index in 0..8u64 {
        let (source, data, q) = (500 + index, 600 + index, 700 + index);
        cells.insert(
            format!("logic_b_{index}"),
            lut(0xAAAA, [json!(source), x(), x(), x()], data, &[]),
        );
        cells.insert(format!("state_b_{index}"), dffe(4, data, q));
        nets.insert(format!("source_b_{index}"), source);
        nets.insert(format!("data_b_{index}"), data);
        nets.insert(format!("q_b_{index}"), q);
    }
    for (index, z) in (0..4).chain(8..16).enumerate() {
        let out = 10000 + 100 * index as u64;
        let mut cell = lut(0, [x(), x(), x(), x()], out, &[]);
        cell["attributes"]["NEXTPNR_BEL"] = json!(format!("X14Y11_SLICE{z}"));
        cell["attributes"]["BEL_STRENGTH"] = json!(bin(5, 32));
        cells.insert(format!("reserve_{z}"), cell);
        nets.insert(format!("reserve_q_{z}"), out);
    }
    design(cells, &nets)
}

fn dual(value: &str) -> Outcome {
    run(
        &devdb("strict_control"),
        &dual_pair_with_one_feasible_group_per_tile(),
        &[
            ("AGRV2K_SHARED_CONTROL_ENABLE", "1"),
            ("AGRV2K_CONTROL_REPARTITION", "1"),
            ("AGRV2K_DUAL_NATIVE_CONTROL", value),
        ],
        &Invocation::no_route().heap().seed(1),
    )
}

/// From test_dual_control_repartition.py::test_infeasible_dual_pair_unpairs_before_single_group_repartition
#[test]
fn infeasible_dual_pair_unpairs_before_single_group_repartition() {
    // The slots the fixture leaves really admit two single-enable clusters.
    dual("0").assert_ok();

    let out = dual("1");
    out.assert_ok();
    assert!(out.has("unpair infeasible native groups"), "{}", out.tail());
    assert!(!out.has("repartition impossible enable group"));

    let enables = ["enable_a", "enable_b"];
    let mut groups: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    let mut controls: BTreeMap<&str, &Value> = BTreeMap::new();
    for cell in out.cells().values() {
        let Some(enable) = attr(cell, "AGRV2K_CLOCK_ENABLE_NET").and_then(Value::as_str) else {
            continue;
        };
        let Some(&enable) = enables.iter().find(|e| **e == enable) else {
            continue;
        };
        match cell["type"].as_str() {
            Some("GENERIC_SLICE") => groups.entry(enable).or_default().push(cell),
            Some("AGRV2K_TILE_CONTROL") => {
                controls.insert(enable, cell);
            }
            _ => {}
        }
    }
    let sizes: BTreeMap<&str, usize> = groups.iter().map(|(k, v)| (*k, v.len())).collect();
    assert_eq!(sizes, BTreeMap::from([("enable_a", 3), ("enable_b", 8)]));
    assert!(
        groups
            .values()
            .flatten()
            .all(|c| attr(c, "AGRV2K_SHARED_CONTROL_MODE") == Some(&json!("CLOCK_ENABLE_POS")))
    );
    assert_eq!(controls.keys().copied().collect::<Vec<_>>(), enables);

    // Rebuilt clusters own CLKEN0 independently, each in its own tile.
    let mut tiles = BTreeSet::new();
    for (enable, control) in &controls {
        let bel = attr(control, "NEXTPNR_BEL").unwrap().as_str().unwrap();
        assert!(bel.ends_with("_CLKEN0"), "{bel}");
        let tile = bel.rsplit_once('_').unwrap().0;
        tiles.insert(tile.to_string());
        for cell in &groups[enable] {
            let slice = attr(cell, "NEXTPNR_BEL").unwrap().as_str().unwrap();
            assert!(
                slice.starts_with(&format!("{tile}_SLICE")),
                "{slice} not in {tile}"
            );
        }
    }
    assert_eq!(tiles.len(), 2);
    let a = attr(controls["enable_a"], "NEXTPNR_BEL")
        .unwrap()
        .as_str()
        .unwrap();
    assert!(a.starts_with("X14Y11_"), "{a}");
}
