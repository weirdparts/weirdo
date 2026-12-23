//! Constant BRAM inputs: ground drivers, shared constant sources and shared
//! data/address trees under corridor negotiation.

use crate::agrv2k_a_support as support;

use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use support::*;

/// `test_native_bram_unassigned_output._design`.
fn base_design(bel: &str) -> Value {
    document(
        json!({
            "ram": {
                "type": "ALTA_BRAM9K", "parameters": {}, "attributes": {"BEL": bel},
                "port_directions": {"DataOutA[0]": "output", "Clk0": "input"},
                "connections": {"DataOutA[0]": [2], "Clk0": [3]},
            },
            "sink": {
                "type": "GENERIC_SLICE", "attributes": {},
                "parameters": {"K": "100", "INIT": bin(0xAAAA, 16), "FF_USED": "0"},
                "port_directions": {"I": "input", "F": "output", "Q": "output"},
                "connections": {"I": [2, "x", "x", "x"], "F": [], "Q": []},
            },
            "clock": {
                "type": "MCU_BUS_CLOCK", "attributes": {}, "parameters": {},
                "port_directions": {"CLK": "output"}, "connections": {"CLK": [3]},
            },
        }),
        json!({
            "read": {"bits": [2], "attributes": {}},
            "clock": {"bits": [3], "attributes": {}},
        }),
    )
}

fn module(d: &mut Value) -> &mut Value {
    &mut d["modules"]["top"]
}

fn set_pin(ram: &mut Value, pin: &str, bits: Value, dir: &str) {
    ram["connections"][pin] = bits;
    ram["port_directions"][pin] = json!(dir);
}

/// `_pack_constants` of test_native_bram_constant_inputs.py: the packed bus
/// bits and every cell whose output drives one of them.
fn pack_constants(
    width: u64,
    port: &str,
    family: &str,
    value: u8,
    readonly: bool,
) -> (Vec<Value>, Vec<Value>) {
    let mut d = base_design("X13Y4_BRAM");
    let m = module(&mut d);
    {
        let ram = &mut m["cells"]["ram"];
        ram["parameters"]["PORTA_WIDTH"] = json!(bin(width, 5));
        ram["parameters"]["PORTB_WIDTH"] = json!(bin(width, 5));
    }
    if port == "B" {
        set_pin(&mut m["cells"]["ram"], "DataOutB[0]", json!([5]), "output");
        let mut sink = m["cells"]["sink"].clone();
        sink["connections"]["I"][0] = json!(5);
        m["cells"]["sink_b"] = sink;
    }
    let ram = &mut m["cells"]["ram"];
    let we = if readonly { json!(["0"]) } else { json!([3]) };
    set_pin(ram, &format!("We{port}"), we, "input");
    let indices: &[u32] = if family == "Address" { &[10, 11] } else { &[0] };
    for i in indices {
        set_pin(
            ram,
            &format!("{family}{port}[{i}]"),
            json!([value.to_string()]),
            "input",
        );
    }
    let out = run(
        &devdb("strict"),
        &d,
        &[("AGRV2K_BRAM_HARDCONST", "1")],
        &Invocation::pack_only(),
    );
    out.assert_ok();
    let bits: Vec<Value> = conn(out.cell("ram"), &format!("{family}{port}")).to_vec();
    let mut drivers = Vec::new();
    for cell in out.cells().values() {
        for (pin, nets) in cell["connections"].as_object().unwrap() {
            if cell["port_directions"].get(pin).and_then(Value::as_str) == Some("output")
                && nets.as_array().unwrap().iter().any(|b| bits.contains(b))
            {
                drivers.push(cell.clone());
            }
        }
    }
    (bits, drivers)
}

const WIDTHS: [u64; 5] = [0, 8, 12, 14, 15];

