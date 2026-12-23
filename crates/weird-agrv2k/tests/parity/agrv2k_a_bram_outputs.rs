//! BRAM output identities, saved output/readback paths and optional saved
//! address prefixes.

use crate::agrv2k_a_support as support;

use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use support::*;

fn chipdb_s() -> String {
    chipdb().to_string_lossy().into_owned()
}

fn mcu_dout(bit: Value) -> Value {
    json!({
        "type": "MCU_DOUT", "parameters": {}, "attributes": {},
        "port_directions": {"DOUT": "input"}, "connections": {"DOUT": [bit]},
    })
}

fn bus_clock(bit: u64) -> Value {
    json!({
        "type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
        "port_directions": {"CLK": "output"}, "connections": {"CLK": [bit]},
    })
}

fn identity_sink(bit: u64) -> Value {
    json!({
        "type": "GENERIC_SLICE", "attributes": {},
        "parameters": {"K": "100", "INIT": "1010101010101010", "FF_USED": "0"},
        "port_directions": {"I": "input", "F": "output", "Q": "output"},
        "connections": {"I": [bit, "x", "x", "x"], "F": [], "Q": []},
    })
}

/// `design` of test_native_bram_output_bridges.py.
fn output_bridge_design(lanes: &[u64], memory: &str) -> Value {
    let mut cells = json!({
        memory: {
            "type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": "00000"},
            "attributes": {"BEL": "X13Y4_BRAM"},
            "port_directions": {"DataOutA": "output", "Clk0": "input"},
            "connections": {"DataOutA": (100..118).collect::<Vec<u64>>(), "Clk0": [3]},
        },
        "clock": bus_clock(3),
    });
    for lane in lanes {
        cells[format!("mcu_h{lane}")] = mcu_dout(json!(100 + lane));
    }
    document(
        cells,
        json!({
            "clock": {"bits": [3], "attributes": {}},
            "data": {"bits": (100..118).collect::<Vec<u64>>(), "attributes": {}},
        }),
    )
}

/// From test_native_bram_output_bridges.py::test_output_bridge_preserves_lane_semantics
#[test]
fn output_bridge_preserves_lane_semantics() {
    let data = chipdb_s();
    let cases: [(&[u64], usize, bool); 5] = [
        (&[12], 1, false),
        (&[4, 5], 1, false),
        (&[0], 0, false),
        (&[4, 5, 12], 2, false),
        (&[12], 0, true),
    ];
    for memory in ["storage", "completely_renamed"] {
        for (lanes, expected, disabled) in cases {
            let case = format!("{memory} lanes {lanes:?} disabled {disabled}");
            let mut env = vec![
                ("AGRV2K_DATA", data.as_str()),
                ("AGRV2K_BRAM_PINPACK", "1"),
                ("AGRV2K_IO_PINPACK", "1"),
            ];
            if disabled {
                env.push(("AGRV2K_NO_BRAM_OUTPUT_AUTOBRIDGE", "1"));
            }
            let out = run(
                &devdb("strict"),
                &output_bridge_design(lanes, memory),
                &env,
                &Invocation::pack_only(),
            );
            assert!(out.ok, "{case}:\n{}", out.tail());
            let ram = out.cell(memory);
            let identities: Vec<&Value> = out
                .cells()
                .values()
                .filter(|c| c["type"] == "GENERIC_SLICE")
                .collect();
            assert_eq!(identities.len(), expected, "{case}");
            let mut observed = 0;
            for &lane in lanes {
                let origin = &conn(ram, "DataOutA")[lane as usize];
                let sink = &conn(out.cell(&format!("mcu_h{lane}")), "DOUT")[0];
                if origin == sink {
                    continue;
                }
                let matches: Vec<&&Value> = identities
                    .iter()
                    .filter(|c| conn(c, "F") == std::slice::from_ref(sink))
                    .collect();
                assert_eq!(matches.len(), 1, "{case} lane {lane}");
                let cell = matches[0];
                let inputs = conn(cell, "I");
                assert_eq!(inputs.iter().filter(|b| *b == origin).count(), 1, "{case}");
                let pin = inputs.iter().position(|b| b == origin).unwrap();
                let truth = param(cell, "INIT");
                assert!(
                    (0..16).all(|a| (truth >> a) & 1 == (a >> pin) & 1),
                    "{case}: not an identity on I[{pin}]"
                );
                assert_eq!(param(cell, "FF_USED"), 0, "{case}");
                observed += 1;
            }
            assert_eq!(observed, expected, "{case}");
        }
    }
}

