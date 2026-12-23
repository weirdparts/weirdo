//! Behaviour carried over from the reference engine's clock-validation, legacy clock registry, congestion-marginal and
//! retained replay/routing tests.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use weird_agrv2k::csv::Table;
use weird_agrv2k::options::Options;
use weird_agrv2k::routing::selectors::{
    CleanEdges, NONPORTABLE_RELATIVE_KEYS, nonportable_translation, relative_edges,
    rmux_identity_conflicts,
};
use weird_agrv2k::validate::clock_resources::{
    self, BRAM_BRANCH_EDGES, BRAM_ROOT_EDGE, EXPECTED_TOPOLOGY_SHA256,
};
use weird_agrv2k::validate::clock_validate::{ClockValidation, validate_routed_clock};
use weird_agrv2k::validate::{congestion, retained, special_routes};

const SOURCE_CATALOG_SHA256: &str =
    "0166c3d2eaec1bc7e2832b33d6e7d9afcfb79d23c5d4f185762bf6356d53b1cd";

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn chipdb() -> PathBuf {
    data().join("chipdb")
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/parity/bitstream/validate")
        .join(name)
}

fn opts(vars: &[(&str, &str)]) -> Options {
    Options::from_vars(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())))
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "parity_bitstream_validate_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn err_text<T: std::fmt::Debug>(result: anyhow::Result<T>) -> String {
    format!("{:#}", result.expect_err("expected a refusal"))
}

fn assert_refused<T: std::fmt::Debug>(result: anyhow::Result<T>, needle: &str) {
    let text = err_text(result);
    assert!(text.contains(needle), "expected {needle:?} in {text:?}");
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

// ---------------------------------------------------------------------------------------------
// test_clock_resources_n57a.py

/// `_options()`: the strict GCLK0 environment.
fn clock_opts() -> Options {
    clock_opts_with(&[])
}

fn clock_opts_with(extra: &[(&str, &str)]) -> Options {
    let mut vars: BTreeMap<&str, &str> = [
        ("AGRV2K_NGCLK", "1"),
        ("AGRV2K_CLK_SEAM", "5"),
        ("AGRV2K_SYSCLK", "10"),
        ("AGRV2K_HSE", "8"),
    ]
    .into_iter()
    .collect();
    vars.extend(extra.iter().copied());
    Options::from_vars(vars)
}

const HSE_ROUTE: &str = "X1Y1_ClkMUX03;GCLK0.X1Y1_ClkMUX03;1;\
    GCLK0;X14Y13_InputMUX01.GCLK0;1;\
    X14Y13_InputMUX01;;1";

fn typed_metadata(profile: &str, source_class: &str) -> Value {
    json!({
        "AGRV2K_CLOCK_SCHEMA": "00000000000000000000000000000001",
        "AGRV2K_CLOCK_CLASS": "GCLK0",
        "AGRV2K_CLOCK_SOURCE_CATALOG_SHA256": SOURCE_CATALOG_SHA256,
        "AGRV2K_CLOCK_TOPOLOGY_SHA256": EXPECTED_TOPOLOGY_SHA256,
        "AGRV2K_CLOCK_SOURCE_CLASS": source_class,
        "AGRV2K_CLOCK_SOURCE_PROFILE": profile,
        "AGRV2K_CLOCK_OWNER_NET": "renaming_has_no_authority",
    })
}

/// `_hse_module`: an HSE-sourced owner net (bit 7) clocking one slice FF at X1Y1.
fn hse_module_with(route: &str, source_type: &str, source_bel: &str) -> Value {
    json!({
        "attributes": typed_metadata("HSE_PLL_CLKIN_V1", "HSE_PLL"),
        "cells": {
            "arbitrary_source_name": {
                "type": source_type,
                "attributes": {"NEXTPNR_BEL": source_bel},
                "port_directions": {"O": "output"},
                "connections": {"O": [7]},
            },
            "arbitrary_ff_name": {
                "type": "GENERIC_SLICE",
                "parameters": {"FF_USED": "1"},
                "attributes": {"NEXTPNR_BEL": "X1Y1_SLICE3"},
                "port_directions": {"CLK": "input"},
                "connections": {"CLK": [7]},
            },
        },
        "netnames": {
            "renaming_has_no_authority": {
                "bits": [7], "attributes": {"ROUTING": route},
            },
        },
    })
}

fn hse_module(route: &str) -> Value {
    hse_module_with(route, "GENERIC_IOB", "CLKIN")
}

fn routed(module: &Value) -> anyhow::Result<ClockValidation> {
    validate_routed_clock(module, &chipdb(), &clock_opts(), None, true)
}

/// `validate_clock_intent`: the pre-nextpnr (partial-route) mode.
fn intent(module: &Value) -> anyhow::Result<ClockValidation> {
    validate_routed_clock(module, &chipdb(), &clock_opts(), None, false)
}

fn set(module: &mut Value, path: &[&str], value: Value) {
    let mut node = module;
    for key in &path[..path.len() - 1] {
        node = node
            .as_object_mut()
            .unwrap()
            .entry(key.to_string())
            .or_insert_with(|| json!({}));
    }
    node.as_object_mut()
        .unwrap()
        .insert(path[path.len() - 1].to_string(), value);
}

fn remove(module: &mut Value, path: &[&str]) {
    let mut node = module;
    for key in &path[..path.len() - 1] {
        node = node.get_mut(*key).unwrap();
    }
    node.as_object_mut().unwrap().remove(path[path.len() - 1]);
}

fn bram_cell(bel: Option<&str>, kind: &str, directions: Value, connections: Value) -> Value {
    let mut cell = json!({
        "type": kind,
        "port_directions": directions,
        "connections": connections,
    });
    if let Some(bel) = bel {
        set(&mut cell, &["attributes", "NEXTPNR_BEL"], json!(bel));
    }
    cell
}

/// From test_clock_resources_n57a.py::test_source_catalog_is_exact_self_contained_authority
#[test]
fn clock_source_catalog_is_the_exact_digest_pinned_authority() {
    let catalog = clock_resources::load_source_catalog(&chipdb()).unwrap();
    assert_eq!(catalog.digest, SOURCE_CATALOG_SHA256);
    let names: Vec<&str> = catalog
        .profiles
        .iter()
        .map(|p| p.profile.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "HSE_PLL_CLKIN_V1",
            "MCU_BUS_DEFAULT_V1",
            "MCU_SYS_UNSUPPORTED_V1"
        ]
    );
    let (hse, bus, system) = (
        &catalog.profiles[0],
        &catalog.profiles[1],
        &catalog.profiles[2],
    );
    assert_eq!(hse.root_wire, "X14Y13_InputMUX01");
    assert_eq!(
        hse.entry_edge,
        Some(("X14Y13_InputMUX01".to_string(), "GCLK0".to_string()))
    );
    assert_eq!(bus.root_wire, "GCLK0");
    assert_eq!(bus.entry_edge, None);
    assert!(!system.admitted);
}

