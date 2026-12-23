//! Behaviour carried over from the reference engine's `tests/test_special_routes.py`: the typed L48 left-output
//! special-route catalog and the routed-snapshot validation bitgen runs first.

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use weird_agrv2k::options::Options;
use weird_agrv2k::validate::special_routes::{
    self as sr, Catalog, canonical_routed_sha256, load_catalog, load_validated_routed_json,
};

const CATALOG_NAME: &str = "special_routes_l48_left_output.csv";
const DIGEST: &str = "c900368abe07fe61e0c97a76dcb11e9e8b3d9acdfc56ada99d56de6e5bf30e8e";
const LEGACY_RETAINED_SHA256: &str =
    "b2ac1448106262a71bba927f03e262808adf620c49aa310a06f12f1ee76f3d3c";
const DEVDB: &str = "strict_pcf-devdb";

fn data_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn chipdb() -> PathBuf {
    data_root().join("chipdb")
}

fn catalog() -> Catalog {
    load_catalog(&chipdb()).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("parity-bitstream-special")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn retained_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/parity/bitstream/special/pad_uarch_left_edge_outputs_routed.json")
}

fn physical() -> Options {
    Options::from_vars([
        ("AGRV2K_DEVICE", "AGRV2KL48"),
        ("AGRV2K_PHYSICAL_IO", "1"),
        ("AGRV2K_LEFT_PAD_OUT", "1"),
    ])
}

fn route(edges: &[(String, String)], partial: bool, root: Option<&str>) -> String {
    let used = if partial {
        &edges[..edges.len() - 1]
    } else {
        edges
    };
    let mut triples = vec![
        root.unwrap_or(&edges[0].0).to_string(),
        String::new(),
        "1".into(),
    ];
    for (src, dst) in used {
        triples.extend([dst.clone(), format!("{src}.{dst}"), "5".into()]);
    }
    triples.join(";")
}

const SOURCE_BELS: [&str; 4] = [
    "X14Y11_SLICE4",
    "X14Y11_SLICE5",
    "X14Y11_SLICE6",
    "X14Y11_SLICE7",
];
const SINK_BELS: [&str; 4] = ["X0Y4_IOB0", "X0Y4_IOB1", "X0Y4_IOB2", "X0Y4_IOB3"];

/// `_document(active, partial=, tokens=)` with the enabled physical-top marker.
fn document(active: &[usize], partial: Option<usize>, tokens: bool) -> Value {
    let catalog = catalog();
    let mut cells = serde_json::Map::new();
    let mut nets = serde_json::Map::new();
    for &lane in active {
        let bit = 100 + lane as i64;
        let mut attrs = json!({"NEXTPNR_BEL": SOURCE_BELS[lane]});
        if tokens {
            attrs["AGRV2K_SPECIAL_ROUTE_CLASS"] = "L48_LEFT_OUTPUT".into();
            attrs["AGRV2K_SPECIAL_ROUTE_VERSION"] = "v1".into();
            attrs["AGRV2K_SPECIAL_ROUTE_LANE"] = lane.to_string().into();
            attrs["AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256"] = catalog.digest.clone().into();
        }
        cells.insert(
            format!("driver{lane}"),
            json!({
                "type": "GENERIC_SLICE", "attributes": attrs,
                "parameters": {"FF_USED": "0"},
                "port_directions": {"Q": "output", "F": "output", "I": "input"},
                "connections": {"Q": [bit]},
            }),
        );
        cells.insert(
            format!("sink{lane}"),
            json!({
                "type": "GENERIC_IOB", "attributes": {"NEXTPNR_BEL": SINK_BELS[lane]},
                "port_directions": {"I": "input", "PAD": "inout"},
                "connections": {"I": [bit], "PAD": []},
            }),
        );
        nets.insert(
            format!("lane{lane}"),
            json!({"bits": [bit], "attributes": {
                "ROUTING": route(&catalog.lanes[lane].edges, partial == Some(lane), None)
            }}),
        );
    }
    json!({"modules": {"top": {
        "attributes": {
            "top": 1,
            "AGRV2K_SPECIAL_ROUTE_SCHEMA": "1",
            "AGRV2K_SPECIAL_ROUTE_CLASS": "L48_LEFT_OUTPUT",
            "AGRV2K_SPECIAL_ROUTE_VERSION": "v1",
            "AGRV2K_SPECIAL_ROUTE_DEVICE": "AGRV2KL48",
            "AGRV2K_SPECIAL_ROUTE_PACKAGE": "L48",
            "AGRV2K_SPECIAL_ROUTE_PROFILE": "physical-io",
            "AGRV2K_SPECIAL_ROUTE_ENABLED": "1",
            "AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256": catalog.digest,
        },
        "cells": cells, "netnames": nets,
    }}})
}

