//! Behaviour carried over from the reference engine's `test_uarch_special_routes.py`: the typed L48
//! left-output special routes, checked when the database loads, on import,
//! before and after routing.

#![allow(clippy::needless_range_loop)]

use crate::agrv2k_b_support as support;

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use support::*;
use weird_agrv2k::Options;
use weird_agrv2k::validate::special_routes::{Catalog, load_catalog, load_validated_routed_json};

/// `(source_bel, source_port, sink_bel)` of each lane.
const LANES: [(&str, &str, &str); 4] = [
    ("X14Y11_SLICE4", "Q", "X0Y4_IOB0"),
    ("X14Y11_SLICE5", "Q", "X0Y4_IOB1"),
    ("X14Y11_SLICE6", "Q", "X0Y4_IOB2"),
    ("X14Y11_SLICE7", "Q", "X0Y4_IOB3"),
];

fn catalog() -> Catalog {
    load_catalog(&chipdb()).unwrap()
}

fn base() -> PathBuf {
    devdb("strict_pcf")
}

fn physical_env() -> Vec<(String, String)> {
    vec![
        ("AGRV2K_DEVICE".into(), "AGRV2KL48".into()),
        ("AGRV2K_PHYSICAL_IO".into(), "1".into()),
        ("AGRV2K_LEFT_PAD_OUT".into(), "1".into()),
        (
            "AGRV2K_SPECIAL_ROUTE_DEVDB".into(),
            base().to_string_lossy().into_owned(),
        ),
    ]
}

fn run_on(devdb: &Path, document: &Value, stages: Stages, extra: &[(&str, &str)]) -> Run {
    let mut vars: Vec<(&str, String)> = vec![];
    let pe = physical_env();
    for (k, v) in &pe {
        vars.push((k.as_str(), v.clone()));
    }
    let mut all: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
    all.extend_from_slice(extra);
    pnr(devdb, document, env(&all), &stages)
}

fn run(document: &Value, stages: Stages) -> Run {
    run_on(&base(), document, stages, &[])
}

fn import_only() -> Stages {
    Stages::full().no_pack().no_place().no_route_()
}

fn import_and_route() -> Stages {
    Stages::full().no_pack().no_place()
}

fn empty() -> Value {
    json!({"modules": {"top": {"attributes": {"top": 1}, "ports": {}, "cells": {}, "netnames": {}}}})
}

fn module(doc: &mut Value) -> &mut Map<String, Value> {
    doc["modules"]["top"].as_object_mut().unwrap()
}

fn bel_of(cell: &Value) -> Option<&str> {
    cell["attributes"]
        .get("NEXTPNR_BEL")
        .and_then(Value::as_str)
}

fn driver_name(doc: &Value, lane: usize) -> String {
    doc["modules"]["top"]["cells"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, c)| bel_of(c) == Some(LANES[lane].0))
        .unwrap()
        .0
        .clone()
}

fn lane_bit(doc: &Value, lane: usize) -> Value {
    let d = driver_name(doc, lane);
    doc["modules"]["top"]["cells"][&d]["connections"][LANES[lane].1][0].clone()
}