/// From test_clock_resources_n57a.py::test_source_catalog_is_exact_self_contained_authority
/// (a catalog that is not the reviewed bytes is refused)
#[test]
fn clock_source_catalog_with_drifted_bytes_is_refused() {
    let dir = scratch("catalog");
    let raw = std::fs::read_to_string(chipdb().join("clock_source_profiles_l48.csv")).unwrap();
    std::fs::write(
        dir.join("clock_source_profiles_l48.csv"),
        raw.replace("MCU_SYS_UNSUPPORTED_V1", "MCU_SYS_ADMITTED_V1"),
    )
    .unwrap();
    assert_refused(
        clock_resources::load_source_catalog(&dir).map(|c| c.digest),
        "source catalog digest is not the reviewed N5.7A authority",
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// From test_clock_resources_n57a.py::test_rename_invariant_hse_route_closes_to_typed_result
#[test]
fn hse_route_closes_to_the_typed_result_independent_of_names() {
    let result = routed(&hse_module(HSE_ROUTE)).unwrap();
    assert_eq!(result.owner_bit, Some(7));
    assert_eq!(result.source_profile.as_deref(), Some("HSE_PLL_CLKIN_V1"));
    assert_eq!(result.source_class.as_deref(), Some("HSE_PLL"));
    assert_eq!(result.clocked_tiles, BTreeSet::from([(1, 1)]));
    assert_eq!(
        result.active_slice_leaves,
        BTreeSet::from(["X1Y1_ClkMUX03".to_string()])
    );
    assert!(result.bram_edges.is_empty());
    assert!(result.quarantined_extra_leaves.is_empty());
    assert_eq!(result.quarantined_bitstream_sha256, None);
    assert_eq!(result.catalog_sha256, SOURCE_CATALOG_SHA256);
    assert_eq!(result.topology_sha256, EXPECTED_TOPOLOGY_SHA256);
}

/// From test_clock_resources_n57a.py::test_complete_typed_metadata_is_bound_to_route_derived_identity
#[test]
fn typed_clock_metadata_is_bound_to_the_route_derived_identity() {
    let module = hse_module(HSE_ROUTE);
    assert_eq!(
        routed(&module).unwrap().source_profile.as_deref(),
        Some("HSE_PLL_CLKIN_V1")
    );
    for (key, value) in [
        (
            "AGRV2K_CLOCK_SOURCE_PROFILE",
            "MCU_BUS_DEFAULT_V1".to_string(),
        ),
        ("AGRV2K_CLOCK_SOURCE_CLASS", "MCU_BUS".to_string()),
        ("AGRV2K_CLOCK_OWNER_NET", "not_an_owner_alias".to_string()),
        ("AGRV2K_CLOCK_TOPOLOGY_SHA256", "0".repeat(64)),
    ] {
        let mut changed = module.clone();
        set(&mut changed, &["attributes", key], json!(value));
        assert_refused(routed(&changed), "metadata");
    }
    let mut partial = hse_module(HSE_ROUTE);
    set(
        &mut partial,
        &["attributes"],
        json!({"AGRV2K_CLOCK_CLASS": "GCLK0"}),
    );
    assert_refused(routed(&partial), "missing or has extra");

    let mut absent = hse_module(HSE_ROUTE);
    remove(&mut absent, &["attributes"]);
    let zero = "0".repeat(64);
    assert_refused(
        validate_routed_clock(&absent, &chipdb(), &clock_opts(), Some(&zero), true),
        "absent outside an exact legacy",
    );
}

/// From test_clock_resources_n57a.py::test_unpacked_clock_intent_survives_packing_and_rejects_route_mutation
/// (the validator half; `annotate_clock_intent` has no Rust counterpart)
#[test]
fn unpacked_dff_intent_validates_and_packed_route_mutation_rejects() {
    for cell_type in ["DFF", "DFFE"] {
        let mut module = hse_module(HSE_ROUTE);
        set(
            &mut module,
            &["attributes"],
            json!({"user_note": "preserved"}),
        );
        set(
            &mut module,
            &["netnames", "renaming_has_no_authority", "attributes"],
            json!({}),
        );
        set(
            &mut module,
            &["cells", "arbitrary_ff_name", "type"],
            json!(cell_type),
        );
        set(
            &mut module,
            &["cells", "arbitrary_ff_name", "attributes"],
            json!({}),
        );
        assert_eq!(intent(&module).unwrap().owner_bit, Some(7), "{cell_type}");
    }
    let mut packed = hse_module(HSE_ROUTE);
    assert_eq!(routed(&packed).unwrap().owner_bit, Some(7));
    set(
        &mut packed,
        &[
            "netnames",
            "renaming_has_no_authority",
            "attributes",
            "ROUTING",
        ],
        json!(""),
    );
    assert!(routed(&packed).is_err());
}

/// From test_clock_resources_n57a.py::test_intent_annotation_rejects_contradictory_metadata_and_foreign_source
/// (foreign source half)
#[test]
fn clock_intent_rejects_a_foreign_source_driver() {
    let mut module = hse_module_with(HSE_ROUTE, "GENERIC_IOB", "X1Y1_IPAD0");
    remove(&mut module, &["attributes"]);
    assert_refused(intent(&module), "typed source driver");
}

/// From test_clock_resources_n57a.py::test_pre_nextpnr_intent_allows_unplaced_but_rejects_explicit_wrong_bels
#[test]
fn pre_nextpnr_intent_allows_unplaced_cells_but_rejects_wrong_bels() {
    let mut module = hse_module("");
    remove(
        &mut module,
        &["cells", "arbitrary_source_name", "attributes"],
    );
    remove(&mut module, &["cells", "arbitrary_ff_name", "attributes"]);
    let result = intent(&module).unwrap();
    assert_eq!(result.owner_bit, Some(7));
    assert_eq!(result.source_profile.as_deref(), Some("HSE_PLL_CLKIN_V1"));
    assert!(result.active_slice_leaves.is_empty());
    assert!(result.clocked_tiles.is_empty());

    let mut wrong_source = module.clone();
    set(
        &mut wrong_source,
        &["cells", "arbitrary_source_name", "attributes"],
        json!({"NEXTPNR_BEL": "X0Y0_IOB0"}),
    );
    assert_refused(intent(&wrong_source), "typed source driver");

    let mut wrong_slice = module;
    set(
        &mut wrong_slice,
        &["cells", "arbitrary_ff_name", "attributes"],
        json!({"NEXTPNR_BEL": "X0Y0_IOB0"}),
    );
    assert_refused(intent(&wrong_slice), "not placed at a slice BEL");
}

/// From test_clock_resources_n57a.py::test_malformed_or_non_boolean_ff_used_rejects
#[test]
fn malformed_or_non_boolean_ff_used_rejects() {
    for bad in [
        None,
        Some(json!(true)),
        Some(json!("")),
        Some(json!("x")),
        Some(json!("2")),
        Some(json!(2)),
    ] {
        let mut module = hse_module(HSE_ROUTE);
        let path = ["cells", "arbitrary_ff_name", "parameters", "FF_USED"];
        match &bad {
            None => remove(&mut module, &path),
            Some(value) => set(&mut module, &path, value.clone()),
        }
        assert_refused(routed(&module), "FF_USED");
    }
}

/// From test_clock_resources_n57a.py::test_unsupported_source_and_noninteger_protected_alias_fail_closed
#[test]
fn unsupported_source_and_noninteger_protected_alias_fail_closed() {
    let mut unsupported = hse_module_with(HSE_ROUTE, "MCU_SYS_CLOCK", "X10Y5_MCU_SYS_CLOCK");
    set(
        &mut unsupported,
        &["cells", "arbitrary_source_name", "port_directions"],
        json!({"CLK": "output"}),
    );
    set(
        &mut unsupported,
        &["cells", "arbitrary_source_name", "connections"],
        json!({"CLK": [7]}),
    );
    set(
        &mut unsupported,
        &[
            "netnames",
            "renaming_has_no_authority",
            "attributes",
            "ROUTING",
        ],
        json!("X1Y1_ClkMUX03;GCLK0.X1Y1_ClkMUX03;1;GCLK0;;1"),
    );
    assert_refused(routed(&unsupported), "classified but unsupported");

    let mut malformed = hse_module(HSE_ROUTE);
    set(
        &mut malformed,
        &["netnames", "renaming_has_no_authority", "bits"],
        json!(["0"]),
    );
    assert_refused(routed(&malformed), "without one integer alias");
}

/// From test_clock_resources_n57a.py::test_fabricated_direct_bram_tap_rejects
#[test]
fn fabricated_direct_bram_clock_tap_rejects() {
    let mut module = hse_module(
        "X1Y1_ClkMUX03;GCLK0.X1Y1_ClkMUX03;1;\
         X13Y4_TileClkMUX01;GCLK0.X13Y4_TileClkMUX01;1;\
         GCLK0;X14Y13_InputMUX01.GCLK0;1;X14Y13_InputMUX01;;1",
    );
    set(
        &mut module,
        &["cells", "memory"],
        bram_cell(
            Some("X13Y4_BRAM"),
            "ALTA_BRAM9K",
            json!({"Clk0": "input"}),
            json!({"Clk0": [7]}),
        ),
    );
    assert_refused(routed(&module), "foreign or wrong-class");
}

/// From test_clock_resources_n57a.py::test_declared_malformed_or_unbound_bram_clock_port_rejects
#[test]
fn declared_malformed_or_unbound_bram_clock_port_rejects() {
    let cases = [
        (json!({}), json!({}), "has no declared clock port"),
        (json!({"Clk0": "input"}), json!({}), "has no bound clock"),
        (
            json!({"Clk0": "input"}),
            json!({"Clk0": ["x"]}),
            "has no bound clock",
        ),
        (
            json!({"Clk0": "input"}),
            json!({"Clk0": ["0"]}),
            "not a proven unused Port B",
        ),
        (
            json!({"Clk0": "input"}),
            json!({"Clk0": ["1"]}),
            "not a proven unused Port B",
        ),
        (
            json!({"Clk0": "input"}),
            json!({"Clk0": [7, 8]}),
            "exactly one integer",
        ),
        (
            json!({"Clk0": "output"}),
            json!({"Clk0": [7]}),
            "must be an input",
        ),
        (json!({}), json!({"Clk0": [7]}), "must be an input"),
    ];
    for (directions, connections, diagnostic) in cases {
        let mut module = hse_module(HSE_ROUTE);
        set(
            &mut module,
            &["cells", "memory"],
            bram_cell(
                Some("X13Y4_BRAM"),
                "ALTA_BRAM9K",
                directions.clone(),
                connections.clone(),
            ),
        );
        let text = err_text(routed(&module));
        assert!(
            text.contains(diagnostic),
            "{directions} {connections}: expected {diagnostic:?} in {text:?}"
        );
    }
}

/// From test_clock_resources_n57a.py::test_clocked_bram_requires_exact_type_and_site
#[test]
fn clocked_bram_requires_the_exact_type_and_site() {
    let mut module = hse_module(
        "X1Y1_ClkMUX03;GCLK0.X1Y1_ClkMUX03;1;\
         X13Y0_BufMUX05;GCLK0.X13Y0_BufMUX05;1;\
         X13Y4_SeamMUX01;X13Y0_BufMUX05.X13Y4_SeamMUX01;1;\
         X13Y4_TileClkMUX01;X13Y4_SeamMUX01.X13Y4_TileClkMUX01;1;\
         GCLK0;X14Y13_InputMUX01.GCLK0;1;X14Y13_InputMUX01;;1",
    );
    set(
        &mut module,
        &["cells", "memory"],
        bram_cell(
            Some("X12Y4_BRAM"),
            "ALTA_BRAM9K",
            json!({"Clk0": "input"}),
            json!({"Clk0": [7]}),
        ),
    );
    assert_refused(routed(&module), "X13Y4_BRAM");
    set(
        &mut module,
        &["cells", "memory", "attributes", "NEXTPNR_BEL"],
        json!("X13Y4_BRAM"),
    );
    set(&mut module, &["cells", "memory", "type"], json!("BRAM9K"));
    assert_refused(routed(&module), "exact ALTA_BRAM9K");
    set(
        &mut module,
        &["cells", "memory", "type"],
        json!("ALTA_BRAM9K"),
    );
    let result = routed(&module).unwrap();
    let mut expected: BTreeSet<(String, String)> =
        BTreeSet::from([(BRAM_ROOT_EDGE.0.into(), BRAM_ROOT_EDGE.1.into())]);
    expected.extend(
        BRAM_BRANCH_EDGES
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string())),
    );
    assert_eq!(result.bram_edges, expected);
}

