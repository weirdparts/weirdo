//! BRAM ingress and egress through MCU lanes: entry escapes, direct-D
//! register pools, fixed endpoints and optional saved address paths.

use crate::agrv2k_a_support as support;

use crate::agrv2k_a_bram as bram;

use bram::*;
use serde_json::{Map, Value, json};
use std::path::Path;
use support::*;

/// `test_uarch_register_input_legality._lut`.
fn lut(init: u64, inputs: Value, output: u64, tags: &[&str]) -> Value {
    let attrs: Map<String, Value> = tags.iter().map(|t| (t.to_string(), json!("1"))).collect();
    json!({"hide_name": 0, "type": "LUT",
        "parameters": {"INIT": bin(init, 16), "K": bin(4, 32)},
        "attributes": attrs,
        "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": inputs, "Q": [output]}})
}

/// `test_uarch_register_input_legality._raw_dff`.
fn raw_dff(clock: u64, data: u64, q: u64) -> Value {
    json!({"hide_name": 0, "type": "DFF", "parameters": {}, "attributes": {},
        "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
        "connections": {"CLK": [clock], "D": [data], "Q": [q]}})
}

/// `test_uarch_direct_d_fusion._observed_feedback` (through
/// `test_uarch_register_input_legality._design`, which adds one typed bus
/// clock per register clock bit).
fn observed_feedback(count: u64) -> Value {
    let mut cells = Map::new();
    let mut nets = Map::new();
    for index in 0..count {
        let (q, f, observed) = (10 + index * 3, 11 + index * 3, 12 + index * 3);
        let mut feedback = lut(0x00ff, json!(["0", "0", "0", q]), f, &[]);
        let attrs = feedback["attributes"].as_object_mut().unwrap();
        for (k, v) in [
            ("agrv2k_direct_d_feedback", "1".to_string()),
            ("agrv2k_direct_d_observe_f", "1".into()),
            ("agrv2k_direct_d_origin", "qin-pack-inferred-own-q".into()),
            ("AGRV2K_NATIVE_DIRECT_D_POOL", "X14Y11_SLICE4_7_V1".into()),
            ("AGRV2K_NATIVE_DIRECT_D_COUNT", count.to_string()),
        ] {
            attrs.insert(k.into(), json!(v));
        }
        cells.insert(format!("feedback{index}"), feedback);
        cells.insert(format!("state{index}"), raw_dff(2, f, q));
        cells.insert(
            format!("observer{index}"),
            lut(0xaaaa, json!([f, "0", "0", "0"]), observed, &[]),
        );
        for (n, b) in [("q", q), ("f", f), ("observed", observed)] {
            nets.insert(
                format!("{n}{index}"),
                json!({"hide_name": 0, "bits": [b], "attributes": {}}),
            );
        }
    }
    cells.insert(
        "typed_mcu_bus_clock_0".into(),
        json!({"hide_name": 0, "type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
            "port_directions": {"CLK": "output"}, "connections": {"CLK": [2]}}),
    );
    document(Value::Object(cells), Value::Object(nets))
}

