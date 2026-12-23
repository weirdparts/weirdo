//! Behaviour carried over from the reference engine's `test_uarch_typed_gclk0.py`: the bounded
//! single-GCLK0 typed clock tree, its locking and its audits.

use crate::agrv2k_b_support as support;

use serde_json::{Map, Value, json};
use support::*;

const STRENGTH5: &str = "00000000000000000000000000000101";
const TOPOLOGY_SHA256: &str = "57c7c819bf1ccddbe16243f2349597620743f047b6f2ccbc133378d44043f26d";
const SOURCE_CATALOG_SHA256: &str =
    "0166c3d2eaec1bc7e2832b33d6e7d9afcfb79d23c5d4f185762bf6356d53b1cd";

fn source(kind: &str, bit: i64, fixed_hse: bool, bel: Option<&str>) -> Value {
    let bel = if fixed_hse { Some("CLKIN") } else { bel };
    let attrs = match bel {
        Some(b) => json!({"NEXTPNR_BEL": b, "BEL_STRENGTH": STRENGTH5}),
        None => json!({}),
    };
    let port = if kind == "GENERIC_IOB" { "O" } else { "CLK" };
    json!({"hide_name": 0, "type": kind, "parameters": {}, "attributes": attrs,
        "port_directions": {port: "output"}, "connections": {port: [bit]}})
}

fn slice(clock: i64, output: i64, bel: &str, active: bool) -> Value {
    json!({"hide_name": 0, "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": format!("{:032b}", active as u32), "INIT": "0000000000000000", "K": format!("{:032b}", 4)},
        "attributes": {"AGRV2K_REGISTER_INPUT_MODE": if active {"LUT_COMPUTE_TO_FF"} else {"NONE"},
            "NEXTPNR_BEL": bel, "BEL_STRENGTH": STRENGTH5},
        "port_directions": {"Q": "output", "F": "output", "CLK": "input", "I": "input"},
        "connections": {"Q": if active { json!([output]) } else { json!([]) },
            "F": if active { json!([]) } else { json!([output]) },
            "CLK": [clock], "I": ["x", "x", "x", "x"]}})
}

fn bram(clock: i64, mode: &str) -> Value {
    let conns = match mode {
        "missing" => json!({}),
        "unbound" => json!({"Clk0": ["x"]}),
        _ => json!({"Clk0": [clock]}),
    };
    json!({"hide_name": 0, "type": "ALTA_BRAM9K", "parameters": {},
        "attributes": {"NEXTPNR_BEL": "X13Y4_BRAM", "BEL_STRENGTH": STRENGTH5},
        "port_directions": {"Clk0": "input"}, "connections": conns})
}

/// `json.dumps(..., sort_keys=True)`.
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

fn netlist(cells: Value, nets: &[(&str, i64)]) -> Value {
    let mut nn = Map::new();
    for (name, bit) in nets {
        nn.insert(
            name.to_string(),
            json!({"hide_name": 0, "bits": [bit], "attributes": {}}),
        );
    }
    json!({"creator": "N5.7A compiled typed-clock test", "modules": {"top": {
        "attributes": {"top": 1}, "ports": {}, "cells": cells, "netnames": nn}}})
}

fn one_ff(kind: &str) -> Value {
    netlist(
        json!({"clock_source": source(kind, 2, false, None), "state": slice(2, 20, "X1Y1_SLICE0", true)}),
        &[("clock", 2), ("q", 20)],
    )
}

fn run(doc: &Value, stages: Stages) -> Run {
    pnr(&devdb("strict"), &sorted(doc.clone()), env(&[]), &stages)
}