/// From test_clock_resources_n57a.py::test_validated_consumers_activate_generated_clock
/// (validator half: disabled clock generation with active consumers is refused)
#[test]
fn disabled_clock_generation_with_active_consumers_is_refused() {
    let mut module = hse_module(HSE_ROUTE);
    let disabled = clock_opts_with(&[("AGRV2K_NO_CLKGEN", "1")]);
    assert_refused(
        validate_routed_clock(&module, &chipdb(), &disabled, None, true),
        "AGRV2K_NO_CLKGEN",
    );
    let empty = json!({"cells": {}, "netnames": {}});
    let result = validate_routed_clock(&empty, &chipdb(), &disabled, None, true).unwrap();
    assert_eq!(result.owner_bit, None);
    // An MCU bus source closes with a direct GCLK0 root and no entry edge.
    set(
        &mut module,
        &["attributes"],
        typed_metadata("MCU_BUS_DEFAULT_V1", "MCU_BUS"),
    );
    set(
        &mut module,
        &["cells", "arbitrary_source_name"],
        json!({
            "type": "MCU_BUS_CLOCK",
            "attributes": {"NEXTPNR_BEL": "X10Y5_MCU_BUS_CLOCK"},
            "port_directions": {"CLK": "output"},
            "connections": {"CLK": [7]},
        }),
    );
    set(
        &mut module,
        &[
            "netnames",
            "renaming_has_no_authority",
            "attributes",
            "ROUTING",
        ],
        json!("GCLK0;;1;X1Y1_ClkMUX03;GCLK0.X1Y1_ClkMUX03;1"),
    );
    let result = routed(&module).unwrap();
    assert_eq!(result.source_class.as_deref(), Some("MCU_BUS"));
}

/// From test_clock_resources_n57a.py::test_unused_bram_port_b_constant_clock_is_not_a_dynamic_owner
#[test]
fn unused_bram_port_b_constant_clock_is_not_a_dynamic_owner() {
    for constant in ["0", "1"] {
        let mut module = hse_module(HSE_ROUTE);
        set(
            &mut module,
            &["cells", "memory"],
            bram_cell(
                None,
                "ALTA_BRAM9K",
                json!({"Clk0": "input", "Clk1": "input"}),
                json!({"Clk0": [7], "Clk1": [constant]}),
            ),
        );
        let result = intent(&module).unwrap();
        assert_eq!(result.owner_bit, Some(7));
        assert!(!result.bram_edges.is_empty());
        set(
            &mut module,
            &["cells", "memory", "connections", "Clk1"],
            json!([8]),
        );
        assert_refused(intent(&module), "more than one");
    }
}

/// From test_clock_resources_n57a.py::test_live_constant_bram_clock_is_not_silently_discarded
#[test]
fn live_constant_bram_clock_is_not_silently_discarded() {
    for usage in ["write", "cell_read", "top_read", "port_a"] {
        for constant in ["0", "1"] {
            let mut module = hse_module(HSE_ROUTE);
            let mut memory = bram_cell(
                None,
                "ALTA_BRAM9K",
                json!({"Clk0": "input", "Clk1": "input"}),
                json!({"Clk0": [7], "Clk1": [constant]}),
            );
            match usage {
                "write" => set(&mut memory, &["connections", "WeB"], json!(["1"])),
                "port_a" => {
                    set(&mut memory, &["connections", "Clk0"], json!([constant]));
                    set(&mut memory, &["connections", "Clk1"], json!([7]));
                }
                _ => {
                    set(&mut memory, &["connections", "DataOutB"], json!([900]));
                    set(
                        &mut memory,
                        &["port_directions", "DataOutB"],
                        json!("output"),
                    );
                    if usage == "top_read" {
                        set(
                            &mut module,
                            &["ports", "result"],
                            json!({"direction": "output", "bits": [900]}),
                        );
                    } else {
                        set(
                            &mut module,
                            &["cells", "consumer"],
                            json!({
                                "type": "sink",
                                "port_directions": {"I": "input"},
                                "connections": {"I": [900]},
                            }),
                        );
                    }
                }
            }
            set(&mut module, &["cells", "memory"], memory);
            let text = err_text(intent(&module));
            assert!(
                text.contains("not a proven unused Port B"),
                "{usage}/{constant}: {text}"
            );
        }
    }
}