/// From test_native_bram_constant_inputs.py::test_active_constant_zero_bram_inputs_have_ground_driver
#[test]
fn active_constant_zero_bram_inputs_have_ground_driver() {
    for width in WIDTHS {
        for port in ["A", "B"] {
            for family in ["Address", "DataIn"] {
                let case = format!("width {width} port {port} {family}");
                let (bits, drivers) = pack_constants(width, port, family, 0, false);
                assert!(
                    !bits.is_empty(),
                    "{case}: required zero input was disconnected"
                );
                let expected = if family == "Address" && port == "B" {
                    2
                } else {
                    1
                };
                let distinct: HashSet<String> = bits.iter().map(Value::to_string).collect();
                assert_eq!(distinct.len(), expected, "{case}");
                assert_eq!(drivers.len(), expected, "{case}");
                for d in &drivers {
                    assert_eq!(param(d, "INIT"), 0, "{case}");
                    assert_eq!(param(d, "FF_USED"), 0, "{case}");
                }
            }
        }
    }
}

/// From test_native_bram_constant_inputs.py::test_readonly_data_remains_dont_care
#[test]
fn readonly_data_remains_dont_care() {
    for width in WIDTHS {
        for port in ["A", "B"] {
            let (bits, drivers) = pack_constants(width, port, "DataIn", 0, true);
            assert!(
                bits.is_empty() && drivers.is_empty(),
                "width {width} port {port}"
            );
        }
    }
}

/// From test_native_bram_constant_inputs.py::test_active_constant_high_data_keeps_characterized_default
#[test]
fn active_constant_high_data_keeps_characterized_default() {
    for port in ["A", "B"] {
        let (bits, drivers) = pack_constants(15, port, "DataIn", 1, false);
        assert!(bits.is_empty() && drivers.is_empty(), "port {port}");
    }
}

/// `_run` of test_native_bram_shared_constants.py.
#[derive(Clone)]
struct Shared {
    width: u64,
    port: &'static str,
    count: u32,
    source_kind: &'static str,
    bel: Option<&'static str>,
    family: &'static str,
    dynamic_addresses: u32,
    lanes: Option<Vec<u32>>,
    trace: bool,
    exact_paths: bool,
    profile: &'static str,
}

impl Default for Shared {
    fn default() -> Self {
        Shared {
            width: 15,
            port: "A",
            count: 5,
            source_kind: "literal",
            bel: None,
            family: "Address",
            dynamic_addresses: 0,
            lanes: None,
            trace: false,
            exact_paths: false,
            profile: "strict",
        }
    }
}