fn clock_route(r: &Run) -> String {
    r.module()["netnames"]["clock"]["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .to_string()
}

#[track_caller]
fn refused(r: &Run, text: &str) {
    r.assert_fails_with(text);
    assert!(r.written.is_none());
}

/// From test_uarch_typed_gclk0.py::test_admitted_sources_lock_one_exact_tree
#[test]
fn admitted_sources_lock_one_exact_tree() {
    for kind in ["MCU_BUS_CLOCK", "GENERIC_IOB"] {
        let hse = kind == "GENERIC_IOB";
        let r = run(&one_ff(kind), Stages::full());
        r.assert_ok();
        r.assert_log("loaded typed GCLK0 authority");
        r.assert_log(&format!(
            "atomically bound {} typed GCLK0 tree PIP(s)",
            if hse { 2 } else { 1 }
        ));
        let attrs = &r.module()["attributes"];
        assert_eq!(
            attrs["AGRV2K_CLOCK_SOURCE_PROFILE"],
            if hse {
                "HSE_PLL_CLKIN_V1"
            } else {
                "MCU_BUS_DEFAULT_V1"
            }
        );
        assert_eq!(
            attrs["AGRV2K_CLOCK_SOURCE_CLASS"],
            if hse { "HSE_PLL" } else { "MCU_BUS" }
        );
        assert_eq!(attrs["AGRV2K_CLOCK_OWNER_NET"], "clock");
        assert_eq!(
            attrs["AGRV2K_CLOCK_SOURCE_CATALOG_SHA256"],
            SOURCE_CATALOG_SHA256
        );
        assert_eq!(attrs["AGRV2K_CLOCK_TOPOLOGY_SHA256"], TOPOLOGY_SHA256);
        let route = clock_route(&r);
        assert!(route.contains("GCLK0.X1Y1_ClkMUX00"), "{route}");
        if hse {
            assert!(route.contains("X14Y13_InputMUX01.GCLK0"), "{route}");
        }
    }
}

/// From test_uarch_typed_gclk0.py::test_one_owner_spans_multiple_tiles_with_exact_leaf_set
#[test]
fn one_owner_spans_multiple_tiles_with_exact_leaf_set() {
    let mut doc = one_ff("MCU_BUS_CLOCK");
    let m = &mut doc["modules"]["top"];
    m["cells"]["state_b"] = slice(2, 21, "X2Y1_SLICE2", true);
    m["netnames"]["q_b"] = json!({"hide_name": 0, "bits": [21], "attributes": {}});
    let r = run(&doc, Stages::full());
    r.assert_ok();
    r.assert_log("atomically bound 2 typed GCLK0 tree PIP(s)");
    let route = clock_route(&r);
    assert!(
        route.contains("GCLK0.X1Y1_ClkMUX00") && route.contains("GCLK0.X2Y1_ClkMUX02"),
        "{route}"
    );
}

/// From test_uarch_typed_gclk0.py::test_inactive_slice_clock_is_canonicalized_before_tree_closure
#[test]
fn inactive_slice_clock_is_canonicalized_before_tree_closure() {
    let mut doc = one_ff("MCU_BUS_CLOCK");
    let m = &mut doc["modules"]["top"];
    m["cells"]["inactive_logic"] = slice(2, 21, "X1Y1_SLICE2", false);
    m["netnames"]["f"] = json!({"hide_name": 0, "bits": [21], "attributes": {}});
    let r = run(&doc, Stages::pack_only());
    r.assert_ok();
    r.assert_log("canonicalized 1 inactive slice clock connection(s)");
    assert_eq!(r.cell("inactive_logic")["connections"]["CLK"], json!([]));
}

/// From test_uarch_typed_gclk0.py::test_single_connected_bram_port_uses_the_exact_three_hop_tree
#[test]
fn single_connected_bram_port_uses_the_exact_three_hop_tree() {
    let doc = netlist(
        json!({"clock_source": source("MCU_BUS_CLOCK", 2, false, None), "memory": bram(2, "bound")}),
        &[("clock", 2)],
    );
    let r = run(&doc, Stages::full());
    r.assert_ok();
    r.assert_log("atomically bound 3 typed GCLK0 tree PIP(s)");
    let route = clock_route(&r);
    for token in [
        "GCLK0.X13Y0_BufMUX05",
        "X13Y0_BufMUX05.X13Y4_SeamMUX01",
        "X13Y4_SeamMUX01.X13Y4_TileClkMUX01",
    ] {
        assert!(route.contains(token), "{token} in {route}");
    }
}

/// From test_uarch_typed_gclk0.py::test_declared_bram_clock_port_cannot_be_missing_or_unbound
#[test]
fn declared_bram_clock_port_cannot_be_missing_or_unbound() {
    for (mode, text) in [
        ("missing", "no declared clock port"),
        ("unbound", "declared clock ports have no bound clock"),
    ] {
        let doc = netlist(
            json!({"clock_source": source("MCU_BUS_CLOCK", 2, false, None), "memory": bram(2, mode)}),
            &[("clock", 2)],
        );
        refused(&run(&doc, Stages::pack_only()), text);
    }
}

/// From test_uarch_typed_gclk0.py::test_unsupported_or_multiple_sources_fail_closed
#[test]
fn unsupported_or_multiple_clock_sources_fail_closed() {
    refused(
        &run(&one_ff("MCU_SYS_CLOCK"), Stages::pack_only()),
        "rejects unsupported source class MCU_SYS",
    );
    let doc = netlist(
        json!({
            "bus_source": source("MCU_BUS_CLOCK", 2, false, None),
            "hse_source": source("GENERIC_IOB", 3, true, None),
            "state_a": slice(2, 20, "X1Y1_SLICE0", true),
            "state_b": slice(3, 21, "X2Y1_SLICE0", true),
        }),
        &[("clock_a", 2), ("clock_b", 3), ("q_a", 20), ("q_b", 21)],
    );
    refused(
        &run(&doc, Stages::pack_only()),
        "rejects multiple whole-device clocks",
    );
}

/// From test_uarch_typed_gclk0.py::test_internal_fabric_and_wrong_package_clock_sources_fail_closed
#[test]
fn internal_fabric_and_wrong_package_clock_sources_fail_closed() {
    let mut internal = one_ff("MCU_BUS_CLOCK");
    let m = &mut internal["modules"]["top"];
    m["cells"]["clock_source"] = slice(30, 2, "X1Y1_SLICE1", false);
    m["netnames"]["source_input"] = json!({"hide_name": 0, "bits": [30], "attributes": {}});
    refused(&run(&internal, Stages::pack_only()), "unclassified source");
    let mut wrong = one_ff("GENERIC_IOB");
    wrong["modules"]["top"]["cells"]["clock_source"] =
        source("GENERIC_IOB", 2, false, Some("X14Y13_IO0"));
    refused(&run(&wrong, Stages::pack_only()), "wrong BEL/port/root");
}

fn complete_hse_route() -> Value {
    let r = run(&one_ff("GENERIC_IOB"), Stages::full());
    r.assert_ok();
    r.written.unwrap()
}

fn reimport(doc: &Value) -> Run {
    run(doc, Stages::full().no_pack().no_place())
}

/// From test_uarch_typed_gclk0.py::test_complete_no_pack_no_place_reimport_passes
#[test]
fn complete_clock_tree_reimport_passes() {
    let r = reimport(&complete_hse_route());
    r.assert_ok();
    assert!(r.written.is_some());
}

/// From test_uarch_typed_gclk0.py::test_no_route_still_serializes_the_exact_locked_clock_tree
#[test]
fn no_route_still_serializes_the_exact_locked_clock_tree() {
    let r = run(&one_ff("MCU_BUS_CLOCK"), Stages::no_route());
    r.assert_ok();
    assert!(clock_route(&r).contains("GCLK0.X1Y1_ClkMUX00"));
    assert_eq!(
        r.module()["attributes"]["AGRV2K_CLOCK_SOURCE_PROFILE"],
        "MCU_BUS_DEFAULT_V1"
    );
}

/// From test_uarch_typed_gclk0.py::test_partial_or_extra_imported_tree_fails_closed
#[test]
fn partial_or_extra_imported_clock_tree_fails_closed() {
    let routed = complete_hse_route();
    for (route, text) in [
        (
            "X14Y13_InputMUX01;;1;GCLK0;X14Y13_InputMUX01.GCLK0;5",
            "partial imported tree",
        ),
        (
            "X14Y13_InputMUX01;;1;X1Y1_ClkMUX00;GCLK0.X1Y1_ClkMUX00;5;X1Y1_ClkMUX01;GCLK0.X1Y1_ClkMUX01;5;GCLK0;X14Y13_InputMUX01.GCLK0;5",
            "rejects extra/foreign/wrong-class PIP",
        ),
        (
            "X14Y13_InputMUX04;;1;X1Y1_ClkMUX00;GCLK0.X1Y1_ClkMUX00;5;GCLK0;X14Y13_InputMUX04.GCLK0;5",
            "rejects extra/foreign/wrong-class PIP",
        ),
        (
            "X14Y13_InputMUX01;;1;X1Y1_ClkMUX00;GCLK0.X1Y1_ClkMUX00;5;X13Y0_BufMUX05;GCLK0.X13Y0_BufMUX05;5;GCLK0;X14Y13_InputMUX01.GCLK0;5",
            "rejects extra/foreign/wrong-class PIP",
        ),
    ] {
        let mut changed = routed.clone();
        changed["modules"]["top"]["netnames"]["clock"]["attributes"]["ROUTING"] = json!(route);
        refused(&reimport(&changed), text);
    }
}

/// From test_uarch_typed_gclk0.py::test_foreign_net_cannot_prebind_a_protected_clock_leaf
#[test]
fn foreign_net_cannot_prebind_a_protected_clock_leaf() {
    let mut routed = complete_hse_route();
    let m = &mut routed["modules"]["top"];
    m["cells"]["foreign_source"] = source("MCU_BUS_CLOCK", 99, false, Some("X10Y5_MCU_BUS_CLOCK"));
    m["cells"]["foreign_sink"] = slice(99, 98, "X2Y1_SLICE2", false);
    m["netnames"]["foreign_claim"] = json!({"hide_name": 0, "bits": [99],
        "attributes": {"ROUTING": "GCLK0;;5;X2Y1_ClkMUX02;GCLK0.X2Y1_ClkMUX02;5"}});
    m["netnames"]["foreign_sink_output"] = json!({"hide_name": 0, "bits": [98], "attributes": {}});
    let r = reimport(&routed);
    assert!(!r.ok, "foreign prebind accepted");
    assert!(
        r.has("clock audit rejects extra/foreign/wrong-class PIP")
            || r.has("not bound to wire 'GCLK0' in wires map")
            || r.has("would rebind wire GCLK0 still owned by 'foreign_claim'"),
        "{}",
        r.tail()
    );
    assert!(r.written.is_none());
}

/// From test_uarch_typed_gclk0.py::test_generated_devdb_and_cache_bindings_are_exact_and_mutation_closed
#[test]
fn generated_clock_bindings_are_exact_and_mutation_closed() {
    let base = devdb("strict");
    let meta = std::fs::read_to_string(base.join("dev_clock_meta.csv")).unwrap();
    for row in [
        "entry_count,46",
        "slice_leaf_count,2112",
        "bram_root_count,1",
        "bram_branch_count,2",
        &format!("topology_sha256,{TOPOLOGY_SHA256}"),
        &format!("source_catalog_sha256,{SOURCE_CATALOG_SHA256}"),
    ] {
        assert!(meta.lines().any(|l| l == row), "{row}");
    }
    let mutations: [(&str, String, String); 5] = [
        (
            "dev_clock_sources.csv",
            "MCU_BUS_DEFAULT_V1".into(),
            "MCU_BUS_DRIFT_V1".into(),
        ),
        ("dev_clock_meta.csv", TOPOLOGY_SHA256.into(), "0".repeat(64)),
        (
            "dev_meta.csv",
            format!("clock_topology_sha256,{TOPOLOGY_SHA256}"),
            format!("clock_topology_sha256,{}", "0".repeat(64)),
        ),
        (
            "dev_wires.csv",
            "GCLK0,GCLK0_SPINE,0,0".into(),
            "GCLK0,GLOBAL_CLK,0,0".into(),
        ),
        ("dev_pips.csv", "GCLK0_SLICE_LEAF".into(), "ROUTE".into()),
    ];
    for (file, old, new) in mutations {
        let content = std::fs::read_to_string(base.join(file)).unwrap();
        assert!(content.contains(&old), "{file}: {old}");
        let v = DevdbVariant::new(&base, "clock", &[(file, &content.replacen(&old, &new, 1))]);
        let s = v.0.to_string_lossy().into_owned();
        let result = weird_agrv2k::agrv2k::Arch::new([("chipdb", s.as_str())], env(&[]))
            .and_then(|mut a| a.init());
        assert!(result.is_err(), "{file} mutation accepted");
    }
}

fn pin_settings() -> [(&'static str, &'static str); 4] {
    [
        ("AGRV2K_DEVICE", "AGRV2KQ32"),
        ("AGRV2K_PIN_CLOCK0", "1"),
        ("AGRV2K_CLK_SEAM", "0"),
        ("AGRV2K_PIN_CLOCK_HZ", "500000"),
    ]
}
fn pin_database() -> std::path::PathBuf {
    support::devdb_with(
        "q32-pin0-corridor-v3",
        &[
            "AGRV2K_DEVICE=AGRV2KQ32",
            "AGRV2K_PIN_CLOCK0=1",
            "AGRV2K_CLK_SEAM=0",
            "AGRV2K_PIN_CLOCK_HZ=500000",
        ],
    )
}
fn pin_document() -> Value {
    let mut doc = one_ff("AG32_PIN_CLKBUF0");
    let cells = &mut doc["modules"]["top"]["cells"];
    cells["state"]["attributes"]["NEXTPNR_BEL"] = json!("X19Y12_SLICE0");
    cells["clock_source"]["port_directions"]["I"] = json!("input");
    cells["clock_source"]["connections"]["I"] = json!([7]);
    cells["pad"] = source("GENERIC_IOB", 7, false, Some("X0Y1_IPAD0"));
    doc["modules"]["top"]["netnames"]["pin_input"] =
        json!({"hide_name": 0, "bits": [7], "attributes": {}});
    doc
}
#[test]
fn pin_clock_exact_corridor_and_refusals() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let database = pin_database();
    let doc = pin_document();
    let r = pnr(&database, &doc, env(&pin_settings()), &Stages::full());
    r.assert_ok();
    let options = weird_agrv2k::Options::from_vars(pin_settings());
    let written = r.written.as_ref().unwrap();
    validate_routed_clock(written, &chipdb(), &options, None, true).unwrap();
    // An omitted blackbox input may be exported as x. Actual constant or
    // signal connections must require the explicit enable profile as well.
    for value in [json!(["0"]), json!(["1"]), json!([999999]), json!("0")] {
        let mut bad = written.clone();
        bad["modules"]["top"]["cells"]["clock_source"]["connections"]["ENA"] = value;
        assert!(validate_routed_clock(&bad, &chipdb(), &options, None, true).is_err());
    }
    let mut unconnected = written.clone();
    unconnected["modules"]["top"]["cells"]["clock_source"]["connections"]["ENA"] = json!(["x"]);
    validate_routed_clock(&unconnected, &chipdb(), &options, None, true).unwrap();
    let route = written["modules"]["top"]["netnames"]["pin_input"]["attributes"]["ROUTING"]
        .as_str()
        .unwrap();
    assert_eq!(route.split(';').count(), 30);
    for (src, dst) in weird_agrv2k::clockbram::pin_entry::edges() {
        assert!(route.contains(&format!("{src}.{dst}")));
    }
    let mut bad = doc.clone();
    bad["modules"]["top"]["cells"]["pad"]["attributes"]["NEXTPNR_BEL"] = json!("X18Y13_OPAD3");
    refused(
        &pnr(&database, &bad, env(&pin_settings()), &Stages::pack_only()),
        "conflicting pad placement",
    );
    let mut bad = doc.clone();
    bad["modules"]["top"]["cells"]["state"]["connections"]["I"] = json!([7, "x", "x", "x"]);
    refused(
        &pnr(&database, &bad, env(&pin_settings()), &Stages::pack_only()),
        "exclusively feed its buffer",
    );
    let mut bad = doc.clone();
    bad["modules"]["top"]["cells"]["clock_source"]["connections"]
        .as_object_mut()
        .unwrap()
        .remove("I");
    refused(
        &pnr(&database, &bad, env(&pin_settings()), &Stages::pack_only()),
        "requires input I",
    );
    for mutation in 0..5 {
        let mut bad = written.clone();
        match mutation {
            0 => {
                bad["modules"]["top"]["netnames"]["pin_input"]["attributes"]["ROUTING"] =
                    json!(route.replacen(
                        "X21Y4_OMUX15.X22Y4_IOMUX00",
                        "X21Y4_OMUX05.X22Y4_IOMUX00",
                        1
                    ))
            }
            1 => {
                bad["modules"]["top"]["netnames"]["foreign"] =
                    json!({"bits":[99], "attributes":{"ROUTING":route}})
            }
            2 => {
                bad["modules"]["top"]["netnames"]["foreign"] =
                    json!({"bits":["x"], "attributes":{"ROUTING":route}})
            }
            3 => {
                bad["modules"]["top"]["cells"]["processor"] =
                    json!({"type":"MCU_DIN", "connections":{}, "port_directions":{}})
            }
            _ => {
                bad["modules"]["top"]["cells"]["pad"]["attributes"]["NEXTPNR_BEL"] =
                    json!("X18Y13_OPAD3")
            }
        }
        assert!(
            validate_routed_clock(&bad, &chipdb(), &options, None, true).is_err(),
            "mutation {mutation} accepted"
        );
    }
    for (key, value) in [
        ("AGRV2K_PIN_CLOCK_HZ", "6000001"),
        ("AGRV2K_PIN_CLOCK_HZ", "0"),
        ("AGRV2K_CLK_SEAM", "5"),
        ("AGRV2K_PIN_BUFFER", "1"), // valid buffer, wrong saved route
        ("AGRV2K_PIN_BUFFER", "5"),
        ("AGRV2K_CORE_DIVIDER", "1"),
    ] {
        let mut bad = options.clone();
        bad.set(key, value);
        assert!(
            validate_routed_clock(written, &chipdb(), &bad, None, true).is_err(),
            "option {key}={value} accepted"
        );
    }
}