fn lane_net(doc: &mut Value, lane: usize) -> &mut Value {
    let bit = lane_bit(doc, lane);
    module(doc)["netnames"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .find(|n| n["bits"].as_array().is_some_and(|b| b.contains(&bit)))
        .unwrap()
}

/// `_retained_document`.
fn retained(active: &[usize], routed: bool, authenticated: bool) -> Value {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/parity/agrv2k_b/special/pad_uarch_left_edge_outputs_routed.json"),
    )
    .unwrap();
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    let cat = catalog();
    module(&mut doc)["ports"] = json!({});
    {
        let cells = module(&mut doc)["cells"].as_object_mut().unwrap();
        let names: Vec<String> = cells.keys().cloned().collect();
        for name in names {
            let bel = bel_of(&cells[&name]).map(str::to_string);
            if (0..4).any(|l| bel.as_deref() == Some(LANES[l].2) && !active.contains(&l)) {
                cells.shift_remove(&name);
            }
        }
    }
    let mut replacement = 900000i64;
    for lane in 0..4 {
        if !active.contains(&lane) {
            continue;
        }
        let bit = lane_bit(&doc, lane);
        let cells = module(&mut doc)["cells"].as_object_mut().unwrap();
        for cell in cells.values_mut() {
            if bel_of(cell) == Some(LANES[lane].2) {
                continue;
            }
            let dirs = cell["port_directions"].clone();
            let Some(conns) = cell["connections"].as_object_mut() else {
                continue;
            };
            for (port, bits) in conns.iter_mut() {
                let dir = dirs.get(port).and_then(Value::as_str);
                if !matches!(dir, Some("input" | "inout")) {
                    continue;
                }
                let list = bits.as_array_mut().unwrap();
                if list.contains(&bit) {
                    for item in list.iter_mut() {
                        if *item == bit {
                            *item = json!(replacement);
                        }
                    }
                    replacement += 1;
                }
            }
        }
        if routed {
            let edges = &cat.lanes[lane].edges;
            let mut triples = vec![edges[0].0.clone(), String::new(), "1".into()];
            for (src, dst) in edges {
                triples.extend([dst.clone(), format!("{src}.{dst}"), "5".into()]);
            }
            lane_net(&mut doc, lane)["attributes"]["ROUTING"] = json!(triples.join(";"));
        }
    }
    if !routed {
        for net in module(&mut doc)["netnames"]
            .as_object_mut()
            .unwrap()
            .values_mut()
        {
            if let Some(a) = net["attributes"].as_object_mut() {
                a.shift_remove("ROUTING");
            }
        }
    }
    if authenticated {
        let attrs = module(&mut doc)["attributes"].as_object_mut().unwrap();
        for (k, v) in [
            ("AGRV2K_SPECIAL_ROUTE_SCHEMA", "1"),
            ("AGRV2K_SPECIAL_ROUTE_CLASS", "L48_LEFT_OUTPUT"),
            ("AGRV2K_SPECIAL_ROUTE_VERSION", "v1"),
            ("AGRV2K_SPECIAL_ROUTE_DEVICE", "AGRV2KL48"),
            ("AGRV2K_SPECIAL_ROUTE_PACKAGE", "L48"),
            ("AGRV2K_SPECIAL_ROUTE_PROFILE", "physical-io"),
            ("AGRV2K_SPECIAL_ROUTE_ENABLED", "1"),
            ("AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256", cat.digest.as_str()),
        ] {
            attrs.insert(k.into(), json!(v));
        }
        for lane in 0..4 {
            if !active.contains(&lane) {
                continue;
            }
            let d = driver_name(&doc, lane);
            let a = module(&mut doc)["cells"][&d]["attributes"]
                .as_object_mut()
                .unwrap();
            a.insert(
                "AGRV2K_SPECIAL_ROUTE_CLASS".into(),
                json!("L48_LEFT_OUTPUT"),
            );
            a.insert("AGRV2K_SPECIAL_ROUTE_VERSION".into(), json!("v1"));
            a.insert("AGRV2K_SPECIAL_ROUTE_LANE".into(), json!(lane.to_string()));
            a.insert(
                "AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256".into(),
                json!(cat.digest),
            );
        }
    }
    doc
}

fn all_lanes() -> Value {
    retained(&[0, 1, 2, 3], true, true)
}