/// From test_native_bram_direct_d_bridges.py::test_bram_entries_preserve_native_register_pool
#[test]
fn bram_entries_preserve_native_direct_d_register_pool() {
    for source_port in ["F", "Q"] {
        for count in 1..=3u64 {
            let mut design = observed_feedback(count);
            let module = module_mut(&mut design);
            let mut connections = Map::new();
            connections.insert("Clk0".into(), json!([2]));
            connections.insert("WeA".into(), json!([200]));
            connections.insert("DataOutA[0]".into(), json!([201]));
            for lane in 0..18u64 {
                connections.insert(
                    format!("DataInA[{lane}]"),
                    json!([10 + u64::from(source_port == "F") + 3 * (lane % count)]),
                );
            }
            let directions: Map<String, Value> = connections
                .keys()
                .map(|k| {
                    let d = if k.starts_with("DataOut") {
                        "output"
                    } else {
                        "input"
                    };
                    (k.clone(), json!(d))
                })
                .collect();
            let cells = module["cells"].as_object_mut().unwrap();
            cells.insert(
                "ram".into(),
                json!({"type": "ALTA_BRAM9K", "attributes": {"BEL": "X13Y4_BRAM"},
                    "parameters": {"PORTA_WIDTH": "00000", "PORTB_WIDTH": "00000"},
                    "connections": connections, "port_directions": directions}),
            );
            cells.insert(
                "write_enable".into(),
                json!({"type": "GENERIC_SLICE", "attributes": {},
                    "parameters": {"K": "100", "INIT": bin(0xaaaa, 16), "FF_USED": "1"},
                    "port_directions": {"CLK": "input", "I": "input", "Q": "output", "F": "output"},
                    "connections": {"CLK": [2], "I": ["x", "x", "x", "x"], "Q": [200], "F": []}}),
            );
            cells.insert(
                "read_sink".into(),
                json!({"type": "GENERIC_SLICE", "attributes": {},
                    "parameters": {"K": "100", "INIT": bin(0xaaaa, 16), "FF_USED": "0"},
                    "port_directions": {"I": "input", "F": "output", "Q": "output"},
                    "connections": {"I": [201, "x", "x", "x"], "F": [], "Q": []}}),
            );
            let out = run(
                &devdb("strict"),
                &design,
                &[("AGRV2K_BRAM_PINPACK", "1"), ("AGRV2K_BRAM_HARDCONST", "1")],
                &Invocation::pack_only(),
            );
            if source_port == "Q" {
                out.assert_failed_with("requires registered Q to be local-only");
                continue;
            }
            out.assert_ok();
            for index in 0..count {
                let register = out.cell(&format!("feedback{index}_LC"));
                assert_eq!(
                    attr(register, "AGRV2K_REGISTER_INPUT_MODE"),
                    Some(&json!("DIRECT_D_I3"))
                );
                assert!(attr(register, "AGRV2K_BRAM_PINPACKED").is_none());
                assert!(attr(register, "NEXTPNR_BEL").is_none());
                let f = &conn(register, "F")[0];
                let entries: Vec<&Value> = out
                    .cells()
                    .iter()
                    .filter(|(n, c)| {
                        n.contains("$bram_direct_d_bridge") && conn(c, "I").contains(f)
                    })
                    .map(|(_, c)| c)
                    .collect();
                assert_eq!(entries.len(), 1, "count {count} index {index}");
                assert_eq!(param(entries[0], "FF_USED"), 0);
            }
            assert_eq!(
                out.log.matches("source remains placer-owned").count() as u64,
                count
            );
        }
    }
}

/// From test_native_bram_fixed_endpoint.py::test_mcu_command_register_can_reach_fixed_bram_across_rows
#[test]
fn mcu_command_register_reaches_fixed_bram_across_rows() {
    for memory in ["storage", "renamed_array"] {
        let mut design = unassigned_design(Some("X13Y4_BRAM"));
        let module = module_mut(&mut design);
        let cells = module["cells"].as_object_mut().unwrap();
        let mut ram = cells.shift_remove("ram").unwrap();
        ram["connections"]["WeA"] = json!([11]);
        ram["port_directions"]["WeA"] = json!("input");
        cells.insert(memory.into(), ram);
        cells.insert("mcu_haddr5".into(), mcu_din(10));
        cells.insert(
            "command_register".into(),
            json!({"type": "GENERIC_SLICE", "attributes": {},
                "parameters": {"K": "100", "INIT": bin(0xf0f0, 16), "FF_USED": "1"},
                "port_directions": {"I": "input", "F": "output", "Q": "output", "CLK": "input"},
                "connections": {"I": ["x", "x", 10, "x"], "F": [], "Q": [11], "CLK": [3]}}),
        );
        let nets = module["netnames"].as_object_mut().unwrap();
        nets.insert("command".into(), json!({"bits": [10], "attributes": {}}));
        nets.insert(
            "write_request".into(),
            json!({"bits": [11], "attributes": {}}),
        );
        let data = chipdb().to_string_lossy().into_owned();
        let out = run(
            &devdb("strict"),
            &design,
            &[
                ("AGRV2K_BRAM_PINPACK", "1"),
                ("AGRV2K_BRAM_HARDCONST", "1"),
                ("AGRV2K_DATA", &data),
            ],
            &Invocation::no_route(),
        );
        out.assert_ok();
        let register = out.cell("command_register");
        assert_eq!(attr(register, "NEXTPNR_BEL"), Some(&json!("X15Y4_SLICE0")));
        assert_eq!(conn(register, "Q"), conn(out.cell(memory), "WeA"));
    }
}