#[test]
fn registered_pin5_enable_has_separate_exclusive_ownership() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let database = support::devdb_with(
        "q32-pin0-enable5-v2",
        &[
            "AGRV2K_DEVICE=AGRV2KQ32",
            "AGRV2K_PIN_CLOCK0=1",
            "AGRV2K_PIN_ENABLE5=1",
            "AGRV2K_CLK_SEAM=0",
            "AGRV2K_PIN_CLOCK_HZ=500000",
        ],
    );
    let mut settings = pin_settings().to_vec();
    settings.push(("AGRV2K_PIN_ENABLE5", "1"));
    let mut doc = pin_document();
    let cells = &mut doc["modules"]["top"]["cells"];
    cells["clock_source"]["port_directions"]["ENA"] = json!("input");
    cells["clock_source"]["connections"]["ENA"] = json!([8]);
    cells["enable_pad"] = source("GENERIC_IOB", 8, false, Some("X22Y3_IPAD1"));
    doc["modules"]["top"]["netnames"]["enable_input"] =
        json!({"hide_name":0,"bits":[8],"attributes":{}});
    let r = pnr(&database, &doc, env(&settings), &Stages::full());
    r.assert_ok();
    let written = r.written.as_ref().unwrap();
    let options = weird_agrv2k::Options::from_vars(settings.clone());
    validate_routed_clock(written, &chipdb(), &options, None, true).unwrap();
    let route = written["modules"]["top"]["netnames"]["enable_input"]["attributes"]["ROUTING"]
        .as_str()
        .unwrap();
    for (src, dst) in weird_agrv2k::clockbram::enable_entry::edges() {
        assert!(route.contains(&format!("{src}.{dst}")));
    }
    let enable_bit = &written["modules"]["top"]["cells"]["clock_source"]["connections"]["ENA"][0];
    let clock_bit = &written["modules"]["top"]["cells"]["clock_source"]["connections"]["I"][0];
    for mutation in 0..6 {
        let mut bad = written.clone();
        match mutation {
            0 => {
                bad["modules"]["top"]["netnames"]["enable_input"]["attributes"]["ROUTING"] =
                    json!(route.replacen(
                        "X21Y4_OMUX14.X22Y4_IOMUX01",
                        "X21Y4_OMUX15.X22Y4_IOMUX01",
                        1
                    ))
            }
            1 => {
                bad["modules"]["top"]["cells"]["enable_pad"]["attributes"]["NEXTPNR_BEL"] =
                    json!("X0Y1_IPAD0")
            }
            2 => {
                bad["modules"]["top"]["cells"]["state"]["connections"]["I"] =
                    json!([enable_bit, "x", "x", "x"])
            }
            3 => {
                bad["modules"]["top"]["cells"]["clock_source"]["connections"]["ENA"] =
                    json!([clock_bit])
            }
            4 => {
                bad["modules"]["top"]["netnames"]["foreign"] =
                    json!({"bits":[99],"attributes":{"ROUTING":route}})
            }
            _ => {
                bad["modules"]["top"]["cells"]["clock_source"]["connections"]
                    .as_object_mut()
                    .unwrap()
                    .remove("ENA");
            }
        }
        assert!(
            validate_routed_clock(&bad, &chipdb(), &options, None, true).is_err(),
            "enable mutation {mutation} accepted"
        );
    }
    let ungated = weird_agrv2k::Options::from_vars(pin_settings());
    assert!(validate_routed_clock(written, &chipdb(), &ungated, None, true).is_err());
    // Imports before placement must refuse data fanout from the enable pad.
    doc["modules"]["top"]["cells"]["state"]["connections"]["I"] = json!([8, "x", "x", "x"]);
    refused(
        &pnr(&database, &doc, env(&settings), &Stages::pack_only()),
        "exclusively feed its buffer",
    );
}

