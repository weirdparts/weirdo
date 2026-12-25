//! The project's circuit without what `controls` of `[fabric.capture]` adds.
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use weird_board_config::fabric::{SET, added};

fn numbers(bits: &Value) -> impl Iterator<Item = u64> {
    bits.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
}

fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

/// The bits that a cell reads, or those that it drives.
fn side(cell: &Value, output: bool) -> impl Iterator<Item = u64> {
    entries(&cell["connections"])
        .filter(move |(port, _)| (cell["port_directions"][*port] == "output") == output)
        .flat_map(|(_, bits)| numbers(bits))
}

/// The netlist as if no control was ever set: the multiplexers that let one in
/// give way to what the project's Verilog drives.
pub fn as_written(mut netlist: Value) -> Value {
    let modules = netlist["modules"].as_object_mut();
    for (_, module) in modules.into_iter().flatten() {
        undo(module);
    }
    netlist
}

fn undo(module: &mut Value) {
    let set: BTreeSet<u64> = entries(&module["netnames"])
        .filter(|(name, _)| name.starts_with(SET))
        .flat_map(|(_, net)| numbers(&net["bits"]))
        .collect();
    if set.is_empty() {
        return;
    }
    let mut same: BTreeMap<u64, Value> = BTreeMap::new();
    let mut unused = BTreeSet::new();
    let mut cells = std::mem::take(&mut module["cells"]);
    let Some(cells) = cells.as_object_mut() else {
        return;
    };
    cells.retain(|_, cell| {
        let ports = &cell["connections"];
        let chooses = cell["type"] == "$mux" && numbers(&ports["S"]).any(|bit| set.contains(&bit));
        let own = cell["type"]
            .as_str()
            .is_some_and(|kind| kind.starts_with('$'));
        if chooses {
            let from = ports["A"].as_array().into_iter().flatten().cloned();
            same.extend(numbers(&ports["Y"]).zip(from));
        } else if !own || !side(cell, true).any(|bit| set.contains(&bit)) {
            return true;
        }
        unused.extend(side(cell, false));
        false
    });
    let resolve = |bits: &mut Value| {
        for bit in bits.as_array_mut().into_iter().flatten() {
            while let Some(from) = bit.as_u64().and_then(|n| same.get(&n)) {
                *bit = from.clone();
            }
            if bit.as_u64().is_some_and(|n| set.contains(&n)) {
                *bit = json!("0");
            }
        }
    };
    for (_, cell) in cells.iter_mut() {
        let ports = cell["connections"].as_object_mut();
        ports
            .into_iter()
            .flatten()
            .for_each(|(_, bits)| resolve(bits));
    }
    for list in ["ports", "netnames"] {
        let named = module[list].as_object_mut();
        named
            .into_iter()
            .flatten()
            .for_each(|(_, one)| resolve(&mut one["bits"]));
    }
    drop_unused(module, cells, unused);
    module["cells"] = Value::Object(std::mem::take(cells));
}

/// Take out the cells that only what is gone has read.
fn drop_unused(module: &Value, cells: &mut Map<String, Value>, mut unused: BTreeSet<u64>) {
    let mut named: BTreeSet<u64> = BTreeSet::new();
    for list in ["ports", "netnames"] {
        named.extend(
            entries(&module[list])
                .filter(|(name, one)| one["hide_name"] != 1 && !added(name))
                .flat_map(|(_, one)| numbers(&one["bits"])),
        );
    }
    loop {
        let read: BTreeSet<u64> = cells.values().flat_map(|cell| side(cell, false)).collect();
        let before = cells.len();
        cells.retain(|_, cell| {
            let own = cell["type"]
                .as_str()
                .is_some_and(|kind| kind.starts_with('$'));
            let mut out = side(cell, true).peekable();
            let gone = own
                && out.peek().is_some()
                && out.all(|bit| {
                    unused.contains(&bit) && !read.contains(&bit) && !named.contains(&bit)
                });
            if gone {
                unused.extend(side(cell, false));
            }
            !gone
        });
        if cells.len() == before {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(kind: &str, inputs: Value, output: (&str, Value)) -> Value {
        let (port, bits) = output;
        let mut directions = json!({port: "output"});
        let mut connections = inputs;
        for (name, _) in entries(&connections) {
            directions[name] = json!("input");
        }
        connections[port] = bits;
        json!({"type": kind, "port_directions": directions, "connections": connections})
    }

    #[test]
    fn controls_leave_no_trace_in_the_schematic() {
        // level <= weird_set_0[2] ? weird_set_0[1:0] : level + 1, and a wire
        // that takes its value through a mask.
        let with = json!({"modules": {"dimmer": {
            "ports": {
                "clk": {"direction": "input", "bits": [2]},
                "weird_set_0": {"direction": "input", "bits": [3, 4, 5]},
                "weird_set_1": {"direction": "input", "bits": [6, 7]},
                "out": {"direction": "output", "bits": [20]}
            },
            "netnames": {
                "level": {"bits": [8, 9]},
                "out": {"bits": [20]},
                "$next": {"hide_name": 1, "bits": [10, 11]},
                "weird_raw_1": {"bits": [21]},
                "weird_set_0": {"bits": [3, 4, 5]},
                "weird_set_1": {"bits": [6, 7]}
            },
            "cells": {
                "$add": cell("$add", json!({"A": [8, 9], "B": ["1"]}), ("Y", json!([10, 11]))),
                "$pick": cell("$mux", json!({"A": [10, 11], "B": [3, 4], "S": [5]}), ("Y", json!([12, 13]))),
                "$level": cell("$dff", json!({"D": [12, 13], "CLK": [2]}), ("Q", json!([8, 9]))),
                "$and": cell("$and", json!({"A": [8], "B": [9]}), ("Y", json!([21]))),
                "$keep": cell("$and", json!({"A": [21], "B": ["0"]}), ("Y", json!([22]))),
                "$or": cell("$or", json!({"A": [22], "B": [6]}), ("Y", json!([23]))),
                "$out": cell("$mux", json!({"A": [21], "B": [23], "S": [7]}), ("Y", json!([20]))),
                "part": cell("part", json!({"weird_set_0": [3, 4, 5]}), ("weird_tap_0", json!([30])))
            }
        }}});
        let module = as_written(with)["modules"]["dimmer"].take();
        let names: Vec<&String> = entries(&module["cells"]).map(|(name, _)| name).collect();
        assert_eq!(names, ["$add", "$and", "$level", "part"]);
        assert_eq!(
            module["cells"]["$level"]["connections"]["D"],
            json!([10, 11])
        );
        assert_eq!(module["ports"]["out"]["bits"], json!([21]));
        assert_eq!(module["netnames"]["out"]["bits"], json!([21]));
    }
}