/// From test_clock_resources_n57a.py::test_malformed_second_bram_clock_still_rejects
#[test]
fn malformed_second_bram_clock_still_rejects() {
    for malformed in [json!(["0", "0"]), json!(["z"]), json!([true]), json!("0")] {
        let mut module = hse_module(HSE_ROUTE);
        set(
            &mut module,
            &["cells", "memory"],
            bram_cell(
                None,
                "ALTA_BRAM9K",
                json!({"Clk0": "input", "Clk1": "input"}),
                json!({"Clk0": [7], "Clk1": malformed.clone()}),
            ),
        );
        let text = err_text(intent(&module));
        assert!(text.contains("exactly one integer"), "{malformed}: {text}");
    }
}

/// From test_clock_resources_n57a.py::test_wrong_entry_foreign_net_and_wrong_resource_class_reject
#[test]
fn wrong_entry_foreign_net_and_wrong_resource_class_reject() {
    let wrong_entry = hse_module(
        "X1Y1_ClkMUX03;GCLK0.X1Y1_ClkMUX03;5;\
         GCLK0;X14Y13_InputMUX04.GCLK0;5;X14Y13_InputMUX04;;5",
    );
    assert_refused(routed(&wrong_entry), "foreign or wrong-class");
    let wrong_class = hse_module(
        "X1Y1_ClkMUX03;GCLK0.X1Y1_ClkMUX03;5;\
         X13Y0_BufMUX05;GCLK0.X13Y0_BufMUX05;5;\
         GCLK0;X14Y13_InputMUX01.GCLK0;5;X14Y13_InputMUX01;;5",
    );
    assert_refused(routed(&wrong_class), "foreign or wrong-class");
    let mut foreign = hse_module(HSE_ROUTE);
    set(
        &mut foreign,
        &["netnames", "foreign_clock_claim"],
        json!({
            "bits": [8],
            "attributes": {"ROUTING": "X1Y1_ClkMUX04;GCLK0.X1Y1_ClkMUX04;5;GCLK0;;5"},
        }),
    );
    assert_refused(routed(&foreign), "foreign signal alias");
}

/// From test_clock_resources_n57a.py::test_internal_or_wrong_package_clock_source_rejects
#[test]
fn internal_or_wrong_package_clock_source_rejects() {
    let mut internal = hse_module_with(HSE_ROUTE, "AG32_FA", "X1Y1_SLICE1");
    set(
        &mut internal,
        &["cells", "arbitrary_source_name", "port_directions"],
        json!({"SUM": "output"}),
    );
    set(
        &mut internal,
        &["cells", "arbitrary_source_name", "connections"],
        json!({"SUM": [7]}),
    );
    assert_refused(routed(&internal), "typed source driver");
    let wrong_package = hse_module_with(HSE_ROUTE, "GENERIC_IOB", "PIN_16");
    assert_refused(routed(&wrong_package), "typed source driver");
}

fn bitgen_refuses_without_stale_output(module: Value, tag: &str, needle: &str) {
    let dir = scratch(tag);
    let routed_path = dir.join("routed.json");
    std::fs::write(
        &routed_path,
        serde_json::to_vec(&json!({"modules": {"top": module}})).unwrap(),
    )
    .unwrap();
    let stale = dir.join("stale.bin");
    std::fs::write(&stale, b"stale").unwrap();
    let result = weird_agrv2k::bitgen::to_bin(&routed_path, &stale, &data(), &Options::new());
    let text = err_text(result.map(|_| ()));
    assert!(text.contains(needle), "expected {needle:?} in {text:?}");
    assert!(!stale.exists(), "stale image survived a refusal");
    std::fs::remove_dir_all(dir).unwrap();
}

/// From test_clock_resources_n57a.py::test_direct_pack_and_bitgen_reject_incomplete_tree_before_emission
#[test]
fn bitgen_rejects_an_incomplete_clock_tree_before_emission() {
    bitgen_refuses_without_stale_output(
        hse_module("GCLK0;X14Y13_InputMUX01.GCLK0;5;X14Y13_InputMUX01;;5"),
        "incomplete",
        "incomplete",
    );
}

/// From test_clock_resources_n57a.py::test_direct_pack_and_bitgen_reject_fresh_route_without_typed_metadata
#[test]
fn bitgen_rejects_a_fresh_route_without_typed_metadata() {
    let mut module = hse_module(HSE_ROUTE);
    remove(&mut module, &["attributes"]);
    bitgen_refuses_without_stale_output(module, "untyped", "absent outside an exact legacy");
}