#[test]
fn pin_clock_routes_both_logic_regions_and_rejects_foreign_leaves() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let mut doc = pin_document();
    let top = &mut doc["modules"]["top"];
    top["cells"]["west"] = slice(2, 21, "X1Y1_SLICE15", true);
    top["netnames"]["west_q"] = json!({"bits":[21],"attributes":{},"hide_name":0});
    let mut settings = pin_settings();
    settings[3].1 = "6000000";
    let r = pnr(&pin_database(), &doc, env(&settings), &Stages::full());
    r.assert_ok();
    let written = r.written.as_ref().unwrap();
    let options = weird_agrv2k::Options::from_vars(settings);
    let validate = |m: &Value| validate_routed_clock(m, &chipdb(), &options, None, true);
    let valid = validate(written).unwrap();
    assert_eq!(
        valid.clocked_tiles,
        [(1, 1), (19, 12)].into_iter().collect()
    );
    let route = clock_route(&r);
    assert!(route.contains("GCLK0.X1Y1_ClkMUX15"));
    for (tile, slot) in [("X13Y1", 15), ("X1Y5", 15), ("X20Y13", 15), ("X1Y1", 16)] {
        // Mutate both placement and routing. They agree with one another
        // but have no physical FF clock tap at this location.
        let mut bad = written.clone();
        let top = &mut bad["modules"]["top"];
        let bel = format!("{tile}_SLICE{slot}");
        let attrs = &mut top["cells"]["west"]["attributes"];
        attrs["NEXTPNR_BEL"] = json!(bel);
        if attrs.get("BEL").is_some() {
            attrs["BEL"] = json!(bel);
        }
        top["netnames"]["clock"]["attributes"]["ROUTING"] =
            json!(route.replace("X1Y1_ClkMUX15", &format!("{tile}_ClkMUX{slot:02}")));
        assert!(validate(&bad).is_err(), "{bel}");
    }
    let mut bad = written.clone();
    bad["modules"]["top"]["cells"]["ram"] = bram(2, "connected");
    assert!(validate(&bad).is_err());
}