fn remove_route_edge(doc: &mut Value, lane: usize, edge: &(String, String)) {
    let net = lane_net(doc, lane);
    let parts: Vec<String> = net["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .split(';')
        .map(str::to_string)
        .collect();
    let pip = format!("{}.{}", edge.0, edge.1);
    let mut kept = vec![];
    let mut removed = 0;
    for chunk in parts.chunks(3) {
        if chunk[1] == pip {
            removed += 1;
        } else {
            kept.extend_from_slice(chunk);
        }
    }
    assert_eq!(removed, 1);
    net["attributes"]["ROUTING"] = json!(kept.join(";"));
}

fn validate(doc: &Value, phase: &str) -> anyhow::Result<()> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(
        format!(
            "parity-agrv2k_b-special-{}-{:?}.json",
            std::process::id(),
            std::thread::current().id()
        )
        .replace(['(', ')'], ""),
    );
    std::fs::write(&path, serde_json::to_vec(doc).unwrap()).unwrap();
    let options = Options::from_vars(physical_env());
    let b = base();
    let result = load_validated_routed_json(
        &path,
        phase,
        &chipdb(),
        &options,
        Some(&b.to_string_lossy()),
    );
    let _ = std::fs::remove_file(&path);
    result.map(|_| ())
}

#[track_caller]
fn refused_at_init(devdb: &DevdbVariant, text: &str) {
    let r = run_on(&devdb.0, &empty(), import_only(), &[]);
    r.assert_fails_with(text);
}

// ---------------------------------------------------------------- catalog checks at init

/// From test_uarch_special_routes.py::test_direct_nextpnr_rejects_graph_valid_catalog_row_drift_at_init
#[test]
fn graph_valid_catalog_row_drift_is_rejected_at_init() {
    let v = DevdbVariant::edit_csv(&base(), "dev_special_routes.csv", |rows| {
        let mut changed = 0;
        for row in rows.iter_mut().skip(1) {
            if row[6] == "0" && row[12] == "2" {
                assert_eq!(row[13..15], ["X15Y11_RMUX44", "X15Y8_RMUX80"]);
                row[14] = "X15Y7_RMUX80".into();
                changed += 1;
            }
            if row[6] == "0" && row[12] == "3" {
                assert_eq!(row[13..15], ["X15Y8_RMUX80", "X15Y4_RMUX26"]);
                row[13] = "X15Y7_RMUX80".into();
                changed += 1;
            }
        }
        assert_eq!(changed, 2);
    });
    refused_at_init(
        &v,
        "actual special-route catalog row drift at lane 0 step 2",
    );
}

/// From test_uarch_special_routes.py::test_direct_nextpnr_rejects_catalog_canonical_row_reordering
#[test]
fn catalog_row_reordering_is_rejected() {
    let v = DevdbVariant::edit_csv(&base(), "dev_special_routes.csv", |rows| rows.swap(1, 2));
    refused_at_init(&v, "catalog canonical row-order/digest drift at row 0");
}

/// From test_uarch_special_routes.py::test_direct_nextpnr_rejects_noncanonical_catalog_numeric_fields
#[test]
fn noncanonical_catalog_numeric_fields_are_rejected() {
    for (column, value) in [(6, "0junk"), (6, "00"), (12, "0junk"), (12, "+0")] {
        let v = DevdbVariant::edit_csv(&base(), "dev_special_routes.csv", |rows| {
            rows[1][column] = value.into()
        });
        refused_at_init(&v, "malformed special-route catalog row");
    }
}

/// From test_uarch_special_routes.py::test_direct_nextpnr_rejects_surplus_csv_fields
#[test]
fn surplus_csv_fields_are_rejected() {
    for (file, row, text) in [
        (
            "dev_special_routes.csv",
            0,
            "malformed dev_special_routes.csv header",
        ),
        (
            "dev_special_routes.csv",
            1,
            "malformed special-route catalog row",
        ),
        (
            "dev_special_route_meta.csv",
            0,
            "malformed dev_special_route_meta.csv header",
        ),
        (
            "dev_special_route_meta.csv",
            1,
            "malformed dev_special_route_meta.csv row",
        ),
        ("dev_meta.csv", 0, "malformed dev_meta.csv header"),
        ("dev_meta.csv", 1, "malformed dev_meta.csv row"),
    ] {
        let v = DevdbVariant::edit_csv(&base(), file, |rows| rows[row].push("surplus".into()));
        refused_at_init(&v, text);
    }
}