fn run_shared(s: &Shared) -> Outcome {
    let mut d = base_design("X13Y4_BRAM");
    let m = module(&mut d);
    {
        let ram = &mut m["cells"]["ram"];
        ram["parameters"]["PORTA_WIDTH"] = json!(bin(s.width, 5));
        ram["parameters"]["PORTB_WIDTH"] = json!(bin(s.width, 5));
        if s.port == "B" {
            let c = ram["connections"]
                .as_object_mut()
                .unwrap()
                .remove("DataOutA[0]")
                .unwrap();
            let p = ram["port_directions"]
                .as_object_mut()
                .unwrap()
                .remove("DataOutA[0]")
                .unwrap();
            ram["connections"]["DataOutB[0]"] = c;
            ram["port_directions"]["DataOutB[0]"] = p;
        }
    }
    let mut source_bit = json!("0");
    if s.source_kind != "literal" {
        source_bit = json!(9);
        let registered = s.source_kind == "registered";
        let init = match s.source_kind {
            "unknown" => "x".repeat(16),
            "dynamic" => bin(0xAAAA, 16),
            _ => bin(0, 16),
        };
        let attrs = match s.bel {
            Some(b) => json!({"BEL": b}),
            None => json!({}),
        };
        m["cells"]["arbitrary_source_name"] = json!({
            "type": "GENERIC_SLICE",
            "attributes": attrs,
            "parameters": {"K": "100", "INIT": init, "FF_USED": (registered as u8).to_string()},
            "port_directions": {"I": "input", "F": "output", "Q": "output", "CLK": "input"},
            "connections": {
                "I": ["x", "x", "x", "x"],
                "F": if registered { json!([]) } else { json!([9]) },
                "Q": if registered { json!([9]) } else { json!([]) },
                "CLK": if registered { json!([3]) } else { json!([]) },
            },
        });
        m["netnames"]["renamed_shared_source"] = json!({"bits": [9], "attributes": {}});
    }
    let lanes: Vec<u32> = s.lanes.clone().unwrap_or_else(|| (0..s.count).collect());
    for i in lanes {
        set_pin(
            &mut m["cells"]["ram"],
            &format!("{}{}[{i}]", s.family, s.port),
            json!([source_bit.clone()]),
            "input",
        );
    }
    for i in 0..s.dynamic_addresses {
        let name = format!("mcu_haddr{}", i + 2);
        let bit = 100 + i;
        m["cells"][&name] = json!({
            "type": "MCU_DIN", "parameters": {}, "attributes": {},
            "port_directions": {"DIN": "output"}, "connections": {"DIN": [bit]},
        });
        m["netnames"][&name] = json!({"bits": [bit], "attributes": {}});
        m["cells"]["ram"]["connections"][format!("AddressA[{i}]")] = json!([bit]);
    }
    let we = format!("We{}", s.port);
    m["cells"]["ram"]["connections"][&we] = if s.family == "DataIn" {
        json!([11])
    } else {
        json!(["0"])
    };
    if s.family == "DataIn" {
        m["cells"]["write_enable"] = json!({
            "type": "GENERIC_SLICE", "attributes": {},
            "parameters": {"K": "100", "INIT": bin(0xAAAA, 16), "FF_USED": "1"},
            "port_directions": {"I": "input", "F": "output", "Q": "output", "CLK": "input"},
            "connections": {"I": ["x", "x", "x", "x"], "F": [], "Q": [11], "CLK": [3]},
        });
        m["netnames"]["write_enable"] = json!({"bits": [11], "attributes": {}});
    }
    m["cells"]["ram"]["port_directions"][&we] = json!("input");
    let data = chipdb().to_string_lossy().into_owned();
    let mut env = vec![("AGRV2K_BRAM_PINPACK", "1"), ("AGRV2K_BRAM_HARDCONST", "1")];
    if s.trace {
        env.push(("AGRV2K_TRACE_BRAM_CORRIDORS", "1"));
        env.push(("AGRV2K_BRAM_GENERIC_LOCK", "1"));
    }
    if s.exact_paths {
        env.push(("AGRV2K_DATA", &data));
    }
    run(&devdb(s.profile), &d, &env, &Invocation::pack_only())
}

fn is_slice_driving(c: &Value, bit: &Value) -> bool {
    c["type"] == "GENERIC_SLICE" && conn(c, "F").contains(bit)
}

/// From test_native_bram_shared_constants.py::test_shared_required_address_zeros_pack
#[test]
fn shared_required_address_zeros_pack() {
    for width in WIDTHS {
        for port in ["A", "B"] {
            for count in [5u32, 13] {
                let case = format!("width {width} port {port} count {count}");
                let out = run_shared(&Shared {
                    width,
                    port,
                    count,
                    ..Shared::default()
                });
                assert!(out.ok, "{case}:\n{}", out.tail());
                let bits = conn(out.cell("ram"), &format!("Address{port}")).to_vec();
                assert_eq!(bits.len(), count as usize, "{case}");
                let distinct = |b: &[Value]| -> usize {
                    b.iter().map(Value::to_string).collect::<HashSet<_>>().len()
                };
                if port == "B" {
                    assert_eq!(distinct(&bits[..3]), 1, "{case}");
                    assert_eq!(distinct(&bits), count as usize - 2, "{case}");
                } else {
                    assert_eq!(distinct(&bits), 1, "{case}");
                }
                let drivers: Vec<&Value> = out
                    .cells()
                    .values()
                    .filter(|c| bits.iter().any(|b| is_slice_driving(c, b)))
                    .collect();
                assert_eq!(drivers.len(), distinct(&bits), "{case}");
                let mut unique: Vec<&Value> = Vec::new();
                for b in &bits {
                    if !unique.contains(&b) {
                        unique.push(b);
                    }
                }
                for bit in unique {
                    let ds: Vec<&&Value> = drivers
                        .iter()
                        .filter(|c| conn(c, "F").contains(bit))
                        .collect();
                    assert_eq!(ds.len(), 1, "{case}");
                    let d = ds[0];
                    assert_eq!(param(d, "INIT"), 0, "{case}");
                    assert_eq!(param(d, "FF_USED"), 0, "{case}");
                    assert_eq!(pinpacked(d), 1, "{case}");
                    assert!(attr(d, "AGRV2K_OMUX_SEL").is_none(), "{case}");
                }
            }
        }
    }
}