#[cfg(unix)]
#[test]
fn pin_clock_sdp18_rejects_unqualified_ports_and_aliases() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fabric/pin-sdp18/routed.json.gz");
    let data = std::process::Command::new("gzip")
        .arg("-dc")
        .arg(fixture)
        .output()
        .unwrap();
    assert!(data.status.success());
    let doc: Value = serde_json::from_slice(&data.stdout).unwrap();
    let mut settings = pin_settings();
    settings[3].1 = "6000000";
    let options = weird_agrv2k::Options::from_vars(settings);
    let validate = |m: &Value| validate_routed_clock(m, &chipdb(), &options, None, true);
    assert_eq!(validate(&doc).unwrap().bram_edges.len(), 3);
    let path = "/modules/top/cells/core_probe.words.0.0";
    let ram = doc.pointer(path).unwrap();
    let clock = ram["connections"]["Clk0"][0].clone();
    let mask = ram["connections"]["ByteEnB"][0].clone();
    for (section, key, value) in [
        ("connections", "Clk1", json!([])),
        ("connections", "Clk1", json!([9999999])),
        ("connections", "WeA", json!([clock])),
        ("connections", "ReB", json!([clock])),
        ("connections", "DataOutB", json!([clock])),
        ("connections", "ByteEnB", json!([mask, clock])),
        ("connections", "ByteEnA", json!([mask, mask])),
        ("connections", "AsyncReset0", json!([clock])),
        ("parameters", "CLKMODE", json!("01")),
        ("parameters", "PORTB_WIDTH", json!("00001")),
        ("parameters", "INIT_VAL", json!("1")),
        ("attributes", "agrv2k_common_clock_x18", json!("0")),
        ("attributes", "agrv2k_clock_domain", json!("core")),
        ("attributes", "NEXTPNR_BEL", json!("X13Y3_BRAM")),
    ] {
        let mut bad = doc.clone();
        bad.pointer_mut(path).unwrap()[section][key] = value;
        assert!(validate(&bad).is_err(), "admitted {section}.{key}");
    }
    let mut bad = doc.clone();
    bad["modules"]["top"]["ports"]["mask"] = json!({"direction":"input", "bits":[mask]});
    assert!(validate(&bad).is_err());
}