/// `fixture` of test_native_bram_output_reservation.py.
fn reservation_design(width: u64, endpoint: u64, site: u64, shared: bool, memory: &str) -> Value {
    let mut cells = json!({
        memory: {
            "type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": bin(width, 5)},
            "attributes": {"BEL": format!("X13Y{site}_BRAM")},
            "port_directions": {"DataOutA": "output", "Clk0": "input"},
            "connections": {"DataOutA": (100..118).collect::<Vec<u64>>(), "Clk0": [3]},
        },
        "clock": bus_clock(3),
    });
    for (lane, output) in [(13, endpoint), (14, 5)] {
        cells[format!("mcu_h{output}")] = mcu_dout(json!(100 + lane));
    }
    if shared {
        cells["unrelated_sink"] = identity_sink(113);
    }
    document(
        cells,
        json!({
            "clock": {"bits": [3], "attributes": {}},
            "output_bus": {"bits": (100..118).collect::<Vec<u64>>(), "attributes": {}},
        }),
    )
}

/// From test_native_bram_output_reservation.py::test_saved_output_path_requires_actual_endpoint
#[test]
fn saved_output_path_requires_actual_endpoint() {
    let data = chipdb_s();
    let cases = [
        (8, 4, 4, false, true),
        (0, 4, 4, false, true),
        (8, 13, 4, false, false),
        (0, 13, 4, false, false),
        (8, 4, 3, false, false),
        (8, 4, 4, true, false),
    ];
    for memory in ["ram", "independently_renamed"] {
        for (width, endpoint, site, shared, reserve) in cases {
            let case =
                format!("{memory} width {width} endpoint {endpoint} site {site} shared {shared}");
            let out = run(
                &devdb("strict"),
                &reservation_design(width, endpoint, site, shared, memory),
                &[
                    ("AGRV2K_BRAM_PINPACK", "1"),
                    ("AGRV2K_IO_PINPACK", "1"),
                    ("AGRV2K_DATA", &data),
                ],
                &Invocation::pack_only(),
            );
            assert!(out.ok, "{case}:\n{}", out.tail());
            assert_eq!(
                out.has("pre-routed simultaneous x9 q4 over"),
                reserve,
                "{case}:\n{}",
                out.tail()
            );
        }
    }
}

/// From test_native_bram_output_prefix.py::test_mandatory_readback_prefix_is_bound_for_router
#[test]
fn mandatory_readback_prefix_is_bound_for_router() {
    let data = chipdb_s();
    for memory in ["ram", "unrelated_storage_name"] {
        for shared_address_ground in [false, true] {
            let case = format!("{memory} shared_address_ground {shared_address_ground}");
            let mut cells = json!({
                memory: {
                    "type": "ALTA_BRAM9K", "parameters": {"PORTA_WIDTH": "01111"},
                    "attributes": {"BEL": "X13Y4_BRAM"},
                    "port_directions": {"DataOutA": "output", "Clk0": "input"},
                    "connections": {"DataOutA": (100..118).collect::<Vec<u64>>(), "Clk0": [3]},
                },
                "clock": bus_clock(3),
                "mcu_h3": mcu_dout(json!(103)),
                "mcu_hresp": {
                    "type": "MCU_AHB_HRESP", "parameters": {}, "attributes": {},
                    "port_directions": {"DOUT": "input"}, "connections": {"DOUT": ["0"]},
                },
            });
            if shared_address_ground {
                cells[memory]["port_directions"]["AddressA"] = json!("input");
                cells[memory]["connections"]["AddressA"] = json!(vec!["0"; 13]);
            }
            let design = document(
                cells,
                json!({
                    "readback": {"bits": [103], "attributes": {}},
                    "clock": {"bits": [3], "attributes": {}},
                }),
            );
            let out = run(
                &devdb("strict"),
                &design,
                &[
                    ("AGRV2K_BRAM_PINPACK", "1"),
                    ("AGRV2K_BRAM_HARDCONST", "1"),
                    ("AGRV2K_DATA", &data),
                ],
                &Invocation::route(),
            );
            assert!(out.ok, "{case}:\n{}", out.tail());
            let nets = out.top()["netnames"].as_object().unwrap();
            let readback = &nets["readback"];
            let routing = readback["attributes"]["ROUTING"].as_str().unwrap();
            assert!(
                routing.contains("X13Y4_BufMUX03.X14Y4_RMUX08"),
                "{case}: {routing}"
            );
            for (name, net) in nets {
                if net["bits"] != readback["bits"] {
                    let r = net["attributes"]
                        .get("ROUTING")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    assert!(
                        !r.contains("X14Y4_RMUX08"),
                        "{case}: {name} uses X14Y4_RMUX08"
                    );
                }
            }
        }
    }
}

