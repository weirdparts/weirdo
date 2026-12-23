//! Behaviour carried over from the reference engine's MCU boundary tests: the exact BRAM address terminals, the typed
//! HWDATA25 endpoint, the GPIO5/UART/SPI/I2C corridor tables, the HADDR region fields and the
//! SPI MISO pad-enable ownership.

use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use weird_agrv2k::agrv2k::{Arch, Ua, lock_i2c_corridors, lock_uart_tx_corridors};
use weird_agrv2k::canvas::Canvas;
use weird_agrv2k::cells::{Bit, CellMap};
use weird_agrv2k::csv::Table;
use weird_agrv2k::ctx::Ctx;
use weird_agrv2k::data::Data;
use weird_agrv2k::emit::mcu_ahb::TYPED_MCU;
use weird_agrv2k::emit::routing::mcu_entry_first_hops;
use weird_agrv2k::env::Env;
use weird_agrv2k::io::exact_wire;
use weird_agrv2k::io::mcu_ahb;
use weird_agrv2k::io::mcu_gpio;
use weird_agrv2k::io::physical_io::PhysicalIoState;
use weird_agrv2k::logic::mcu_endpoint::{
    load_mcu_endpoint_capability, validate_module_mcu_endpoints,
};
use weird_agrv2k::options::Options;
use weird_agrv2k::routing::{
    self, BramRouter, McuMetadata, PhysicalIoInputs, Q32Inputs, RoutingSelectorTables,
};
use weird_agrv2k::validate::selector_injectivity;
use weird_agrv2k::validate::silicon_negatives::refuse_known_silicon_negative_digest;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data");

fn data() -> Data {
    Data::new(DATA, None)
}

fn chipdb() -> PathBuf {
    Path::new(DATA).join("chipdb")
}

type Row = BTreeMap<String, String>;

fn rows(name: &str) -> Vec<Row> {
    let table = Table::read(&chipdb().join(name)).unwrap();
    table
        .rows()
        .map(|r| {
            table
                .header
                .iter()
                .map(|h| (h.clone(), r.get(h).unwrap_or("").to_string()))
                .collect()
        })
        .collect()
}

fn ints(text: &str) -> Vec<i32> {
    text.split(';')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect()
}

fn err<T: std::fmt::Debug>(result: anyhow::Result<T>) -> String {
    format!("{:#}", result.unwrap_err())
}

#[track_caller]
fn assert_err_contains<T: std::fmt::Debug>(result: anyhow::Result<T>, needle: &str) {
    let message = err(result);
    assert!(
        message.contains(needle),
        "expected {needle:?} in error: {message}"
    );
}

/// `McuAhbFeature.load_routing_metadata(CHIPDB, options_from({}))` as bitgen assembles it.
fn routing_metadata() -> mcu_ahb::McuRoutingMetadata {
    let data = data();
    let gpio = mcu_gpio::load_exact_pip_fields(&data).unwrap();
    let violations = selector_injectivity::audit(&chipdb()).unwrap();
    let ambiguous = selector_injectivity::ambiguous_exact_pips(&chipdb(), &violations).unwrap();
    mcu_ahb::load_routing_metadata(&data, &Options::new(), &[&gpio], &ambiguous, None).unwrap()
}

fn typed(bit: i64) -> &'static str {
    TYPED_MCU.iter().find(|(b, _)| *b == bit).unwrap().1
}

fn first_hops() -> HashMap<String, HashSet<String>> {
    mcu_entry_first_hops(&chipdb()).unwrap()
}

// ---- BRAM dynamic address terminals ----

/// From test_bram_dynamic_address8_selection.py::test_address8_terminal_uses_single_source_codeword
#[test]
fn bram_address8_terminal_uses_single_source_codeword() {
    let table = rows("bram_address_gnd_terminal_pip_cfg.csv");
    let row = table
        .iter()
        .find(|r| r["dst_wire"] == "X13Y4_IMUX04")
        .unwrap();
    assert_eq!(row["src_wire"], "X13Y4_RMUX28");
    assert_eq!(ints(&row["clear_selectors"]), (0..12).collect::<Vec<_>>());
    assert_eq!(row["set_selectors"], "5;10");
}

/// From test_bram_dynamic_address9_selection.py::test_address9_exact_word_selects_only_rmux54_not_rmux78
#[test]
fn bram_address9_exact_word_selects_only_rmux54() {
    let table = rows("bram_address_gnd_terminal_pip_cfg.csv");
    let row = table
        .iter()
        .find(|r| r["dst_wire"] == "X13Y4_IMUX03")
        .unwrap();
    assert_eq!(row["src_wire"], "X14Y4_RMUX54");
    assert_eq!(ints(&row["clear_selectors"]), (36..48).collect::<Vec<_>>());
    assert_eq!(row["set_selectors"], "42;45");
    assert_eq!(
        row["evidence"],
        "qualification/BRAM_ADDRESS9_TERMINAL_20260905.md"
    );
}

/// From test_bram_dynamic_address9_selection.py::test_generic_exact_tuple_agrees_with_corrected_boundary_override
#[test]
fn bram_address9_resolver_agrees_with_boundary_override() {
    let resolver: Value =
        serde_json::from_slice(&std::fs::read(chipdb().join("bram_resolver.json")).unwrap())
            .unwrap();
    assert_eq!(resolver["L0"]["IMUX|3|RMUX|54|-1|0"], json!([6, 9]));
}

/// From test_bram_dynamic_address8_selection.py::test_effective_address8_override_replaces_the_complete_field
/// and test_bram_dynamic_address9_selection.py::test_effective_loader_keeps_single_source_word_and_complete_clear_field
#[test]
fn bram_address_overrides_replace_the_complete_field() {
    let metadata = routing_metadata();
    let get = |src: &str, dst: &str| {
        metadata.exact_pips[&(exact_wire(src).unwrap(), exact_wire(dst).unwrap())].clone()
    };
    assert_eq!(
        get("X13Y4_RMUX28", "X13Y4_IMUX04"),
        (
            "fabric".to_string(),
            "CFG_IMUX1".to_string(),
            (0..12).collect(),
            vec![5, 10]
        )
    );
    assert_eq!(
        get("X14Y4_RMUX54", "X13Y4_IMUX03"),
        (
            "fabric".to_string(),
            "CFG_IMUX0".to_string(),
            (36..48).collect(),
            vec![42, 45]
        )
    );
}

// ---- typed HWDATA25 endpoint ----

fn endpoint_attrs() -> serde_json::Map<String, Value> {
    json!({
        "NEXTPNR_BEL": "X10Y5_MCU_DIN69",
        "AGRV2K_MCU_ENDPOINT_INTERFACE": "HWDATA",
        "AGRV2K_MCU_ENDPOINT_LANE": format!("{:032b}", 25),
        "AGRV2K_MCU_ENDPOINT_MODE": "DIRECT_FABRIC_INPUT",
        "AGRV2K_MCU_ENDPOINT_VERSION": format!("{:032b}", 1),
    })
    .as_object()
    .unwrap()
    .clone()
}

fn endpoint_route(sink: &str, first: &str) -> String {
    let edges = [
        ("X13Y9_BufMUX07", first),
        (first, "X14Y9_RMUX71"),
        ("X14Y9_RMUX71", sink),
    ];
    let mut items = vec!["X13Y9_BufMUX07".to_string(), String::new(), "1".into()];
    for (src, dst) in edges {
        items.extend([dst.to_string(), format!("{src}.{dst}"), "1".into()]);
    }
    items.join(";")
}

fn default_route() -> String {
    endpoint_route("X14Y9_IMUX33", "X13Y9_InputMUX06")
}

