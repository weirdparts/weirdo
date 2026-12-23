//! Behaviour carried over from the reference engine's PCF tests: `cli._read_pcf` and the pre-P&R pad
//! checks (`test_cli.py`), `pcf_bind_json.py` binding (`test_bidirectional_iob.py`,
//! `test_large_flow_helpers.py`), the PCF-key alias relation
//! (`test_pcf_port_resolution.py`) and the L48 physical I/O tables those
//! bindings rely on.

use regex::Regex;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use weird_agrv2k::front::Report;
use weird_agrv2k::front::pcf::{
    Pcf, output_constraints, pcf_bind, qualified_pad_vendor_out, read_pcf,
    shared_pad_corridor_conflicts, typed_hard_output_pins, unconstrained_pads,
};
use weird_agrv2k::front::pyjson::{Row, read_csv};
use weird_agrv2k::front::qin::alias_map;

const CHIPDB: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/chipdb");

fn chipdb() -> &'static Path {
    Path::new(CHIPDB)
}

fn rows(name: &str) -> Vec<Row> {
    read_csv(&chipdb().join(name)).unwrap()
}

fn tuple(row: &Row, keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| row[*k].clone()).collect()
}

/// A fresh scratch directory, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "parity_front_build_pcf_{}_{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn append(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        let mut old = std::fs::read_to_string(&path).unwrap();
        old.push_str(text);
        std::fs::write(&path, old).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pcf_of(pairs: &[(&str, &str)]) -> Pcf {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[track_caller]
fn err_text<T: std::fmt::Debug>(result: anyhow::Result<T>) -> String {
    format!("{:#}", result.expect_err("expected an error"))
}

// ---------------------------------------------------------------------------
// cli._read_pcf
// ---------------------------------------------------------------------------

/// From test_cli.py::test_pcf_package_pins_are_canonical_decimal
#[test]
fn pcf_package_pins_are_canonical_decimal() {
    let dir = Scratch::new();
    for (text, port, pin) in [
        ("set_io led PIN_10\n", "led", "PIN_10"),
        ("set_io led 10\n", "led", "PIN_10"),
        ("set_io clock PIN_HSE\n", "clock", "PIN_HSE"),
    ] {
        let path = dir.write("pins.pcf", text);
        assert_eq!(read_pcf(&path).unwrap(), pcf_of(&[(port, pin)]), "{text}");
    }
}

/// From test_cli.py::test_pcf_rejects_non_decimal_or_noncanonical_package_pins
#[test]
fn pcf_rejects_non_decimal_or_noncanonical_package_pins() {
    let dir = Scratch::new();
    for spelling in ["0x10", "PIN_0x10", "PIN_A", "PIN_010"] {
        let path = dir.write("bad.pcf", &format!("set_io led {spelling}\n"));
        let text = err_text(read_pcf(&path));
        assert!(text.contains("decimal physical lead"), "{spelling}: {text}");
    }
}

/// From test_cli.py::test_pcf_refuses_one_package_pin_bound_to_two_ports
#[test]
fn pcf_refuses_one_package_pin_bound_to_two_ports() {
    let dir = Scratch::new();
    let path = dir.write(
        "contended.pcf",
        "set_io led PIN_17\nset_io reset PIN_15\nset_io dig[2] PIN_15\n",
    );
    let text = err_text(read_pcf(&path));
    assert!(
        text.contains("PIN_15 is assigned to both reset and dig[2]"),
        "{text}"
    );
}

// ---------------------------------------------------------------------------
// Vendor-output slice selection
// ---------------------------------------------------------------------------

const QUALIFIED: &str = "pad_output_qualified_L48.csv";
const APPROACHES: &str = "pad_output_approaches_L48.csv";

fn no_hard() -> BTreeSet<String> {
    BTreeSet::new()
}

/// From test_cli.py::test_qualified_pad_vendor_presentation_is_derived_from_the_pcf
#[test]
fn qualified_pad_vendor_presentation_is_derived_from_the_pcf() {
    let dir = Scratch::new();
    dir.write(
        QUALIFIED,
        "pin,vendor_out_slice\nPIN_16,\nPIN_14,\"14,9,15\"\n",
    );
    assert_eq!(
        qualified_pad_vendor_out(&pcf_of(&[("o", "PIN_16")]), &dir.0, &no_hard()).unwrap(),
        None
    );
    assert_eq!(
        qualified_pad_vendor_out(&pcf_of(&[("o", "PIN_14")]), &dir.0, &no_hard()).unwrap(),
        Some("14,9,15".to_string())
    );
}

/// From test_cli.py::test_multiple_qualified_vendor_presentations_fail_closed
#[test]
fn multiple_qualified_vendor_presentations_fail_closed() {
    let dir = Scratch::new();
    dir.write(
        QUALIFIED,
        "pin,vendor_out_slice\nPIN_14,\"14,9,15\"\nPIN_13,\"14,9,14\"\n",
    );
    let pcf = pcf_of(&[("a", "PIN_14"), ("b", "PIN_13")]);
    let text = err_text(qualified_pad_vendor_out(&pcf, &dir.0, &no_hard()));
    assert!(text.contains("multiple vendor-output slices"), "{text}");
}

fn typed_netlist(types: &[&str]) -> Value {
    let cells: serde_json::Map<String, Value> = types
        .iter()
        .map(|t| (t.to_string(), json!({"type": t})))
        .collect();
    json!({"modules": {"top": {"attributes": {"top": "1"}, "cells": cells}}})
}

/// From test_cli.py::test_complete_typed_spi_profile_bypasses_fabric_output_slices
#[test]
fn complete_typed_spi_profile_bypasses_fabric_output_slices() {
    let dir = Scratch::new();
    dir.write(
        QUALIFIED,
        "pin,vendor_out_slice\nPIN_12,\"14,9,4\"\nPIN_13,\"14,9,10\"\nPIN_14,\"14,9,15\"\n",
    );
    let design = typed_netlist(&[
        "MCU_SPI0_SCK_DATA",
        "MCU_SPI0_SCK_OE",
        "MCU_SPI0_CSN_DATA",
        "MCU_SPI0_CSN_OE",
        "MCU_SPI0_MOSI_DATA",
        "MCU_SPI0_MOSI_OE",
    ]);
    let outputs = pcf_of(&[("sck", "PIN_12"), ("csn", "PIN_13"), ("mosi", "PIN_14")]);
    let hard = typed_hard_output_pins(&design, &outputs).unwrap();
    let expected: BTreeSet<String> = ["PIN_12", "PIN_13", "PIN_14"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(hard, expected);
    assert_eq!(
        qualified_pad_vendor_out(&outputs, &dir.0, &hard).unwrap(),
        None
    );
}

/// From test_cli.py::test_partial_typed_spi_profile_keeps_fabric_output_slice_gate
#[test]
fn partial_typed_spi_profile_keeps_fabric_output_slice_gate() {
    let dir = Scratch::new();
    dir.write(QUALIFIED, "pin,vendor_out_slice\nPIN_12,\"14,9,4\"\n");
    let design = typed_netlist(&["MCU_SPI0_SCK_DATA"]);
    let outputs = pcf_of(&[("sck", "PIN_12")]);
    let hard = typed_hard_output_pins(&design, &outputs).unwrap();
    assert!(hard.is_empty());
    assert_eq!(
        qualified_pad_vendor_out(&outputs, &dir.0, &hard).unwrap(),
        Some("14,9,4".to_string())
    );
}

fn iob_netlist(cells: Value, ports: Value) -> Value {
    json!({"modules": {"top": {"attributes": {"top": "1"}, "ports": ports, "cells": cells}}})
}

/// From test_cli.py::test_vendor_output_selection_uses_synthesized_io_direction
#[test]
fn vendor_output_selection_uses_synthesized_io_direction() {
    let dir = Scratch::new();
    dir.write(
        QUALIFIED,
        "pin,vendor_out_slice\nPIN_12,\"14,9,4\"\nPIN_16,\n",
    );
    let design = iob_netlist(
        json!({
            "$iopadmap$top.pin_in": {"type": "GENERIC_IOB",
                "port_directions": {"PAD": "inout", "O": "output"}},
            "$iopadmap$top.pin_out": {"type": "GENERIC_IOB",
                "port_directions": {"PAD": "inout", "I": "input"}},
        }),
        json!({}),
    );
    let pcf = pcf_of(&[("pin_in", "PIN_12"), ("pin_out", "PIN_16")]);
    let outputs = output_constraints(&design, &pcf).unwrap();
    assert_eq!(outputs, pcf_of(&[("pin_out", "PIN_16")]));
    assert_eq!(
        qualified_pad_vendor_out(&outputs, &dir.0, &no_hard()).unwrap(),
        None
    );
}

/// From test_cli.py::test_vendor_output_selection_keeps_actual_pin12_output
#[test]
fn vendor_output_selection_keeps_actual_pin12_output() {
    let dir = Scratch::new();
    dir.write(QUALIFIED, "pin,vendor_out_slice\nPIN_12,\"14,9,4\"\n");
    let design = iob_netlist(
        json!({"$iopadmap$top.pin_out": {"type": "GENERIC_IOB",
            "port_directions": {"PAD": "inout", "I": "input"}}}),
        json!({}),
    );
    let outputs = output_constraints(&design, &pcf_of(&[("pin_out", "PIN_12")])).unwrap();
    assert_eq!(outputs, pcf_of(&[("pin_out", "PIN_12")]));
    assert_eq!(
        qualified_pad_vendor_out(&outputs, &dir.0, &no_hard()).unwrap(),
        Some("14,9,4".to_string())
    );
}

/// From test_cli.py::test_pcf_output_selection_accepts_output_only_enable
#[test]
fn pcf_output_selection_accepts_output_only_enable() {
    let design = iob_netlist(
        json!({"$iopadmap$top.pin_out": {"type": "GENERIC_IOB",
            "port_directions": {"PAD": "inout", "I": "input", "EN": "input"}}}),
        json!({}),
    );
    let pcf = pcf_of(&[("pin_out", "PIN_10")]);
    assert_eq!(output_constraints(&design, &pcf).unwrap(), pcf);
}

/// From test_cli.py::test_pcf_output_direction_resolves_vector_offset_by_pad_bit
#[test]
fn pcf_output_direction_resolves_vector_offset_by_pad_bit() {
    let design = iob_netlist(
        json!({"$iopadmap$top.gpio_1": {"type": "GENERIC_IOB",
            "port_directions": {"PAD": "inout", "I": "input"},
            "connections": {"PAD": [102]}}}),
        json!({"gpio": {"direction": "output", "offset": 4, "bits": [101, 102]}}),
    );
    let pcf = pcf_of(&[("gpio[5]", "PIN_12")]);
    assert_eq!(output_constraints(&design, &pcf).unwrap(), pcf);
}

/// From test_cli.py::test_pcf_output_direction_resolution_fails_closed_on_ambiguous_iob
#[test]
fn pcf_output_direction_resolution_fails_closed_on_ambiguous_iob() {
    let pcf = pcf_of(&[("pin", "PIN_12")]);
    for (cells, count) in [
        (json!({}), 0),
        (
            json!({
                "$iopadmap$top.pin": {"type": "GENERIC_IOB", "port_directions": {"I": "input"}},
                "$another.pin": {"type": "GENERIC_IOB", "port_directions": {"I": "input"}},
            }),
            2,
        ),
    ] {
        let design = iob_netlist(cells, json!({}));
        let text = err_text(output_constraints(&design, &pcf));
        assert!(
            text.contains(&format!("matched {count} synthesized GENERIC_IOB cells")),
            "{text}"
        );
    }
}

/// From test_cli.py::test_pcf_output_direction_resolution_fails_closed_on_malformed_bidir
#[test]
fn pcf_output_direction_resolution_fails_closed_on_malformed_bidir() {
    let design = iob_netlist(
        json!({"$iopadmap$top.pin": {"type": "GENERIC_IOB",
            "port_directions": {"I": "input", "O": "output"}}}),
        json!({}),
    );
    let text = err_text(output_constraints(&design, &pcf_of(&[("pin", "PIN_12")])));
    assert!(
        text.contains("malformed bidirectional I/O directions"),
        "{text}"
    );
}

// ---------------------------------------------------------------------------
// Shared pad corridors
// ---------------------------------------------------------------------------

const QUALIFIED_PADS: &str = "pad_x,pad_y,z,pin,feeder_rmux,src_res,src_x,src_y,approach_res,approach_x,approach_y,vendor_out_slice,pico_gp,evidence\n\
18,13,0,PIN_18,28,RMUX69,18,9,RMUX15,14,9,,8,e\n\
18,13,3,PIN_17,16,RMUX85,18,9,RMUX68,15,9,\"14,9,8\",7,e\n\
17,13,3,PIN_19,16,RMUX85,17,9,RMUX68,15,9,\"14,9,8\",9,e\n\
19,13,0,PIN_16,8,RMUX55,19,9,RMUX61,15,9,,6,e\n\
19,13,3,PIN_13,8,RMUX55,19,9,RMUX61,15,9,\"14,9,10\",3,e\n";

const PIN17_APPROACH: &str = "feed_res,feed_x,feed_y,approach_res,approach_x,approach_y,cfg,evidence\n\
RMUX85,18,9,RMUX68,17,9,\"CFG_RMUX14[2,8]\",pipwit-pad/pad_20260919_004105\n";

/// From test_cli.py::test_shared_pad_corridor_is_refused_before_place_and_route
#[test]
fn shared_pad_corridor_is_refused_before_place_and_route() {
    let dir = Scratch::new();
    dir.write(QUALIFIED, QUALIFIED_PADS);
    let messages = shared_pad_corridor_conflicts(
        &pcf_of(&[("led", "PIN_17"), ("red", "PIN_19"), ("yellow", "PIN_18")]),
        &dir.0,
        None,
    )
    .unwrap();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("PIN_17 (led) and PIN_19 (red)"));
    assert!(messages[0].contains("RMUX68@(15,9)"));
    assert!(messages[0].contains("(PIN_13, PIN_16)"));
    assert!(
        shared_pad_corridor_conflicts(&pcf_of(&[("a", "PIN_17"), ("b", "PIN_18")]), &dir.0, None)
            .unwrap()
            .is_empty()
    );
    // PIN_13 and PIN_16 share both the approach and the feed source: one message.
    assert_eq!(
        shared_pad_corridor_conflicts(&pcf_of(&[("a", "PIN_13"), ("b", "PIN_16")]), &dir.0, None)
            .unwrap()
            .len(),
        1
    );
    // A table without corridor columns constrains nothing.
    dir.write(QUALIFIED, "pin,vendor_out_slice\nPIN_17,\nPIN_19,\n");
    assert!(
        shared_pad_corridor_conflicts(
            &pcf_of(&[("led", "PIN_17"), ("red", "PIN_19")]),
            &dir.0,
            None
        )
        .unwrap()
        .is_empty()
    );
}

/// From test_cli.py::test_witnessed_extra_approaches_lift_the_shared_approach_conflict
#[test]
fn witnessed_extra_approaches_lift_the_shared_approach_conflict() {
    let dir = Scratch::new();
    dir.write(QUALIFIED, QUALIFIED_PADS);
    dir.write(APPROACHES, PIN17_APPROACH);
    assert!(
        shared_pad_corridor_conflicts(
            &pcf_of(&[("led", "PIN_17"), ("red", "PIN_19")]),
            &dir.0,
            None
        )
        .unwrap()
        .is_empty()
    );
    // PIN_13 and PIN_16 share the feed wire itself: still impossible.
    assert_eq!(
        shared_pad_corridor_conflicts(&pcf_of(&[("a", "PIN_13"), ("b", "PIN_16")]), &dir.0, None)
            .unwrap()
            .len(),
        1
    );
}

/// From test_cli.py::test_witnessed_extra_approaches_free_the_pad_from_its_vendor_output_slice
#[test]
fn witnessed_extra_approaches_free_the_pad_from_its_vendor_output_slice() {
    let dir = Scratch::new();
    dir.write(QUALIFIED, QUALIFIED_PADS);
    dir.append(
        QUALIFIED,
        "20,13,1,PIN_10,8,RMUX55,20,9,RMUX61,17,9,\"14,9,4\",4,e\n",
    );
    let both = pcf_of(&[("txd", "PIN_10"), ("led", "PIN_17")]);
    let text = err_text(qualified_pad_vendor_out(&both, &dir.0, &no_hard()));
    assert!(text.contains("multiple vendor-output slices"), "{text}");
    dir.write(APPROACHES, PIN17_APPROACH);
    assert_eq!(
        qualified_pad_vendor_out(&both, &dir.0, &no_hard()).unwrap(),
        Some("14,9,4".to_string())
    );
    assert_eq!(
        qualified_pad_vendor_out(&pcf_of(&[("led", "PIN_17")]), &dir.0, &no_hard()).unwrap(),
        None
    );
}

/// From test_cli.py::test_shared_pad_corridor_allows_one_net_on_two_pads
#[test]
fn shared_pad_corridor_allows_one_net_on_two_pads() {
    let dir = Scratch::new();
    dir.write(QUALIFIED, QUALIFIED_PADS);
    let design = json!({"modules": {"top": {
        "attributes": {"top": "1"}, "cells": {},
        "ports": {"led": {"direction": "output", "bits": [5]},
                  "red": {"direction": "output", "bits": [5]},
                  "other": {"direction": "output", "bits": [6]}}}}});
    assert!(
        shared_pad_corridor_conflicts(
            &pcf_of(&[("led", "PIN_17"), ("red", "PIN_19")]),
            &dir.0,
            Some(&design)
        )
        .unwrap()
        .is_empty()
    );
    assert_eq!(
        shared_pad_corridor_conflicts(
            &pcf_of(&[("led", "PIN_17"), ("other", "PIN_19")]),
            &dir.0,
            Some(&design)
        )
        .unwrap()
        .len(),
        1
    );
}

// ---------------------------------------------------------------------------
// Unconstrained pads
// ---------------------------------------------------------------------------

fn out_iob(pad: i64) -> Value {
    json!({"type": "GENERIC_IOB", "connections": {"PAD": [pad]},
           "port_directions": {"PAD": "inout", "I": "input"}})
}

/// From test_cli.py::test_unconstrained_output_pad_is_named
#[test]
fn unconstrained_output_pad_is_named() {
    let design = iob_netlist(
        json!({"$iopadmap$top.led": out_iob(2), "$iopadmap$top.txd": out_iob(3)}),
        json!({"led": {"direction": "output", "bits": [2]},
               "txd": {"direction": "output", "bits": [3]}}),
    );
    assert_eq!(
        unconstrained_pads(&design, &pcf_of(&[("led", "PIN_17")])).unwrap(),
        vec!["txd".to_string()]
    );
    assert!(
        unconstrained_pads(&design, &pcf_of(&[("led", "PIN_17"), ("txd", "PIN_10")]))
            .unwrap()
            .is_empty()
    );
}

/// From test_cli.py::test_unconstrained_input_pad_is_not_reported
#[test]
fn unconstrained_input_pad_is_not_reported() {
    let design = iob_netlist(
        json!({
            "$iopadmap$top.clock": {"type": "GENERIC_IOB", "connections": {"PAD": [2]},
                "port_directions": {"PAD": "inout", "O": "output"}},
            "$iopadmap$top.led": out_iob(3),
        }),
        json!({"clock": {"direction": "input", "bits": [2]},
               "led": {"direction": "output", "bits": [3]}}),
    );
    assert!(
        unconstrained_pads(&design, &pcf_of(&[("led", "PIN_17")]))
            .unwrap()
            .is_empty()
    );
}

/// From test_cli.py::test_unconstrained_pad_check_resolves_vector_bits
#[test]
fn unconstrained_pad_check_resolves_vector_bits() {
    let design = iob_netlist(
        json!({"$iopadmap$top.gpio_0": out_iob(4), "$iopadmap$top.gpio_1": out_iob(5)}),
        json!({"gpio": {"direction": "output", "bits": [4, 5], "offset": 4}}),
    );
    assert_eq!(
        unconstrained_pads(&design, &pcf_of(&[("gpio[5]", "PIN_12")])).unwrap(),
        vec!["gpio[4]".to_string()]
    );
    assert!(
        unconstrained_pads(
            &design,
            &pcf_of(&[("gpio[4]", "PIN_11"), ("gpio[5]", "PIN_12")])
        )
        .unwrap()
        .is_empty()
    );
}

// ---------------------------------------------------------------------------
// pcf_bind_json
// ---------------------------------------------------------------------------

const LINK: &str = "$iopadmap$top.link[0]";

/// `test_bidirectional_iob._netlist`: one bidirectional IOB whose read wire
/// feeds a sink.
fn bidir_netlist() -> Value {
    json!({"modules": {"top": {
        "attributes": {"top": 1}, "ports": {"link": {"direction": "inout", "bits": [10]}},
        "cells": {
            LINK: {
                "type": "GENERIC_IOB",
                "attributes": {},
                "port_directions": {"PAD": "inout", "O": "output", "I": "input", "EN": "input"},
                "connections": {"PAD": [10], "O": [20], "I": [21], "EN": [22]},
            },
            "read_consumer": {
                "type": "TEST_SINK",
                "attributes": {},
                "port_directions": {"A": "input"},
                "connections": {"A": [20]},
            },
        }, "netnames": {},
    }}})
}

fn link(design: &mut Value) -> &mut Value {
    &mut design["modules"]["top"]["cells"][LINK]
}

fn bind(design: &mut Value, pins: &[(&str, &str)], device: &str) -> anyhow::Result<Report> {
    let mut constraints: Vec<(String, String)> = pins
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    constraints.sort();
    pcf_bind(design, &constraints, chipdb(), Some(device))
}

fn bel_of(design: &Value, cell: &str) -> String {
    design["modules"]["top"]["cells"][cell]["attributes"]["NEXTPNR_BEL"]
        .as_str()
        .unwrap_or_else(|| panic!("{cell} has no NEXTPNR_BEL"))
        .to_string()
}

/// From test_bidirectional_iob.py::test_combined_iob_pcf_binding_is_characterization_gated
#[test]
fn combined_iob_binding_is_characterization_gated() {
    let mut design = bidir_netlist();
    bind(&mut design, &[("link", "PIN_16")], "AGRV2KL48").unwrap();
    assert_eq!(bel_of(&design, LINK), "X19Y13_IOB0");

    let mut design = bidir_netlist();
    let text = err_text(bind(&mut design, &[("link", "PIN_10")], "AGRV2KL48"));
    assert!(
        text.contains("bidirectional pin PIN_10 is not characterized"),
        "{text}"
    );
}

/// From test_bidirectional_iob.py::test_explicit_input_only_iob_parameters_bind_unqualified_pin_as_ipad
#[test]
fn explicit_input_only_iob_parameters_bind_unqualified_pin_as_ipad() {
    let mut design = bidir_netlist();
    design["modules"]["top"]["ports"]["link"]["direction"] = json!("input");
    link(&mut design)["parameters"] =
        json!({"INPUT_USED": "1", "OUTPUT_USED": "0", "ENABLE_USED": "0"});
    bind(&mut design, &[("link", "PIN_17")], "AGRV2KL48").unwrap();
    let cell = link(&mut design);
    assert_eq!(cell["attributes"]["NEXTPNR_BEL"], "X18Y13_IPAD3");
    assert_eq!(cell["connections"]["I"], json!([]));
    assert_eq!(cell["connections"]["EN"], json!([]));
}

/// From test_bidirectional_iob.py::test_pin10_dynamic_output_binding_is_narrower_than_bidirectional
#[test]
fn pin10_dynamic_output_binds_to_oepad() {
    let mut design = bidir_netlist();
    let cell = link(&mut design);
    cell["port_directions"] = json!({"PAD": "inout", "I": "input", "EN": "input"});
    cell["connections"] = json!({"PAD": [10], "I": [20], "EN": [22]});
    design["modules"]["top"]["ports"]["link"]["direction"] = json!("output");
    bind(&mut design, &[("link", "PIN_10")], "AGRV2KL48").unwrap();
    assert_eq!(bel_of(&design, LINK), "X20Y13_OEPAD1");
}

/// From test_bidirectional_iob.py::test_declared_but_unconnected_iob_output_is_dynamic_output
#[test]
fn declared_but_unconnected_iob_output_is_dynamic_output() {
    let mut design = bidir_netlist();
    link(&mut design)["connections"]["O"] = json!([]);
    bind(&mut design, &[("link", "PIN_12")], "AGRV2KL48").unwrap();
    assert_eq!(bel_of(&design, LINK), "X20Y13_OEPAD3");
}

/// From test_bidirectional_iob.py::test_unconsumed_iopadmap_read_wire_is_removed_for_dynamic_output
#[test]
fn unconsumed_iopadmap_read_wire_is_removed_for_dynamic_output() {
    let mut design = bidir_netlist();
    design["modules"]["top"]["cells"]
        .as_object_mut()
        .unwrap()
        .shift_remove("read_consumer");
    bind(&mut design, &[("link", "PIN_13")], "AGRV2KL48").unwrap();
    assert_eq!(link(&mut design)["connections"]["O"], json!([]));
    assert_eq!(bel_of(&design, LINK), "X19Y13_OEPAD3");
}

/// From test_bidirectional_iob.py::test_pin10_ordinary_output_tristate_folds_into_dynamic_iob
#[test]
fn pin10_ordinary_output_tristate_folds_into_dynamic_iob() {
    let mut design = bidir_netlist();
    design["modules"]["top"]["ports"]["link"]["direction"] = json!("output");
    let cell = link(&mut design);
    cell["port_directions"] = json!({"PAD": "inout", "I": "input"});
    cell["connections"] = json!({"PAD": [10], "I": [30]});
    design["modules"]["top"]["cells"]["$auto$simplemap_tribuf"] = json!({
        "type": "$_TBUF_",
        "attributes": {},
        "port_directions": {"A": "input", "E": "input", "Y": "output"},
        "connections": {"A": [20], "E": [22], "Y": [30]},
    });
    let report = bind(&mut design, &[("link", "PIN_10")], "AGRV2KL48").unwrap();
    let cells = &design["modules"]["top"]["cells"];
    assert!(cells.get("$auto$simplemap_tribuf").is_none());
    let iob = &cells[LINK];
    assert_eq!(
        iob["connections"],
        json!({"PAD": [10], "I": [20], "EN": [22]})
    );
    assert_eq!(
        iob["port_directions"],
        json!({"PAD": "inout", "I": "input", "EN": "input"})
    );
    assert_eq!(iob["attributes"]["agrv2k_output_tbuf_folded"], "1");
    assert_eq!(iob["attributes"]["NEXTPNR_BEL"], "X20Y13_OEPAD1");
    assert!(
        report
            .stdout
            .iter()
            .any(|l| l.contains("PCF JSON fold $auto$simplemap_tribuf")),
        "{:?}",
        report.stdout
    );
}

/// From test_bidirectional_iob.py::test_shared_output_tristate_is_not_folded
#[test]
fn shared_output_tristate_is_not_folded() {
    // `_fold_output_tbuf_iobs` is private; observe it through `pcf_bind` on
    // PIN_16, whose plain-output binding needs no fold.
    let mut design = json!({"modules": {"top": {
        "attributes": {"top": "1"},
        "ports": {"iob": {"direction": "output", "bits": [10]}},
        "cells": {
            "tbuf": {
                "type": "$_TBUF_",
                "port_directions": {"A": "input", "E": "input", "Y": "output"},
                "connections": {"A": [20], "E": [22], "Y": [30]},
            },
            "$iopadmap$top.iob": {
                "type": "GENERIC_IOB",
                "port_directions": {"PAD": "inout", "I": "input"},
                "connections": {"PAD": [10], "I": [30]},
            },
            "other": {
                "type": "GENERIC_SLICE",
                "port_directions": {"I0": "input"},
                "connections": {"I0": [30]},
            },
        },
    }}});
    let report = bind(&mut design, &[("iob", "PIN_16")], "AGRV2KL48").unwrap();
    let cells = &design["modules"]["top"]["cells"];
    assert!(cells.get("tbuf").is_some());
    assert!(
        cells["$iopadmap$top.iob"]["connections"]
            .get("EN")
            .is_none()
    );
    assert!(!report.stdout.iter().any(|l| l.contains("PCF JSON fold")));
}

/// From test_bidirectional_iob.py::test_scalar_directions_bind_to_characterized_combined_iob_sites
#[test]
fn scalar_directions_bind_to_characterized_combined_iob_sites() {
    for (pin, directions, connections, expected) in [
        (
            "PIN_25",
            json!({"PAD": "inout", "O": "output"}),
            json!({"PAD": [10], "O": [20]}),
            "X0Y4_IOB0",
        ),
        (
            "PIN_26",
            json!({"PAD": "inout", "I": "input"}),
            json!({"PAD": [10], "I": [20]}),
            "X0Y4_IOB1",
        ),
    ] {
        let mut design = bidir_netlist();
        let cell = link(&mut design);
        cell["port_directions"] = directions;
        cell["connections"] = connections;
        bind(&mut design, &[("link", pin)], "AGRV2KL48").unwrap();
        assert_eq!(bel_of(&design, LINK), expected, "{pin}");
    }
}

fn hse_input(design: &mut Value) {
    let cell = link(design);
    cell["port_directions"] = json!({"PAD": "inout", "O": "output"});
    cell["connections"] = json!({"PAD": [10], "O": [20]});
}

/// From test_bidirectional_iob.py::test_l48_hse_function_pin_binds_to_typed_clkin
#[test]
fn l48_hse_function_pin_binds_to_typed_clkin() {
    let mut design = bidir_netlist();
    hse_input(&mut design);
    bind(&mut design, &[("link", "PIN_HSE")], "AGRV2KL48").unwrap();
    assert_eq!(bel_of(&design, LINK), "CLKIN");
}

/// From test_bidirectional_iob.py::test_hse_function_pin_rejects_bidirectional_and_unqualified_packages
#[test]
fn hse_function_pin_rejects_bidirectional_and_unqualified_packages() {
    let mut design = bidir_netlist();
    let text = err_text(bind(&mut design, &[("link", "PIN_HSE")], "AGRV2KL48"));
    assert!(
        text.contains("PIN_HSE requires a scalar input signal"),
        "{text}"
    );

    let mut design = bidir_netlist();
    hse_input(&mut design);
    let text = err_text(bind(&mut design, &[("link", "PIN_HSE")], "AGRV2KL64"));
    assert!(
        text.contains("PIN_HSE is not characterized for AGRV2KL64"),
        "{text}"
    );
}

fn reset_q_netlist() -> Value {
    json!({"modules": {"top": {
        "cells": {
            "$iopadmap$top.reset": {"type": "GENERIC_IOB", "attributes": {},
                "port_directions": {"PAD": "inout", "O": "output"},
                "connections": {"PAD": [], "O": [2]}},
            "$iopadmap$top.q": {"type": "GENERIC_IOB", "attributes": {},
                "port_directions": {"PAD": "inout", "I": "input"},
                "connections": {"PAD": [], "I": [3]}},
        },
        "netnames": {}, "ports": {}, "attributes": {},
    }}})
}

/// From test_large_flow_helpers.py::test_pcf_bind_json_binds_physical_iobs
#[test]
fn pcf_bind_binds_physical_iobs_and_warns_on_recovered_packages() {
    let pins = [("reset", "PIN_10"), ("q", "PIN_16")];
    let mut design = reset_q_netlist();
    let report = bind(&mut design, &pins, "AGRV2KL48").unwrap();
    assert!(report.stderr.is_empty(), "{:?}", report.stderr);
    assert_eq!(bel_of(&design, "$iopadmap$top.reset"), "X20Y13_IPAD1");
    assert_eq!(bel_of(&design, "$iopadmap$top.q"), "X19Y13_OPAD0");

    let report = bind(&mut design, &pins, "AGRV2KL64").unwrap();
    assert!(
        report
            .stderr
            .iter()
            .any(|l| l.contains("recovered-unqualified")),
        "{:?}",
        report.stderr
    );
    assert_eq!(bel_of(&design, "$iopadmap$top.reset"), "X22Y3_IPAD1");
    assert_eq!(bel_of(&design, "$iopadmap$top.q"), "X20Y13_OPAD3");
}

/// From test_large_flow_helpers.py::test_pcf_bind_json_resolves_vector_port_bits_by_pad_connection
#[test]
fn pcf_bind_resolves_vector_port_bits_by_pad_connection() {
    let input = |pad: i64, o: i64| {
        json!({"type": "GENERIC_IOB", "attributes": {},
               "port_directions": {"PAD": "inout", "O": "output"},
               "connections": {"PAD": [pad], "O": [o]}})
    };
    let mut design = json!({"modules": {"top": {
        "cells": {
            "$iopadmap$top.sel": input(10, 20),
            "$iopadmap$top.sel_1": input(11, 21),
            "$iopadmap$top.sel_2": input(12, 22),
        },
        "netnames": {}, "attributes": {},
        "ports": {"sel": {"direction": "input", "bits": [10, 11, 12]}},
    }}});
    bind(
        &mut design,
        &[
            ("sel[0]", "PIN_19"),
            ("sel[1]", "PIN_15"),
            ("sel[2]", "PIN_11"),
        ],
        "AGRV2KL48",
    )
    .unwrap();
    assert_eq!(bel_of(&design, "$iopadmap$top.sel"), "X17Y13_IPAD3");
    assert_eq!(bel_of(&design, "$iopadmap$top.sel_1"), "X19Y13_IPAD1");
    assert_eq!(bel_of(&design, "$iopadmap$top.sel_2"), "X20Y13_IPAD2");
}

/// From test_pcf_port_resolution.py::test_the_placer_fails_closed_on_a_constraint_that_binds_nothing
/// (intent: a PCF entry matching no IOB is an error, not a warning)
#[test]
fn pcf_constraint_that_binds_nothing_is_fatal() {
    let mut design = reset_q_netlist();
    let text = err_text(bind(&mut design, &[("led[0]", "PIN_17")], "AGRV2KL48"));
    assert!(
        text.contains("signal led[0] matched 0 GENERIC_IOB cells"),
        "{text}"
    );
}

// ---------------------------------------------------------------------------
// pcf_ports.alias_map
// ---------------------------------------------------------------------------

fn aliases(keys: &[&str]) -> std::collections::HashMap<String, String> {
    alias_map(&keys.iter().map(|k| k.to_string()).collect::<Vec<_>>())
}

/// From test_pcf_port_resolution.py::test_a_scalar_port_resolves_to_itself
#[test]
fn a_scalar_port_resolves_to_itself() {
    let map = aliases(&["o_pin18"]);
    assert_eq!(map.len(), 1);
    assert_eq!(map["o_pin18"], "o_pin18");
}

/// From test_pcf_port_resolution.py::test_vector_bits_resolve_to_the_yosys_spelling
#[test]
fn vector_bits_resolve_to_the_yosys_spelling() {
    for (key, alias) in [
        ("led[0]", "led"),
        ("led[1]", "led_1"),
        ("led[3]", "led_3"),
        ("q_out[12]", "q_out_12"),
    ] {
        let map = aliases(&[key]);
        assert_eq!(map[alias], key);
        assert_eq!(map[key], key);
    }
}

/// From test_pcf_port_resolution.py::test_the_exact_spelling_always_wins_over_a_derived_alias
#[test]
fn the_exact_spelling_always_wins_over_a_derived_alias() {
    assert_eq!(aliases(&["led[1]", "led_1"])["led_1"], "led_1");
}

/// From test_pcf_port_resolution.py::test_an_unknown_port_resolves_to_nothing
#[test]
fn an_unknown_port_resolves_to_nothing() {
    assert!(!aliases(&["led[0]"]).contains_key("something_else"));
}

// ---------------------------------------------------------------------------
// L48 physical I/O tables
// ---------------------------------------------------------------------------

fn cell_set(name: &str) -> HashSet<Vec<String>> {
    rows(name)
        .iter()
        .map(|r| tuple(r, &["x", "y", "mux", "sel"]))
        .collect()
}

fn edge_set(name: &str) -> HashSet<Vec<String>> {
    rows(name)
        .iter()
        .map(|r| {
            tuple(
                r,
                &["src_x", "src_y", "src_res", "dst_x", "dst_y", "dst_res"],
            )
        })
        .collect()
}

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// From test_bidirectional_iob.py::test_physical_iob_table_is_package_coherent_and_encodable
#[test]
fn physical_iob_table_is_package_coherent_and_encodable() {
    let bonds: BTreeMap<String, Vec<String>> = rows("bondmap_L48.csv")
        .iter()
        .map(|r| (r["pin"].clone(), tuple(r, &["x", "y", "z"])))
        .collect();
    let inputs: HashSet<Vec<String>> = rows("pad_input_L48.csv")
        .iter()
        .map(|r| tuple(r, &["verified_pin", "pad_x", "pad_y", "inputmux"]))
        .collect();
    let io_cells = cell_set("pips_io.csv");
    let physical = rows("physical_iob_L48.csv");
    let pins: BTreeSet<&str> = physical.iter().map(|r| r["pin"].as_str()).collect();
    assert_eq!(
        pins,
        BTreeSet::from([
            "PIN_11", "PIN_15", "PIN_16", "PIN_25", "PIN_26", "PIN_27", "PIN_28"
        ])
    );
    for row in &physical {
        assert_eq!(bonds[&row["pin"]], tuple(row, &["x", "y", "z"]));
        assert!(inputs.contains(&tuple(row, &["pin", "x", "y", "inputmux"])));
        for sel in row["oe_sels"].split(';') {
            let mut key = tuple(row, &["cfg_x", "cfg_y", "oe_cfg"]);
            key.push(sel.to_string());
            assert!(io_cells.contains(&key), "{key:?}");
        }
    }
}

/// From test_bidirectional_iob.py::test_pin10_dynamic_output_table_matches_exact_vendor_uart_route
#[test]
fn pin10_dynamic_output_table_matches_exact_vendor_uart_route() {
    let table = rows("physical_oepad_L48.csv");
    let pins: BTreeSet<&str> = table.iter().map(|r| r["pin"].as_str()).collect();
    assert_eq!(
        pins,
        BTreeSet::from(["PIN_10", "PIN_11", "PIN_12", "PIN_13", "PIN_14", "PIN_15"])
    );
    let pin10 = table.iter().find(|r| r["pin"] == "PIN_10").unwrap();
    let expected: Row = [
        ("pin", "PIN_10"),
        ("x", "20"),
        ("y", "13"),
        ("z", "1"),
        ("data_iomux", "1"),
        ("data_rmux", "0"),
        ("oe_iomux", "5"),
        ("oe_rmux", "8"),
        ("cfg_x", "19"),
        ("cfg_y", "13"),
        ("oe_cfg", "CFG_IOMUX0"),
        ("oe_sels", "37;39"),
        ("clear_scope", "full_field"),
        ("companion_sets", "CFG_IOMUX1:27;CFG_IOMUX2:13"),
        ("companion_clears", "CFG_IOMUX3:6;CFG_IOMUX3:34"),
        (
            "qualification",
            "vendor-four-seed-uart-and-pico-silicon-20260823",
        ),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert_eq!(pin10, &expected);
    let cells = cell_set("pips_io.csv");
    for (mux, sel) in [
        ("CFG_IOMUX0", "37"),
        ("CFG_IOMUX0", "39"),
        ("CFG_IOMUX1", "27"),
        ("CFG_IOMUX2", "13"),
        ("CFG_IOMUX3", "6"),
        ("CFG_IOMUX3", "34"),
    ] {
        assert!(cells.contains(&v(&["19", "13", mux, sel])), "{mux} {sel}");
    }
    let edges = edge_set("physical_iob_edges_L48.csv");
    assert!(edges.contains(&v(&["20", "13", "RMUX00", "20", "13", "IOMUX01"])));
    assert!(edges.contains(&v(&["20", "13", "RMUX08", "20", "13", "IOMUX05"])));
}

/// From test_bidirectional_iob.py::test_left_pad_oe_terminals_use_isolated_vendor_route_feeders
/// (table half; the routing.py source grep is skipped)
#[test]
fn left_pad_oe_terminals_use_isolated_vendor_route_feeders() {
    let physical: BTreeMap<String, (String, String)> = rows("physical_iob_L48.csv")
        .iter()
        .map(|r| {
            (
                r["pin"].clone(),
                (r["oe_rmux"].clone(), r["oe_iomux"].clone()),
            )
        })
        .collect();
    for (pin, rmux, iomux) in [
        ("PIN_25", "0", "6"),
        ("PIN_26", "24", "7"),
        ("PIN_27", "13", "8"),
        ("PIN_28", "31", "9"),
    ] {
        assert_eq!(
            physical[pin],
            (rmux.to_string(), iomux.to_string()),
            "{pin}"
        );
    }
    let edges = edge_set("physical_iob_edges_L48.csv");
    for (rmux, iomux) in [
        ("RMUX24", "IOMUX06"),
        ("RMUX24", "IOMUX07"),
        ("RMUX25", "IOMUX08"),
        ("RMUX25", "IOMUX09"),
    ] {
        assert!(edges.contains(&v(&["0", "4", rmux, "0", "4", iomux])));
    }
    let all = rows("physical_iob_edges_L48.csv");
    let fixed: Vec<&Row> = all
        .iter()
        .filter(|r| r["tier"].ends_with("-fixed"))
        .collect();
    assert!(!fixed.is_empty());
    assert!(
        fixed
            .iter()
            .all(|r| r["cfg"].is_empty() && r["source"] == "observed")
    );
}

/// From test_bidirectional_iob.py::test_quad_oe_corridors_are_complete_distinct_and_exactly_encodable
#[test]
fn quad_oe_corridors_are_complete_distinct_and_exactly_encodable() {
    let all = rows("pad_oe_L48_left_corridors.csv");
    assert_eq!(all.len(), 28);
    let by_link: BTreeMap<i64, Vec<&Row>> = (0..4)
        .map(|link| {
            (
                link,
                all.iter()
                    .filter(|r| r["link"].parse::<i64>().unwrap() == link)
                    .collect(),
            )
        })
        .collect();
    let lengths: BTreeMap<i64, usize> = by_link.iter().map(|(k, p)| (*k, p.len())).collect();
    assert_eq!(lengths, BTreeMap::from([(0, 6), (1, 8), (2, 7), (3, 7)]));
    let sources: BTreeSet<&str> = by_link
        .values()
        .map(|p| p[0]["source_bel"].as_str())
        .collect();
    assert_eq!(
        sources,
        BTreeSet::from([
            "X10Y4_SLICE0",
            "X14Y12_SLICE0",
            "X14Y8_SLICE0",
            "X14Y4_SLICE0"
        ])
    );
    let fabric = cell_set("pips_full.csv");
    let io = cell_set("pips_io.csv");
    let mut owners = BTreeSet::new();
    for path in by_link.values() {
        assert!(
            path.windows(2)
                .all(|w| w[0]["dst_wire"] == w[1]["src_wire"])
        );
        owners.insert(
            path.iter()
                .rev()
                .map(|r| r["src_wire"].as_str())
                .find(|w| w.starts_with("X4Y4_RMUX"))
                .unwrap(),
        );
        for row in path {
            let table = if row["cell_table"] == "io" {
                &io
            } else {
                &fabric
            };
            for sel in row["set_selectors"].split(';') {
                let mut key = tuple(row, &["x", "y", "cfg_group"]);
                key.push(sel.to_string());
                assert!(table.contains(&key), "{key:?}");
            }
        }
    }
    assert_eq!(
        owners,
        BTreeSet::from(["X4Y4_RMUX49", "X4Y4_RMUX63", "X4Y4_RMUX33", "X4Y4_RMUX20"])
    );
}

/// From test_bidirectional_iob.py::test_quad_link_input_corridors_and_hse_boundary_are_fail_closed
/// (table half; the agrv2k.cc source greps are skipped)
#[test]
fn quad_link_input_corridors_and_hse_boundary_are_fail_closed() {
    let all = rows("pad_input_L48_left_corridors.csv");
    assert_eq!(all.len(), 8);
    let mut targets = BTreeSet::new();
    for link in 0..4 {
        let path: Vec<&Row> = all
            .iter()
            .filter(|r| r["link"].parse::<i64>().unwrap() == link)
            .collect();
        assert_eq!(path.len(), 2);
        targets.insert(path[0]["target_bel"].as_str());
        assert_eq!(path[0]["dst_wire"], path[1]["src_wire"]);
        assert_eq!(path[0]["cell_table"], "");
        assert_eq!(path[1]["cell_table"], "fabric");
    }
    assert_eq!(targets, BTreeSet::from(["X1Y4_SLICE2", "X1Y4_SLICE9"]));

    let table = rows("pad_input_L48.csv");
    let hse = table
        .iter()
        .find(|r| r["verified_pin"] == "PIN_HSE")
        .unwrap();
    assert_eq!(
        tuple(
            hse,
            &["pad_x", "pad_y", "inputmux", "dst_x", "dst_y", "dst_rmux"]
        ),
        v(&["14", "13", "1", "14", "12", "8"])
    );
    assert_eq!(hse["cfg"], "CFG_RMUX1[23,29]");
    assert_eq!(hse["set_cells"], "-");
}

/// From test_bidirectional_iob.py::test_top_input_table_has_stable_optional_exact_pin_schema
#[test]
fn top_input_table_has_stable_optional_exact_pin_schema() {
    let text = std::fs::read_to_string(chipdb().join("pad_input_L48.csv")).unwrap();
    assert_eq!(
        text.lines().next().unwrap().trim_end(),
        "pad_x,pad_y,inputmux,dst_x,dst_y,dst_rmux,cfg,enable_byte,enable_mask,verified_pin,\
         set_cells,clear_cells,target_pin"
    );
    let table = rows("pad_input_L48.csv");
    assert!(
        table
            .iter()
            .all(|r| r.len() == 13 && r.contains_key("target_pin"))
    );
    let pin10 = table
        .iter()
        .find(|r| r["verified_pin"] == "PIN_10")
        .unwrap();
    assert_eq!(pin10["target_pin"], "");
    assert_eq!(
        tuple(pin10, &["cfg", "set_cells", "clear_cells"]),
        v(&["CFG_RMUX3[23,29]", "85:1", ""])
    );
    let pin10_routes: BTreeMap<i64, &str> = table
        .iter()
        .filter(|r| r["verified_pin"] == "PIN_10")
        .map(|r| (r["dst_rmux"].parse().unwrap(), r["cfg"].as_str()))
        .collect();
    assert_eq!(
        pin10_routes,
        BTreeMap::from([(20, "CFG_RMUX3[23,29]"), (15, "CFG_RMUX2[33,39]")])
    );
    // Every row's cfg block must write the node it names: CFG_RMUXn selector
    // slots are ten to a node (6n + sel/10).
    let cfg = Regex::new(r"^CFG_RMUX(\d+)\[(\d+),\s*(\d+)\]$").unwrap();
    for row in &table {
        let m = cfg
            .captures(&row["cfg"])
            .unwrap_or_else(|| panic!("unparsable pad_input cfg: {:?}", row["cfg"]));
        let instance: i64 = m[1].parse().unwrap();
        let blocks: BTreeSet<i64> = [
            m[2].parse::<i64>().unwrap() / 10,
            m[3].parse::<i64>().unwrap() / 10,
        ]
        .into();
        assert_eq!(blocks.len(), 1, "{} straddles two nodes", row["cfg"]);
        assert_eq!(
            instance * 6 + blocks.first().unwrap(),
            row["dst_rmux"].parse::<i64>().unwrap(),
            "{}: cfg {} does not write RMUX{}",
            row["verified_pin"],
            row["cfg"],
            row["dst_rmux"]
        );
    }
    let repaired: BTreeMap<&str, &str> = table
        .iter()
        .filter(|r| r["verified_pin"] == "PIN_HSE" || r["verified_pin"] == "PIN_16")
        .map(|r| (r["verified_pin"].as_str(), r["cfg"].as_str()))
        .collect();
    assert_eq!(
        repaired,
        BTreeMap::from([
            ("PIN_HSE", "CFG_RMUX1[23,29]"),
            ("PIN_16", "CFG_RMUX0[33,39]")
        ])
    );
    let pin12 = table
        .iter()
        .find(|r| r["verified_pin"] == "PIN_12")
        .unwrap();
    assert_eq!(pin12["target_pin"], "2");
    assert_eq!(
        tuple(
            pin12,
            &["pad_x", "pad_y", "inputmux", "dst_x", "dst_y", "dst_rmux"]
        ),
        v(&["20", "13", "7", "20", "12", "56"])
    );
}

/// From test_bidirectional_iob.py::test_left_input_corridor_schema_matches_l48_bond_and_lut_targets
#[test]
fn left_input_corridor_schema_matches_l48_bond_and_lut_targets() {
    let all = rows("pad_input_L48_left_corridors.csv");
    let bond: BTreeMap<String, Vec<String>> = rows("bondmap_L48.csv")
        .iter()
        .map(|r| (r["pin"].clone(), tuple(r, &["x", "y", "z", "edge"])))
        .collect();
    let slice = Regex::new(r"^X1Y4_SLICE(\d+)$").unwrap();
    for link in 0..4 {
        let related: Vec<&Row> = all
            .iter()
            .filter(|r| r["link"].parse::<i64>().unwrap() == link)
            .collect();
        let fixed: Vec<&&Row> = related
            .iter()
            .filter(|r| r["cell_table"].is_empty())
            .collect();
        let configurable: Vec<&&Row> = related
            .iter()
            .filter(|r| !r["cell_table"].is_empty())
            .collect();
        assert_eq!((fixed.len(), configurable.len()), (1, 1));
        let (head, tail) = (fixed[0], configurable[0]);
        assert_eq!(
            bond[&head["pin"]],
            v(&["0", "4", &link.to_string(), "LEFT"])
        );
        assert_eq!(head["pin"], tail["pin"]);
        assert_eq!(head["target_bel"], tail["target_bel"]);
        assert_eq!(head["target_pin"], tail["target_pin"]);
        assert_eq!(head["dst_wire"], tail["src_wire"]);
        let m = slice.captures(&head["target_bel"]).unwrap();
        let imux = 4 * m[1].parse::<i64>().unwrap() + head["target_pin"].parse::<i64>().unwrap();
        assert_eq!(tail["dst_wire"], format!("X1Y4_IMUX{imux:02}"));
    }
}

fn dead_edges() -> HashSet<Vec<String>> {
    let pattern = Regex::new(r"^(\w+)@(-?\d+),(-?\d+)->(\w+)@(-?\d+),(-?\d+)$").unwrap();
    rows("dead_edges_silicon.csv")
        .iter()
        .map(|r| {
            let m = pattern
                .captures(&r["edge"])
                .unwrap_or_else(|| panic!("malformed dead edge {:?}", r["edge"]));
            (1..=6).map(|i| m[i].to_string()).collect()
        })
        .collect()
}

/// From test_bidirectional_iob.py::test_direct_pin25_witness_edge_is_admitted_after_silicon_control
#[test]
fn direct_pin25_witness_edge_is_admitted_after_silicon_control() {
    let target = v(&["RMUX68", "9", "4", "RMUX74", "11", "4"]);
    assert!(!dead_edges().contains(&target));
    let text = std::fs::read_to_string(chipdb().join("rrg_edges_full.csv")).unwrap();
    let found = text.lines().skip(1).any(|line| {
        let f: Vec<&str> = line.splitn(9, ',').collect();
        f.len() == 9
            && [f[3], f[1], f[2], f[7], f[5], f[6]] == ["RMUX68", "9", "4", "RMUX74", "11", "4"]
            && (f[8].starts_with("\"CFG_RMUX12[3,8]\",") || f[8].starts_with("CFG_RMUX12[3,8],"))
    });
    assert!(found, "PIN_25 witness edge is not in rrg_edges_full.csv");
}

/// From test_large_flow_helpers.py::test_silicon_dead_edges_have_absolute_precedence
/// (data half; the routing.py source greps are skipped)
#[test]
fn silicon_dead_edges_carry_no_positive_evidence() {
    let master = std::fs::read_to_string(chipdb().join("master_conduction.csv")).unwrap();
    assert!(master.contains("RMUX07,14,11,RMUX46,14,12,ahb-write-silicon"));
    assert!(master.contains("RMUX87,14,11,RMUX59,14,12,ahb-write-silicon"));
    let dead = dead_edges();
    assert!(dead.contains(&v(&["IMUX17", "14", "8", "RMUX69", "14", "8"])));
    let keys = ["src_res", "src_x", "src_y", "dst_res", "dst_x", "dst_y"];
    let mut positive = HashSet::new();
    for name in [
        "master_conduction.csv",
        "ff2_conduction.csv",
        "harvest_conduction.csv",
        "ring_witness_conduction.csv",
        "corpus_conduction.csv",
        "vendor_recovered_edges.csv",
        "bram_vendor_recovered_exits.csv",
    ] {
        positive.extend(rows(name).iter().map(|r| tuple(r, &keys)));
    }
    assert!(!positive.is_empty());
    // Compare on normalised resource names (RMUX09 == RMUX9): the corpora
    // spell wires zero-padded, the blacklist may not.
    let digits = Regex::new(r"^([A-Za-z]+)0*(\d)").unwrap();
    let norm = |e: &Vec<String>| -> Vec<String> {
        let mut e = e.clone();
        for i in [0, 3] {
            e[i] = digits.replace(&e[i], "$1$2").into_owned();
        }
        e
    };
    let dead_norm: HashSet<Vec<String>> = dead.iter().map(norm).collect();
    let clash: Vec<&Vec<String>> = positive
        .iter()
        .filter(|e| dead_norm.contains(&norm(e)))
        .collect();
    assert!(
        clash.is_empty(),
        "convicted edges with positive evidence: {clash:?}"
    );
    let padded = Regex::new(r"^[A-Za-z]+0\d+$").unwrap();
    assert!(
        positive
            .iter()
            .any(|e| padded.is_match(&e[0]) || padded.is_match(&e[3])),
        "no positive edge is zero-padded"
    );
}