/// `_run` of test_native_bram_optional_prefix.py.
fn optional_prefix(missing: bool) -> (Outcome, usize) {
    let db = devdb("strict");
    let pins: HashMap<(String, String), String> = csv_rows(&db.join("dev_belpins.csv"))
        .into_iter()
        .map(|r| ((r["bel"].clone(), r["pin"].clone()), r["wire"].clone()))
        .collect();
    let source = pins[&("X10Y5_MCU_DIN81".to_string(), "DIN".to_string())].clone();
    let target = pins[&("X14Y4_SLICE9".to_string(), "I[0]".to_string())].clone();
    let mut graph: HashMap<String, Vec<String>> = HashMap::new();
    for r in csv_rows(&db.join("dev_pips.csv")) {
        graph
            .entry(r["src"].clone())
            .or_default()
            .push(r["dst"].clone());
    }
    let mut predecessor: HashMap<String, Option<String>> = HashMap::from([(source.clone(), None)]);
    let mut queue = VecDeque::from([source.clone()]);
    while let Some(wire) = queue.pop_front() {
        if predecessor.contains_key(&target) {
            break;
        }
        for dst in graph.get(&wire).into_iter().flatten() {
            if !predecessor.contains_key(dst) {
                predecessor.insert(dst.clone(), Some(wire.clone()));
                queue.push_back(dst.clone());
            }
        }
    }
    assert!(predecessor.contains_key(&target));
    let mut route = Vec::new();
    let mut cursor = target;
    while cursor != source {
        let prev = predecessor[&cursor].clone().unwrap();
        route.push((prev.clone(), cursor));
        cursor = prev;
    }
    route.reverse();
    assert!(route.len() >= 2);
    if missing {
        let first = route[0].clone();
        route = vec![first.clone(), (first.1, "TEST_ABSENT_WIRE".to_string())];
    }
    let data = scratch("optional-data");
    let mut csv = String::from("design,port,bit,step,src,dst,kind\r\n");
    for (i, (src, dst)) in route.iter().enumerate() {
        csv.push_str(&format!("test,AddressA,5,{i},{src},{dst},test\r\n"));
    }
    std::fs::write(data.join("bram_x9_haddr_paths.csv"), csv).unwrap();

    let design = document(
        json!({
            "ram": {
                "type": "ALTA_BRAM9K",
                "parameters": {"PORTA_WIDTH": "01111", "PORTB_WIDTH": "01111"},
                "attributes": {"BEL": "X13Y4_BRAM"},
                "port_directions": {"DataOutA[0]": "output", "Clk0": "input", "AddressA[5]": "input"},
                "connections": {"DataOutA[0]": [2], "Clk0": [3], "AddressA[5]": [9]},
            },
            "sink": identity_sink(2),
            "clock": bus_clock(3),
            "identity": {
                "type": "GENERIC_SLICE", "attributes": {"BEL": "X14Y4_SLICE9"},
                "parameters": {"K": "100", "INIT": bin(0xAAAA, 16), "FF_USED": "0"},
                "port_directions": {"I": "input", "F": "output", "Q": "output"},
                "connections": {"I": [100, "x", "x", "x"], "F": [9], "Q": []},
            },
            "mcu_haddr7": {
                "type": "MCU_DIN", "parameters": {}, "attributes": {},
                "port_directions": {"DIN": "output"}, "connections": {"DIN": [100]},
            },
        }),
        json!({
            "read": {"bits": [2], "attributes": {}},
            "clock": {"bits": [3], "attributes": {}},
            "identity_out": {"bits": [9], "attributes": {}},
            "address_root": {"bits": [100], "attributes": {}},
        }),
    );
    let data_s = data.to_string_lossy().into_owned();
    let out = run(
        &db,
        &design,
        &[
            ("AGRV2K_BRAM_PINPACK", "1"),
            ("AGRV2K_BRAM_HARDCONST", "1"),
            ("AGRV2K_DATA", &data_s),
        ],
        &Invocation::pack_only(),
    );
    let _ = std::fs::remove_dir_all(&data);
    (out, route.len())
}

/// From test_native_bram_optional_prefix.py::test_optional_prefix_is_complete_or_not_bound
#[test]
fn optional_prefix_is_complete_or_not_bound() {
    for missing in [false, true] {
        let (out, len) = optional_prefix(missing);
        assert!(out.ok, "missing {missing}:\n{}", out.tail());
        assert!(!out.has("Assertion failure"));
        if missing {
            assert!(
                !out.has("pre-routed split AddressA[5] prefix"),
                "{}",
                out.tail()
            );
        } else {
            assert!(
                out.has("pre-routed split AddressA[5] prefix"),
                "{}",
                out.tail()
            );
            assert!(
                out.has(&format!("prefix over {len} exact x9 pip(s)")),
                "{}",
                out.tail()
            );
        }
    }
}