fn endpoint_module(endpoint_name: &str, route: Option<String>, with_sink: bool) -> Value {
    let mut cells = serde_json::Map::new();
    cells.insert(
        endpoint_name.into(),
        json!({
            "type": "MCU_DIN",
            "parameters": {},
            "attributes": endpoint_attrs(),
            "port_directions": {"DIN": "output"},
            "connections": {"DIN": [7]},
        }),
    );
    if with_sink {
        cells.insert(
            "arbitrary_consumer_name".into(),
            json!({
                "type": "GENERIC_SLICE",
                "parameters": {"INIT": format!("{:016b}", 0xCCCC), "FF_USED": "0"},
                "attributes": {"NEXTPNR_BEL": "X14Y9_SLICE8"},
                "port_directions": {"I": "input", "F": "output", "Q": "output"},
                "connections": {"I": [0, 7, 0, 0], "F": [9], "Q": []},
            }),
        );
    }
    let mut net = json!({"bits": [7], "attributes": {}});
    if let Some(route) = route {
        net["attributes"]["ROUTING"] = route.into();
    }
    json!({"cells": cells, "netnames": {"semantic_signal": net}, "ports": {}})
}

/// From test_mcu_endpoint_n58a.py::test_capability_is_exactly_one_hash_bound_cross_checked_hwdata25_row
#[test]
fn endpoint_capability_is_one_hash_bound_hwdata25_row() {
    load_mcu_endpoint_capability(&data()).unwrap();
    let table = rows("mcu_endpoint_capabilities.csv");
    assert_eq!(table.len(), 1);
    let row = &table[0];
    for (field, value) in [
        ("interface", "HWDATA"),
        ("lane", "25"),
        ("hard_pin", "MCU_DIN69"),
        ("hard_bel", "X10Y5_MCU_DIN69"),
        ("source_root", "X13Y9_BufMUX07"),
        ("first_hop_dst", "X13Y9_InputMUX06"),
        ("selector_owner", "mcu"),
        ("selector_field", "InputMUX6"),
        ("selector_selection", "0"),
    ] {
        assert_eq!(row[field], value, "{field}");
    }
}