fn top(document: &mut Value) -> &mut Value {
    &mut document["modules"]["top"]
}

fn write(dir: &Path, document: &Value, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, serde_json::to_vec(document).unwrap()).unwrap();
    path
}

fn validate(
    path: &Path,
    phase: &str,
    options: &Options,
    devdb: Option<&str>,
) -> anyhow::Result<()> {
    load_validated_routed_json(path, phase, &chipdb(), options, devdb).map(|_| ())
}

#[track_caller]
fn refused(result: anyhow::Result<()>, needle: &str) {
    let error = format!("{:#}", result.expect_err("expected a refusal"));
    assert!(error.contains(needle), "{error:?} lacks {needle:?}");
}

fn copied_catalog(dir: &Path, edit: impl FnOnce(String) -> String) {
    let text = fs::read_to_string(chipdb().join(CATALOG_NAME)).unwrap();
    fs::write(dir.join(CATALOG_NAME), edit(text)).unwrap();
}

/// From test_special_routes.py::test_catalog_is_complete_disjoint_and_identity_frozen
#[test]
fn catalog_is_complete_disjoint_and_digest_bound() {
    let catalog = catalog();
    assert_eq!(
        catalog
            .lanes
            .iter()
            .map(|l| l.edges.len())
            .collect::<Vec<_>>(),
        [10, 9, 9, 8]
    );
    let edges: std::collections::HashSet<_> =
        catalog.lanes.iter().flat_map(|l| l.edges.iter()).collect();
    assert_eq!(edges.len(), 36);
    let wires: std::collections::HashSet<_> = edges
        .iter()
        .flat_map(|(a, b)| [a.as_str(), b.as_str()])
        .collect();
    assert_eq!(wires.len(), 40);
    assert_eq!(catalog.digest, DIGEST);
    let text = fs::read_to_string(chipdb().join(CATALOG_NAME)).unwrap();
    for (lane, (source, sink)) in SOURCE_BELS.iter().zip(SINK_BELS).enumerate() {
        let pin = format!("PIN_{},{source},Q,{sink},I,", 25 + lane);
        assert_eq!(text.matches(&pin).count(), catalog.lanes[lane].edges.len());
    }
}

/// From test_special_routes.py::test_self_consistent_catalog_endpoint_edit_still_fails
#[test]
fn self_consistent_catalog_endpoint_edit_still_fails() {
    let dir = scratch("endpoint-edit");
    copied_catalog(&dir, |t| t.replace("X14Y11_SLICE4", "X14Y11_SLICE8"));
    let error = load_catalog(&dir).err().unwrap().to_string();
    assert!(error.contains("frozen qualified identity"), "{error}");
}

/// From test_special_routes.py::test_catalog_requires_exactly_16_fields_in_header_and_rows
#[test]
fn catalog_requires_exactly_16_fields_in_header_and_rows() {
    for (row_index, needle) in [(0usize, "wrong columns"), (1, "exactly 16 fields")] {
        let dir = scratch(&format!("surplus-{row_index}"));
        copied_catalog(&dir, |t| {
            let mut lines: Vec<String> = t.lines().map(str::to_string).collect();
            lines[row_index].push_str(",surplus");
            lines.join("\n") + "\n"
        });
        let error = load_catalog(&dir).err().unwrap().to_string();
        assert!(error.contains(needle), "{error}");
    }
}

