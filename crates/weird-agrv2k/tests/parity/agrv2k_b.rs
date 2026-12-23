//! Behaviour carried over from the reference engine's native packing, placement and routing tests
//! (`src/agrv2k/`): small designs run through the in-process flow.

use crate::agrv2k_b_support as support;

use serde_json::json;
use support::*;

fn reach_cell(
    bel: &str,
    inputs: serde_json::Value,
    output: i64,
    constant: bool,
) -> serde_json::Value {
    json!({"type": "GENERIC_SLICE", "attributes": {"BEL": bel},
        "parameters": {"K": "100", "INIT": if constant {"0000000000000000"} else {"1010101010101010"}, "FF_USED": "0"},
        "port_directions": {"I": "input", "F": "output", "Q": "output"},
        "connections": {"I": inputs, "F": [output], "Q": []}})
}

fn reach(source_tile: &str) -> Run {
    let design = document(
        json!({
            "driver": reach_cell(&format!("{source_tile}_SLICE10"), json!(["x","x","x","x"]), 2, true),
            "sink": reach_cell("X20Y9_SLICE14", json!([2,"x","x","x"]), 3, false),
        }),
        nets(&[("data", 2), ("output", 3)]),
    );
    pnr(
        &devdb("tiered"),
        &design,
        env(&[("AGRV2K_ROUTING_ADMISSION", "tiered")]),
        &Stages::no_route(),
    )
}

/// From test_native_local_reachability.py::test_small_input_component_constrains_large_output_component
#[test]
fn unreachable_cross_tile_slice_pair_is_rejected() {
    reach("X20Y8").assert_fails_with("local output topology cannot conduct net");
}

/// From test_native_local_reachability.py::test_small_input_component_constrains_large_output_component
#[test]
fn reachable_cross_tile_slice_pair_places() {
    reach("X20Y9").assert_ok();
}

// ---------------------------------------------------------------- shared shapes

fn bits(v: &serde_json::Value) -> Vec<serde_json::Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn int2(v: &serde_json::Value) -> i64 {
    i64::from_str_radix(v.as_str().unwrap(), 2).unwrap()
}

/// Packing (`--pack-only`) on the tiered database, as `test_uarch_carry_drc._run`.
fn carry_pack(design: &CarryJson, extra: &[(&str, &str)]) -> Run {
    pnr(
        &devdb("tiered"),
        &design.document(),
        env(extra),
        &Stages::pack_only(),
    )
}

/// `test_native_bram_unassigned_output._design`.
fn bram_design(bel: &str) -> serde_json::Value {
    document(
        json!({
            "ram": {"type": "ALTA_BRAM9K", "parameters": {}, "attributes": {"BEL": bel},
                "port_directions": {"DataOutA[0]": "output", "Clk0": "input"},
                "connections": {"DataOutA[0]": [2], "Clk0": [3]}},
            "sink": {"type": "GENERIC_SLICE", "attributes": {},
                "parameters": {"K": "100", "INIT": "1010101010101010", "FF_USED": "0"},
                "port_directions": {"I": "input", "F": "output", "Q": "output"},
                "connections": {"I": [2, "x", "x", "x"], "F": [], "Q": []}},
            "clock": {"type": "MCU_BUS_CLOCK", "attributes": {}, "parameters": {},
                "port_directions": {"CLK": "output"}, "connections": {"CLK": [3]}},
        }),
        nets(&[("read", 2), ("clock", 3)]),
    )
}

fn top_mut(doc: &mut serde_json::Value) -> &mut serde_json::Value {
    &mut doc["modules"]["top"]
}

fn rename_net(design: &mut CarryJson, from: &str, to: &str) {
    let v = design.netnames.shift_remove(from).unwrap();
    design.netnames.insert(to.into(), v);
}

fn rename_cell(design: &mut CarryJson, from: &str, to: &str) {
    let v = design.cells.shift_remove(from).unwrap();
    design.cells.insert(to.into(), v);
}

fn cells_of(run: &Run) -> serde_json::Map<String, serde_json::Value> {
    run.module()["cells"].as_object().unwrap().clone()
}

// ---------------------------------------------------------------- constant drivers

/// From test_native_constant_driver_semantics.py::test_live_carry_input_is_not_folded_by_signal_name
#[test]
fn live_carry_input_is_not_folded_by_signal_name() {
    for (port, mask) in [("A", 0xA5FA), ("B", 0x3CC0), ("CIN", 0x00AA)] {
        for name in ["ordinary", "PACKER_GND", "PACKER_VCC", "CARRY_VCC"] {
            let mut design = CarryJson::new();
            let fa = design.feedback_registered_chain(1, "fb")[0].clone();
            let q = design.port("fb_ff_0", "Q")[0].clone();
            rename_net(&mut design, "fb_q_0", &format!("live_{name}_state"));
            let c = design.conns(&fa);
            c["A"] = json!(["0"]);
            c["B"] = json!(["1"]);
            c["CIN"] = json!(["0"]);
            c[port] = json!([q]);
            let run = carry_pack(&design, &[]);
            run.assert_ok();
            let cells = cells_of(&run);
            let carry = &cells[&format!("{fa}_CARRY")];
            let subject = if port == "CIN" {
                &cells["$CARRY_SEED"]
            } else {
                carry
            };
            let pin = if port == "B" { 1 } else { 0 };
            assert_eq!(
                subject["connections"]["I"][pin], carry["connections"]["Q"][0],
                "{port} {name}"
            );
            assert_eq!(int2(&subject["parameters"]["INIT"]), mask, "{port} {name}");
        }
    }
}