fn registry_row(file: &str, registry: &str) -> Map<String, Value> {
    let doc = read_json(&chipdb().join(registry));
    doc["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["routed"] == format!("qualification/{file}"))
        .unwrap_or_else(|| panic!("{file} not in {registry}"))
        .as_object()
        .unwrap()
        .clone()
}

fn row_options(row: &Map<String, Value>, extra: &[(&str, &str)]) -> Options {
    let env = row["environment"].as_object().unwrap();
    let get =
        |k: &str, d: &'static str| env.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
    let mut vars: BTreeMap<String, String> = [
        ("AGRV2K_NGCLK".to_string(), "1".to_string()),
        ("AGRV2K_CLK_SEAM".to_string(), "5".to_string()),
        ("AGRV2K_SYSCLK".to_string(), get("AGRV2K_SYSCLK", "10")),
        ("AGRV2K_HSE".to_string(), get("AGRV2K_HSE", "8")),
    ]
    .into_iter()
    .collect();
    for (k, v) in extra {
        vars.insert(k.to_string(), v.to_string());
    }
    Options::from_vars(vars)
}

const QUARANTINED: &str = "mcu_ahb_register_bank16_read_word0_gated_routed.json";
const CLEAN_LEGACY: &str = "counter8_carry_routed.json";

/// From test_clock_resources_n57a.py::test_exact_quarantine_is_dual_hash_bound_and_corpus_complete
/// (the two retained checkpoints shipped as fixtures; the full 58-artifact corpus is not)
#[test]
fn exact_legacy_quarantine_is_dual_hash_bound() {
    let row = registry_row(QUARANTINED, "clock_legacy_pack_registry.json");
    let routed_sha = row["routed_sha256"].as_str().unwrap();
    let document = read_json(&fixture(QUARANTINED));
    let opts = row_options(&row, &[]);
    let result =
        validate_routed_clock(&document, &chipdb(), &opts, Some(routed_sha), true).unwrap();
    assert!(!result.quarantined_extra_leaves.is_empty());
    assert_eq!(
        result.quarantined_bitstream_sha256.as_deref(),
        row["bitstream_sha256"].as_str()
    );

    let zero = "0".repeat(64);
    assert_refused(
        validate_routed_clock(&document, &chipdb(), &opts, Some(&zero), true),
        "exact legacy",
    );
    let mut changed = document.clone();
    set(
        &mut changed,
        &["modules", "top", "attributes", "unrelated_mutation"],
        json!("1"),
    );
    assert_refused(
        validate_routed_clock(&changed, &chipdb(), &opts, Some(routed_sha), true),
        "module mismatch",
    );

    let clean_row = registry_row(CLEAN_LEGACY, "clock_legacy_pack_registry.json");
    let clean_sha = clean_row["routed_sha256"].as_str().unwrap();
    let clean = read_json(&fixture(CLEAN_LEGACY));
    let clean_opts = row_options(&clean_row, &[]);
    let result =
        validate_routed_clock(&clean, &chipdb(), &clean_opts, Some(clean_sha), true).unwrap();
    assert!(result.owner_bit.is_some());
    assert!(result.quarantined_extra_leaves.is_empty());
    let mut changed = clean;
    set(
        &mut changed,
        &["modules", "top", "attributes", "unrelated_mutation"],
        json!("1"),
    );
    assert_refused(
        validate_routed_clock(&changed, &chipdb(), &clean_opts, Some(clean_sha), true),
        "module mismatch",
    );
}

/// From test_clock_resources_n57a.py::test_exact_quarantine_is_dual_hash_bound_and_corpus_complete
/// (quarantine table shape and its agreement with the legacy registry)
#[test]
fn legacy_quarantine_table_is_complete_and_agrees_with_the_registry() {
    let quarantine = read_json(&chipdb().join(clock_resources::LEGACY_QUARANTINE_NAME));
    let artifacts = quarantine["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 19);
    let leaves: usize = artifacts
        .iter()
        .map(|row| {
            quarantine["leaf_sets"][row["leaf_set"].as_str().unwrap()]
                .as_array()
                .unwrap()
                .len()
        })
        .sum();
    assert_eq!(leaves, 440);
    let registry = read_json(&chipdb().join("clock_legacy_pack_registry.json"));
    let by_hash: BTreeMap<&str, &Value> = registry["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["routed_sha256"].as_str().unwrap(), row))
        .collect();
    let mut matched = 0;
    let mut matched_leaves = 0;
    for row in artifacts {
        if let Some(pack) = by_hash.get(row["routed_sha256"].as_str().unwrap()) {
            assert_eq!(row["bitstream_sha256"], pack["bitstream_sha256"]);
            matched += 1;
            matched_leaves += quarantine["leaf_sets"][row["leaf_set"].as_str().unwrap()]
                .as_array()
                .unwrap()
                .len();
        }
    }
    // 15 of the 58 corpus artifacts are quarantined with 432 extra leaves; the remaining four
    // rows (8 leaves) are the packaged pack-only profiles.
    assert_eq!(matched, 15);
    assert_eq!(matched_leaves, 432);
}

// ---------------------------------------------------------------------------------------------
// test_legacy_clock_runtime_registry.py

/// From test_legacy_clock_runtime_registry.py::test_packaged_clock_registry_is_exact_source_derivative
#[test]
fn packaged_legacy_clock_registry_has_58_artifacts() {
    let registry = read_json(&chipdb().join("clock_legacy_pack_registry.json"));
    assert_eq!(registry["artifacts"].as_array().unwrap().len(), 58);
    assert_eq!(registry["schema"], 1);
    assert_eq!(
        registry["hash_mode"],
        "routed-sha256-lf-v1+bitstream-sha256-binary-v1"
    );
}

/// From test_legacy_clock_runtime_registry.py::test_runtime_admission_is_dual_hash_bound_and_fails_on_registry_drift
#[test]
fn legacy_clock_admission_is_dual_hash_bound_and_fails_on_registry_drift() {
    let row = registry_row(CLEAN_LEGACY, "clock_legacy_pack_registry.json");
    let routed_sha = row["routed_sha256"].as_str().unwrap().to_string();
    let document = read_json(&fixture(CLEAN_LEGACY));
    let opts = row_options(&row, &[]);
    let dir = scratch("registry");
    for name in [
        "clock_source_profiles_l48.csv",
        "clock_legacy_extra_leaves.json",
        "clock_legacy_pack_registry.json",
        "retained_pre_owner_v1.json",
    ] {
        std::fs::copy(chipdb().join(name), dir.join(name)).unwrap();
    }
    let validate = |doc: &Value| validate_routed_clock(doc, &dir, &opts, Some(&routed_sha), true);
    assert_eq!(
        validate(&document)
            .unwrap()
            .quarantined_bitstream_sha256
            .as_deref(),
        row["bitstream_sha256"].as_str()
    );
    let mut mutated = document.clone();
    set(
        &mut mutated,
        &["modules", "top", "attributes", "unrelated_mutation"],
        json!("1"),
    );
    assert_refused(validate(&mutated), "module mismatch");
    let mut raw = std::fs::read(chipdb().join("clock_legacy_pack_registry.json")).unwrap();
    raw.push(b' ');
    std::fs::write(dir.join("clock_legacy_pack_registry.json"), raw).unwrap();
    assert_refused(validate(&document), "registry digest drifted");
    std::fs::remove_dir_all(dir).unwrap();
}

// ---------------------------------------------------------------------------------------------
// test_congestion_marginal_edges.py

const BOARD_PIPS: [&str; 6] = [
    "X20Y12_RMUX53.X20Y12_IMUX05",
    "X20Y12_RMUX65.X20Y12_IMUX19",
    "X20Y12_RMUX77.X20Y12_IMUX19",
    "X20Y12_RMUX59.X20Y12_IMUX19",
    "X20Y12_RMUX29.X20Y12_IMUX19",
    "X20Y12_RMUX71.X20Y12_IMUX19",
];
const LFSR_SHAPE_PIP: &str = "X16Y5_RMUX02.X16Y9_RMUX18";
const RAM_PAIR_PIPS: [&str; 2] = ["X16Y5_RMUX31.X19Y5_RMUX40", "X19Y3_RMUX02.X19Y5_RMUX13"];
const AFEXE_BOARD_PIP: &str = "X16Y3_RMUX57.X16Y4_RMUX34";

type EdgeTuple = (String, String, String, String, String, String);

fn edge_tuple(edge: &str) -> EdgeTuple {
    let (src, dst) = edge.split_once("->").unwrap();
    let (sr, sxy) = src.split_once('@').unwrap();
    let (sx, sy) = sxy.split_once(',').unwrap();
    let (dr, dxy) = dst.split_once('@').unwrap();
    let (dx, dy) = dxy.split_once(',').unwrap();
    (
        sr.into(),
        sx.into(),
        sy.into(),
        dr.into(),
        dx.into(),
        dy.into(),
    )
}

fn edges(name: &str) -> BTreeSet<EdgeTuple> {
    let table = Table::read(&chipdb().join(name)).unwrap();
    if table.has_column("edge") {
        table.rows().map(|r| edge_tuple(r.s("edge"))).collect()
    } else {
        table
            .rows()
            .map(|r| {
                (
                    r.s("src_res").into(),
                    r.s("src_x").into(),
                    r.s("src_y").into(),
                    r.s("dst_res").into(),
                    r.s("dst_x").into(),
                    r.s("dst_y").into(),
                )
            })
            .collect()
    }
}

fn congestion_rows() -> Vec<BTreeMap<String, String>> {
    let table = Table::read(&chipdb().join("congestion_marginal_edges.csv")).unwrap();
    let header = table.header.clone();
    table
        .rows()
        .map(|r| {
            header
                .iter()
                .map(|h| (h.clone(), r.s(h).to_string()))
                .collect()
        })
        .collect()
}

fn net_doc(nets: &[(&str, &str)]) -> Value {
    let netnames: Map<String, Value> = nets
        .iter()
        .map(|(name, routing)| {
            (
                name.to_string(),
                json!({"attributes": {"ROUTING": routing}}),
            )
        })
        .collect();
    json!({"modules": {"top": {"netnames": netnames}}})
}

fn single_pip_doc(pip: &str) -> Value {
    net_doc(&[("n", &format!("W0;{pip};1;W1;;1"))])
}

fn check(document: &Value) -> anyhow::Result<()> {
    congestion::validate_document(document, &chipdb(), None)
}

/// From test_congestion_marginal_edges.py::test_congestion_marginal_edges_file_has_the_board_confirmed_pips
#[test]
fn congestion_table_has_the_six_board_confirmed_x20y12_pips() {
    let rows: Vec<_> = congestion_rows()
        .into_iter()
        .filter(|r| r["source"].starts_with("board_congestion_"))
        .collect();
    assert_eq!(rows.len(), 6);
    let mut found = BTreeSet::new();
    for row in &rows {
        assert_eq!(row["tile"], "X20Y12");
        assert_eq!(row["source"], "board_congestion_20260925");
        assert!(!row["evidence"].is_empty() && !row["note"].is_empty());
        found.insert(edge_tuple(&row["edge"]));
    }
    let expected: BTreeSet<EdgeTuple> = [
        "53:IMUX05",
        "65:IMUX19",
        "77:IMUX19",
        "59:IMUX19",
        "29:IMUX19",
        "71:IMUX19",
    ]
    .iter()
    .map(|s| {
        let (src, dst) = s.split_once(':').unwrap();
        edge_tuple(&format!("RMUX{src}@20,12->{dst}@20,12"))
    })
    .collect();
    assert_eq!(found, expected);
}

/// From test_congestion_marginal_edges.py::test_congestion_marginal_edges_are_not_conflated_with_silicon_dead
#[test]
fn congestion_edges_are_disjoint_from_silicon_dead_and_carry_positive_evidence() {
    let dead = edges("dead_edges_silicon.csv");
    let congestion = edges("congestion_marginal_edges.csv");
    assert!(dead.is_disjoint(&congestion));
    let mut positive = edges("ring_witness_conduction.csv");
    positive.extend(edges("corpus_conduction.csv"));
    for row in congestion_rows() {
        if row["source"].starts_with("board_congestion_") {
            assert!(
                positive.contains(&edge_tuple(&row["edge"])),
                "{}",
                row["edge"]
            );
        }
    }
}

/// From test_congestion_marginal_edges.py::test_pip_names_convert_edge_csv_to_routed_json_spelling
#[test]
fn congestion_pips_use_routed_json_spelling() {
    let sources = congestion::pip_sources(&chipdb(), None).unwrap();
    let board: BTreeSet<&str> = sources
        .iter()
        .filter(|(_, s)| s.starts_with("board_congestion_"))
        .map(|(p, _)| p.as_str())
        .collect();
    assert_eq!(board, BTreeSet::from(BOARD_PIPS));
}

/// From test_congestion_marginal_edges.py::test_clean_module_passes
#[test]
fn clean_routed_module_passes_the_congestion_check() {
    check(&net_doc(&[(
        "safe_net",
        "W0;X20Y12_RMUX47.X20Y12_IMUX05;1;W1;;1",
    )]))
    .unwrap();
}

/// From test_congestion_marginal_edges.py::test_module_using_a_banned_pip_is_refused
#[test]
fn module_using_a_banned_pip_is_refused_naming_net_and_pip() {
    let text = err_text(check(&net_doc(&[(
        "hb[0]",
        "W0;X17Y12_RMUX15.X20Y12_RMUX53;1;W1;X20Y12_RMUX53.X20Y12_IMUX05;1;W2;;1",
    )])));
    assert!(text.contains("hb[0]"), "{text}");
    assert!(text.contains("X20Y12_RMUX53.X20Y12_IMUX05"), "{text}");
}

/// From test_congestion_marginal_edges.py::test_all_banned_pips_are_individually_caught
#[test]
fn every_board_confirmed_pip_is_individually_refused() {
    for pip in BOARD_PIPS {
        assert!(check(&single_pip_doc(pip)).is_err(), "{pip} not refused");
    }
}

/// From test_congestion_marginal_edges.py::test_known_good_sources_into_the_same_terminals_are_not_banned
#[test]
fn known_good_sources_into_the_same_terminals_are_admitted() {
    for pip in ["X20Y12_RMUX83.X20Y12_IMUX19", "X20Y12_RMUX47.X20Y12_IMUX05"] {
        check(&single_pip_doc(pip)).unwrap();
    }
}

/// From test_congestion_marginal_edges.py::test_document_wrapper_requires_modules_top
#[test]
fn congestion_check_requires_modules_top() {
    assert_refused(
        check(&json!({"modules": {}})),
        "routed document requires exact modules['top']",
    );
}

/// From test_congestion_marginal_edges.py::test_unproven_shape_and_board_pair_rows_are_present_and_labelled
#[test]
fn refusal_classes_are_present_counted_and_labelled() {
    let rows = congestion_rows();
    let mut classes: BTreeMap<String, Vec<&BTreeMap<String, String>>> = BTreeMap::new();
    for row in &rows {
        assert!(!row["evidence"].is_empty() && !row["note"].is_empty());
        edge_tuple(&row["edge"]);
        classes.entry(row["source"].clone()).or_default().push(row);
    }
    assert_eq!(
        classes.keys().collect::<Vec<_>>(),
        [
            "afexe_absent_20260929",
            "afexe_absent_board_20260929",
            "afexe_codeword_conflict_20260930",
            "board_congestion_20260925",
            "board_pair_20260929",
            "unproven_shape_20260929",
        ]
    );
    assert_eq!(classes["afexe_codeword_conflict_20260930"].len(), 6);
    assert_eq!(classes["afexe_absent_20260929"].len(), 9);
    let mut board: Vec<&str> = classes["afexe_absent_board_20260929"]
        .iter()
        .map(|r| r["edge"].as_str())
        .collect();
    board.sort();
    let mut expected = vec![
        "RMUX57@16,3->RMUX34@16,4",
        "RMUX14@14,1->RMUX61@14,2",
        "RMUX03@14,6->RMUX15@14,6",
        "RMUX25@11,4->RMUX00@11,1",
        "RMUX25@12,4->RMUX01@12,4",
    ];
    expected.sort();
    assert_eq!(board, expected);
    assert_eq!(classes["unproven_shape_20260929"].len(), 2416);
    assert_eq!(classes["board_pair_20260929"].len(), 207);
    let unique: BTreeSet<&str> = rows.iter().map(|r| r["edge"].as_str()).collect();
    assert_eq!(unique.len(), rows.len(), "duplicate edges");
    let sources = congestion::pip_sources(&chipdb(), None).unwrap();
    assert_eq!(sources[LFSR_SHAPE_PIP], "unproven_shape_20260929");
    for pip in RAM_PAIR_PIPS {
        assert_eq!(sources[pip], "board_pair_20260929");
    }
}

/// From test_congestion_marginal_edges.py::test_refusal_edges_use_routed_pip_spelling
#[test]
fn refusal_edges_spell_mux_indices_with_two_digits() {
    for row in congestion_rows() {
        let (src, _, _, dst, _, _) = edge_tuple(&row["edge"]);
        for name in [src, dst] {
            let digits = name.trim_start_matches(|c: char| c.is_ascii_alphabetic());
            assert!(digits.len() >= 2, "{}", row["edge"]);
        }
    }
}

/// From test_congestion_marginal_edges.py::test_no_shipped_qualified_routed_image_uses_a_refused_pip
/// (over the retained checkpoints shipped as fixtures here)
#[test]
fn shipped_qualified_checkpoints_use_no_refused_pip() {
    let dir = fixture("");
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            check(&read_json(&path)).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            count += 1;
        }
    }
    assert!(count > 0);
}

/// From test_congestion_marginal_edges.py::test_x13_terminal_shapes_are_not_refused_by_shape
#[test]
fn x13_non_rmux_terminals_are_not_refused_by_shape() {
    for row in congestion_rows() {
        if row["source"] != "unproven_shape_20260929" {
            continue;
        }
        let (_, _, _, dst, dx, _) = edge_tuple(&row["edge"]);
        assert!(dx != "13" || dst.starts_with("RMUX"), "{}", row["edge"]);
    }
}

/// From test_congestion_marginal_edges.py::test_refusal_message_names_the_evidence_class
#[test]
fn refusal_message_names_the_evidence_class() {
    for (pip, needle) in [
        (LFSR_SHAPE_PIP, "never-proven pip shape"),
        (
            RAM_PAIR_PIPS[0],
            "same-placement pass/fail board comparison",
        ),
        (
            "X20Y12_RMUX53.X20Y12_IMUX05",
            "board-confirmed congestion-marginal",
        ),
        (
            AFEXE_BOARD_PIP,
            "unknown to the vendor router and board-proven wrong",
        ),
    ] {
        let text = err_text(check(&single_pip_doc(pip)));
        assert!(text.contains(needle), "{pip}: {text}");
    }
}

/// From test_congestion_marginal_edges.py::test_every_attempt_is_bounded_unless_the_user_set_a_limit
#[test]
fn default_attempt_timeout_is_300_seconds() {
    assert_eq!(weird_agrv2k::build::DEFAULT_ATTEMPT_SECONDS, 300.0);
}

// ---------------------------------------------------------------------------------------------
// test_retained_replay.py

const REPLAY_FIXTURES: [&str; 3] = [
    "tff_L48_freq100_routed.json",
    "input_pin12_to_pin16_routed.json",
    "pad_pair_pin16_pin13_routed.json",
];
const READ_WORD0: (&str, &str) = (
    "mcu-ahb-bank16-read-word0",
    "mcu_ahb_register_bank16_read_word0_gated_routed.json",
);
const SCRATCH4: (&str, &str) = (
    "mcu-ahb-bank16-public-scratch4",
    "mcu_ahb_register_bank16_public_scratch4_routed.json",
);

fn top_module(path: &Path) -> Map<String, Value> {
    let document = read_json(path);
    special_routes::physical_top_module(&document)
        .unwrap()
        .clone()
}

fn replay_options(row: &Map<String, Value>, extra: &[(&str, &str)]) -> Options {
    let mut vars: BTreeMap<String, String> = row["environment"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| {
            (
                retained::current_option_name(k),
                v.as_str().unwrap().to_string(),
            )
        })
        .collect();
    vars.insert("AGRV2K_RETAINED_REPLAY".into(), "pre-owner-v1".into());
    for (k, v) in extra {
        vars.insert(k.to_string(), v.to_string());
    }
    Options::from_vars(vars)
}

fn crlf_copy(source: &Path, dir: &Path) -> PathBuf {
    let raw = std::fs::read(source).unwrap();
    let lf = String::from_utf8(raw).unwrap().replace("\r\n", "\n");
    let path = dir.join("checkout.json");
    std::fs::write(&path, lf.replace('\n', "\r\n")).unwrap();
    path
}

/// From test_retained_replay.py::test_exact_original_checkpoint
#[test]
fn replay_authenticates_exact_original_checkpoints_and_crlf_copies() {
    let dir = scratch("replay_crlf");
    for name in REPLAY_FIXTURES {
        let row = registry_row(name, "retained_pre_owner_v1.json");
        let source = fixture(name);
        let module = top_module(&source);
        let options = replay_options(&row, &[]);
        let expected = row["bitstream_sha256"].as_str().map(str::to_string);
        assert_eq!(
            retained::authenticate_replay(&options, &source, &module, &chipdb()).unwrap(),
            expected,
            "{name}"
        );
        let crlf = crlf_copy(&source, &dir);
        assert_eq!(
            retained::authenticate_replay(&options, &crlf, &module, &chipdb()).unwrap(),
            expected,
            "{name} (CRLF)"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// From test_retained_replay.py::test_reject_modified_checkpoint_and_options
#[test]
fn replay_rejects_modified_checkpoint_module_and_environment() {
    let name = REPLAY_FIXTURES[0];
    let row = registry_row(name, "retained_pre_owner_v1.json");
    let source = fixture(name);
    let module = top_module(&source);
    let dir = scratch("replay_edit");
    let changed = dir.join("edited.json");
    let mut raw = std::fs::read(&source).unwrap();
    raw.push(b' ');
    std::fs::write(&changed, raw).unwrap();
    let options = replay_options(&row, &[]);
    assert_refused(
        retained::authenticate_replay(&options, &changed, &module, &chipdb()),
        "exact authenticated",
    );
    assert_refused(
        retained::authenticate_replay(
            &replay_options(&row, &[("AGRV2K_HSE", "7")]),
            &source,
            &module,
            &chipdb(),
        ),
        "environment mismatch",
    );
    let mut altered = module.clone();
    altered
        .entry("attributes")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .unwrap()
        .insert("unexpected".into(), json!(1));
    assert_refused(
        retained::authenticate_replay(&options, &source, &altered, &chipdb()),
        "exact authenticated",
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// From test_retained_replay.py::test_default_and_unknown_version
#[test]
fn replay_is_off_by_default_and_refuses_unknown_versions() {
    let module = Map::new();
    assert_eq!(
        retained::authenticate_replay(
            &Options::new(),
            Path::new("/nonexistent"),
            &module,
            Path::new("/nonexistent")
        )
        .unwrap(),
        None
    );
    assert_refused(
        retained::enabled(&opts(&[("AGRV2K_RETAINED_REPLAY", "anything")])),
        "unknown retained",
    );
}

/// From test_retained_replay.py::test_clock_replay_selection_accepts_mapping_and_engine_options
/// and test_qualified_replay_rejects_unknown_and_legacy_mode_combination
#[test]
fn replay_mode_selection_is_closed_and_exclusive() {
    assert_eq!(retained::selected_profile(&Options::new()).unwrap(), None);
    assert_eq!(
        retained::selected_profile(&opts(&[("AGRV2K_RETAINED_REPLAY", "pre-owner-v1")]))
            .unwrap()
            .as_deref(),
        Some("pre-owner-v1")
    );
    let qualified = opts(&[("AGRV2K_QUALIFIED_RETAINED_REPLAY", READ_WORD0.0)]);
    assert_eq!(
        retained::selected_profile(&qualified).unwrap().as_deref(),
        Some(READ_WORD0.0)
    );
    assert!(retained::enabled(&qualified).unwrap());
    for unknown in ["unknown", "arbitrary"] {
        assert_refused(
            retained::selected_profile(&opts(&[("AGRV2K_QUALIFIED_RETAINED_REPLAY", unknown)])),
            "unknown qualified",
        );
    }
    assert_refused(
        retained::selected_profile(&opts(&[
            ("AGRV2K_RETAINED_REPLAY", "pre-owner-v1"),
            ("AGRV2K_QUALIFIED_RETAINED_REPLAY", READ_WORD0.0),
        ])),
        "mutually exclusive",
    );
}

/// From test_retained_replay.py::test_qualified_profile_replay_binds_only_its_exact_checkpoint
#[test]
fn qualified_profile_replay_binds_only_its_exact_checkpoint() {
    for ((profile, file), (wrong, _)) in [(READ_WORD0, SCRATCH4), (SCRATCH4, READ_WORD0)] {
        let row = registry_row(file, "retained_pre_owner_v1.json");
        let routed_sha = row["routed_sha256"].as_str().unwrap();
        let image = row["bitstream_sha256"].as_str().map(str::to_string);
        let source = fixture(file);
        let module = top_module(&source);
        let options = clock_opts_with(&[("AGRV2K_QUALIFIED_RETAINED_REPLAY", profile)]);
        assert_eq!(
            retained::authenticate_replay(&options, &source, &module, &chipdb()).unwrap(),
            image,
            "{profile}"
        );
        let module_value = Value::Object(module.clone());
        let validation =
            validate_routed_clock(&module_value, &chipdb(), &options, Some(routed_sha), true)
                .unwrap();
        assert_eq!(validation.quarantined_bitstream_sha256, image, "{profile}");
        let wrong_options = clock_opts_with(&[("AGRV2K_QUALIFIED_RETAINED_REPLAY", wrong)]);
        assert_refused(
            retained::authenticate_replay(&wrong_options, &source, &module, &chipdb()),
            "does not bind this checkpoint/image pair",
        );
        let mut altered = module_value.clone();
        set(&mut altered, &["attributes", "altered"], json!(1));
        assert_refused(
            validate_routed_clock(&altered, &chipdb(), &options, Some(routed_sha), true),
            "exact authenticated checkpoint",
        );
    }
}

/// From test_retained_replay.py::test_registry_tamper
#[test]
fn replay_registry_tamper_is_refused() {
    let dir = scratch("replay_tamper");
    let mut raw = std::fs::read(chipdb().join("retained_pre_owner_v1.json")).unwrap();
    raw.push(b' ');
    std::fs::write(dir.join("retained_pre_owner_v1.json"), raw).unwrap();
    assert_refused(
        retained::authenticate_replay(
            &opts(&[("AGRV2K_RETAINED_REPLAY", "pre-owner-v1")]),
            Path::new("/nonexistent"),
            &Map::new(),
            &dir,
        ),
        "digest mismatch",
    );
    std::fs::remove_dir_all(dir).unwrap();
}

// ---------------------------------------------------------------------------------------------
// test_retained_routing.py

const SERV_PIP: &str = "X18Y3_RMUX27.X18Y6_RMUX20";

/// `(destination (x, y, index), source (x, y, index), selector pair)` of an RMUX edge.
type CleanRow = ((i64, i64, i64), (i64, i64, i64), (u8, u8));

fn clean_edges(rows: &[CleanRow]) -> CleanEdges {
    let mut clean = CleanEdges::default();
    clean.families.intern(b"RMUX").unwrap();
    for &((dx, dy, di), (sx, sy, si), pair) in rows {
        let key = clean.key(dx, dy, "RMUX", di, "RMUX", sx, sy, si).unwrap();
        clean.map.insert(key, pair);
    }
    clean
}

/// `retained_routing.withdrawn_pips`.
fn withdrawn(pips: &[&str], clean: &CleanEdges) -> BTreeSet<String> {
    let relative = relative_edges(clean, false);
    let conflicts = rmux_identity_conflicts(clean, &relative);
    pips.iter()
        .filter(|pip| {
            let (source, destination) = pip.split_once('.').unwrap();
            nonportable_translation(clean, &conflicts, source, destination)
        })
        .map(|pip| pip.to_string())
        .collect()
}

fn authenticate(
    pips: &[&str],
    clean: &CleanEdges,
    path: &Path,
    module: &Map<String, Value>,
    options: &Options,
) -> anyhow::Result<(BTreeSet<String>, Option<String>)> {
    retained::authenticate_routing(withdrawn(pips, clean), path, module, options)
}

/// From test_retained_routing.py::test_other_withdrawn_translations_refused_before_resolving
/// (the routing-feature `prepare` guard needs the full selector table set and is not repeated)
#[test]
fn other_withdrawn_translations_are_refused_before_resolving() {
    let pips = [
        "X18Y2_RMUX27.X18Y5_RMUX20",
        "X14Y11_RMUX07.X14Y12_RMUX46",
        "X14Y7_RMUX15.X14Y7_RMUX69",
        "X14Y11_RMUX87.X14Y12_RMUX59",
        "X19Y12_RMUX03.X20Y12_RMUX14",
        "X17Y9_RMUX50.X17Y10_RMUX08",
        "X17Y10_RMUX69.X17Y10_RMUX86",
        "X17Y10_RMUX86.X17Y10_RMUX57",
        "X15Y9_RMUX87.X15Y9_RMUX68",
        "X19Y12_RMUX92.X19Y11_RMUX74",
        "X18Y10_RMUX93.X19Y10_RMUX87",
        "X17Y10_RMUX69.X17Y10_RMUX87",
        "X17Y9_RMUX33.X18Y9_RMUX39",
        "X18Y10_RMUX69.X18Y9_RMUX83",
        "X18Y10_RMUX85.X18Y9_RMUX65",
        "X19Y10_RMUX61.X18Y10_RMUX54",
        "X19Y8_RMUX31.X18Y8_RMUX25",
        "X20Y9_RMUX49.X20Y9_RMUX07",
        "X17Y10_RMUX92.X17Y9_RMUX81",
    ];
    let clean = CleanEdges::default();
    for pip in pips {
        assert_refused(
            authenticate(
                &[pip],
                &clean,
                Path::new("/nonexistent"),
                &Map::new(),
                &Options::new(),
            ),
            "withdrawn selector translation",
        );
    }
    assert!(NONPORTABLE_RELATIVE_KEYS.len() >= pips.len());
}

/// From test_retained_routing.py::test_no_exception_for_changed_checkpoint_module_or_environment
/// (the changed-checkpoint case; the SERV checkpoint itself is 713 KB and not shipped)
#[test]
fn serv_translation_without_its_exact_checkpoint_is_refused() {
    let clean = CleanEdges::default();
    let source = fixture(REPLAY_FIXTURES[0]);
    let module = top_module(&source);
    let options = Options::from_vars([
        ("AGRV2K_DIRECT_D", "1"),
        ("AGRV2K_HSE", "8"),
        ("AGRV2K_LEFT_PAD_OUT", "1"),
        ("AGRV2K_SYSCLK", "25"),
    ]);
    assert_refused(
        authenticate(&[SERV_PIP], &clean, &source, &module, &options),
        "exact retained checkpoint",
    );
}

/// From test_retained_routing.py::test_exact_observation_remains_admitted_without_replay
#[test]
fn exact_observation_remains_admitted_without_replay() {
    let clean = clean_edges(&[((13, 4, 20), (13, 1, 27), (2, 9))]);
    assert_eq!(
        authenticate(
            &["X13Y1_RMUX27.X13Y4_RMUX20"],
            &clean,
            Path::new("/nonexistent"),
            &Map::new(),
            &Options::new(),
        )
        .unwrap(),
        (BTreeSet::new(), None)
    );
}

/// From test_retained_routing.py::test_batch_identity_check_indexes_once_without_reusing_changed_evidence
/// (the call-count half is a Python mechanic and is not ported)
#[test]
fn identity_conflict_withdraws_until_an_exact_observation_exists() {
    let contested = "X16Y5_RMUX19.X16Y4_RMUX95";
    let mut rows = vec![
        ((15, 2, 95), (15, 3, 19), (6, 9)),
        ((16, 4, 95), (16, 8, 67), (6, 9)),
    ];
    let clean = clean_edges(&rows);
    assert_eq!(
        withdrawn(&[contested; 64], &clean),
        BTreeSet::from([contested.to_string()])
    );
    assert_refused(
        authenticate(
            &[contested],
            &clean,
            Path::new("/nonexistent"),
            &Map::new(),
            &Options::new(),
        ),
        "exact retained checkpoint",
    );
    rows.push(((16, 4, 95), (16, 5, 19), (6, 9)));
    let clean = clean_edges(&rows);
    assert_eq!(
        authenticate(
            &[contested],
            &clean,
            Path::new("/nonexistent"),
            &Map::new(),
            &Options::new(),
        )
        .unwrap(),
        (BTreeSet::new(), None)
    );
}