#[cfg(unix)]
#[test]
fn split18_rechecks_registers_and_memory_domains_after_routing() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fabric/pin-split18/routed.json.gz");
    let data = std::process::Command::new("gzip")
        .arg("-dc")
        .arg(fixture)
        .output()
        .unwrap();
    assert!(data.status.success());
    let doc: Value = serde_json::from_slice(&data.stdout).unwrap();
    let mut settings = pin_settings();
    settings[3].1 = "6000000";
    let options = weird_agrv2k::Options::from_vars(settings);
    let validate = |m: &Value| validate_routed_clock(m, &chipdb(), &options, None, true);
    assert_eq!(validate(&doc).unwrap().bram_edges.len(), 3);
    let cells = doc["modules"]["top"]["cells"].as_object().unwrap();
    let ram = cells
        .iter()
        .find(|(_, c)| c["type"] == "ALTA_BRAM9K")
        .unwrap()
        .0;
    let sys = cells
        .iter()
        .find(|(_, c)| c["attributes"]["agrv2k_clock_domain"] == "core")
        .unwrap()
        .0;
    let pin = cells
        .iter()
        .find(|(_, c)| {
            c["type"] == "GENERIC_SLICE"
                && c["attributes"]["agrv2k_clock_domain"].is_null()
                && c["connections"]["Q"][0].is_number()
        })
        .unwrap()
        .0;
    for (cell, section, key, value) in [
        (ram, "attributes", "agrv2k_system_ram_input", json!("0")),
        (ram, "attributes", "agrv2k_system_ram_input", json!("2")),
        (ram, "attributes", "agrv2k_split_clock_x18", json!("0")),
        (ram, "attributes", "agrv2k_common_clock_x18", json!("1")),
        (
            ram,
            "attributes",
            "agrv2k_split_registers",
            json!("pin=44,system=0"),
        ),
        (sys, "attributes", "agrv2k_clock_domain", json!("pin")),
        (pin, "attributes", "agrv2k_clock_domain", json!("core")),
        (
            sys,
            "attributes",
            "NEXTPNR_BEL",
            cells[pin]["attributes"]["NEXTPNR_BEL"].clone(),
        ),
        (
            ram,
            "connections",
            "WeB",
            cells[pin]["connections"]["Q"].clone(),
        ),
        (
            ram,
            "connections",
            "AddressA",
            cells[ram]["connections"]["AddressB"].clone(),
        ),
        (
            ram,
            "connections",
            "DataInB",
            cells[ram]["connections"]["DataOutA"].clone(),
        ),
        (
            sys,
            "connections",
            "I",
            json!([cells[pin]["connections"]["Q"][0], 0, 0, 0]),
        ),
    ] {
        let mut bad = doc.clone();
        bad["modules"]["top"]["cells"][cell][section][key] = value;
        assert!(validate(&bad).is_err(), "admitted {cell}.{key}");
    }
    let mut bad = doc.clone();
    bad["modules"]["top"]["cells"][sys]["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("agrv2k_clock_domain");
    assert!(validate(&bad).is_err());
}