fn bram_cell(width: &str, addresses: Value, data_out: std::ops::Range<u64>) -> Value {
    json!({"type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": width, "PORTB_WIDTH": "00000"},
        "attributes": {"BEL": "X13Y4_BRAM"},
        "port_directions": {"DataOutA": "output", "AddressA": "input", "Clk0": "input", "ClkEn0": "input"},
        "connections": {"DataOutA": data_out.collect::<Vec<_>>(), "AddressA": addresses,
            "Clk0": [2], "ClkEn0": [3]}})
}

fn clock_and_ready(cells: &mut Map<String, Value>) {
    cells.insert(
        "clock".into(),
        json!({"type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
            "port_directions": {"CLK": "output"}, "connections": {"CLK": [2]}}),
    );
    cells.insert(
        "ready".into(),
        json!({"type": "MCU_AHB_HREADY", "parameters": {}, "attributes": {},
            "port_directions": {"DIN": "output"}, "connections": {"DIN": [3]}}),
    );
}

fn routed_env(data: &str) -> Vec<(&str, &str)> {
    vec![
        ("AGRV2K_DATA", data),
        ("AGRV2K_BRAM_PINPACK", "1"),
        ("AGRV2K_IO_PINPACK", "1"),
        ("AGRV2K_BRAM_HARDCONST", "1"),
    ]
}

/// From test_native_bram_destination_ingress.py::test_full_address_bus_routes_without_stealing_entry_escape
#[test]
fn full_address_bus_routes_without_stealing_entry_escape() {
    for memory in ["storage", "independent_full_depth_memory"] {
        full_address_bus(memory);
    }
}

fn full_address_bus(memory: &str) {
    let mut addresses = vec![json!("1"), json!("1")];
    addresses.extend((200..211).map(|b| json!(b)));
    let mut cells = Map::new();
    cells.insert(
        memory.into(),
        bram_cell("01100", json!(addresses), 100..118),
    );
    clock_and_ready(&mut cells);
    for bit in 0..11 {
        cells.insert(format!("mcu_haddr{}", bit + 2), mcu_din(200 + bit));
    }
    for bit in 0..4 {
        cells.insert(format!("mcu_h{bit}"), mcu_dout(103 + bit));
    }
    let design = document(
        Value::Object(cells),
        json!({"clock": {"bits": [2], "attributes": {}},
            "address": {"bits": (200..211).collect::<Vec<_>>(), "attributes": {}}}),
    );
    let data = chipdb().to_string_lossy().into_owned();
    let out = run(
        &devdb("strict"),
        &design,
        &routed_env(&data),
        &Invocation::route().heap().seed(1),
    );
    out.assert_ok();
    let addresses = conn(out.cell(memory), "AddressA");
    for bit in 0..11 {
        let (origin, stages) = address_origin(out.cells(), &addresses[bit + 2]);
        assert_eq!(origin, format!("mcu_haddr{}", bit + 2));
        assert!(stages <= 2, "AddressA[{}] {stages} stages", bit + 2);
    }
    let data_out = conn(out.cell(memory), "DataOutA");
    for bit in 0..4 {
        let mut observed = conn(out.cell(&format!("mcu_h{bit}")), "DOUT")[0].clone();
        let mut visited = Vec::new();
        while observed != data_out[bit + 3] {
            assert!(!visited.contains(&observed));
            visited.push(observed.clone());
            let drivers: Vec<&Value> = out
                .cells()
                .values()
                .filter(|c| conn(c, "F") == [observed.clone()])
                .collect();
            assert_eq!(drivers.len(), 1);
            let cell = drivers[0];
            assert_eq!(cell["type"], "GENERIC_SLICE");
            assert_eq!(param(cell, "FF_USED"), 0);
            let pins = identity_pins(param(cell, "INIT"));
            assert_eq!(pins.len(), 1);
            observed = conn(cell, "I")[pins[0]].clone();
        }
    }
}

/// A copy of `dir` with every entry symlinked except `except`.
fn overlay(dir: &Path, into: &Path, except: &str) {
    std::fs::create_dir_all(into).unwrap();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.file_name() != except {
            std::os::unix::fs::symlink(
                entry.path().canonicalize().unwrap(),
                into.join(entry.file_name()),
            )
            .unwrap();
        }
    }
}