/// From test_uarch_special_routes.py::test_direct_nextpnr_rejects_named_pip_with_spoofed_actual_endpoint
#[test]
fn named_pip_with_spoofed_endpoint_is_rejected() {
    let v = DevdbVariant::edit_csv(&base(), "dev_pips.csv", |rows| {
        let mut changed = 0;
        for row in rows.iter_mut().skip(1) {
            if row[0] == "X14Y11_OMUX13.X14Y11_OMUX12" {
                assert_eq!(row[2..4], ["X14Y11_OMUX13", "X14Y11_OMUX12"]);
                row[3] = "X14Y11_OMUX15".into();
                changed += 1;
            }
        }
        assert_eq!(changed, 1);
    });
    refused_at_init(&v, "named special-route PIP endpoint drift");
}

/// From test_uarch_special_routes.py::test_direct_nextpnr_rejects_spoofed_bel_pin_endpoint
#[test]
fn spoofed_bel_pin_endpoint_is_rejected() {
    for (bel, pin, replacement, endpoint) in [
        ("X14Y11_SLICE4", "Q", "X14Y11_OMUX14", "source"),
        ("X0Y4_IOB0", "I", "X0Y4_IOMUX01", "sink"),
    ] {
        let v = DevdbVariant::edit_csv(&base(), "dev_belpins.csv", |rows| {
            let mut changed = 0;
            for row in rows.iter_mut().skip(1) {
                if row[0] == bel && row[1] == pin {
                    row[2] = replacement.into();
                    changed += 1;
                }
            }
            assert_eq!(changed, 1);
        });
        refused_at_init(
            &v,
            &format!("special-route {endpoint} BEL-pin endpoint drift"),
        );
    }
}

fn with_cached_env(value: &str, append: bool) -> DevdbVariant {
    DevdbVariant::edit_csv(&base(), "dev_meta.csv", |rows| {
        let mut changed = 0;
        for row in rows.iter_mut().skip(1) {
            if row[0] == "agrv2k_env" {
                if append {
                    row[1] += value;
                } else {
                    row[1] = value.into();
                }
                changed += 1;
            }
        }
        assert_eq!(changed, 1);
    })
}

/// From test_uarch_special_routes.py::test_direct_nextpnr_rejects_enabled_cache_with_wrong_actual_profile
#[test]
fn enabled_cache_with_wrong_profile_is_rejected() {
    for cached in [
        "AGRV2K_LEFT_PAD_OUT=0;AGRV2K_PHYSICAL_IO=1",
        "AGRV2K_LEFT_PAD_OUT=1;AGRV2K_PHYSICAL_IO=0",
        "AGRV2K_LEFT_PAD_OUT=11;AGRV2K_PHYSICAL_IO=10",
    ] {
        refused_at_init(
            &with_cached_env(cached, false),
            "enabled state does not match exact cached profile",
        );
    }
}

/// From test_uarch_special_routes.py::test_direct_nextpnr_rejects_malformed_or_duplicate_cached_profile_tokens
#[test]
fn malformed_or_duplicate_cached_profile_tokens_are_rejected() {
    for cached in [
        "AGRV2K_LEFT_PAD_OUT=1;AGRV2K_PHYSICAL_IO",
        "AGRV2K_LEFT_PAD_OUT=1;AGRV2K_PHYSICAL_IO=1;AGRV2K_PHYSICAL_IO=1",
        "AGRV2K_LEFT_PAD_OUT=1;AGRV2K_PHYSICAL_IO=1;",
        "AGRV2K_LEFT_PAD_OUT=1;AGRV2K_PHYSICAL_IO=1;X=value\\",
    ] {
        refused_at_init(
            &with_cached_env(cached, false),
            "malformed/duplicate agrv2k_env token",
        );
    }
}

/// From test_uarch_special_routes.py::test_direct_nextpnr_accepts_escaped_cached_profile_values
#[test]
fn escaped_cached_profile_values_are_accepted() {
    for value in [r"X14Y11_SLICE4\;X14Y11_SLICE5", r"a\\b", r"a\;"] {
        let v = with_cached_env(&format!(";ESCAPED_TEST_VALUE={value}"), true);
        run_on(&v.0, &empty(), import_only(), &[]).assert_ok();
    }
}