fn pinpacked(c: &Value) -> u64 {
    attr(c, "AGRV2K_BRAM_PINPACKED").map_or(0, int2)
}

/// From test_native_bram_shared_constants.py::test_active_zero_data_lanes_share_a_constant_source
#[test]
fn active_zero_data_lanes_share_a_constant_source() {
    for port in ["A", "B"] {
        let out = run_shared(&Shared {
            width: 14,
            port,
            count: 2,
            family: "DataIn",
            ..Shared::default()
        });
        assert!(out.ok, "port {port}:\n{}", out.tail());
        let bits = conn(out.cell("ram"), &format!("DataIn{port}")).to_vec();
        assert_eq!(bits.len(), 2);
        assert_eq!(bits[0], bits[1]);
        let driver = out
            .cells()
            .values()
            .find(|c| is_slice_driving(c, &bits[0]))
            .expect("driver");
        assert_eq!(param(driver, "INIT"), 0);
        assert_eq!(pinpacked(driver), 1);
        assert!(attr(driver, "AGRV2K_OMUX_SEL").is_none());
    }
}

/// From test_native_bram_shared_constants.py::test_constant_identity_is_semantic_and_respects_requested_bel
#[test]
fn constant_identity_is_semantic_and_respects_requested_bel() {
    for bel in [None, Some("X14Y4_SLICE0")] {
        let out = run_shared(&Shared {
            source_kind: "zero",
            bel,
            ..Shared::default()
        });
        assert!(out.ok, "{bel:?}:\n{}", out.tail());
        let cell = out.cell("arbitrary_source_name");
        assert_eq!(pinpacked(cell), 1);
        assert!(attr(cell, "AGRV2K_OMUX_SEL").is_none());
        assert!(
            out.has("driver 'arbitrary_source_name'.F"),
            "{}",
            out.tail()
        );
        if let Some(bel) = bel {
            assert!(out.has(&format!("-> {bel}")), "{}", out.tail());
            assert!(attr(cell, "BEL").is_none());
        }
    }
}

/// From test_native_bram_shared_constants.py::test_nonconstant_or_unproven_source_keeps_dynamic_constraints
#[test]
fn nonconstant_or_unproven_source_keeps_dynamic_constraints() {
    for source_kind in ["dynamic", "registered", "unknown"] {
        for profile in ["strict", "strict_pcf"] {
            let out = run_shared(&Shared {
                source_kind,
                profile,
                ..Shared::default()
            });
            assert!(!out.ok, "{source_kind} {profile} packed:\n{}", out.tail());
            assert!(out.json.is_none());
            assert!(
                out.has("shared BRAM driver") && out.has("no BEL reaching all"),
                "{source_kind} {profile}:\n{}",
                out.tail()
            );
        }
    }
}