/// `test_native_bram_optional_saved_path.test_optional_address_path`.
fn optional_address_path(memory: &str, fault: &str) -> Outcome {
    let mut addresses = vec![json!("1"); 3];
    addresses.extend((200..210).map(|b| json!(b)));
    let mut cells = Map::new();
    cells.insert(
        memory.into(),
        bram_cell("01000", json!(addresses), 100..118),
    );
    clock_and_ready(&mut cells);
    cells.insert("mcu_h0".into(), mcu_dout(109));
    for bit in 0..10 {
        cells.insert(format!("mcu_haddr{}", bit + 2), mcu_din(200 + bit));
    }
    let design = document(
        Value::Object(cells),
        json!({"clock": {"bits": [2], "attributes": {}},
            "address": {"bits": (200..210).collect::<Vec<_>>(), "attributes": {}}}),
    );
    let dir = scratch("optional-path");
    let mut data = chipdb();
    let mut db = devdb("strict");
    if fault == "absent" || fault == "discontinuous" {
        let name = "bram_x9_haddr_paths.csv";
        let overlay_dir = dir.join("data");
        overlay(&data, &overlay_dir, name);
        let text = std::fs::read_to_string(data.join(name)).unwrap();
        let mut changed = 0;
        let rows: Vec<String> = text
            .lines()
            .map(|line| {
                let mut f: Vec<&str> = line.split(',').collect();
                if f[2] == "7" && f[3] == "0" && fault == "absent" {
                    f[5] = "NONEXISTENT_OPTIONAL_WIRE";
                    changed += 1;
                }
                if f[2] == "7" && f[3] == "1" && fault == "discontinuous" {
                    f[4] = "NONEXISTENT_OPTIONAL_WIRE";
                    changed += 1;
                }
                f.join(",")
            })
            .collect();
        assert_eq!(changed, 1);
        std::fs::write(overlay_dir.join(name), rows.join("\n") + "\n").unwrap();
        data = overlay_dir;
    }
    if fault == "disconnected" {
        let isolated = dir.join("devdb");
        overlay(&db, &isolated, "dev_pips.csv");
        let text = std::fs::read_to_string(db.join("dev_pips.csv")).unwrap();
        let total = text.lines().count();
        let retained: Vec<&str> = text
            .lines()
            .filter(|l| !split_csv(l).iter().any(|f| f == "X13Y12_BufMUX16"))
            .collect();
        assert!(retained.len() < total);
        std::fs::write(isolated.join("dev_pips.csv"), retained.join("\n") + "\n").unwrap();
        db = isolated;
    }
    let data = data.to_string_lossy().into_owned();
    let out = run(
        &db,
        &design,
        &routed_env(&data),
        &Invocation::route().heap().seed(1),
    );
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn assert_addresses_reach_mcu(out: &Outcome, memory: &str) {
    let addresses = conn(out.cell(memory), "AddressA");
    for bit in 0..10 {
        let (origin, stages) = address_origin(out.cells(), &addresses[bit + 3]);
        assert_eq!(origin, format!("mcu_haddr{}", bit + 2));
        assert!(stages <= 2);
    }
}

/// From test_native_bram_optional_saved_path.py::test_optional_address_path (original)
#[test]
fn saved_address_path_routes() {
    for memory in ["storage", "renamed_memory"] {
        let out = optional_address_path(memory, "original");
        out.assert_ok();
        assert!(out.has("saved AddressA[7] pip absent"), "{}", out.tail());
        assert_addresses_reach_mcu(&out, memory);
    }
}

/// From test_native_bram_optional_saved_path.py::test_optional_address_path (absent)
#[test]
fn absent_saved_address_pip_falls_back() {
    for memory in ["storage", "renamed_memory"] {
        let out = optional_address_path(memory, "absent");
        out.assert_ok();
        assert!(out.has("saved AddressA[7] pip absent"), "{}", out.tail());
        assert_addresses_reach_mcu(&out, memory);
    }
}

/// From test_native_bram_optional_saved_path.py::test_optional_address_path (discontinuous)
#[test]
fn discontinuous_saved_address_path_falls_back() {
    for memory in ["storage", "renamed_memory"] {
        let out = optional_address_path(memory, "discontinuous");
        out.assert_ok();
        assert!(out.has("discontinuous saved AddressA[7]"), "{}", out.tail());
        assert_addresses_reach_mcu(&out, memory);
    }
}

/// From test_native_bram_optional_saved_path.py::test_optional_address_path (disconnected)
#[test]
fn disconnected_graph_still_refuses_the_bridge() {
    for memory in ["storage", "renamed_memory"] {
        let out = optional_address_path(memory, "disconnected");
        out.assert_failed_with(&format!(
            "no available two-stage graph bridge for {memory}$bridge$AddressA[7]"
        ));
    }
}