/// From test_mcu_endpoint_n58a.py::test_capability_manifest_rejects_byte_drift
#[test]
fn endpoint_capability_manifest_rejects_byte_drift() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity_logic_io_mcu_manifest");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "mcu_endpoint_capabilities.csv",
        "mcu_endpoint_capability_manifest.json",
        "mcu_hwdata_lanes.csv",
        "mcu_ahb32_corridors.csv",
        "mcu_ahb32_pip_cfg.csv",
    ] {
        std::fs::copy(chipdb().join(name), dir.join(name)).unwrap();
    }
    let drifted = Data::new(DATA, Some(dir.to_str().unwrap()));
    load_mcu_endpoint_capability(&drifted).unwrap();
    let mut table = std::fs::read(dir.join("mcu_endpoint_capabilities.csv")).unwrap();
    table.push(b'\n');
    std::fs::write(dir.join("mcu_endpoint_capabilities.csv"), table).unwrap();
    assert_err_contains(
        load_mcu_endpoint_capability(&drifted),
        "manifest does not bind",
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// From test_mcu_endpoint_n58a.py::test_renamed_exact_endpoint_and_consumer_route_are_accepted
#[test]
fn endpoint_renamed_exact_endpoint_and_route_are_accepted() {
    let module = endpoint_module("names_have_no_authority", Some(default_route()), true);
    let requirements = validate_module_mcu_endpoints(&module, &data()).unwrap();
    assert_eq!(requirements.len(), 1);
    assert_eq!(requirements["names_have_no_authority"], 1);
}

/// From test_mcu_endpoint_n58a.py::test_kept_but_unused_typed_boundary_cell_activates_no_route_authority
#[test]
fn endpoint_unused_typed_cell_activates_no_route_authority() {
    let module = endpoint_module("renamed_endpoint", None, false);
    let requirements = validate_module_mcu_endpoints(&module, &data()).unwrap();
    assert_eq!(requirements["renamed_endpoint"], 0);
}

/// From test_mcu_endpoint_n58a.py::test_partial_intent_metadata_fails_closed
#[test]
fn endpoint_partial_intent_fails_closed() {
    for missing in [
        "AGRV2K_MCU_ENDPOINT_INTERFACE",
        "AGRV2K_MCU_ENDPOINT_LANE",
        "AGRV2K_MCU_ENDPOINT_MODE",
        "AGRV2K_MCU_ENDPOINT_VERSION",
    ] {
        let mut module = endpoint_module("renamed_endpoint", Some(default_route()), true);
        module["cells"]["renamed_endpoint"]["attributes"]
            .as_object_mut()
            .unwrap()
            .remove(missing);
        assert_err_contains(
            validate_module_mcu_endpoints(&module, &data()),
            "partial endpoint intent",
        );
    }
}

/// From test_mcu_endpoint_n58a.py::test_adjacent_hwdata_lanes_are_explicit_non_generalization_controls
#[test]
fn endpoint_adjacent_hwdata_lanes_are_refused() {
    for lane in [24, 26] {
        let mut module = endpoint_module("renamed_endpoint", Some(default_route()), true);
        module["cells"]["renamed_endpoint"]["attributes"]["AGRV2K_MCU_ENDPOINT_LANE"] =
            format!("{lane:032b}").into();
        assert_err_contains(
            validate_module_mcu_endpoints(&module, &data()),
            "HWDATA24/26",
        );
    }
}

/// From test_mcu_endpoint_n58a.py::test_malformed_type_direction_bel_and_sink_forms_fail_closed
#[test]
fn endpoint_malformed_type_direction_bel_and_sink_fail_closed() {
    type Mutation<'a> = &'a dyn Fn(&mut Value);
    let cases: [(Mutation, &str); 6] = [
        (
            &|m| {
                m["cells"]["renamed_endpoint"]["attributes"]["NEXTPNR_BEL"] =
                    "X10Y5_MCU_DIN68".into()
            },
            "exact hard BEL",
        ),
        (
            &|m| m["cells"]["renamed_endpoint"]["type"] = "GENERIC_SLICE".into(),
            "requires type MCU_DIN",
        ),
        (
            &|m| m["cells"]["renamed_endpoint"]["port_directions"] = json!({"DIN": "input"}),
            "contradicts known MCU_DIN",
        ),
        (
            &|m| m["cells"]["arbitrary_consumer_name"]["port_directions"] = Value::Null,
            "direction metadata is missing",
        ),
        (
            &|m| {
                m["cells"]["arbitrary_consumer_name"]["port_directions"] = json!({"I": "sideways"})
            },
            "direction metadata is unknown",
        ),
        (
            &|m| {
                m["cells"]["arbitrary_consumer_name"]["attributes"]["NEXTPNR_BEL"] =
                    "X99Y99_SLICE8".into()
            },
            "does not reach consumer",
        ),
    ];
    for (mutate, reason) in cases {
        let mut module = endpoint_module("renamed_endpoint", Some(default_route()), true);
        mutate(&mut module);
        assert_err_contains(validate_module_mcu_endpoints(&module, &data()), reason);
    }
}

/// From test_mcu_endpoint_n58a.py::test_wrong_first_hop_fails_even_when_downstream_route_is_encodable
#[test]
fn endpoint_wrong_first_hop_fails() {
    let route = endpoint_route("X14Y9_IMUX33", "X13Y9_InputMUX07");
    let module = endpoint_module("renamed_endpoint", Some(route), true);
    assert_err_contains(
        validate_module_mcu_endpoints(&module, &data()),
        "mandatory first hop",
    );
}

/// From test_mcu_endpoint_n58a.py::test_missing_sink_and_disconnected_tree_fail_closed
#[test]
fn endpoint_missing_sink_and_disconnected_tree_fail_closed() {
    let route = endpoint_route("X14Y9_IMUX32", "X13Y9_InputMUX06");
    let module = endpoint_module("renamed_endpoint", Some(route), true);
    assert_err_contains(
        validate_module_mcu_endpoints(&module, &data()),
        "does not reach consumer",
    );
    let route = default_route() + ";X18Y9_RMUX1;X17Y9_RMUX1.X18Y9_RMUX1;1";
    let module = endpoint_module("renamed_endpoint", Some(route), true);
    assert_err_contains(
        validate_module_mcu_endpoints(&module, &data()),
        "disconnected tree",
    );
}

/// From test_mcu_endpoint_n58a.py::test_duplicate_endpoint_and_foreign_route_ownership_fail_closed
#[test]
fn endpoint_duplicate_and_foreign_route_fail_closed() {
    let mut duplicate = endpoint_module("renamed_endpoint", Some(default_route()), true);
    let copy = duplicate["cells"]["renamed_endpoint"].clone();
    duplicate["cells"]["second_endpoint"] = copy;
    assert_err_contains(
        validate_module_mcu_endpoints(&duplicate, &data()),
        "duplicate HWDATA25",
    );

    let mut collision = endpoint_module("renamed_endpoint", Some(default_route()), true);
    collision["netnames"]["foreign"] = json!({
        "bits": [8],
        "attributes": {"ROUTING": "X15Y9_RMUX1;;1;X14Y9_RMUX71;X15Y9_RMUX1.X14Y9_RMUX71;1"},
    });
    let message = err(validate_module_mcu_endpoints(&collision, &data()));
    assert!(
        regex::Regex::new("foreign route.*collides")
            .unwrap()
            .is_match(&message),
        "{message}"
    );
}

/// From test_mcu_endpoint_n58a.py::test_attribute_absent_legacy_module_needs_no_new_capability_table
#[test]
fn endpoint_absent_attributes_need_no_capability_table() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity_logic_io_mcu_empty");
    std::fs::create_dir_all(&dir).unwrap();
    let empty = Data::new(DATA, Some(dir.to_str().unwrap()));
    let module = json!({"cells": {}, "netnames": {}});
    assert!(
        validate_module_mcu_endpoints(&module, &empty)
            .unwrap()
            .is_empty()
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---- GPIO5 loop ----

/// From test_mcu_gpio5_loop.py::test_gpio5_boundary_unit_is_exact_and_typed
#[test]
fn gpio5_boundary_unit_is_exact_and_typed() {
    let paths = rows("mcu_gpio5_loop_paths.csv");
    let cfg = rows("mcu_gpio5_loop_pip_cfg.csv");
    assert_eq!(paths.len(), 9);
    assert_eq!(cfg.len(), 8);
    let signals: BTreeSet<&str> = paths.iter().map(|r| r["signal"].as_str()).collect();
    assert_eq!(
        signals,
        BTreeSet::from(["gpio5_io_in", "gpio5_io_out_data", "gpio5_io_out_en"])
    );
    assert_eq!(paths[0]["src_wire"], "X9Y5_BufMUX02");
    assert_eq!(paths[3]["src_wire"], "X9Y5_BufMUX10");
    assert_eq!(paths[8]["dst_wire"], "X0Y5_SinkMUXPseudo151");
    assert_eq!(cfg[7]["set_selectors"], "1;4");
    assert_eq!(typed(259), "MCU_GPIO5_OUT_DATA1");
    assert_eq!(typed(260), "MCU_GPIO5_OUT_EN1");
    assert_eq!(typed(261), "MCU_GPIO5_IN2");
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_gpio5_loop_pip_cfg.csv"));
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_gpio5_loop_l48_pip_cfg.csv"));
}

/// From test_mcu_gpio5_loop.py::test_gpio5_boundary_unit_is_exact_and_typed (the seven inactive
/// BBMUXS terminal defaults `(0, 1, 3, 4, 5, 6, 7)` at index 8)
#[test]
fn gpio5_sources_select_seven_inactive_bbmuxs_defaults() {
    let mcu_cells = routing::load_mcu_cells(&data()).unwrap();
    let lookup = |x: i32, y: i32, mux: &str, sel: i32| {
        mcu_cells
            .get(&(x as i64, y as i64, mux.to_string(), sel as i64))
            .copied()
    };
    for source in [
        "MCU_GPIO5_OUT_DATA0",
        "MCU_GPIO5_OUT_EN0",
        "MCU_GPIO5_OUT_DATA1",
        "MCU_GPIO5_OUT_EN1",
    ] {
        let module = json!({"cells": {"s": {"type": source}}});
        let state = mcu_gpio::prepare(&module, lookup, None).unwrap();
        let expected: Vec<Bit> = [0, 1, 3, 4, 5, 6, 7]
            .iter()
            .map(|m| lookup(9, 5, &format!("BBMUXS{m}"), 8).unwrap())
            .collect();
        assert_eq!(state.sets, expected, "{source}");
    }
    let module = json!({"cells": {"s": {"type": "MCU_GPIO5_IN2"}}});
    assert!(
        mcu_gpio::prepare(&module, lookup, None)
            .unwrap()
            .sets
            .is_empty()
    );
    let module = json!({"cells": {"s": {"type": "MCU_GPIO5_OUT_DATA1"}}});
    assert_err_contains(
        mcu_gpio::prepare(&module, |_, _, _, _| None, None),
        "missing characterized GPIO5 inactive-terminal default BBMUXS0[8]",
    );
}

/// From test_mcu_gpio5_loop.py::test_l48_gpio5_lane0_differential_is_explicit_and_fail_closed
#[test]
fn gpio5_l48_lane0_differential_is_explicit() {
    let paths = rows("mcu_gpio5_lane0_l48_paths.csv");
    let cfg = rows("mcu_gpio5_lane0_l48_pip_cfg.csv");
    assert_eq!(paths.len(), 9);
    assert_eq!(cfg.len(), 8);
    assert_eq!(paths[0]["src_wire"], "X9Y5_BufMUX01");
    assert_eq!(paths[3]["src_wire"], "X9Y5_BufMUX09");
    assert_eq!(paths[8]["dst_wire"], "X0Y5_SinkMUXPseudo151");
    assert_eq!(
        (
            cfg[0]["cfg_group"].as_str(),
            cfg[0]["set_selectors"].as_str()
        ),
        ("InputMUX0", "0")
    );
    assert_eq!(
        (
            cfg[3]["cfg_group"].as_str(),
            cfg[3]["set_selectors"].as_str()
        ),
        ("InputMUX9", "0")
    );
    assert_eq!(cfg[7]["set_selectors"], "1;5");
    assert_eq!(typed(262), "MCU_GPIO5_OUT_DATA0");
    assert_eq!(typed(263), "MCU_GPIO5_OUT_EN0");
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_gpio5_lane0_l48_pip_cfg.csv"));
}

// ---- HADDR region ----

/// From test_mcu_haddr_region.py::test_region_paths_are_three_contiguous_edges_to_distinct_lut_inputs
#[test]
fn haddr_region_paths_are_three_contiguous_edges_to_distinct_lut_inputs() {
    let table = rows("mcu_haddr_region_logic_paths.csv");
    let fields = mcu_ahb::load_exact_pip_fields(&data()).unwrap();
    for (lane, target) in [(4, 1), (29, 2), (30, 3), (31, 0)] {
        let path: Vec<&Row> = table
            .iter()
            .filter(|r| r["source_bit"].parse::<i32>().unwrap() == lane)
            .collect();
        let steps: Vec<i32> = path.iter().map(|r| r["step"].parse().unwrap()).collect();
        assert_eq!(steps, [0, 1, 2], "lane {lane}");
        assert!(
            path.windows(2)
                .all(|w| w[0]["dst_wire"] == w[1]["src_wire"])
        );
        assert_eq!(path[2]["dst_wire"], format!("X14Y10_IMUX{target:02}"));
        for r in &path {
            let k = (
                exact_wire(&r["src_wire"]).unwrap(),
                exact_wire(&r["dst_wire"]).unwrap(),
            );
            assert!(fields.contains_key(&k), "lane {lane}: {k:?}");
        }
    }
}

struct NoBram;

impl BramRouter for NoBram {
    fn resolve_route(
        &mut self,
        _: &routing::Wire,
        _: &routing::Wire,
        _: &CellMap,
        _: &mut Vec<Bit>,
        _: &mut Vec<Bit>,
        _: bool,
        _: Option<(i64, i64)>,
    ) -> anyhow::Result<Option<bool>> {
        Ok(None)
    }
}

/// From test_mcu_haddr_region.py::test_exact_field_emission_replaces_only_its_field_and_refuses_missing_cells
#[test]
fn haddr_region_exact_field_emission_replaces_only_its_field() {
    let data = data();
    let tables = RoutingSelectorTables::load(&data, &Options::new()).unwrap();
    let fields = mcu_ahb::load_exact_pip_fields(&data).unwrap();
    let wire = |w: &weird_agrv2k::io::Wire| (w.0 as i64, w.1 as i64, w.2.clone(), w.3 as i64);
    let widen = |v: &[i32]| v.iter().map(|&s| s as i64).collect::<Vec<_>>();
    let mcu = McuMetadata {
        exact_pips: fields
            .iter()
            .map(|((s, d), (t, c, cl, se))| {
                (
                    (wire(s), wire(d)),
                    (t.clone(), c.clone(), widen(cl), widen(se)),
                )
            })
            .collect(),
        exit_pairs: HashMap::new(),
    };
    let cfg = rows("mcu_haddr_region_logic_pip_cfg.csv");
    assert!(cfg.len() >= 12);
    for row in &cfg[..12] {
        let clear = ints(&row["clear_selectors"]);
        let selected = ints(&row["set_selectors"]);
        let is_mcu = row["cell_table"] == "mcu";
        if is_mcu {
            assert_eq!(clear, [0]);
            let want: &[i32] = if row["dst_wire"].ends_with("InputMUX01") {
                &[]
            } else {
                &[0]
            };
            assert_eq!(selected, want);
        } else {
            assert_eq!(selected.len(), 2);
        }
        let (x, y): (i32, i32) = (row["x"].parse().unwrap(), row["y"].parse().unwrap());
        for missing in [false, true] {
            let mut cell = CellMap::default();
            let mut mcu_cells = IndexMap::new();
            let kept = if missing {
                &clear[..clear.len() - 1]
            } else {
                &clear[..]
            };
            for &s in kept {
                let bit = ((s + 10) as usize, 1u8);
                if is_mcu {
                    mcu_cells.insert(
                        (x as i64, y as i64, row["cfg_group"].clone(), s as i64),
                        bit,
                    );
                } else {
                    cell.cells.insert((x, y, row["cfg_group"].clone(), s), bit);
                }
            }
            let physical = PhysicalIoInputs {
                pips: BTreeSet::from([format!("{}.{}", row["src_wire"], row["dst_wire"])]),
                ..Default::default()
            };
            let prepare = |options: &Options| {
                routing::prepare(
                    &data,
                    options,
                    &tables,
                    &cell,
                    &physical,
                    &mut BTreeSet::new(),
                    &mcu,
                    &mcu_cells,
                    &mut NoBram,
                    &HashMap::new(),
                    &HashSet::new(),
                    &HashMap::new(),
                    &HashMap::new(),
                    &HashSet::new(),
                    &Q32Inputs::default(),
                )
            };
            if missing {
                assert_err_contains(
                    prepare(&Options::new()),
                    "refusing to emit a partial bitstream",
                );
                let mut permissive = Options::new();
                permissive.set("AGRV2K_ALLOW_UNMAPPED", "1");
                let state = prepare(&permissive).unwrap();
                assert_eq!((state.unmapped, state.mapped), (1, 0));
                assert!(state.clears.is_empty() && state.sets.is_empty());
                continue;
            }
            let state = prepare(&Options::new()).unwrap();
            assert_eq!((state.unmapped, state.predicted, state.mapped), (0, 0, 1));
            let as_set = |bits: &[Bit]| bits.iter().copied().collect::<BTreeSet<_>>();
            let bits_of = |sels: &[i32]| -> BTreeSet<Bit> {
                sels.iter().map(|&s| ((s + 10) as usize, 1)).collect()
            };
            assert_eq!(as_set(&state.clears), bits_of(&clear));
            assert_eq!(as_set(&state.sets), bits_of(&selected));
            let mut canvas = Canvas::new(Vec::new(), vec![255u8; 100]);
            let writer = canvas
                .ownership
                .bind("routing", routing::writable_bits(&state), &[])
                .unwrap();
            routing::clear_bitstream(&mut canvas, &writer.clearing(), &state).unwrap();
            routing::emit_bitstream(&mut canvas, &writer, &state).unwrap();
            let cleared: BTreeSet<i32> = clear
                .iter()
                .filter(|s| !selected.contains(s))
                .copied()
                .collect();
            let expected: Vec<u8> = (0..100)
                .map(|i| {
                    if cleared.contains(&(i - 10)) {
                        254
                    } else {
                        255
                    }
                })
                .collect();
            assert_eq!(canvas.image, expected, "{row:?}");
        }
    }
}

// ---- six-lane boundary compositions ----

/// Lanes grouped by signal and sorted by step; checks contiguous steps, endpoints and edges.
fn check_lanes(
    paths: &[Row],
    expected: &[(&str, &str, &str)],
    evidence: Option<&str>,
) -> BTreeMap<String, Vec<Row>> {
    let mut by_signal: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    for row in paths {
        if let Some(evidence) = evidence {
            assert_eq!(row["evidence"], evidence);
        }
        by_signal
            .entry(row["signal"].clone())
            .or_default()
            .push(row.clone());
    }
    let signals: BTreeSet<&str> = by_signal.keys().map(String::as_str).collect();
    let want: BTreeSet<&str> = expected.iter().map(|e| e.0).collect();
    assert_eq!(signals, want);
    for (signal, lane) in by_signal.iter_mut() {
        lane.sort_by_key(|r| r["step"].parse::<i32>().unwrap());
        let steps: Vec<i32> = lane.iter().map(|r| r["step"].parse().unwrap()).collect();
        assert_eq!(steps, (0..lane.len() as i32).collect::<Vec<_>>());
        let (_, src, dst) = expected.iter().find(|e| e.0 == signal).unwrap();
        assert_eq!(lane[0]["src_wire"], *src, "{signal}");
        assert_eq!(lane[lane.len() - 1]["dst_wire"], *dst, "{signal}");
        assert!(
            lane.windows(2)
                .all(|w| w[0]["dst_wire"] == w[1]["src_wire"])
        );
    }
    by_signal
}

fn edges(rows: &[Row]) -> BTreeSet<(String, String)> {
    rows.iter()
        .map(|r| (r["src_wire"].clone(), r["dst_wire"].clone()))
        .collect()
}

/// Fabric rows clear ten contiguous selectors and set two of them; MCU rows clear `[0]` and set
/// `[]` or `[0]`, or (when `bbmux_full`) a BBMUX clears 0..9 and sets two.
fn check_cfg_fields(cfg: &[Row], bbmux_full: bool) {
    for row in cfg {
        let clears = ints(&row["clear_selectors"]);
        let sets = ints(&row["set_selectors"]);
        if row["cell_table"] == "fabric" {
            assert_eq!(clears.len(), 10, "{row:?}");
            assert_eq!(clears, (clears[0]..clears[0] + 10).collect::<Vec<_>>());
            assert_eq!(sets.len(), 2, "{row:?}");
            assert!(sets.iter().all(|s| clears.contains(s)));
        } else {
            assert_eq!(row["cell_table"], "mcu");
            if bbmux_full && row["cfg_group"].starts_with("BBMUX") {
                assert_eq!(clears, (0..9).collect::<Vec<_>>());
                assert_eq!(sets.len(), 2);
            } else {
                assert_eq!(clears, [0], "{row:?}");
                assert!(sets.is_empty() || sets == [0], "{row:?}");
            }
            assert!(sets.iter().all(|s| clears.contains(s)));
        }
    }
}

fn check_first_hops(by_signal: &BTreeMap<String, Vec<Row>>, signals: &[&str]) {
    let hops = first_hops();
    for signal in signals {
        let lane = &by_signal[*signal];
        assert_eq!(
            hops[&lane[0]["src_wire"]],
            HashSet::from([lane[0]["dst_wire"].clone()]),
            "{signal}"
        );
    }
}

type PadfeedKey = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

fn check_padfeeds(required: &[(PadfeedKey, (&str, &str, &str))]) {
    let padfeeds = rows("padfeed_L48_top.csv");
    for ((px, py, z, rmux, src, sx, sy), codeword) in required {
        let row = padfeeds
            .iter()
            .find(|r| {
                (
                    r["padtile_x"].as_str(),
                    r["padtile_y"].as_str(),
                    r["iomux_z"].as_str(),
                    r["padfeed_rmux"].as_str(),
                    r["src_res"].as_str(),
                    r["src_x"].as_str(),
                    r["src_y"].as_str(),
                ) == (*px, *py, *z, *rmux, *src, *sx, *sy)
            })
            .unwrap_or_else(|| panic!("no padfeed row {px},{py},{z},{rmux},{src}"));
        assert_eq!(
            (
                row["codeword_sels"].as_str(),
                row["codeword_bytes"].as_str(),
                row["codeword_masks"].as_str()
            ),
            *codeword
        );
    }
}

fn check_oepads(
    file: &str,
    expected: &[(&str, [&str; 7])],
    qualification: &str,
) -> BTreeMap<String, Row> {
    let oepads: BTreeMap<String, Row> = rows(file)
        .into_iter()
        .map(|r| (r["pin"].clone(), r))
        .collect();
    for (pin, values) in expected {
        let row = &oepads[*pin];
        let actual = [
            "x",
            "y",
            "data_iomux",
            "data_rmux",
            "oe_iomux",
            "oe_rmux",
            "oe_sels",
        ]
        .map(|k| row[k].as_str());
        assert_eq!(actual, *values, "{pin}");
        assert_eq!(row["clear_scope"], "selector_group");
        assert_eq!(row["qualification"], qualification);
    }
    oepads
}

fn pad_input(pin: &str, key: [&str; 6]) -> Row {
    rows("pad_input_L48.csv")
        .into_iter()
        .find(|r| {
            r["verified_pin"] == pin
                && ["pad_x", "pad_y", "inputmux", "dst_x", "dst_y", "dst_rmux"]
                    .map(|k| r[k].as_str())
                    == key
        })
        .unwrap()
}

const I2C0_EVIDENCE: &str = "vendor-i2c0-eight-seed-exact-simultaneous-route-composition";
const I2C1_EVIDENCE: &str = "vendor-i2c1-eight-seed-exact-simultaneous-route-composition";
const SCL_KEY: (i32, i32, i32, i32, i32, i32) = (19, 13, 2, 19, 9, 20);
const SDA_KEY: (i32, i32, i32, i32, i32, i32) = (20, 13, 4, 20, 9, 26);
const MISO_KEY: (i32, i32, i32, i32, i32, i32) = (18, 13, 7, 18, 9, 56);

fn i2c_physical() -> PhysicalIoState {
    let mut state = PhysicalIoState::default();
    state.pad_input_edge.insert(
        SCL_KEY,
        ("CFG_RMUX3".into(), vec![26, 29], vec![(89, 4)], vec![]),
    );
    state.pad_input_edge.insert(
        SDA_KEY,
        (
            "CFG_RMUX4".into(),
            vec![26, 29],
            vec![(84, 16), (85, 2), (85, 64)],
            vec![(85, 32)],
        ),
    );
    state
}

fn miso_physical() -> PhysicalIoState {
    let mut state = PhysicalIoState::default();
    state.pad_input_edge.insert(
        MISO_KEY,
        ("CFG_RMUX9".into(), vec![26, 29], vec![(92, 64)], vec![]),
    );
    state
}

fn no_cells(_: i32, _: i32, _: &str, _: i32) -> Option<Bit> {
    None
}

/// From test_mcu_i2c0.py::test_i2c0_six_lane_composition_is_exact_and_l48_only
#[test]
fn i2c0_six_lane_composition_is_exact() {
    let paths = rows("mcu_i2c0_l48_paths.csv");
    let cfg = rows("mcu_i2c0_l48_pip_cfg.csv");
    assert_eq!((paths.len(), cfg.len()), (48, 38));
    let by_signal = check_lanes(
        &paths,
        &[
            ("i2c0_scl_data", "X12Y5_BufMUX09", "X19Y13_IOMUX01"),
            ("i2c0_scl_oe", "X11Y5_BufMUX05", "X19Y13_IOMUX05"),
            (
                "i2c0_scl_input",
                "X19Y13_InputMUX02",
                "X0Y5_SinkMUXPseudo137",
            ),
            ("i2c0_sda_data", "X12Y5_BufMUX10", "X20Y13_IOMUX02"),
            ("i2c0_sda_oe", "X11Y5_BufMUX06", "X20Y13_IOMUX06"),
            (
                "i2c0_sda_input",
                "X20Y13_InputMUX04",
                "X0Y5_SinkMUXPseudo138",
            ),
        ],
        Some(I2C0_EVIDENCE),
    );
    assert!(edges(&cfg).is_subset(&edges(&paths)));
    assert!(cfg.iter().all(|r| r["evidence"] == I2C0_EVIDENCE));
    check_cfg_fields(&cfg, true);
    check_first_hops(
        &by_signal,
        &[
            "i2c0_scl_data",
            "i2c0_scl_oe",
            "i2c0_sda_data",
            "i2c0_sda_oe",
        ],
    );
}

/// From test_mcu_i2c0.py::test_i2c0_physical_open_drain_terminals_are_exact
#[test]
fn i2c0_physical_open_drain_terminals_are_exact() {
    check_oepads(
        "physical_oepad_L48.csv",
        &[
            ("PIN_15", ["19", "13", "1", "28", "5", "20", "36;40"]),
            ("PIN_11", ["20", "13", "2", "8", "6", "0", "0;4"]),
        ],
        I2C0_EVIDENCE,
    );
    check_padfeeds(&[
        (
            ("19", "13", "1", "28", "RMUX92", "19", "9"),
            ("25,27", "2612,2495", "64,1"),
        ),
        (
            ("19", "13", "5", "20", "RMUX62", "19", "9"),
            ("25,27", "2612,2496", "32,8"),
        ),
        (
            ("20", "13", "2", "8", "RMUX55", "20", "9"),
            ("0,4", "404,520", "8,16"),
        ),
        (
            ("20", "13", "6", "0", "RMUX25", "20", "9"),
            ("0,4", "404,520", "4,2"),
        ),
    ]);
    let scl = pad_input("PIN_15", ["19", "13", "2", "19", "9", "20"]);
    let sda = pad_input("PIN_11", ["20", "13", "4", "20", "9", "26"]);
    let cells = |r: &Row| {
        (
            r["cfg"].clone(),
            r["set_cells"].clone(),
            r["clear_cells"].clone(),
        )
    };
    assert_eq!(
        cells(&scl),
        ("CFG_RMUX3[26,29]".into(), "89:4".into(), String::new())
    );
    assert_eq!(
        cells(&sda),
        (
            "CFG_RMUX4[26,29]".into(),
            "84:16;85:2;85:64".into(),
            "85:32".into()
        )
    );
}

/// From test_mcu_i2c0.py::test_i2c0_prepare_claims_both_characterized_input_edges and
/// test_mcu_i2c1.py::test_i2c1_prepare_claims_both_characterized_input_edges
#[test]
fn i2c_prepare_claims_both_characterized_input_edges() {
    for n in [0, 1] {
        let mut physical = i2c_physical();
        let module = json!({"cells": {
            "scl_input": {"type": format!("MCU_I2C{n}_SCL_INPUT")},
            "sda_input": {"type": format!("MCU_I2C{n}_SDA_INPUT")},
        }});
        mcu_gpio::prepare(&module, no_cells, Some(&mut physical)).unwrap();
        assert_eq!(
            physical.pad_input_used,
            BTreeSet::from([
                (SCL_KEY, vec![(89, 4)], vec![]),
                (SDA_KEY, vec![(84, 16), (85, 2), (85, 64)], vec![(85, 32)]),
            ]),
            "I2C{n}"
        );
        assert_err_contains(
            mcu_gpio::prepare(&module, no_cells, None),
            "typed I2C input requires prepared physical_io state",
        );
    }
}

fn arch(env: &[(&str, &str)], types: &[&str]) -> Arch {
    let mut ctx = Ctx::default();
    ctx.env = Env::from_vars(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    for (i, ty) in types.iter().enumerate() {
        let name = ctx.id(&format!("cell{i}"));
        let ty = ctx.id(ty);
        ctx.create_cell(name, ty);
    }
    Arch {
        ctx,
        ua: Ua::new(String::new()),
    }
}

/// From test_mcu_i2c0.py::test_i2c0_typed_ports_and_atomic_lock_are_public (typed bel bits)
#[test]
fn i2c_typed_bel_bits() {
    for (n, base) in [(0, 280), (1, 286)] {
        for (i, suffix) in [
            "SCL_DATA",
            "SCL_OE",
            "SCL_INPUT",
            "SDA_DATA",
            "SDA_OE",
            "SDA_INPUT",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(typed(base + i as i64), format!("MCU_I2C{n}_{suffix}"));
        }
    }
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_i2c0_l48_pip_cfg.csv"));
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_i2c1_l48_pip_cfg.csv"));
}

/// From test_mcu_i2c1.py::test_i2c1_typed_ports_and_atomic_lock_are_public
#[test]
fn i2c_mixed_controllers_are_refused() {
    let mut a = arch(
        &[("AGRV2K_DATA", DATA)],
        &["MCU_I2C0_SCL_DATA", "MCU_I2C1_SDA_OE"],
    );
    assert_err_contains(
        lock_i2c_corridors(&mut a),
        "mixed I2C0/I2C1 typed composition is not characterized",
    );
}

/// From test_mcu_i2c1.py::test_i2c1_six_lane_composition_is_exact_and_l48_only
#[test]
fn i2c1_six_lane_composition_is_exact() {
    let paths = rows("mcu_i2c1_l48_paths.csv");
    let cfg = rows("mcu_i2c1_l48_pip_cfg.csv");
    assert_eq!((paths.len(), cfg.len()), (49, 39));
    let by_signal = check_lanes(
        &paths,
        &[
            ("i2c1_scl_data", "X12Y5_BufMUX11", "X19Y13_IOMUX01"),
            ("i2c1_scl_oe", "X11Y5_BufMUX07", "X19Y13_IOMUX05"),
            (
                "i2c1_scl_input",
                "X19Y13_InputMUX02",
                "X0Y5_SinkMUXPseudo139",
            ),
            ("i2c1_sda_data", "X11Y5_BufMUX00", "X20Y13_IOMUX02"),
            ("i2c1_sda_oe", "X11Y5_BufMUX08", "X20Y13_IOMUX06"),
            (
                "i2c1_sda_input",
                "X20Y13_InputMUX04",
                "X0Y5_SinkMUXPseudo140",
            ),
        ],
        Some(I2C1_EVIDENCE),
    );
    assert!(edges(&cfg).is_subset(&edges(&paths)));
    assert!(cfg.iter().all(|r| r["evidence"] == I2C1_EVIDENCE));
    check_first_hops(
        &by_signal,
        &[
            "i2c1_scl_data",
            "i2c1_scl_oe",
            "i2c1_sda_data",
            "i2c1_sda_oe",
        ],
    );
}

/// From test_mcu_i2c1.py::test_i2c1_physical_open_drain_terminals_are_exact
#[test]
fn i2c1_physical_open_drain_terminals_are_exact() {
    check_oepads(
        "physical_i2c1_oe_L48.csv",
        &[
            ("PIN_15", ["19", "13", "1", "16", "5", "4", "36;39"]),
            ("PIN_11", ["20", "13", "2", "16", "6", "8", "2;4"]),
        ],
        I2C1_EVIDENCE,
    );
    check_padfeeds(&[
        (
            ("19", "13", "1", "16", "RMUX85", "19", "9"),
            ("0,4", "408,524", "32,16"),
        ),
        (
            ("19", "13", "5", "4", "RMUX75", "19", "9"),
            ("26,28", "2497,2613", "32,32"),
        ),
        (
            ("20", "13", "2", "16", "RMUX85", "20", "9"),
            ("0,4", "403,519", "2,1"),
        ),
        (
            ("20", "13", "6", "8", "RMUX55", "20", "9"),
            ("0,4", "404,520", "8,16"),
        ),
    ]);
}

// ---- SPI receive ----

fn check_rx(file: &str, sink: &str, evidence: &str, last_group: &str) -> Vec<Row> {
    let paths = rows(&format!("{file}_paths.csv"));
    let cfg = rows(&format!("{file}_pip_cfg.csv"));
    assert_eq!((paths.len(), cfg.len()), (5, 4));
    let steps: Vec<i32> = paths.iter().map(|r| r["step"].parse().unwrap()).collect();
    assert_eq!(steps, [0, 1, 2, 3, 4]);
    assert_eq!(paths[0]["src_wire"], "X18Y13_InputMUX07");
    assert_eq!(paths[4]["dst_wire"], sink);
    assert!(
        paths
            .windows(2)
            .all(|w| w[0]["dst_wire"] == w[1]["src_wire"])
    );
    assert!(paths.iter().chain(&cfg).all(|r| r["evidence"] == evidence));
    let groups: Vec<(&str, &str)> = cfg
        .iter()
        .map(|r| (r["cfg_group"].as_str(), r["set_selectors"].as_str()))
        .collect();
    assert_eq!(
        groups,
        [
            ("CFG_RMUX9", "26;29"),
            ("CFG_RMUX4", "31;38"),
            ("CFG_RMUX3", "26;29"),
            (last_group, "2;6"),
        ]
    );
    cfg
}

/// From test_mcu_spi0_rx.py::test_spi0_rx_exact_l48_ingress_is_one_literal_vendor_majority_path
#[test]
fn spi0_rx_l48_ingress_is_one_literal_path() {
    let cfg = check_rx(
        "mcu_spi0_rx_l48",
        "X0Y5_SinkMUXPseudo110",
        "vendor-spi0-duplex-eight-seed-majority-route-five-run-codeword-agreement",
        "BBMUXE1",
    );
    for row in &cfg[..3] {
        let clear = ints(&row["clear_selectors"]);
        assert_eq!(clear, (clear[0]..clear[0] + 10).collect::<Vec<_>>());
        assert!(
            ints(&row["set_selectors"])
                .iter()
                .all(|s| clear.contains(s))
        );
        assert_eq!(row["cell_table"], "fabric");
    }
    assert_eq!(cfg[3]["cell_table"], "mcu");
    assert_eq!(cfg[3]["clear_selectors"], "0;1;2;3;4;5;6;7;8");
}

/// From test_mcu_spi1_rx.py::test_spi1_rx_exact_l48_ingress_is_one_literal_vendor_path
#[test]
fn spi1_rx_l48_ingress_is_one_literal_path() {
    let cfg = check_rx(
        "mcu_spi1_rx_l48",
        "X0Y5_SinkMUXPseudo114",
        "vendor-spi1-duplex-eight-seed-endpoint-three-seed-literal-path",
        "BBMUXE5",
    );
    assert_eq!(
        cfg[3]["observed_runs"].split(';').collect::<Vec<_>>(),
        [
            "user_7021",
            "structural_7027",
            "structural_7047",
            "structural_7057"
        ]
    );
}

/// From test_mcu_spi0_rx.py::test_spi0_rx_pin17_input_enable_is_bound_to_the_exact_perimeter_edge
/// and test_mcu_spi1_rx.py::test_spi1_rx_reuses_exact_pin17_physical_input_enable
#[test]
fn spi_rx_pin17_input_enable_is_bound_to_the_perimeter_edge() {
    let pad = rows("pad_input_L48.csv")
        .into_iter()
        .find(|r| r["verified_pin"] == "PIN_17")
        .unwrap();
    let key = ["pad_x", "pad_y", "inputmux", "dst_x", "dst_y", "dst_rmux"]
        .map(|k| pad[k].parse::<i32>().unwrap());
    assert_eq!(key, [18, 13, 7, 18, 9, 56]);
    assert_eq!(pad["cfg"], "CFG_RMUX9[26,29]");
    assert_eq!(pad["set_cells"], "92:64");
    assert_eq!(pad["clear_cells"], "");
    assert_eq!(
        (pad["enable_byte"].as_str(), pad["enable_mask"].as_str()),
        ("92", "64")
    );
    for file in ["mcu_spi0_rx_l48_paths.csv", "mcu_spi1_rx_l48_paths.csv"] {
        let paths = rows(file);
        assert_eq!(
            (paths[0]["src_wire"].as_str(), paths[0]["dst_wire"].as_str()),
            ("X18Y13_InputMUX07", "X18Y9_RMUX56")
        );
    }
}

/// From test_mcu_spi0_rx.py::test_spi0_rx_typed_sink_is_public_and_l48_only and
/// test_mcu_spi1_rx.py::test_spi1_rx_typed_sink_is_public_and_l48_only
#[test]
fn spi_rx_typed_sinks() {
    assert_eq!(typed(272), "MCU_SPI0_MISO_INPUT");
    assert_eq!(typed(279), "MCU_SPI1_MISO_INPUT");
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_spi0_rx_l48_pip_cfg.csv"));
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_spi1_rx_l48_pip_cfg.csv"));
}

/// From test_mcu_spi0_rx.py::test_spi0_rx_exact_composition_selects_corrected_physical_enable,
/// test_mcu_spi1_rx.py::test_spi1_rx_exact_composition_selects_corrected_physical_enable and
/// test_spi_miso_pad_ownership.py::test_prepare_admits_corrected_receive_enable
#[test]
fn spi_rx_prepare_selects_the_physical_enable() {
    for n in [0, 1] {
        let mut physical = miso_physical();
        let module = json!({"cells": {"spi_miso": {"type": format!("MCU_SPI{n}_MISO_INPUT")}}});
        mcu_gpio::prepare(&module, no_cells, Some(&mut physical)).unwrap();
        assert_eq!(
            physical.pad_input_used,
            BTreeSet::from([(MISO_KEY, vec![(92, 64)], vec![])])
        );
    }
}

// ---- SPI MISO pad ownership ----

/// From test_spi_miso_pad_ownership.py::test_both_receivers_request_the_same_owned_enable
#[test]
fn spi_miso_both_receivers_request_the_same_enable() {
    for n in [0, 1] {
        let module = json!({"cells": {"miso": {"type": format!("MCU_SPI{n}_MISO_INPUT")}}});
        let mut state = miso_physical();
        mcu_gpio::mark_spi_miso_pad_input(&module, Some(&mut state)).unwrap();
        assert_eq!(
            state.pad_input_used,
            BTreeSet::from([(MISO_KEY, vec![(92, 64)], vec![])])
        );
        mcu_gpio::mark_spi_miso_pad_input(&module, Some(&mut state)).unwrap();
        assert_eq!(state.pad_input_used.len(), 1);
    }
}

/// From test_spi_miso_pad_ownership.py::test_missing_physical_binding_refused and
/// test_prepare_still_refuses_missing_physical_binding
#[test]
fn spi_miso_missing_physical_binding_is_refused() {
    for n in [0, 1] {
        let module = json!({"cells": {"miso": {"type": format!("MCU_SPI{n}_MISO_INPUT")}}});
        assert_err_contains(
            mcu_gpio::mark_spi_miso_pad_input(&module, None),
            "SPI MISO input",
        );
        assert_err_contains(mcu_gpio::prepare(&module, no_cells, None), "SPI MISO input");
        let mut empty = PhysicalIoState::default();
        assert_err_contains(
            mcu_gpio::mark_spi_miso_pad_input(&module, Some(&mut empty)),
            "SPI MISO input",
        );
        let mut empty = PhysicalIoState::default();
        assert_err_contains(
            mcu_gpio::prepare(&module, no_cells, Some(&mut empty)),
            "SPI MISO input",
        );
    }
}

/// From test_spi_miso_pad_ownership.py::test_unrelated_logic_does_not_request_enable
#[test]
fn spi_miso_unrelated_logic_requests_no_enable() {
    let mut state = miso_physical();
    let module = json!({"cells": {"tx": {"type": "MCU_SPI0_MOSI_OUTPUT"}}});
    mcu_gpio::mark_spi_miso_pad_input(&module, Some(&mut state)).unwrap();
    assert!(state.pad_input_used.is_empty());
}

/// From test_spi_miso_pad_ownership.py::test_old_stuck_high_spi_images_remain_rejected
#[test]
fn spi_old_stuck_high_images_remain_rejected() {
    for digest in [
        "b883504de4b28f3175c641d944d63899a262a8a880ba506c0071195193ef7ea6",
        "e6e1cf153eb519368a91c45737a16c25aeb6bc75462710734d1663f9b3c09fca",
    ] {
        assert_err_contains(refuse_known_silicon_negative_digest(digest), "VP-AGM-008");
    }
}

// ---- SPI / UART transmit ----

fn check_tx_cfg_outside_edges(paths: &[Row], cfg: &[Row]) {
    let path_edges = edges(paths);
    let cfg_edges = edges(cfg);
    assert!(cfg_edges.is_subset(&path_edges));
    for (_, dst) in path_edges.difference(&cfg_edges) {
        assert!(
            dst.contains("Y13_RMUX") || dst.contains("Y13_IOMUX"),
            "{dst}"
        );
    }
}

/// From test_mcu_spi0_tx.py::test_spi0_tx_six_lane_composition_is_exact_and_l48_only
#[test]
fn spi0_tx_six_lane_composition_is_exact() {
    let paths = rows("mcu_spi0_tx_l48_paths.csv");
    let cfg = rows("mcu_spi0_tx_l48_pip_cfg.csv");
    assert_eq!((paths.len(), cfg.len()), (51, 39));
    let by_signal = check_lanes(
        &paths,
        &[
            ("spi0_sck_data", "X10Y5_BufMUX02", "X20Y13_IOMUX03"),
            ("spi0_sck_oe", "X10Y5_BufMUX10", "X20Y13_IOMUX07"),
            ("spi0_csn_data", "X10Y5_BufMUX03", "X19Y13_IOMUX03"),
            ("spi0_csn_oe", "X10Y5_BufMUX11", "X19Y13_IOMUX07"),
            ("spi0_mosi_data", "X13Y7_BufMUX08", "X19Y13_IOMUX02"),
            ("spi0_mosi_oe", "X13Y7_BufMUX16", "X19Y13_IOMUX06"),
        ],
        Some("vendor-spi0-tx-eight-root-agreement-structural6907-composition"),
    );
    check_cfg_fields(&cfg, false);
    check_tx_cfg_outside_edges(&paths, &cfg);
    let signals: Vec<&str> = by_signal.keys().map(String::as_str).collect();
    check_first_hops(&by_signal, &signals);
}

/// From test_mcu_spi0_tx.py::test_spi0_tx_physical_terminals_and_typed_lock_are_bound
#[test]
fn spi0_tx_physical_terminals_are_bound() {
    let oepads = check_oepads(
        "physical_oepad_L48.csv",
        &[
            ("PIN_12", ["20", "13", "3", "0", "7", "20", "8;12"]),
            ("PIN_13", ["19", "13", "3", "0", "7", "12", "10;11"]),
            ("PIN_14", ["19", "13", "2", "8", "6", "20", "1;5"]),
        ],
        "vendor-spi0-tx-eight-root-agreement-structural6907-composition",
    );
    assert_eq!(
        oepads["PIN_12"]["companion_sets"],
        "CFG_IOMUX1:41;CFG_IOMUX2:27;CFG_IOMUX3:13;CFG_IOMUX3:41"
    );
    check_padfeeds(&[
        (("20", "13", "7", "20", "RMUX39", "20", "9"), ("", "", "")),
        (
            ("19", "13", "3", "0", "RMUX25", "19", "9"),
            ("0,4", "409,525", "64,32"),
        ),
        (
            ("19", "13", "7", "12", "RMUX09", "19", "9"),
            ("25,27", "2612,2496", "32,8"),
        ),
        (
            ("19", "13", "2", "8", "RMUX55", "19", "9"),
            ("0,4", "409,524", "128,1"),
        ),
        (
            ("19", "13", "6", "20", "RMUX62", "19", "9"),
            ("25,27", "2612,2496", "32,8"),
        ),
    ]);
    for (i, suffix) in [
        "SCK_DATA",
        "SCK_OE",
        "CSN_DATA",
        "CSN_OE",
        "MOSI_DATA",
        "MOSI_OE",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(typed(266 + i as i64), format!("MCU_SPI0_{suffix}"));
        assert_eq!(typed(273 + i as i64), format!("MCU_SPI1_{suffix}"));
    }
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_spi0_tx_l48_pip_cfg.csv"));
}

/// From test_mcu_spi1_tx.py::test_spi1_tx_six_lane_composition_is_exact_and_l48_only
#[test]
fn spi1_tx_six_lane_composition_is_exact() {
    let paths = rows("mcu_spi1_tx_l48_paths.csv");
    let cfg = rows("mcu_spi1_tx_l48_pip_cfg.csv");
    assert_eq!((paths.len(), cfg.len()), (52, 40));
    let by_signal = check_lanes(
        &paths,
        &[
            ("spi1_sck_data", "X10Y5_BufMUX04", "X20Y13_IOMUX03"),
            ("spi1_sck_oe", "X9Y5_BufMUX00", "X20Y13_IOMUX07"),
            ("spi1_csn_data", "X9Y5_BufMUX01", "X19Y13_IOMUX03"),
            ("spi1_csn_oe", "X9Y5_BufMUX09", "X19Y13_IOMUX07"),
            ("spi1_mosi_data", "X13Y7_BufMUX12", "X19Y13_IOMUX02"),
            ("spi1_mosi_oe", "X13Y6_BufMUX00", "X19Y13_IOMUX06"),
        ],
        Some("vendor-spi1-tx-eight-root-agreement-structural6987-composition"),
    );
    assert_eq!(edges(&paths).len(), 52);
    check_cfg_fields(&cfg, false);
    check_tx_cfg_outside_edges(&paths, &cfg);
    let signals: Vec<&str> = by_signal.keys().map(String::as_str).collect();
    check_first_hops(&by_signal, &signals);
    let padfeeds = rows("padfeed_L48_top.csv");
    let pin12 = padfeeds
        .iter()
        .find(|r| {
            [
                "padtile_x",
                "padtile_y",
                "iomux_z",
                "padfeed_rmux",
                "src_res",
                "src_x",
                "src_y",
            ]
            .map(|k| r[k].as_str())
                == ["20", "13", "3", "16", "RMUX85", "20", "9"]
        })
        .unwrap();
    assert_eq!(pin12["cfg_group"], "CFG_RMUX2");
    assert_eq!(pin12["codeword_sels"], "0,4");
    assert_eq!(pin12["codeword_bytes"], "403,519");
}

/// From test_mcu_uart0_tx.py::test_uart0_tx_boundary_is_exact_typed_and_l48_only
#[test]
fn uart0_tx_boundary_is_exact() {
    let paths = rows("mcu_uart0_tx_l48_paths.csv");
    let cfg = rows("mcu_uart0_tx_l48_pip_cfg.csv");
    assert_eq!((paths.len(), cfg.len()), (20, 6));
    let signals: BTreeSet<&str> = paths.iter().map(|r| r["signal"].as_str()).collect();
    assert_eq!(signals, BTreeSet::from(["uart0_txd_data", "uart0_txd_oe"]));
    assert_eq!(paths[0]["src_wire"], "X6Y5_BufMUX05");
    assert_eq!(paths[1]["dst_wire"], "X6Y4_RMUX38");
    let lane = |signal: &str| -> Vec<(String, String)> {
        paths
            .iter()
            .filter(|r| r["signal"] == signal)
            .map(|r| (r["src_wire"].clone(), r["dst_wire"].clone()))
            .collect()
    };
    let pairs = |items: &[(&str, &str)]| -> Vec<(String, String)> {
        items
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    let data = lane("uart0_txd_data");
    let enable = lane("uart0_txd_oe");
    assert_eq!(
        data[data.len() - 3..],
        pairs(&[
            ("X20Y5_RMUX55", "X20Y9_RMUX25"),
            ("X20Y9_RMUX25", "X20Y13_RMUX00"),
            ("X20Y13_RMUX00", "X20Y13_IOMUX01"),
        ])
    );
    assert_eq!(enable[0].0, "X5Y5_BufMUX02");
    assert_eq!(enable[1].1, "X5Y4_RMUX15");
    assert_eq!(
        enable[enable.len() - 3..],
        pairs(&[
            ("X20Y5_RMUX85", "X20Y9_RMUX55"),
            ("X20Y9_RMUX55", "X20Y13_RMUX08"),
            ("X20Y13_RMUX08", "X20Y13_IOMUX05"),
        ])
    );
    assert_eq!(cfg[0]["set_selectors"], "0");
    assert_eq!(cfg[2]["set_selectors"], "");
    assert_eq!(cfg[4]["clear_selectors"], "10;11;12;13;14;15;16;17;18;19");
    assert_eq!(cfg[4]["set_selectors"], "12;19");
    assert_eq!(cfg[5]["set_selectors"], "12;19");

    let pin10 = rows("physical_oepad_L48.csv")
        .into_iter()
        .find(|r| r["pin"] == "PIN_10")
        .unwrap();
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
    assert_eq!(pin10, expected);

    assert_eq!(typed(264), "MCU_UART0_TXD_DATA");
    assert_eq!(typed(265), "MCU_UART0_TXD_OE");
    assert!(mcu_gpio::CFG_FILES.contains(&"mcu_uart0_tx_l48_pip_cfg.csv"));

    let hops = first_hops();
    assert_eq!(
        hops["X6Y5_BufMUX05"],
        HashSet::from(["X6Y5_InputMUX05".to_string()])
    );
    assert_eq!(
        hops["X5Y5_BufMUX02"],
        HashSet::from(["X5Y5_InputMUX02".to_string()])
    );
}

/// From test_mcu_uart0_tx.py::test_uart0_tx_boundary_is_exact_typed_and_l48_only (packer: mixed
/// UART controllers are refused)
#[test]
fn uart_mixed_controllers_are_refused() {
    let mut a = arch(
        &[("AGRV2K_DATA", DATA)],
        &["MCU_UART0_TXD_DATA", "MCU_UART1_TXD_OE"],
    );
    assert_err_contains(
        lock_uart_tx_corridors(&mut a),
        "mixed UART controller typed composition is not characterized",
    );
}
