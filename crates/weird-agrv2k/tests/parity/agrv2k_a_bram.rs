//! Netlist builders and checks shared by the `parity_agrv2k_a_bram_*` tests
//! (`test_native_bram_unassigned_output._design`,
//! `test_native_bram_bridges.design/address_origin`).

#![allow(dead_code)]

use crate::agrv2k_a_support::*;
use serde_json::{Map, Value, json};

/// `test_native_bram_unassigned_output._design`.
pub fn unassigned_design(bel: Option<&str>) -> Value {
    let attrs = match bel {
        Some(b) => json!({"BEL": b}),
        None => json!({}),
    };
    json!({"modules": {"top": {
        "attributes": {"top": 1}, "ports": {},
        "cells": {
            "ram": {"type": "ALTA_BRAM9K", "parameters": {}, "attributes": attrs,
                "port_directions": {"DataOutA[0]": "output", "Clk0": "input"},
                "connections": {"DataOutA[0]": [2], "Clk0": [3]}},
            "sink": {"type": "GENERIC_SLICE", "attributes": {},
                "parameters": {"K": "100", "INIT": bin(0xAAAA, 16), "FF_USED": "0"},
                "port_directions": {"I": "input", "F": "output", "Q": "output"},
                "connections": {"I": [2, "x", "x", "x"], "F": [], "Q": []}},
            "clock": {"type": "MCU_BUS_CLOCK", "attributes": {}, "parameters": {},
                "port_directions": {"CLK": "output"}, "connections": {"CLK": [3]}},
        },
        "netnames": {
            "read": {"bits": [2], "attributes": {}},
            "clock": {"bits": [3], "attributes": {}},
        },
    }}})
}

pub fn module_mut(design: &mut Value) -> &mut Value {
    &mut design["modules"]["top"]
}

/// `test_native_bram_bridges.design`.
pub fn bridge_design(
    addresses: &[u64],
    explicit: bool,
    shared: Option<u64>,
    memory_name: &str,
) -> Value {
    let mut fixture = unassigned_design(Some("X13Y4_BRAM"));
    let module = module_mut(&mut fixture);
    let mut ram = module["cells"]
        .as_object_mut()
        .unwrap()
        .shift_remove("ram")
        .unwrap();
    ram["parameters"]["PORTA_WIDTH"] = json!("01111");
    ram["parameters"]["PORTB_WIDTH"] = json!("01111");
    ram["connections"]["AddressA"] = json!(vec!["0"; 13]);
    ram["port_directions"]["AddressA"] = json!("input");
    let mut cells = Map::new();
    let mut nets = Map::new();
    for &bit in addresses {
        let mut source = 200 + bit;
        let name = format!("mcu_haddr{}", bit + 2);
        cells.insert(name.clone(), mcu_din(source));
        nets.insert(name, json!({"bits": [source], "attributes": {}}));
        if explicit && (bit == 5 || bit == 9) {
            let slot = if bit == 5 { 9 } else { 13 };
            cells.insert(
                format!("identity_{bit}"),
                json!({"type": "GENERIC_SLICE",
                    "attributes": {"BEL": format!("X14Y4_SLICE{slot}")},
                    "parameters": {"K": "100", "INIT": "1010101010101010", "FF_USED": "0"},
                    "port_directions": {"I": "input", "F": "output", "Q": "output"},
                    "connections": {"I": [source, "x", "x", "x"], "F": [100 + bit], "Q": []}}),
            );
            source = 100 + bit;
            nets.insert(
                format!("identity_{bit}"),
                json!({"bits": [source], "attributes": {}}),
            );
        }
        ram["connections"]["AddressA"][bit as usize] = json!(source);
    }
    if let Some(shared) = shared {
        let bit = if explicit { 100 } else { 200 } + shared;
        cells.insert(
            "additional_consumer".into(),
            json!({"type": "GENERIC_SLICE", "attributes": {},
                "parameters": {"K": "100", "INIT": "1010101010101010", "FF_USED": "0"},
                "port_directions": {"I": "input", "F": "output", "Q": "output"},
                "connections": {"I": [bit, "x", "x", "x"], "F": [], "Q": []}}),
        );
    }
    cells.insert(memory_name.into(), ram);
    module["cells"].as_object_mut().unwrap().extend(cells);
    module["netnames"].as_object_mut().unwrap().extend(nets);
    fixture
}

pub fn mcu_din(bit: u64) -> Value {
    json!({"type": "MCU_DIN", "parameters": {}, "attributes": {},
        "port_directions": {"DIN": "output"}, "connections": {"DIN": [bit]}})
}

pub fn mcu_dout(bit: u64) -> Value {
    json!({"type": "MCU_DOUT", "parameters": {}, "attributes": {},
        "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [bit]}})
}

/// The input pins a truth table passes through unchanged.
pub fn identity_pins(truth: u64) -> Vec<usize> {
    (0..4)
        .filter(|&pin| (0..16).all(|a| ((truth >> a) & 1) == ((a >> pin) & 1)))
        .collect()
}

/// `test_native_bram_bridges.address_origin`: follow single-input,
/// unregistered identity LUTs back to the MCU input driving `bit`.
pub fn address_origin(cells: &Map<String, Value>, bit: &Value) -> (String, usize) {
    let mut bit = bit.clone();
    let mut stages = 0;
    let mut seen = Vec::new();
    loop {
        assert!(!seen.contains(&bit), "loop at {bit}");
        seen.push(bit.clone());
        let drivers: Vec<(&String, &Value, &str)> = cells
            .iter()
            .flat_map(|(n, c)| {
                ["F", "Q", "DIN"]
                    .into_iter()
                    .filter(|p| conn(c, p) == [bit.clone()])
                    .map(move |p| (n, c, p))
            })
            .collect();
        assert_eq!(drivers.len(), 1, "drivers of {bit}");
        let (name, cell, port) = drivers[0];
        if cell["type"] == "MCU_DIN" {
            return (name.clone(), stages);
        }
        assert!(cell["type"] == "GENERIC_SLICE" && port == "F", "{name}");
        assert_eq!(param(cell, "FF_USED"), 0, "{name}");
        let pins = identity_pins(param(cell, "INIT"));
        assert_eq!(pins.len(), 1, "{name}");
        bit = conn(cell, "I")[pins[0]].clone();
        stages += 1;
    }
}

/// The run environment: exactly these variables.
pub fn env_with<'a>(
    base: &[(&'a str, &'a str)],
    extra: &[(&'a str, &'a str)],
) -> Vec<(&'a str, &'a str)> {
    base.iter().chain(extra).copied().collect()
}