#[cfg(unix)]
#[test]
fn pin5_clock_owns_its_path_and_cannot_be_reinterpreted_as_a_gate() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let mut settings = pin_settings().to_vec();
    settings[3].1 = "6000000";
    settings.push(("AGRV2K_PIN_CLOCK1", "1"));
    let opts = weird_agrv2k::Options::from_vars(settings.clone());
    let validate = |m: &Value| validate_routed_clock(m, &chipdb(), &opts, None, true);
    for fixture in ["dual-pin-write", "dual-pin-registers"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/fabric")
            .join(fixture)
            .join("routed.json.gz");
        let data = std::process::Command::new("gzip")
            .arg("-dc")
            .arg(path)
            .output()
            .unwrap();
        assert!(data.status.success());
        let doc: Value = serde_json::from_slice(&data.stdout).unwrap();
        validate(&doc).unwrap();
        for (clock, gate) in [("0", "0"), ("0", "1"), ("1", "1"), ("2", "0")] {
            let mut bad = settings.clone();
            bad[4].1 = clock;
            bad.push(("AGRV2K_PIN_ENABLE5", gate));
            let options = weird_agrv2k::Options::from_vars(bad);
            assert!(validate_routed_clock(&doc, &chipdb(), &options, None, true).is_err());
        }
        let mut bad = doc.clone();
        let route =
            &mut bad["modules"]["top"]["netnames"]["core_probe.slow_pin"]["attributes"]["ROUTING"];
        *route = json!(
            route
                .as_str()
                .unwrap()
                .replace("RMUX88", "RMUX89")
                .replace("IOMUX02", "IOMUX01")
        );
        assert!(validate(&bad).is_err());
        let ports = &doc["modules"]["top"]["cells"]["clock_buffer"]["connections"];
        for (port, value) in [
            ("SECOND", ports["I"].clone()),
            ("SECOND", json!([])),
            ("ENA", ports["SECOND"].clone()),
        ] {
            let mut bad = doc.clone();
            bad["modules"]["top"]["cells"]["clock_buffer"]["connections"][port] = value;
            assert!(validate(&bad).is_err(), "{port}");
        }
        let mut bad = doc.clone();
        let owner = if fixture == "dual-pin-write" {
            "core_probe.words.0.0"
        } else {
            "clock_buffer"
        };
        bad["modules"]["top"]["cells"][owner]["attributes"]
            .as_object_mut()
            .unwrap()
            .remove("agrv2k_split_registers");
        assert!(validate(&bad).is_err());
        let mut bad = doc.clone();
        bad["modules"]["top"]["cells"][owner]["attributes"]["agrv2k_system_ram_input"] = json!("1");
        assert!(validate(&bad).is_err());
    }
}

#[cfg(unix)]
#[test]
fn external_ram_clock_branch_must_match_the_occupied_site() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fabric/dual-site-y2-write/routed.json.gz");
    let data = std::process::Command::new("gzip")
        .arg("-dc")
        .arg(path)
        .output()
        .unwrap();
    assert!(data.status.success());
    let doc: Value = serde_json::from_slice(&data.stdout).unwrap();
    let mut settings = pin_settings().to_vec();
    settings[3].1 = "6000000";
    settings.push(("AGRV2K_PIN_CLOCK1", "1"));
    let validate = |m: &Value, opts: Vec<(&str, &str)>| {
        validate_routed_clock(
            m,
            &chipdb(),
            &weird_agrv2k::Options::from_vars(opts),
            None,
            true,
        )
    };
    assert!(validate(&doc, settings.clone()).is_err());
    settings.push(("AGRV2K_PIN_RAM_SITES", "1"));
    assert_eq!(
        validate(&doc, settings.clone()).unwrap().bram_edges.len(),
        3
    );
    for bel in [
        "X13Y1_BRAM",
        "X13Y3_BRAM",
        "X13Y4_BRAM",
        "X13Y02_BRAM",
        "X13Y5_BRAM",
    ] {
        let mut bad = doc.clone();
        bad["modules"]["top"]["cells"]["core_probe.words.0.0"]["attributes"]["NEXTPNR_BEL"] =
            json!(bel);
        assert!(validate(&bad, settings.clone()).is_err(), "{bel}");
    }
    let text = serde_json::to_string(&doc).unwrap();
    for wire in ["SeamMUX01", "TileClkMUX01"] {
        let changed = text.replace(&format!("X13Y2_{wire}"), &format!("X13Y4_{wire}"));
        assert_ne!(text, changed);
        assert!(validate(&serde_json::from_str(&changed).unwrap(), settings.clone()).is_err());
    }
    settings.push(("AGRV2K_BRAM_MULTISITE", "1"));
    assert!(validate(&doc, settings).is_err());
}