/// From test_native_bram_shared_constants.py::test_single_registered_zero_init_remains_a_dynamic_source
#[test]
fn single_registered_zero_init_remains_a_dynamic_source() {
    let out = run_shared(&Shared {
        source_kind: "registered",
        lanes: Some(vec![3]),
        ..Shared::default()
    });
    out.assert_ok();
    let driver = out.cell("arbitrary_source_name");
    assert_eq!(param(driver, "FF_USED"), 1);
    assert!(conn(driver, "F").is_empty());
    assert_eq!(conn(out.cell("ram"), "AddressA"), conn(driver, "Q"));
    assert!(attr(driver, "AGRV2K_OMUX_SEL").is_some());
}

/// From test_native_bram_shared_constants.py::test_dynamic_address_cannot_steal_a_ground_terminal_sole_ingress
#[test]
fn dynamic_address_cannot_steal_a_ground_terminal_sole_ingress() {
    for dynamic_addresses in [3, 4] {
        let out = run_shared(&Shared {
            count: 13,
            dynamic_addresses,
            exact_paths: true,
            trace: true,
            ..Shared::default()
        });
        assert!(out.ok, "{dynamic_addresses}:\n{}", out.tail());
        assert!(out.has("pre-routed AddressA[11]"), "{}", out.tail());
    }
}

/// Wires reachable downhill from `from` in the devdb graph.
fn reach(devdb: &std::path::Path, from: &str) -> HashSet<String> {
    let mut adj: HashMap<String, Vec<String>> = HashMap::new();
    for r in csv_rows(&devdb.join("dev_pips.csv")) {
        adj.entry(r["src"].clone())
            .or_default()
            .push(r["dst"].clone());
    }
    let mut seen = HashSet::from([from.to_string()]);
    let mut queue = vec![from.to_string()];
    while let Some(w) = queue.pop() {
        for t in adj.get(&w).into_iter().flatten() {
            if seen.insert(t.clone()) {
                queue.push(t.clone());
            }
        }
    }
    seen
}

/// From test_native_bram_shared_constants.py::test_shared_odd_data_lanes_use_common_reachable_source
#[test]
fn shared_odd_data_lanes_use_common_reachable_source() {
    let db = devdb("strict");
    let wires: HashMap<(String, String), String> = csv_rows(&db.join("dev_belpins.csv"))
        .into_iter()
        .map(|r| ((r["bel"].clone(), r["pin"].clone()), r["wire"].clone()))
        .collect();
    let pattern = regex::Regex::new(
        r"BRAM-pin packed \S+ driver 'arbitrary_source_name'\.([FQ]) \(FF_USED=\d+\) -> (\S+)",
    )
    .unwrap();
    for source_kind in ["dynamic", "registered"] {
        let out = run_shared(&Shared {
            width: 0,
            family: "DataIn",
            lanes: Some((1..18).step_by(2).collect()),
            source_kind,
            trace: true,
            ..Shared::default()
        });
        assert!(out.ok, "{source_kind}:\n{}", out.tail());
        assert!(out.has("driver 'arbitrary_source_name'"));
        assert!(out.has("BRAM trace verified DataInA[1] "), "{}", out.tail());
        assert!(!out.has("no BEL reaching all"));
        let bits = conn(out.cell("ram"), "DataInA").to_vec();
        let pin = if source_kind == "registered" {
            "Q"
        } else {
            "F"
        };
        let bindings: Vec<_> = pattern.captures_iter(&out.log).collect();
        assert_eq!(bindings.len(), 1, "{}", out.tail());
        assert_eq!(&bindings[0][1], pin);
        let bel = bindings[0][2].to_string();
        let driver_bit = &conn(out.cell("arbitrary_source_name"), pin)[0];
        assert_eq!(bits.iter().filter(|b| *b == driver_bit).count(), 9);
        let reached = reach(&db, &wires[&(bel, pin.to_string())]);
        for lane in (1..18).step_by(2) {
            let w = &wires[&("X13Y4_BRAM".to_string(), format!("DataInA[{lane}]"))];
            assert!(
                reached.contains(w),
                "{source_kind}: lane {lane} unreachable"
            );
        }
    }
}