/// From test_special_routes.py::test_self_consistent_topology_or_evidence_substitution_still_fails
#[test]
fn self_consistent_topology_or_evidence_substitution_still_fails() {
    for (index, (old, new)) in [
        ("X15Y8_RMUX80", "X15Y7_RMUX80"),
        (
            "2026-07-15-l48-pin25-28-simultaneous",
            "2026-07-15-unreviewed-self-consistent-substitution",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = scratch(&format!("substitution-{index}"));
        copied_catalog(&dir, |t| {
            assert!(t.contains(old));
            t.replace(old, new)
        });
        let error = load_catalog(&dir).err().unwrap().to_string();
        assert!(
            error.contains("exact reviewed topology/evidence authority"),
            "{error}"
        );
    }
}

/// From test_special_routes.py::test_self_consistent_alternate_catalog_cannot_cross_emission_entries
#[test]
fn alternate_catalog_cannot_cross_validation_or_bitgen() {
    let dir = scratch("alternate");
    let custom = dir.join("alternate-chipdb");
    fs::create_dir_all(&custom).unwrap();
    copied_catalog(&custom, |t| t.replace("X15Y8_RMUX80", "X15Y7_RMUX80"));
    let mut doc = document(&[0], None, true);
    let route = doc["modules"]["top"]["netnames"]["lane0"]["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .replace("X15Y8_RMUX80", "X15Y7_RMUX80");
    top(&mut doc)["netnames"]["lane0"]["attributes"]["ROUTING"] = route.into();
    let path = write(&dir, &doc, "self-consistent-alternate.json");
    let needle = "exact reviewed topology/evidence authority";
    refused(
        load_validated_routed_json(&path, "bitgen", &custom, &physical(), Some(DEVDB)).map(|_| ()),
        needle,
    );

    let output = dir.join("stale.bin");
    let comp = dir.join("stale.bin.comp");
    fs::write(&output, b"stale").unwrap();
    fs::write(&comp, b"stale").unwrap();
    let mut options = physical();
    options.set("AGRV2K_DATA", custom.to_str().unwrap());
    refused(
        weird_agrv2k::bitgen::to_bin(&path, &output, &data_root(), &options).map(|_| ()),
        needle,
    );
    assert!(!output.exists() && !comp.exists());
}

/// From test_special_routes.py::test_active_route_requires_an_explicit_selected_devdb
#[test]
fn active_route_requires_an_explicit_selected_devdb() {
    let dir = scratch("no-devdb");
    let path = write(&dir, &document(&[0], None, true), "route.json");
    refused(
        validate(&path, "post-nextpnr", &physical(), None),
        "active typed special routes require the selected uarch devdb",
    );
}

/// From test_special_routes.py::test_all_15_nonempty_lane_subsets_close_for_each_route_seed
#[test]
fn every_pad_only_lane_subset_passes_snapshot_validation() {
    let dir = scratch("active");
    let graph = crate::agrv2k_b_support::devdb("strict_pcf");
    for mask in 1..16 {
        let lanes = (0..4).filter(|i| mask & (1 << i) != 0).collect::<Vec<_>>();
        let path = write(&dir, &document(&lanes, None, true), "route.json");
        validate(&path, "post-nextpnr", &physical(), graph.to_str()).unwrap();
    }
}

#[test]
fn active_pad_snapshot_rejects_wrong_owner_token_root_and_foreign_wire() {
    let dir = scratch("active-errors");
    let graph = crate::agrv2k_b_support::devdb("strict_pcf");
    for (case, reason) in [
        ("fanout", "pad-only consumer"),
        ("token", "token mismatch"),
        ("root", "wrong root"),
        ("foreign", "foreign net"),
        ("direction", "driver direction"),
        ("placement", "conflicting BEL"),
    ] {
        let mut doc = document(&[0], None, true);
        let m = top(&mut doc);
        match case {
            "fanout" => {
                m["cells"]["extra"] = json!({"type":"GENERIC_SLICE","connections":{"I":[100]}})
            }
            "token" => {
                m["cells"]["driver0"]["attributes"]["AGRV2K_SPECIAL_ROUTE_LANE"] = "1".into()
            }
            "root" => {
                m["netnames"]["lane0"]["attributes"]["ROUTING"] =
                    route(&catalog().lanes[0].edges, false, Some("X0Y1_RMUX01")).into()
            }
            "foreign" => {
                m["netnames"]["other"] =
                    json!({"bits":[101],"attributes":{"ROUTING":"X14Y11_OMUX13;;1"}})
            }
            "direction" => m["cells"]["driver0"]["port_directions"]["Q"] = "input".into(),
            "placement" => m["cells"]["driver0"]["attributes"]["BEL"] = "X14Y11_SLICE5".into(),
            _ => unreachable!(),
        }
        let path = write(&dir, &doc, "route.json");
        refused(
            validate(&path, "bitgen", &physical(), graph.to_str()),
            reason,
        );
    }
}

#[test]
fn cached_graph_cannot_redirect_a_combinational_pad_driver() {
    let base = crate::agrv2k_b_support::devdb("strict_pcf");
    let dir = scratch("active-wrong-F-pin");
    for entry in fs::read_dir(&base).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != "dev_belpins.csv" {
            std::os::unix::fs::symlink(entry.path(), dir.join(entry.file_name())).unwrap();
        }
    }
    let pins = fs::read_to_string(base.join("dev_belpins.csv")).unwrap();
    let changed = pins.replace(
        "X14Y11_SLICE4,F,X14Y11_OMUX12,out",
        "X14Y11_SLICE4,F,X14Y11_OMUX13,out",
    );
    assert_ne!(changed, pins);
    fs::write(dir.join("dev_belpins.csv"), changed).unwrap();
    let mut doc = document(&[0], None, true);
    let m = top(&mut doc);
    m["cells"]["driver0"]["connections"] = json!({"F":[100]});
    m["netnames"]["lane0"]["attributes"]["ROUTING"] =
        route(&catalog().lanes[0].edges[1..], false, None).into();
    let path = write(&dir, &doc, "forward.json");
    validate(&path, "bitgen", &physical(), base.to_str()).unwrap();
    assert!(validate(&path, "bitgen", &physical(), dir.to_str()).is_err());
}

fn ordinary_carrier(carrier: Value) -> Value {
    let mut doc = document(&[], None, true);
    top(&mut doc)["netnames"]["malformed"] = carrier;
    doc
}

/// From test_special_routes.py::test_every_serialized_route_triple_requires_a_canonical_strength
#[test]
fn every_serialized_route_triple_requires_a_canonical_strength() {
    let dir = scratch("strength");
    for strength in ["", "+1", "-1", "01", "junk", "7", "999"] {
        let doc = ordinary_carrier(json!({
            "bits": [9000], "attributes": {"ROUTING": format!("X0Y0_WIRE0;;{strength}")},
        }));
        let path = write(&dir, &doc, "bad-strength.json");
        refused(
            validate(&path, "bitgen", &physical(), Some(DEVDB)),
            "invalid canonical strength",
        );
    }
}

/// From test_special_routes.py::test_every_routing_carrier_requires_exact_nonempty_integer_signal_bits
#[test]
fn every_routing_carrier_requires_exact_nonempty_integer_signal_bits() {
    let dir = scratch("carrier-bits");
    for bits in [
        None,
        Some(json!([])),
        Some(json!(["0"])),
        Some(json!([true])),
        Some(json!([1, "2"])),
        Some(json!("100")),
    ] {
        let mut carrier = json!({"attributes": {"ROUTING": "X0Y0_WIRE0;;1"}});
        if let Some(bits) = bits {
            carrier["bits"] = bits;
        }
        let path = write(&dir, &ordinary_carrier(carrier), "carrier.json");
        refused(
            validate(&path, "bitgen", &physical(), Some(DEVDB)),
            "nonempty exact integer signal-bit tuple",
        );
    }
}

/// From test_special_routes.py::test_nontext_routing_on_an_ordinary_carrier_fails_before_emission
#[test]
fn nontext_routing_on_an_ordinary_carrier_fails() {
    let dir = scratch("nontext");
    let pattern = regex::Regex::new("ROUTING attribute.*text").unwrap();
    for route in [Value::Null, json!(["not", "text"]), json!(0), json!(false)] {
        let doc = ordinary_carrier(json!({"bits": [9000], "attributes": {"ROUTING": route}}));
        let path = write(&dir, &doc, "route.json");
        let error = format!(
            "{:#}",
            validate(&path, "bitgen", &physical(), Some(DEVDB)).unwrap_err()
        );
        assert!(pattern.is_match(&error), "{error}");
    }
}

fn disabled_marker(doc: &mut Value) {
    top(doc)["attributes"]["AGRV2K_SPECIAL_ROUTE_ENABLED"] = "0".into();
}

/// From test_special_routes.py::test_route_alias_grouping_uses_the_exact_ordered_integer_tuple
#[test]
fn route_alias_grouping_uses_the_exact_ordered_integer_tuple() {
    let dir = scratch("alias-order");
    let mut doc = document(&[], None, false);
    disabled_marker(&mut doc);
    let nets = top(&mut doc)["netnames"].as_object_mut().unwrap();
    nets.insert(
        "forward".into(),
        json!({"bits": [9000, 9001], "attributes": {"ROUTING": "X1Y1_RMUX00;;1"}}),
    );
    nets.insert(
        "reverse".into(),
        json!({"bits": [9001, 9000], "attributes": {"ROUTING": "X2Y2_RMUX00;;1"}}),
    );
    let path = write(&dir, &doc, "route.json");
    validate(&path, "bitgen", &Options::new(), None).unwrap();
}

/// From test_special_routes.py::test_aliases_must_have_identical_route
#[test]
fn aliases_must_have_identical_route() {
    let dir = scratch("alias-disagree");
    let mut doc = document(&[0], None, true);
    top(&mut doc)["netnames"]["alias"] = json!({"bits": [100], "attributes": {"ROUTING": " "}});
    let path = write(&dir, &doc, "route.json");
    refused(
        validate(&path, "post-nextpnr", &physical(), Some(DEVDB)),
        "signal aliases for bits (100) disagree about ROUTING",
    );
}

/// From test_special_routes.py::test_duplicate_route_serialization_fails_instead_of_set_collapsing
#[test]
fn duplicate_route_serialization_fails_instead_of_set_collapsing() {
    let dir = scratch("duplicate");
    for (kind, range) in [("root", 0..3), ("pip", 3..6)] {
        let mut doc = document(&[0], None, true);
        let net = &mut top(&mut doc)["netnames"]["lane0"]["attributes"]["ROUTING"];
        let text = net.as_str().unwrap().to_string();
        let parts: Vec<&str> = text.split(';').collect();
        *net = format!("{text};{}", parts[range].join(";")).into();
        let path = write(&dir, &doc, &format!("{kind}.json"));
        refused(
            validate(&path, "post-nextpnr", &physical(), Some(DEVDB)),
            "duplicate",
        );
    }
}

/// From test_special_routes.py::test_decoy_marked_module_cannot_hide_the_emitted_top_from_any_entry
#[test]
fn decoy_marked_module_cannot_hide_the_emitted_top() {
    let dir = scratch("decoy");
    let mut doc = document(&[0], Some(0), true);
    top(&mut doc)["attributes"]["top"] = 0.into();
    doc["modules"]["decoy"] = json!({"attributes": {"top": 1}, "cells": {}, "netnames": {}});
    let path = write(&dir, &doc, "decoy-top.json");
    let needle = "physical top marker conflicts with exact modules['top'] emission module";
    refused(validate(&path, "bitgen", &physical(), Some(DEVDB)), needle);

    let output = dir.join("stale.bin");
    let comp = dir.join("stale.bin.comp");
    fs::write(&output, b"stale").unwrap();
    fs::write(&comp, b"stale").unwrap();
    refused(
        weird_agrv2k::bitgen::to_bin(&path, &output, &data_root(), &physical()).map(|_| ()),
        needle,
    );
    assert!(!output.exists() && !comp.exists());
}

/// From test_special_routes.py::test_unique_physical_top_ignores_retained_template_modules
/// (disabled profile; the port refuses the active one).
#[test]
fn unique_physical_top_ignores_retained_template_modules() {
    let dir = scratch("template");
    let mut doc = document(&[0], Some(0), false);
    disabled_marker(&mut doc);
    doc["modules"]["template"] = json!({"cells": {}, "netnames": {}});
    let path = write(&dir, &doc, "route.json");
    validate(&path, "post-nextpnr", &Options::new(), None).unwrap();
    let module = sr::physical_top_module(&doc).unwrap();
    assert!(module.contains_key("netnames"));
}

/// From test_special_routes.py::test_generic_strict_profile_is_inert_but_physical_marker_cannot_be_removed
#[test]
fn generic_strict_profile_is_inert_but_physical_marker_cannot_be_removed() {
    let dir = scratch("generic");
    let mut generic = document(&[0], Some(0), false);
    top(&mut generic)["attributes"] = json!({"top": 1});
    let path = write(&dir, &generic, "generic.json");
    validate(&path, "bitgen", &Options::new(), None).unwrap();

    let mut forged = document(&[0], None, false);
    top(&mut forged)["attributes"] = json!({"top": 1});
    let path = write(&dir, &forged, "marker-removed.json");
    refused(
        validate(&path, "bitgen", &Options::new(), None),
        "complete physical special-route lane lacks authenticated physical-top marker",
    );
}

/// From test_special_routes.py::test_disabled_emitted_generic_marker_is_inert
#[test]
fn disabled_emitted_generic_marker_is_inert() {
    let dir = scratch("disabled-inert");
    let mut doc = document(&[2], Some(2), false);
    disabled_marker(&mut doc);
    let path = write(&dir, &doc, "route.json");
    validate(&path, "bitgen", &Options::new(), None).unwrap();
}

/// From test_special_routes.py::test_disabled_marker_cannot_hide_a_complete_physical_lane
#[test]
fn disabled_marker_cannot_hide_a_complete_physical_lane() {
    let dir = scratch("disabled-complete");
    let mut doc = document(&[0], None, false);
    disabled_marker(&mut doc);
    let path = write(&dir, &doc, "route.json");
    refused(
        validate(&path, "bitgen", &Options::new(), None),
        "disabled special-route profile contains a complete physical lane",
    );
}

/// From test_special_routes.py::test_malformed_enabled_marker_is_not_coerced_to_disabled
#[test]
fn malformed_enabled_marker_is_not_coerced_to_disabled() {
    let dir = scratch("malformed-enabled");
    let mut doc = document(&[0], None, true);
    top(&mut doc)["attributes"]["AGRV2K_SPECIAL_ROUTE_ENABLED"] = "false".into();
    let path = write(&dir, &doc, "route.json");
    refused(
        validate(&path, "bitgen", &physical(), Some(DEVDB)),
        "physical-top special-route marker has malformed enabled state",
    );
}

/// From test_special_routes.py::test_routed_marker_binds_version_device_package_and_profile
#[test]
fn routed_marker_binds_version_device_package_and_profile() {
    let dir = scratch("marker-drift");
    for (key, value) in [
        ("AGRV2K_SPECIAL_ROUTE_VERSION", "0"),
        ("AGRV2K_SPECIAL_ROUTE_DEVICE", "AGRV2KQ48"),
        ("AGRV2K_SPECIAL_ROUTE_PACKAGE", "Q48"),
        ("AGRV2K_SPECIAL_ROUTE_PROFILE", "generic"),
    ] {
        let mut doc = document(&[0], None, true);
        top(&mut doc)["attributes"][key] = value.into();
        let path = write(&dir, &doc, "route.json");
        refused(
            validate(&path, "bitgen", &physical(), Some(DEVDB)),
            &format!("physical-top special-route marker drift at {key}"),
        );
    }
}

/// From test_special_routes.py::test_active_routed_marker_cannot_cross_the_selected_profile
#[test]
fn active_routed_marker_cannot_cross_the_selected_profile() {
    let dir = scratch("cross-profile");
    let path = write(&dir, &document(&[0], None, true), "route.json");
    let q48 = Options::from_vars([
        ("AGRV2K_DEVICE", "AGRV2KQ48"),
        ("AGRV2K_PHYSICAL_IO", "1"),
        ("AGRV2K_LEFT_PAD_OUT", "1"),
    ]);
    for options in [Options::new(), q48] {
        refused(
            validate(&path, "bitgen", &options, Some(DEVDB)),
            "routed special-route enabled state does not match selected device/profile",
        );
    }
}

/// From test_special_routes.py::test_missing_routed_file_is_a_fail_closed_validation_error
#[test]
fn missing_routed_file_is_a_fail_closed_validation_error() {
    let dir = scratch("missing");
    refused(
        validate(&dir.join("absent.json"), "bitgen", &physical(), Some(DEVDB)),
        "cannot read routed design",
    );
}

/// From test_special_routes.py::test_exact_retained_observation_does_not_bypass_profile_selection
#[test]
fn exact_retained_observation_does_not_bypass_profile_selection() {
    let raw = fs::read(retained_fixture()).unwrap();
    assert_eq!(canonical_routed_sha256(&raw), LEGACY_RETAINED_SHA256);
    validate(&retained_fixture(), "bitgen", &Options::new(), None).unwrap();
}

/// From test_special_routes.py::test_exact_retained_observation_fanout_is_hash_bound_and_cross_eol
/// and ::test_modified_retained_observation_checkpoint_loses_legacy_authority
#[test]
fn retained_observation_authority_is_hash_bound_across_line_endings() {
    let dir = scratch("retained");
    let lf = fs::read(retained_fixture()).unwrap();
    let crlf = String::from_utf8(lf.clone())
        .unwrap()
        .replace('\n', "\r\n")
        .into_bytes();
    for (name, raw) in [("lf.json", &lf), ("crlf.json", &crlf)] {
        assert_eq!(canonical_routed_sha256(raw), LEGACY_RETAINED_SHA256);
        let path = dir.join(name);
        fs::write(&path, raw).unwrap();
        let graph = crate::agrv2k_b_support::devdb("strict_pcf");
        validate(&path, "direct-pack", &physical(), graph.to_str()).unwrap();
        validate(&path, "direct-pack", &physical(), None).unwrap();
    }

    let text = String::from_utf8(lf).unwrap();
    let modified = text.replacen("\"creator\":", "\"creator\" :", 1);
    assert_ne!(modified, text);
    let path = dir.join("modified.json");
    fs::write(&path, modified).unwrap();
    for devdb in [Some(DEVDB), None] {
        refused(
            validate(&path, "direct-pack", &physical(), devdb),
            "enabled state does not match selected device/profile",
        );
    }
}

/// From test_special_routes.py::test_authenticated_markerless_retained_routes_are_exact_hash_only
/// (run on the small retained observation checkpoint, which shares the authenticated set).
#[test]
fn authenticated_markerless_retained_route_is_exact_hash_only() {
    let dir = scratch("reserialized");
    let document: Value = serde_json::from_slice(&fs::read(retained_fixture()).unwrap()).unwrap();
    let changed = write(&dir, &document, "pad_uarch_left_edge_outputs_routed.json");
    assert_ne!(
        fs::read(&changed).unwrap(),
        fs::read(retained_fixture()).unwrap()
    );
    validate(&retained_fixture(), "bitgen", &physical(), None).unwrap();
    refused(
        validate(&changed, "bitgen", &physical(), None),
        "does not match selected device/profile",
    );
}

/// From test_special_routes.py::test_left_output_profile_stays_disabled_outside_l48
#[test]
fn left_output_profile_stays_disabled_outside_l48() {
    assert!(sr::expected_enabled(&physical()));
    let mut q32 = physical();
    q32.set("AGRV2K_DEVICE", "AGRV2KQ32");
    assert!(!sr::expected_enabled(&q32));
}

/// From test_special_routes.py::test_bitgen_rejects_ownership_trace_alias_without_overwriting_image
#[test]
fn bitgen_rejects_ownership_trace_alias() {
    let dir = scratch("trace-alias");
    let path = write(&dir, &document(&[0], Some(0), false), "route.json");
    let output = dir.join("trace-alias.bin");
    let mut options = Options::new();
    options.set("AGRV2K_OWNERSHIP_TRACE", output.to_str().unwrap());
    refused(
        weird_agrv2k::bitgen::to_bin(&path, &output, &data_root(), &options).map(|_| ()),
        "emission products alias",
    );
}

/// From test_special_routes.py::test_bitgen_refusal_removes_stale_ownership_trace
#[test]
fn bitgen_refusal_removes_stale_ownership_trace() {
    let dir = scratch("trace-stale");
    let mut doc = document(&[0], None, false);
    disabled_marker(&mut doc);
    let path = write(&dir, &doc, "route.json");
    let output = dir.join("out.bin");
    let trace = dir.join("trace.json");
    fs::write(&trace, "stale-trace").unwrap();
    let mut options = Options::new();
    options.set("AGRV2K_OWNERSHIP_TRACE", trace.to_str().unwrap());
    refused(
        weird_agrv2k::bitgen::to_bin(&path, &output, &data_root(), &options).map(|_| ()),
        "complete physical lane",
    );
    assert!(!output.exists());
    assert!(!trace.exists());
}