#[cfg(unix)]
fn routed_banks(profile: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fabric")
        .join(profile)
        .join("routed.json.gz");
    let data = std::process::Command::new("gzip")
        .arg("-dc")
        .arg(path)
        .output()
        .unwrap();
    assert!(data.status.success());
    serde_json::from_slice(&data.stdout).unwrap()
}

#[cfg(unix)]
#[test]
fn shared_pin_clock_checks_every_array_and_rejects_cross_array_aliases() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let doc = routed_banks("bank-1234");
    let mut settings = pin_settings().to_vec();
    settings[3].1 = "6000000";
    settings.push(("AGRV2K_PIN_RAM_SITES", "1"));
    let options = weird_agrv2k::Options::from_vars(settings);
    let validate = |m: &Value| validate_routed_clock(m, &chipdb(), &options, None, true);
    // One root and two edges for each occupied site.
    assert_eq!(validate(&doc).unwrap().bram_edges.len(), 9);
    let cells = &doc["modules"]["top"]["cells"];
    for i in 0..4 {
        let name = format!("core_probe.words{i}.0.0");
        let other = &cells[format!("core_probe.words{}.0.0", (i + 1) % 4)];
        for (group, field, value) in [
            (
                "attributes",
                "NEXTPNR_BEL",
                other["attributes"]["NEXTPNR_BEL"].clone(),
            ),
            ("parameters", "PORTB_WIDTH", json!("1")),
            (
                "connections",
                "ByteEnB",
                other["connections"]["ByteEnA"].clone(),
            ),
            ("connections", "Clk1", other["connections"]["WeB"].clone()),
            ("connections", "DataInB", json!([])),
        ] {
            let mut bad = doc.clone();
            bad["modules"]["top"]["cells"][&name][group][field] = value;
            assert!(validate(&bad).is_err(), "{name}: {field}");
        }
        let mut bad = doc.clone();
        let attrs = &mut bad["modules"]["top"]["cells"][&name]["attributes"];
        attrs
            .as_object_mut()
            .unwrap()
            .remove("agrv2k_common_clock_x18");
        attrs["agrv2k_split_clock_x18"] = json!("1");
        assert!(validate(&bad).is_err(), "{name}: split clocks");
    }
}

#[cfg(unix)]
#[test]
fn split_banks_must_agree_on_clock_source_order_and_register_counts() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let doc = routed_banks("split-bank-good");
    let mut settings = pin_settings().to_vec();
    settings[3].1 = "6000000";
    settings.extend([("AGRV2K_PIN_CLOCK1", "1"), ("AGRV2K_PIN_RAM_SITES", "1")]);
    let options = weird_agrv2k::Options::from_vars(settings);
    let validate = |m: &Value| validate_routed_clock(m, &chipdb(), &options, None, true);
    assert_eq!(validate(&doc).unwrap().bram_edges.len(), 9);
    for i in 0..4 {
        let name = format!("core_probe.words{i}.0.0");
        for (key, value) in [
            ("agrv2k_pin5_ram_input", Some("0")),
            ("agrv2k_system_ram_input", Some("1")),
            ("agrv2k_split_registers", Some("pin=1,pin5=1")),
            ("agrv2k_split_clock_x18", None),
            ("agrv2k_pin5_ram_input", None),
            ("agrv2k_split_registers", None),
        ] {
            let mut bad = doc.clone();
            let attrs = bad["modules"]["top"]["cells"][&name]["attributes"]
                .as_object_mut()
                .unwrap();
            if let Some(value) = value {
                attrs.insert(key.into(), json!(value));
            } else {
                attrs.remove(key);
            }
            assert!(validate(&bad).is_err(), "{name}: {key}");
        }
    }
}

#[cfg(unix)]
#[test]
fn mixed_ram_clocks_bind_order_to_sites_and_check_each_crossing() {
    use weird_agrv2k::validate::clock_validate::validate_routed_clock;
    let doc = routed_banks("mixed-dual-1234");
    let mut settings = pin_settings().to_vec();
    settings[3].1 = "6000000";
    settings.extend([("AGRV2K_PIN_CLOCK1", "1"), ("AGRV2K_PIN_RAM_SITES", "1")]);
    let options = weird_agrv2k::Options::from_vars(settings);
    let validate = |m: &Value| validate_routed_clock(m, &chipdb(), &options, None, true);
    assert_eq!(validate(&doc).unwrap().bram_edges.len(), 9);
    let cells = &doc["modules"]["top"]["cells"];
    for i in 0..2 {
        let forward = format!("core_probe.forward{i}.0.0");
        let back = format!("core_probe.back{i}.0.0");
        for (a, b) in [(&forward, &back), (&back, &forward)] {
            for port in ["AddressA", "AddressB", "WeB", "DataInB"] {
                let mut bad = doc.clone();
                bad["modules"]["top"]["cells"][a]["connections"][port] =
                    cells[b]["connections"][port].clone();
                let err = validate(&bad).unwrap_err().to_string();
                assert!(
                    err.contains("asynchronous data crossing"),
                    "{a}.{port}: {err}"
                );
            }
            for key in ["agrv2k_pin5_ram_input", "NEXTPNR_BEL"] {
                // Swapping both fields of the pair keeps all sites occupied.
                let mut bad = doc.clone();
                let changed = &mut bad["modules"]["top"]["cells"];
                changed[a]["attributes"][key] = cells[b]["attributes"][key].clone();
                changed[b]["attributes"][key] = cells[a]["attributes"][key].clone();
                assert!(validate(&bad).is_err(), "{a}: {key}");
            }
        }
    }
}