// ---------------------------------------------------------------- imports and routing

/// From test_uarch_special_routes.py::test_real_router2_closes_all_lane_subsets_across_bounded_seeds
/// (opt-in matrix in the Python; two subsets and one seed here)
#[test]
fn router2_closes_lane_subsets() {
    for active in [&[1usize][..], &[0, 2, 3][..]] {
        let r = run(&retained(active, false, false), import_and_route().seed(4));
        r.assert_ok();
        r.assert_log(&format!(
            "post-route typed L48 left-output audit verified {} active lane(s)",
            active.len()
        ));
    }
}

/// From test_uarch_special_routes.py::test_complete_import_survives_preroute_router_and_postroute_audits
#[test]
fn complete_import_survives_preroute_router_and_postroute_audits() {
    let r = run(&retained(&[0, 1, 2, 3], true, false), import_and_route());
    r.assert_ok();
    r.assert_log("pre-route typed L48 left-output audit verified 4 active lane(s)");
    r.assert_log(
        "post-route typed L48 left-output audit verified 4 active lane(s) with full closure",
    );
}

/// From test_uarch_special_routes.py::test_complete_import_survives_preroute_router_and_postroute_audits
/// The serialized checkpoint must also pass independent bitgen validation.
#[test]
fn routed_active_lanes_pass_the_bitgen_validator() {
    let r = run(&retained(&[0, 1, 2, 3], true, false), import_and_route());
    r.assert_ok();
    validate(r.written.as_ref().unwrap(), "post-nextpnr").unwrap();
}

fn partial() -> Value {
    let mut doc = all_lanes();
    let edge = catalog().lanes[0].edges.last().unwrap().clone();
    remove_route_edge(&mut doc, 0, &edge);
    doc
}

/// From test_uarch_special_routes.py::test_partial_import_rejects_at_every_available_aggregate_hook
#[test]
fn partial_import_rejects_at_every_available_hook() {
    for (stages, phase) in [
        (Stages::pack_only(), "end-pack"),
        (Stages::full().no_place().no_route_(), "end-pack"),
        (import_and_route(), "pre-route"),
    ] {
        let r = run(&partial(), stages);
        r.assert_fails_with(&format!("{phase} typed lane 0 closure is 9/10 PIPs"));
        assert!(!r.has("Routing complete"));
    }
}

/// From test_uarch_special_routes.py::test_no_pack_no_route_partial_import_is_closed_by_independent_validator
#[test]
fn partial_import_without_hooks_is_closed_by_the_validator() {
    let doc = partial();
    run(&doc, import_only()).assert_ok();
    let err = validate(&doc, "bitgen").unwrap_err();
    assert!(format!("{err:#}").contains("incomplete"), "{err:#}");
}

fn append_routing(doc: &mut Value, lane: usize, extra: &str) {
    let net = lane_net(doc, lane);
    let r = net["attributes"]["ROUTING"].as_str().unwrap().to_string() + extra;
    net["attributes"]["ROUTING"] = json!(r);
}

