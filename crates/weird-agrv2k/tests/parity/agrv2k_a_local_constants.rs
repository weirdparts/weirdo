//! Opt-in local constant replication (`AGRV2K_LOCAL_CONSTANTS`).

use crate::agrv2k_a_support as support;

use serde_json::{Value, json};
use std::collections::BTreeSet;
use support::*;

fn consumer(output_bit: u64) -> Value {
    json!({
        "hide_name": 0,
        "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": bin(0, 32), "INIT": bin(0xAAAA, 16), "K": bin(4, 32)},
        "attributes": {"AGRV2K_REGISTER_INPUT_MODE": "NONE"},
        "port_directions": {"Q": "output", "F": "output", "CLK": "input", "I": "input"},
        "connections": {"Q": [], "F": [output_bit], "CLK": ["x"], "I": [2, "x", "x", "x"]},
    })
}

fn netlist() -> Value {
    document(
        json!({
            "vcc_source": {
                "hide_name": 0, "type": "VCC", "parameters": {}, "attributes": {},
                "port_directions": {"Y": "output"}, "connections": {"Y": [2]},
            },
            "consumer_a": consumer(10),
            "consumer_b": consumer(11),
            "consumer_c": consumer(12),
        }),
        json!({
            "vcc": {"hide_name": 0, "bits": [2], "attributes": {}},
            "out_0": {"hide_name": 0, "bits": [10], "attributes": {}},
            "out_1": {"hide_name": 0, "bits": [11], "attributes": {}},
            "out_2": {"hide_name": 0, "bits": [12], "attributes": {}},
        }),
    )
}

fn pack(enabled: bool) -> Outcome {
    let env: &[(&str, &str)] = if enabled {
        &[("AGRV2K_LOCAL_CONSTANTS", "1")]
    } else {
        &[]
    };
    let out = run(&devdb("strict"), &netlist(), env, &Invocation::pack_only());
    out.assert_ok();
    out
}

fn drivers(out: &Outcome) -> Vec<(&String, &Value)> {
    out.cells()
        .iter()
        .filter(|(n, _)| *n == "$PACKER_VCC" || n.starts_with("$PACKER_VCC_LOCAL_"))
        .collect()
}

fn consumer_inputs(out: &Outcome) -> BTreeSet<String> {
    ["consumer_a", "consumer_b", "consumer_c"]
        .iter()
        .map(|n| conn(out.cell(n), "I")[0].to_string())
        .collect()
}

/// From test_local_constant_replication.py::test_unset_path_keeps_one_shared_constant_driver
#[test]
fn unset_keeps_one_shared_constant_driver() {
    let out = pack(false);
    let drivers = drivers(&out);
    let names: Vec<&str> = drivers.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["$PACKER_VCC"]);
    assert!(!out.has("AGRV2K_LOCAL_CONSTANTS replicated"));
    let f = conn(drivers[0].1, "F")[0].to_string();
    assert_eq!(consumer_inputs(&out), BTreeSet::from([f]));
}

/// From test_local_constant_replication.py::test_enabled_path_gives_each_consumer_a_matching_local_driver
#[test]
fn enabled_gives_each_consumer_a_matching_local_driver() {
    let out = pack(true);
    let drivers = drivers(&out);
    let names: BTreeSet<&str> = drivers.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        BTreeSet::from(["$PACKER_VCC", "$PACKER_VCC_LOCAL_2", "$PACKER_VCC_LOCAL_3"])
    );
    assert!(
        out.has("AGRV2K_LOCAL_CONSTANTS replicated 2 local drivers off $PACKER_VCC"),
        "{}",
        out.tail()
    );
    let outputs: BTreeSet<String> = drivers
        .iter()
        .map(|(_, c)| conn(c, "F")[0].to_string())
        .collect();
    assert_eq!(outputs.len(), 3);
    let params: BTreeSet<String> = drivers
        .iter()
        .map(|(_, c)| c["parameters"].to_string())
        .collect();
    assert_eq!(params.len(), 1);
    assert_eq!(consumer_inputs(&out).len(), 3);
}