/// From test_native_bram_tree_negotiation.py::test_reserved_data_and_dynamic_address_corridors_remain_complete
#[test]
fn reserved_data_and_dynamic_address_corridors_remain_complete() {
    let mut d = base_design("X13Y4_BRAM");
    let m = module(&mut d);
    m["cells"].as_object_mut().unwrap().remove("sink");
    m["cells"]["ram"]["parameters"] = json!({"PORTA_WIDTH": "00000", "PORTB_WIDTH": "00000"});
    for (name, bit, bel, registered) in [
        ("address", 10, "X14Y4_SLICE0", false),
        ("even_data", 11, "X14Y4_SLICE2", false),
        ("odd_data", 12, "X14Y4_SLICE5", false),
        ("write_enable", 13, "X15Y4_SLICE0", true),
    ] {
        m["cells"][name] = json!({
            "type": "GENERIC_SLICE", "attributes": {"BEL": bel},
            "parameters": {"K": "100", "INIT": bin(0xAAAA, 16), "FF_USED": (registered as u8).to_string()},
            "port_directions": {"I": "input", "F": "output", "Q": "output", "CLK": "input"},
            "connections": {
                "I": ["x", "x", "x", "x"],
                "F": if registered { json!([]) } else { json!([bit]) },
                "Q": if registered { json!([bit]) } else { json!([]) },
                "CLK": if registered { json!([3]) } else { json!([]) },
            },
        });
        m["netnames"][name] = json!({"bits": [bit], "attributes": {}});
    }
    let ram = &mut m["cells"]["ram"];
    for lane in 0..18 {
        set_pin(
            ram,
            &format!("DataInA[{lane}]"),
            json!([11 + lane % 2]),
            "input",
        );
    }
    for lane in 0..13 {
        let v = if lane == 4 {
            json!([10])
        } else if lane < 4 {
            json!(["1"])
        } else {
            json!(["0"])
        };
        set_pin(ram, &format!("AddressA[{lane}]"), v, "input");
    }
    set_pin(ram, "WeA", json!([13]), "input");
    for lane in 0..18 {
        let bit = 100 + lane;
        set_pin(ram, &format!("DataOutA[{lane}]"), json!([bit]), "output");
    }
    for lane in 0..18 {
        m["cells"][format!("mcu_h{lane}")] = json!({
            "type": "MCU_DOUT", "attributes": {}, "parameters": {},
            "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [100 + lane]},
        });
    }
    let data = chipdb().to_string_lossy().into_owned();
    let out = run(
        &devdb("strict"),
        &d,
        &[
            ("AGRV2K_BRAM_PINPACK", "1"),
            ("AGRV2K_BRAM_HARDCONST", "1"),
            ("AGRV2K_BRAM_GENERIC_LOCK", "1"),
            ("AGRV2K_TRACE_BRAM_CORRIDORS", "1"),
            ("AGRV2K_DATA", &data),
        ],
        &Invocation::pack_only(),
    );
    out.assert_ok();
    let ports = ["DataInA[0]".to_string(), "DataInA[1]".to_string()]
        .into_iter()
        .chain((4..13).map(|i| format!("AddressA[{i}]")));
    for port in ports {
        assert!(
            out.has(&format!("BRAM trace verified {port} ")),
            "{port}:\n{}",
            out.tail()
        );
    }
    let data = conn(out.cell("ram"), "DataInA").to_vec();
    assert_eq!(data.len(), 18);
    let even: BTreeSet<String> = data.iter().step_by(2).map(Value::to_string).collect();
    let odd: BTreeSet<String> = data
        .iter()
        .skip(1)
        .step_by(2)
        .map(Value::to_string)
        .collect();
    assert_eq!(even.len(), 1);
    assert_eq!(odd.len(), 1);
    assert_ne!(data[0], data[1]);
}