/// From test_uarch_special_routes.py::test_wrong_predecessor_is_rejected_during_same_net_import_notification
#[test]
fn wrong_predecessor_is_rejected_on_import() {
    let mut doc = all_lanes();
    let (src, dst) = catalog().lanes[0].edges[1].clone();
    let net = lane_net(&mut doc, 0);
    let mut parts: Vec<String> = net["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .split(';')
        .map(str::to_string)
        .collect();
    let i = (0..parts.len())
        .step_by(3)
        .find(|&i| parts[i + 1] == format!("{src}.{dst}"))
        .unwrap();
    parts[i + 1] = format!("X15Y11_OMUX20.{dst}");
    net["attributes"]["ROUTING"] = json!(parts.join(";"));
    let r = run(&doc, import_only());
    r.assert_fails_with("typed resource notification rejects PIP");
    r.assert_log("X15Y11_OMUX20.X15Y11_RMUX44");
}

/// From test_uarch_special_routes.py::test_imported_owner_departure_cannot_bypass_static_availability
#[test]
fn imported_owner_departure_cannot_bypass_static_availability() {
    let mut doc = all_lanes();
    append_routing(&mut doc, 2, ";X14Y11_OMUX19;X14Y11_OMUX20.X14Y11_OMUX19;1");
    let r = run_on(&base(), &doc, import_only(), &[("AGRV2K_NO_FBBRIDGE", "1")]);
    r.assert_fails_with("typed resource notification rejects PIP");
    r.assert_log("X14Y11_OMUX20.X14Y11_OMUX19");
}

/// From test_uarch_special_routes.py::test_graph_present_owner_departure_is_rejected_by_cpp_legality
#[test]
fn graph_present_owner_departure_is_rejected() {
    let mut doc = all_lanes();
    append_routing(&mut doc, 0, ";X15Y11_RMUX31;X14Y11_OMUX12.X15Y11_RMUX31;1");
    let r = run(&doc, import_only());
    r.assert_fails_with("typed resource notification rejects PIP");
    r.assert_log("X14Y11_OMUX12.X15Y11_RMUX31");
}

fn observer(doc: &mut Value, directions: Option<Value>) {
    let bit = lane_bit(doc, 0);
    let mut cell = json!({"type": "GENERIC_SLICE", "attributes": {"NEXTPNR_BEL": "X14Y11_SLICE8"},
        "connections": {"A": [bit], "F": [999001]}});
    if let Some(d) = directions {
        cell["port_directions"] = d;
    }
    module(doc)["cells"]["r9_internal_state_observer"] = cell;
}

/// From test_uarch_special_routes.py::test_r9_shaped_functional_q_plus_internal_fanout_rejects_in_cpp
#[test]
fn functional_q_plus_internal_fanout_is_rejected() {
    let mut doc = all_lanes();
    observer(&mut doc, Some(json!({"A": "input", "F": "output"})));
    let r = run(&doc, Stages::pack_only());
    r.assert_fails_with("typed resource notification rejects PIP");
    r.assert_log("X14Y11_OMUX13.X14Y11_OMUX12");
}

/// From test_uarch_special_routes.py::test_compiled_import_rejects_malformed_connected_consumer_direction
#[test]
fn malformed_connected_consumer_direction_is_rejected_on_import() {
    let missing = "Failed to get direction for port 'A'";
    for (directions, expected) in [
        (None, missing),
        (Some(Value::Null), missing),
        (Some(json!(["A", "input"])), missing),
        (Some(json!({"F": "output"})), missing),
        (
            Some(json!({"A": null, "F": "output"})),
            "invalid json port direction",
        ),
        (
            Some(json!({"A": "sideways", "F": "output"})),
            "invalid json port direction",
        ),
        (
            Some(json!({"A": "output", "F": "output"})),
            "is multiply driven",
        ),
    ] {
        let mut doc = all_lanes();
        observer(&mut doc, directions.clone());
        let r = run(&doc, Stages::pack_only());
        assert!(!r.ok, "{directions:?} accepted");
        assert!(
            r.has(expected),
            "{directions:?}: expected '{expected}' in\n{}",
            r.tail()
        );
    }
}

/// From test_uarch_special_routes.py::test_shared_f_presentation_cannot_substitute_for_qualified_q_source
#[test]
fn shared_f_presentation_cannot_substitute_for_qualified_q_source() {
    for lane in [2, 3] {
        let mut doc = all_lanes();
        let d = driver_name(&doc, lane);
        let conns = &mut module(&mut doc)["cells"][&d]["connections"];
        let bit = conns["Q"].clone();
        conns["Q"] = json!([]);
        conns["F"] = bit;
        run(&doc, Stages::pack_only())
            .assert_fails_with(&format!("requires exact {}.Q", LANES[lane].0));
    }
}

// ---------------------------------------------------------------- direct-D graph profiles

/// The physical-I/O database emitted with direct-D presentations at
/// `X14Y11_SLICE<z>` for each `z` in `sites` (`_source_profile`).
fn direct_d_devdb(sites: &[u32]) -> PathBuf {
    let list: Vec<String> = sites.iter().map(|z| format!("X14Y11_SLICE{z}")).collect();
    let sites_setting = format!("AGRV2K_DIRECT_D_SITES={}", list.join(";"));
    let name = format!(
        "strict_pcf_directd_{}",
        sites.iter().map(u32::to_string).collect::<String>()
    );
    devdb_with(
        &name,
        &[
            "AGRV2K_PHYSICAL_IO=1",
            "AGRV2K_PADFEED_TOP=1",
            "AGRV2K_HARDEN_PADFEED=1",
            "AGRV2K_LEFT_PAD_OUT=1",
            "AGRV2K_DIRECT_D=1",
            &sites_setting,
        ],
    )
}

/// From test_uarch_direct_d_profiles.py::test_native_loads_real_direct_d_graph_profiles
/// (four of the sixteen site subsets)
#[test]
fn native_loads_real_direct_d_graph_profiles() {
    for sites in [&[][..], &[4][..], &[5, 7][..], &[4, 5, 6, 7][..]] {
        run_on(&direct_d_devdb(sites), &empty(), import_only(), &[]).assert_ok();
    }
}

/// From test_uarch_direct_d_profiles.py::test_native_real_direct_d_profile_owner_compatibility
#[test]
fn native_real_direct_d_profile_owner_compatibility() {
    let db = direct_d_devdb(&[4, 5, 6, 7]);
    for lane in 0..4 {
        let mut doc = retained(&[lane], false, false);
        let m = module(&mut doc);
        let cells = m["cells"].as_object().unwrap().clone();
        let mut drivers: std::collections::HashMap<String, Vec<String>> = Default::default();
        for (name, cell) in &cells {
            for (port, bits) in cell["connections"].as_object().unwrap() {
                if cell["port_directions"].get(port).and_then(Value::as_str) == Some("output") {
                    for b in bits.as_array().unwrap().iter().filter(|b| b.is_i64()) {
                        drivers.entry(b.to_string()).or_default().push(name.clone());
                    }
                }
            }
        }
        let mut pending: Vec<String> = cells
            .iter()
            .filter(|(_, c)| bel_of(c) == Some(LANES[lane].2))
            .map(|(n, _)| n.clone())
            .collect();
        assert_eq!(pending.len(), 1);
        let mut kept = std::collections::HashSet::new();
        while let Some(name) = pending.pop() {
            if !kept.insert(name.clone()) {
                continue;
            }
            let cell = &cells[&name];
            for (port, bits) in cell["connections"].as_object().unwrap() {
                if cell["port_directions"].get(port).and_then(Value::as_str) == Some("input") {
                    for b in bits.as_array().unwrap() {
                        pending.extend(drivers.get(&b.to_string()).cloned().unwrap_or_default());
                    }
                }
            }
        }
        let retained_cells: Map<String, Value> = cells
            .into_iter()
            .filter(|(n, _)| kept.contains(n))
            .collect();
        let used: std::collections::HashSet<String> = retained_cells
            .values()
            .flat_map(|c| {
                c["connections"]
                    .as_object()
                    .unwrap()
                    .values()
                    .flat_map(|b| b.as_array().unwrap().iter().map(Value::to_string))
                    .collect::<Vec<_>>()
            })
            .collect();
        let nets: Map<String, Value> = m["netnames"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, n)| {
                n["bits"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|b| used.contains(&b.to_string()))
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        m["cells"] = Value::Object(retained_cells);
        m["netnames"] = Value::Object(nets);
        let r = run_on(&db, &doc, import_and_route(), &[]);
        if lane >= 2 {
            r.assert_fails_with("incompatible with the selected direct-D graph profile");
        } else {
            r.assert_ok();
        }
    }
}