/// From test_native_constant_driver_semantics.py::test_real_carry_constants_still_fold
#[test]
fn real_carry_constants_still_fold() {
    for port in ["A", "B", "CIN"] {
        for value in [0i64, 1] {
            for replicate in [false, true] {
                let mut design = CarryJson::new();
                let fa = design.feedback_registered_chain(1, "fb")[0].clone();
                let q = design.port("fb_ff_0", "Q")[0].clone();
                let c = design.conns(&fa);
                if port == "B" {
                    c["A"] = json!([q]);
                }
                c[port] = json!([value.to_string()]);
                let extra: &[(&str, &str)] = if replicate {
                    &[("AGRV2K_LOCAL_CONSTANTS", "1")]
                } else {
                    &[]
                };
                let run = carry_pack(&design, extra);
                run.assert_ok();
                let cells = cells_of(&run);
                if port == "CIN" {
                    assert_eq!(
                        int2(&cells["$CARRY_SEED"]["parameters"]["INIT"]),
                        if value == 1 { 0xFF } else { 0 }
                    );
                    continue;
                }
                let mask = int2(&cells[&format!("{fa}_CARRY")]["parameters"]["INIT"]);
                for state in 0..2 {
                    for cin in 0..2 {
                        for unused in 0..2 {
                            let (a, b) = if port == "A" {
                                (unused, state)
                            } else {
                                (state, unused)
                            };
                            let address = a + 2 * b + 4 * cin;
                            let total = state + value + cin;
                            assert_eq!(
                                (mask >> address) & 1,
                                (total >= 2) as i64,
                                "{port} {value} {replicate}"
                            );
                            assert_eq!(
                                (mask >> (8 + address)) & 1,
                                total % 2,
                                "{port} {value} {replicate}"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// From test_native_constant_driver_semantics.py::test_bram_write_data_depends_on_enable_driver
#[test]
fn bram_write_data_depends_on_enable_driver() {
    for port in ["A", "B"] {
        for name in ["ordinary_source", "user_PACKER_GND_source"] {
            for shape in ["dynamic", "registered", "unknown", "zero", "one"] {
                let mut doc = bram_design("X13Y4_BRAM");
                let module = top_mut(&mut doc);
                let ram = &mut module["cells"]["ram"];
                ram["parameters"]["PORTA_WIDTH"] = json!("00000");
                ram["parameters"]["PORTB_WIDTH"] = json!("00000");
                ram["connections"][format!("We{port}")] = json!([4]);
                ram["connections"][format!("DataIn{port}[0]")] = json!([3]);
                ram["port_directions"][format!("We{port}")] = json!("input");
                ram["port_directions"][format!("DataIn{port}[0]")] = json!("input");
                let registered = shape == "registered";
                let output_port = if registered { "Q" } else { "F" };
                let init = match shape {
                    "dynamic" => "1010101010101010",
                    "unknown" => "xxxxxxxxxxxxxxxx",
                    "one" => "1111111111111111",
                    _ => "0000000000000000",
                };
                let mut driver = json!({"type": "GENERIC_SLICE", "attributes": {},
                    "parameters": {"K": "100", "FF_USED": if registered {"1"} else {"0"}, "INIT": init},
                    "port_directions": {"I": "input", output_port: "output"},
                    "connections": {"I": [2, "x", "x", "x"], output_port: [4]}});
                if registered {
                    driver["port_directions"]["CLK"] = json!("input");
                    driver["connections"]["CLK"] = json!([3]);
                }
                module["cells"][name] = driver;
                module["netnames"]["write_enable"] = json!({"bits": [4], "attributes": {}});
                let run = pnr(&devdb("tiered"), &doc, env(&[]), &Stages::pack_only());
                run.assert_ok();
                let data = bits(&run.cell("ram")["connections"][format!("DataIn{port}")]);
                assert_eq!(!data.is_empty(), shape != "zero", "{port} {name} {shape}");
            }
        }
    }
}

fn left_io_design(name: &str, driver: serde_json::Value, bel_attr: bool) -> serde_json::Value {
    let mut doc = bram_design("X13Y4_BRAM");
    let module = top_mut(&mut doc);
    module["cells"][name] = driver;
    let attrs = if bel_attr {
        json!({"NEXTPNR_BEL": "X0Y4_IOB0", "BEL": "X0Y4_IOB0"})
    } else {
        json!({"NEXTPNR_BEL": "X0Y4_IOB0"})
    };
    module["cells"]["pad"] = json!({"type": "GENERIC_IOB", "parameters": {}, "attributes": attrs,
        "port_directions": {"I": "input"}, "connections": {"I": [4]}});
    module["netnames"]["data"] = json!({"bits": [4], "attributes": {}});
    doc
}

/// From test_native_constant_driver_semantics.py::test_left_io_data_uses_actual_constant_value
#[test]
fn left_io_data_uses_actual_constant_value() {
    for name in ["ordinary_source", "user_PACKER_GND_source"] {
        for init in [0i64, 0xFFFF, 0xAAAA] {
            let driver = json!({"type": "GENERIC_SLICE", "attributes": {},
                "parameters": {"K": "100", "INIT": format!("{init:016b}"), "FF_USED": "0"},
                "port_directions": {"I": "input", "F": "output"},
                "connections": {"I": [2, "x", "x", "x"], "F": [4]}});
            let doc = left_io_design(name, driver, true);
            let run = pnr(
                &devdb("strict_pcf"),
                &doc,
                env(&[("AGRV2K_IO_PINPACK", "1")]),
                &Stages::pack_only(),
            );
            run.assert_ok();
            let cells = cells_of(&run);
            let pad = &cells["pad"];
            assert_eq!(pad["attributes"]["NEXTPNR_BEL"], "X0Y4_IOB0");
            assert_eq!(
                !bits(&pad["connections"]["I"]).is_empty(),
                init != 0,
                "{name} {init}"
            );
            assert_eq!(
                pad["attributes"].get("AGRV2K_IO_DATA_GND").is_some(),
                init == 0,
                "{name} {init}"
            );
            if init != 0 {
                assert_eq!(pad["connections"]["I"], cells[name]["connections"]["F"]);
                assert_eq!(int2(&cells[name]["parameters"]["INIT"]), init);
                assert_eq!(
                    cells[name]["attributes"]["AGRV2K_SPECIAL_ROUTE_CLASS"],
                    "L48_LEFT_OUTPUT"
                );
            }
        }
    }
}

/// From test_native_constant_driver_semantics.py::test_characterized_left_io_register_remains_live
#[test]
fn characterized_left_io_register_remains_live() {
    for name in ["ordinary_source", "user_PACKER_GND_source"] {
        let driver = json!({"type": "GENERIC_SLICE", "attributes": {"NEXTPNR_BEL": "X14Y11_SLICE4"},
            "parameters": {"K": "100", "INIT": format!("{:016b}", 0xAAAA), "FF_USED": "1"},
            "port_directions": {"I": "input", "CLK": "input", "Q": "output"},
            "connections": {"I": [2, "x", "x", "x"], "CLK": [3], "Q": [4]}});
        let doc = left_io_design(name, driver, false);
        let run = pnr(
            &devdb("strict_pcf"),
            &doc,
            env(&[("AGRV2K_IO_PINPACK", "1")]),
            &Stages::pack_only(),
        );
        run.assert_ok();
        let cells = cells_of(&run);
        assert_eq!(
            cells["pad"]["connections"]["I"],
            cells[name]["connections"]["Q"]
        );
        assert!(
            cells["pad"]["attributes"]
                .get("AGRV2K_IO_DATA_GND")
                .is_none()
        );
    }
}

// ---------------------------------------------------------------- generated names

/// From test_native_generated_name_collisions.py::test_generated_constant_and_seed_names_preserve_feedback
#[test]
fn generated_constant_and_seed_names_preserve_feedback() {
    for replicate in [false, true] {
        for surface in ["cell", "net"] {
            for base in [
                "ordinary",
                "$PACKER_GND",
                "$PACKER_VCC",
                "$CARRY_SEED",
                "$CARRY_VCC",
            ] {
                let mut design = CarryJson::new();
                let fas = design.feedback_registered_chain(4, "fb");
                let fa = fas[0].clone();
                for (index, member) in fas.iter().enumerate() {
                    design.conns(member)["A"] = json!([(1 - index % 2).to_string()]);
                }
                let name = if surface == "net" && base != "ordinary" {
                    format!("{base}_NET")
                } else {
                    base.to_string()
                };
                if surface == "cell" {
                    rename_cell(&mut design, "fb_ff_0", &name);
                } else {
                    rename_net(&mut design, "fb_q_0", &name);
                }
                let extra: &[(&str, &str)] = if replicate {
                    &[("AGRV2K_LOCAL_CONSTANTS", "1")]
                } else {
                    &[]
                };
                let run = carry_pack(&design, extra);
                run.assert_ok();
                let cells = cells_of(&run);
                let what = format!("{replicate} {surface} {base}");
                let carry = &cells[&format!("{fa}_CARRY")];
                for (index, member) in fas.iter().enumerate() {
                    let packed = &cells[&format!("{member}_CARRY")];
                    assert_eq!(int2(&packed["parameters"]["FF_USED"]), 1, "{what}");
                    assert_eq!(
                        packed["connections"]["I"][1], packed["connections"]["Q"][0],
                        "{what}"
                    );
                    assert_eq!(
                        int2(&packed["parameters"]["INIT"]),
                        if index % 2 == 1 { 0x3CC0 } else { 0xC3FC },
                        "{what}"
                    );
                }
                let seed: Vec<_> = cells
                    .values()
                    .filter(|c| c["connections"].get("COUT") == Some(&carry["connections"]["CIN"]))
                    .collect();
                assert_eq!(seed.len(), 1, "{what}");
                assert_eq!(int2(&seed[0]["parameters"]["INIT"]) & 0xFF, 0, "{what}");
                let d = &carry["connections"]["I"][3];
                let drivers: Vec<_> = cells
                    .values()
                    .filter(|c| c["connections"].get("F") == Some(&json!([d])))
                    .collect();
                assert_eq!(drivers.len(), 1, "{what}");
                assert_eq!(int2(&drivers[0]["parameters"]["FF_USED"]), 0, "{what}");
                assert_eq!(int2(&drivers[0]["parameters"]["INIT"]), 0xFFFF, "{what}");
            }
        }
    }
}

/// From test_native_generated_name_collisions.py::test_carry_generated_cells_avoid_occupied_suffixes
#[test]
fn carry_generated_cells_avoid_occupied_suffixes() {
    for reserved in ["$CARRY_SEED", "$CARRY_VCC", "fb_fa_0_CARRY"] {
        let mut design = CarryJson::new();
        design.feedback_registered_chain(1, "fb");
        let q = design.port("fb_ff_0", "Q")[0].clone();
        let mut outputs = Vec::new();
        for suffix in ["", "_1", "_2"] {
            let name = format!("{reserved}{suffix}");
            let bit = design.net(&format!("{name}_output"));
            design.cells.insert(
                name.clone(),
                json!({"type": "GENERIC_SLICE", "attributes": {},
                "parameters": {"K": "100", "FF_USED": "0", "INIT": "1010101010101010"},
                "port_directions": {"I": "input", "F": "output"},
                "connections": {"I": [q, "x", "x", "x"], "F": [bit]}}),
            );
            outputs.push(name);
        }
        let run = carry_pack(&design, &[]);
        run.assert_ok();
        let cells = cells_of(&run);
        for name in &outputs {
            assert_eq!(cells[name]["type"], "GENERIC_SLICE", "{name}");
            assert_eq!(int2(&cells[name]["parameters"]["INIT"]), 0xAAAA, "{name}");
            assert_eq!(int2(&cells[name]["parameters"]["FF_USED"]), 0, "{name}");
        }
        let carry: Vec<_> = cells
            .values()
            .filter(|c| {
                c["connections"]
                    .get("CIN")
                    .is_some_and(|v| !bits(v).is_empty())
                    && int2(&c["parameters"]["FF_USED"]) != 0
            })
            .collect();
        assert_eq!(carry.len(), 1, "{reserved}");
        assert_eq!(
            carry[0]["connections"]["I"][1],
            carry[0]["connections"]["Q"][0]
        );
        for name in &outputs {
            assert_eq!(
                carry[0]["connections"]["Q"][0], cells[name]["connections"]["I"][0],
                "{name}"
            );
        }
    }
}

/// From test_native_generated_name_collisions.py::test_bram_live_enable_does_not_alias_named_shared_constant
#[test]
fn bram_live_enable_does_not_alias_named_shared_constant() {
    for name in ["ordinary_enable", "$PACKER_GND_NET", "$PACKER_VCC_NET"] {
        for shared in [false, true] {
            let mut doc = bram_design("X13Y4_BRAM");
            let module = top_mut(&mut doc);
            let ram = &mut module["cells"]["ram"];
            ram["parameters"]["PORTA_WIDTH"] = json!("00000");
            ram["parameters"]["PORTB_WIDTH"] = json!("00000");
            ram["connections"]["WeA"] = json!([4]);
            ram["connections"]["DataInA[0]"] = json!([3]);
            ram["port_directions"]["WeA"] = json!("input");
            ram["port_directions"]["DataInA[0]"] = json!("input");
            if shared {
                ram["connections"]["ReA"] = json!(["0"]);
                ram["connections"]["ClkEn0"] = json!(["1"]);
                ram["port_directions"]["ReA"] = json!("input");
                ram["port_directions"]["ClkEn0"] = json!("input");
            }
            module["cells"]["enable"] = json!({"type": "GENERIC_SLICE", "attributes": {},
                "parameters": {"K": "100", "FF_USED": "0", "INIT": "1010101010101010"},
                "port_directions": {"I": "input", "F": "output"},
                "connections": {"I": [2, "x", "x", "x"], "F": [4]}});
            module["netnames"][name] = json!({"bits": [4], "attributes": {}});
            let run = pnr(
                &devdb("tiered"),
                &doc,
                env(&[("AGRV2K_BRAM_HARDCONST", "1")]),
                &Stages::pack_only(),
            );
            run.assert_ok();
            let cells = cells_of(&run);
            assert_eq!(
                cells["ram"]["connections"]["WeA"], cells["enable"]["connections"]["F"],
                "{name} {shared}"
            );
            assert!(
                !bits(&cells["ram"]["connections"]["DataInA"]).is_empty(),
                "{name} {shared}"
            );
            assert_eq!(int2(&cells["enable"]["parameters"]["INIT"]), 0xAAAA);
        }
    }
}

// ---------------------------------------------------------------- unused constants

fn counter() -> CarryJson {
    let mut design = CarryJson::new();
    for (index, name) in design.feedback_registered_chain(4, "fb").iter().enumerate() {
        design.conns(name)["A"] = json!([(index % 2).to_string()]);
    }
    design
}

fn slices(cells: &serde_json::Map<String, serde_json::Value>) -> Vec<&serde_json::Value> {
    cells
        .values()
        .filter(|c| c["type"] == "GENERIC_SLICE")
        .collect()
}

/// From test_native_unused_constants.py::test_disabled_reclamation_preserves_original_packing.
/// With reclamation off the generated constants stay until the end of pack,
/// which removes a $PACKER_GND/$PACKER_VCC packing has left without users (a
/// Q32 addition: the placer would leave it on a random site), so the counter
/// packs to 6 slices (9 with local constants) where upstream packed 8 (11).
#[test]
fn disabled_constant_reclamation_preserves_original_packing() {
    for flag in [None, Some("0"), Some(""), Some("true")] {
        for replicate in [false, true] {
            let mut extra = vec![];
            if let Some(f) = flag {
                extra.push(("AGRV2K_PRUNE_UNUSED_CONSTANTS", f));
            }
            if replicate {
                extra.push(("AGRV2K_LOCAL_CONSTANTS", "1"));
            }
            let run = carry_pack(&counter(), &extra);
            run.assert_ok();
            let cells = cells_of(&run);
            let s = slices(&cells);
            assert_eq!(
                s.len(),
                if replicate { 9 } else { 6 },
                "{flag:?} {replicate}"
            );
            assert_eq!(
                s.iter()
                    .map(|c| int2(&c["parameters"]["FF_USED"]))
                    .sum::<i64>(),
                4
            );
        }
    }
}

/// From test_native_unused_constants.py::test_folded_operands_do_not_leave_unused_generated_slices
#[test]
fn folded_operands_do_not_leave_unused_generated_slices() {
    for replicate in [false, true] {
        let mut extra = vec![("AGRV2K_PRUNE_UNUSED_CONSTANTS", "1")];
        if replicate {
            extra.push(("AGRV2K_LOCAL_CONSTANTS", "1"));
        }
        let run = carry_pack(&counter(), &extra);
        run.assert_ok();
        let cells = cells_of(&run);
        let s = slices(&cells);
        assert_eq!(s.len(), 6, "{replicate}");
        assert_eq!(
            s.iter()
                .map(|c| int2(&c["parameters"]["FF_USED"]))
                .sum::<i64>(),
            4
        );
        let mut users = std::collections::HashSet::new();
        for c in cells.values() {
            for (port, b) in c["connections"].as_object().unwrap() {
                if c["port_directions"].get(port) == Some(&json!("input")) {
                    users.extend(bits(b).into_iter().map(|v| v.to_string()));
                }
            }
        }
        for c in &s {
            let used = c["connections"]
                .as_object()
                .unwrap()
                .iter()
                .any(|(port, b)| {
                    c["port_directions"].get(port) == Some(&json!("output"))
                        && bits(b).iter().any(|v| users.contains(&v.to_string()))
                });
            assert!(used, "unused slice {c}");
        }
    }
}

/// From test_native_unused_constants.py::test_required_bram_constant_address_keeps_a_driver
#[test]
fn required_bram_constant_address_keeps_a_driver() {
    for replicate in [false, true] {
        for value in [0i64, 1] {
            let mut doc = bram_design("X13Y4_BRAM");
            let ram = &mut top_mut(&mut doc)["cells"]["ram"];
            ram["parameters"]["PORTA_WIDTH"] = json!("00000");
            ram["parameters"]["PORTB_WIDTH"] = json!("00000");
            for index in [10, 11] {
                let port = format!("AddressA[{index}]");
                ram["connections"][&port] = json!([value.to_string()]);
                ram["port_directions"][&port] = json!("input");
            }
            let mut extra = vec![
                ("AGRV2K_PRUNE_UNUSED_CONSTANTS", "1"),
                ("AGRV2K_BRAM_HARDCONST", "1"),
            ];
            if replicate {
                extra.push(("AGRV2K_LOCAL_CONSTANTS", "1"));
            }
            let run = pnr(&devdb("tiered"), &doc, env(&extra), &Stages::pack_only());
            run.assert_ok();
            let cells = cells_of(&run);
            let address = bits(&cells["ram"]["connections"]["AddressA"]);
            assert_eq!(address.len(), 2);
            for bit in address {
                let drivers: Vec<_> = cells
                    .values()
                    .filter(|c| c["connections"].get("F") == Some(&json!([bit])))
                    .collect();
                assert_eq!(drivers.len(), 1, "{replicate} {value}");
                assert_eq!(int2(&drivers[0]["parameters"]["FF_USED"]), 0);
                assert_eq!(
                    int2(&drivers[0]["parameters"]["INIT"]),
                    if value == 1 { 0xFFFF } else { 0 }
                );
            }
        }
    }
}

fn imported_unused_constant(reserved: bool) {
    for value in [0, 1] {
        for keep in [false, true] {
            let mut design = counter();
            let name = match (reserved, value) {
                (false, _) => "user_constant",
                (true, 1) => "$PACKER_VCC",
                _ => "$PACKER_GND",
            };
            let bit = design.net("observed_user_constant");
            let attrs = if keep {
                json!({"keep": "1", "BEL": "X14Y10_SLICE0"})
            } else {
                json!({})
            };
            design.cells.insert(name.into(), json!({"type": "GENERIC_SLICE", "attributes": attrs,
                "parameters": {"K": "100", "FF_USED": "0", "INIT": (if value == 1 { "1" } else { "0" }).repeat(16)},
                "port_directions": {"F": "output"}, "connections": {"F": [bit]}}));
            let run = carry_pack(&design, &[("AGRV2K_PRUNE_UNUSED_CONSTANTS", "1")]);
            run.assert_ok();
            let cell = run.cell(name);
            assert!(
                !bits(&cell["connections"]["F"]).is_empty(),
                "{value} {reserved} {keep}"
            );
            assert_eq!(
                int2(&cell["parameters"]["INIT"]),
                if value == 1 { 0xFFFF } else { 0 }
            );
            if keep {
                assert_eq!(int2(&cell["attributes"]["keep"]), 1);
                assert_eq!(cell["attributes"]["BEL"], "X14Y10_SLICE0");
            }
        }
    }
}

/// From test_native_unused_constants.py::test_imported_unused_constant_is_not_owned_by_cleanup
#[test]
fn imported_unused_user_constant_is_not_owned_by_cleanup() {
    imported_unused_constant(false);
}

/// From test_native_unused_constants.py::test_imported_unused_constant_is_not_owned_by_cleanup
#[test]
fn imported_unused_constant_with_reserved_name_is_not_owned_by_cleanup() {
    imported_unused_constant(true);
}

// ---------------------------------------------------------------- output bridges

/// `test_native_bram_output_reservation.fixture`.
fn reservation_fixture(width: u32, endpoint: u32, site: u32) -> serde_json::Value {
    let mut cells = json!({
        "ram": {"type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": format!("{width:05b}")},
            "attributes": {"BEL": format!("X13Y{site}_BRAM")},
            "port_directions": {"DataOutA": "output", "Clk0": "input"},
            "connections": {"DataOutA": (100..118).collect::<Vec<_>>(), "Clk0": [3]}},
        "clock": {"type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
            "port_directions": {"CLK": "output"}, "connections": {"CLK": [3]}},
    });
    for (lane, output) in [(13, endpoint), (14, 5)] {
        cells[format!("mcu_h{output}")] = json!({"type": "MCU_DOUT", "parameters": {}, "attributes": {},
            "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [100 + lane]}});
    }
    document(
        cells,
        json!({"clock": {"bits": [3], "attributes": {}},
        "output_bus": {"bits": (100..118).collect::<Vec<_>>(), "attributes": {}}}),
    )
}

/// From test_native_output_bridge_fallback.py::test_unavailable_bridge_does_not_bypass_native_legality
#[test]
fn unavailable_bridge_does_not_bypass_native_legality() {
    let run = pnr(
        &devdb("strict"),
        &reservation_fixture(8, 4, 3),
        env(&[("AGRV2K_BRAM_PINPACK", "1"), ("AGRV2K_IO_PINPACK", "1")]),
        &Stages::full(),
    );
    run.assert_log("retaining original net for routing");
    run.assert_fails_with("Bel 'X13Y3_BRAM' of type 'ALTA_BRAM9K' is not valid for cell 'ram'");
    assert!(run.written.is_none());
}

/// From test_native_output_bridge_legality.py::test_bridge_chooses_legal_site_before_placement
#[test]
fn bridge_chooses_legal_site_before_placement() {
    let slice_bel = regex::Regex::new(r"^X\d+Y\d+_SLICE\d+$").unwrap();
    for memory in ["memory_a", "renamed_storage"] {
        let cells = json!({
            memory: {"type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": "01000"},
                "attributes": {"BEL": "X13Y4_BRAM"},
                "port_directions": {"DataOutA": "output", "Clk0": "input", "AddressA": "input"},
                "connections": {"DataOutA": (100..118).collect::<Vec<_>>(), "Clk0": [3],
                    "AddressA": ["x","x","x","x","x","x","x","x","x","x","x","x","0"]}},
            "clock": {"type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
                "port_directions": {"CLK": "output"}, "connections": {"CLK": [3]}},
            "mcu_h3": {"type": "MCU_DOUT", "parameters": {}, "attributes": {},
                "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [112]}},
        });
        let doc = document(
            cells,
            json!({"clock": {"bits": [3], "attributes": {}},
            "data": {"bits": (100..118).collect::<Vec<_>>(), "attributes": {}}}),
        );
        let run = pnr(
            &devdb("strict"),
            &doc,
            env(&[("AGRV2K_BRAM_PINPACK", "1"), ("AGRV2K_IO_PINPACK", "1")]),
            &Stages::full(),
        );
        run.assert_ok();
        let module = run.module();
        let sink = &module["cells"]["mcu_h3"]["connections"]["DOUT"];
        let bridges: Vec<_> = module["cells"]
            .as_object()
            .unwrap()
            .values()
            .filter(|c| c["type"] == "GENERIC_SLICE" && c["connections"].get("F") == Some(sink))
            .collect();
        assert_eq!(bridges.len(), 1, "{memory}");
        let bridge = bridges[0];
        let bel = bridge["attributes"]["NEXTPNR_BEL"].as_str().unwrap();
        assert!(slice_bel.is_match(bel), "{bel}");
        assert_eq!(
            bridge["attributes"]["AGRV2K_SOURCE_TYPED_XBAR"]
                .as_str()
                .unwrap()
                .trim(),
            "1"
        );
        let original = &module["cells"][memory]["connections"]["DataOutA"][12];
        let pin = bits(&bridge["connections"]["I"])
            .iter()
            .position(|b| b == original)
            .unwrap();
        let routed = module["netnames"]
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["bits"] == bridge["connections"]["F"])
            .unwrap();
        let routing = routed["attributes"]["ROUTING"].as_str().unwrap();
        assert!(!routing.is_empty());
        assert!(
            routing.contains(bel.rsplit_once('_').unwrap().0),
            "{routing}"
        );
        let truth = int2(&bridge["parameters"]["INIT"]);
        assert!(
            (0..16).all(|a| ((truth >> a) & 1) == ((a >> pin) & 1)),
            "{truth:#x} pin {pin}"
        );
    }
}

// ---------------------------------------------------------------- required routes

fn required_route(route: &str) -> Run {
    let cells = json!({
        "ram": {"type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": "01111"},
            "attributes": {"BEL": "X13Y4_BRAM"},
            "port_directions": {"DataOutA": "output", "Clk0": "input"},
            "connections": {"DataOutA": (100..118).collect::<Vec<_>>(), "Clk0": [3]}},
        "clock": {"type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
            "port_directions": {"CLK": "output"}, "connections": {"CLK": [3]}},
        "mcu_h3": {"type": "MCU_DOUT", "parameters": {}, "attributes": {},
            "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [103]}},
    });
    let doc = document(
        cells,
        json!({"readback": {"bits": [103],
        "attributes": {"AGRV2K_REQUIRED_ROUTE": route}}}),
    );
    pnr(
        &devdb("strict"),
        &doc,
        env(&[("AGRV2K_BRAM_PINPACK", "1"), ("AGRV2K_BRAM_HARDCONST", "1")]),
        &Stages::full(),
    )
}

const RR_ROOT: &str = "X13Y4_BufMUX03";
const RR_DST: &str = "X14Y4_RMUX08";

fn rr_valid() -> String {
    format!("{RR_ROOT};;1;{RR_DST};{RR_ROOT}.{RR_DST};1")
}

/// From test_native_required_routes.py::test_required_route_import (valid)
#[test]
fn valid_required_route_is_reserved_and_routed() {
    let run = required_route(&rr_valid());
    run.assert_ok();
    run.assert_log("reserved 1 required route tree(s)");
    let net = &run.module()["netnames"]["readback"];
    assert!(
        net["attributes"]["ROUTING"]
            .as_str()
            .unwrap()
            .contains(&format!("{RR_ROOT}.{RR_DST}"))
    );
}

/// From test_native_required_routes.py::test_required_route_import (refusals)
#[test]
fn malformed_required_routes_are_refused() {
    let cases: [(String, &[&str]); 4] = [
        ("NONEXISTENT;;1".into(), &["required route wire"]),
        (
            format!("{RR_ROOT};;1;{RR_DST};NONEXISTENT;1"),
            &["required route pip"],
        ),
        (
            format!("{RR_DST};;1"),
            &[
                "differs from its placed driver",
                "mandatory BRAM output prefix conflicts at X14Y4_RMUX08",
            ],
        ),
        (
            format!("{};{RR_DST};{RR_ROOT}.{RR_DST};1", rr_valid()),
            &["disconnected or has multiple parents"],
        ),
    ];
    for (route, errors) in cases {
        let run = required_route(&route);
        assert!(!run.ok, "{route} accepted:\n{}", run.tail());
        assert!(
            errors.iter().any(|e| run.has(e)),
            "{route}:\n{}",
            run.tail()
        );
        assert!(run.written.is_none());
    }
}

// ---------------------------------------------------------------- prebound primitives

/// `test_uarch_register_input_legality._lut`.
fn lut(init: u32, inputs: serde_json::Value, output: i64) -> serde_json::Value {
    json!({"hide_name": 0, "type": "LUT",
        "parameters": {"INIT": format!("{init:016b}"), "K": format!("{:032b}", 4)},
        "attributes": {}, "port_directions": {"I": "input", "Q": "output"},
        "connections": {"I": inputs, "Q": [output]}})
}

/// `test_uarch_register_input_legality._raw_dff`.
fn raw_dff(clock: i64, data: serde_json::Value, q: i64, bel: Option<&str>) -> serde_json::Value {
    let attrs = match bel {
        Some(bel) => json!({"NEXTPNR_BEL": bel, "BEL_STRENGTH": format!("{:032b}", 5)}),
        None => json!({}),
    };
    json!({"hide_name": 0, "type": "DFF", "parameters": {}, "attributes": attrs,
        "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
        "connections": {"CLK": [clock], "D": [data], "Q": [q]}})
}

/// `test_uarch_register_input_legality._design`: adds one admitted clock per
/// clock bit.
fn register_design(
    mut cells: serde_json::Map<String, serde_json::Value>,
    netnames: &[(&str, i64)],
) -> serde_json::Value {
    let mut clocks: Vec<i64> = cells
        .values()
        .filter_map(|c| {
            let b = c["connections"].get("CLK")?.as_array()?;
            if b.len() == 1 { b[0].as_i64() } else { None }
        })
        .collect();
    clocks.sort();
    clocks.dedup();
    for (i, bit) in clocks.iter().enumerate() {
        cells.insert(format!("typed_mcu_bus_clock_{i}"), json!({"hide_name": 0, "type": "MCU_BUS_CLOCK",
            "parameters": {}, "attributes": {}, "port_directions": {"CLK": "output"}, "connections": {"CLK": [bit]}}));
    }
    let mut nn = serde_json::Map::new();
    for (name, bit) in netnames {
        nn.insert(
            name.to_string(),
            json!({"hide_name": 0, "bits": [bit], "attributes": {}}),
        );
    }
    document(
        serde_json::Value::Object(cells),
        serde_json::Value::Object(nn),
    )
}

/// From test_prebound_primitive_packing.py::test_packing_preserves_bound_primitive_location_and_strength
#[test]
fn packing_preserves_bound_primitive_location_and_strength() {
    let (lut_bel, ff_bel) = ("X14Y11_SLICE0", "X14Y11_SLICE1");
    for shape in ["lut", "ff", "fused_lut", "fused_ff", "separate"] {
        let mut cells = serde_json::Map::new();
        if shape != "ff" {
            let mut logic = lut(0, json!(["x", "x", "x", "x"]), 20);
            if ["lut", "fused_lut", "separate"].contains(&shape) {
                logic["attributes"] =
                    json!({"NEXTPNR_BEL": lut_bel, "BEL_STRENGTH": format!("{:032b}", 5)});
            }
            cells.insert("logic".into(), logic);
        }
        if shape != "lut" {
            let data = if shape == "ff" { json!("0") } else { json!(20) };
            let bel = ["ff", "fused_ff", "separate"]
                .contains(&shape)
                .then_some(ff_bel);
            cells.insert("state".into(), raw_dff(2, data, 21, bel));
        }
        let doc = register_design(cells, &[("data", 20), ("q", 21)]);
        let run = pnr(
            &devdb("strict"),
            &doc,
            env(&[]),
            &Stages::no_route().seed(1),
        );
        run.assert_ok();
        let packed = cells_of(&run);
        let mut expected = vec![];
        if ["lut", "fused_lut", "separate"].contains(&shape) {
            expected.push(("logic_LC", lut_bel));
        }
        if ["ff", "separate"].contains(&shape) {
            expected.push(("state_DFFLC", ff_bel));
        }
        if shape == "fused_ff" {
            expected.push(("logic_LC", ff_bel));
        }
        for (name, bel) in expected {
            assert_eq!(
                packed[name]["attributes"]["NEXTPNR_BEL"], bel,
                "{shape} {name}"
            );
            assert_eq!(
                int2(&packed[name]["attributes"]["BEL_STRENGTH"]),
                5,
                "{shape} {name}"
            );
        }
        if shape.starts_with("fused") {
            assert_eq!(
                int2(&packed["logic_LC"]["parameters"]["FF_USED"]),
                1,
                "{shape}"
            );
            assert!(!packed.contains_key("state_DFFLC"), "{shape}");
        }
        if shape == "separate" {
            assert_eq!(int2(&packed["logic_LC"]["parameters"]["FF_USED"]), 0);
        }
    }
}
