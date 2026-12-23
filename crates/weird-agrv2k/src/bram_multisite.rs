//! Bounded two-array Q32 RAM qualification. See the December 9 board record.

use crate::options::Options;
use anyhow::{Result, ensure};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

fn module(document: &Value) -> &Value {
    document
        .get("modules")
        .and_then(|m| m.get("top"))
        .unwrap_or(document)
}

/// Number of physical RAM cells after inference.
pub fn count(document: &Value) -> usize {
    module(document)["cells"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter(|c| c["type"] == "ALTA_BRAM9K")
        .count()
}

fn lane<'a>(cell: &'a Value, port: &str, bit: usize) -> Option<&'a Value> {
    cell["connections"]
        .get(port)
        .and_then(|v| v.get(bit))
        .or_else(|| {
            cell["connections"]
                .get(format!("{port}[{bit}]"))
                .and_then(|v| v.get(0))
        })
}

fn number(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|s| i64::from_str_radix(s, 2).ok()))
}

/// Validate before allocation and independently before bit emission. The first
/// release is the tested 10 MHz, x18 Port-A byte surface at Y4 and Y3. Other
/// arrays, widths, clocks and active Port B stay unavailable in this profile.
pub fn validate(document: &Value, options: &Options, routed: bool) -> Result<()> {
    let fail = "two-array RAM qualification requires Q32, HSE=8, one 10 MHz clock, two x18 Port-A byte memories at Y4/Y3, constant enables and inactive Port B";
    ensure!(
        options.raw("AGRV2K_DEVICE") == Some("AGRV2KQ32")
            && options.integer("AGRV2K_HSE")? == 8
            && options.integer("AGRV2K_SYSCLK")? == 10
            && options.env("AGRV2K_TIMING_MHZ").is_none_or(|s| s == "10"),
        "{fail}"
    );
    let m = module(document);
    let cells = m["cells"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("{fail}"))?;
    let rams: Vec<_> = cells
        .values()
        .filter(|c| c["type"] == "ALTA_BRAM9K")
        .collect();
    ensure!(rams.len() == 2, "{fail}");
    let mut used = HashSet::new();
    let mut constants = HashMap::new();
    let mut driven = HashSet::new();
    let named: HashSet<_> = m["netnames"]
        .as_object()
        .into_iter()
        .flat_map(|n| n.values())
        .flat_map(|n| n["bits"].as_array().into_iter().flatten())
        .filter_map(Value::as_i64)
        .collect();
    for c in cells.values() {
        for (port, bits) in c["connections"].as_object().into_iter().flatten() {
            if c["port_directions"][port] != "output" {
                used.extend(
                    bits.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64),
                );
            }
        }
        for (port, bits) in c["connections"].as_object().into_iter().flatten() {
            if c["port_directions"][port] == "output" {
                driven.extend(
                    bits.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64),
                );
            }
        }
        let init = c["parameters"]["INIT"].as_str().unwrap_or("");
        let combinational = c["type"] == "LUT"
            || (c["type"] == "GENERIC_SLICE" && number(&c["parameters"]["FF_USED"]) == Some(0));
        if combinational
            && !init.is_empty()
            && (init.bytes().all(|b| b == b'0') || init.bytes().all(|b| b == b'1'))
        {
            let value = init.as_bytes()[0] == b'1';
            for port in ["F", "Q"] {
                if let Some(bit) = lane(c, port, 0).and_then(Value::as_i64) {
                    constants.insert(bit, value);
                }
            }
        }
    }
    for port in m["ports"].as_object().into_iter().flat_map(|p| p.values()) {
        if port["direction"] != "input" {
            used.extend(
                port["bits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64),
            );
        }
    }
    let constant = |value: Option<&Value>, default: bool| -> Option<bool> {
        match value {
            Some(Value::String(s)) if s == "0" || s == "1" => Some(s == "1"),
            Some(Value::Number(n)) => n.as_i64().and_then(|n| {
                constants.get(&n).copied().or_else(|| {
                    // Exported buses retain anonymous placeholder IDs for holes
                    // left by disconnected hard-default pins. They have neither
                    // a serialized net nor a driver, unlike a live constant net.
                    (routed
                        && options.enabled("AGRV2K_BRAM_HARDCONST")
                        && !named.contains(&n)
                        && !driven.contains(&n))
                    .then_some(default)
                })
            }),
            None if routed && options.enabled("AGRV2K_BRAM_HARDCONST") => Some(default),
            _ => None,
        }
    };
    let clock = lane(rams[0], "Clk0", 0).filter(|v| v.is_i64());
    ensure!(clock.is_some(), "{fail}");
    let mut sites = HashSet::new();
    for ram in rams {
        ensure!(
            ram["parameters"]
                .as_object()
                .is_some_and(|p| p.keys().all(|k| [
                    "PORTA_WIDTH",
                    "PORTB_WIDTH",
                    "CLKMODE",
                    "PORTB_CLKIN_EN",
                    "PORTB_CLKOUT_EN",
                    "INIT_VAL"
                ]
                .contains(&k.as_str()))),
            "{fail}: unsupported RAM parameter"
        );
        ensure!(
            number(&ram["parameters"]["PORTA_WIDTH"]) == Some(0)
                && number(&ram["parameters"]["PORTB_WIDTH"]) == Some(0)
                && number(&ram["parameters"]["CLKMODE"]) == Some(0)
                && lane(ram, "Clk0", 0) == clock,
            "{fail}"
        );
        for (port, expected) in [
            ("ClkEn0", true),
            ("ReA", true),
            ("ClkEn1", false),
            ("WeB", false),
        ] {
            ensure!(
                constant(lane(ram, port, 0), expected) == Some(expected),
                "{fail}: {port}"
            );
        }
        for port in ["AsyncReset0", "AddressStallA"] {
            if let Some(value) = lane(ram, port, 0) {
                ensure!(
                    constant(Some(value), false) == Some(false),
                    "{fail}: {port}"
                );
            }
        }
        for i in 0..2 {
            ensure!(
                constant(lane(ram, "ByteEnA", i), true) == Some(true),
                "{fail}: ByteEnA"
            );
        }
        for i in 0..4 {
            ensure!(
                constant(lane(ram, "AddressA", i), true) == Some(true),
                "{fail}: address alignment"
            );
        }
        for i in 8..18 {
            ensure!(
                lane(ram, "DataInA", i)
                    .is_none_or(|v| !v.is_i64() || constant(Some(v), false).is_some())
                    && lane(ram, "DataOutA", i)
                        .and_then(Value::as_i64)
                        .is_none_or(|b| !used.contains(&b)),
                "{fail}: byte width"
            );
        }
        for i in 0..18 {
            ensure!(
                lane(ram, "DataOutB", i)
                    .and_then(Value::as_i64)
                    .is_none_or(|b| !used.contains(&b)),
                "{fail}: live Port B"
            );
        }
        if let Some(init) = ram["parameters"]["INIT_VAL"].as_str() {
            ensure!(!init.contains('1'), "{fail}: nonzero initialization");
        }
        let bel = ram["attributes"]["NEXTPNR_BEL"]
            .as_str()
            .or_else(|| ram["attributes"]["BEL"].as_str());
        if let Some(bel) = bel {
            ensure!(
                ["X13Y4_BRAM", "X13Y3_BRAM"].contains(&bel) && sites.insert(bel.to_string()),
                "{fail}: array placement"
            );
        } else {
            ensure!(!routed, "{fail}: missing array placement");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn options() -> Options {
        Options::from_vars([
            ("AGRV2K_DEVICE", "AGRV2KQ32"),
            ("AGRV2K_HSE", "8"),
            ("AGRV2K_SYSCLK", "10"),
        ])
    }

    fn design() -> Value {
        let ram = |base: u32| {
            json!({
                "type":"ALTA_BRAM9K", "attributes":{},
                "parameters":{"PORTA_WIDTH":"00000", "PORTB_WIDTH":"00000", "CLKMODE":"00"},
                "port_directions":{"Clk0":"input", "ClkEn0":"input", "ClkEn1":"input", "ReA":"input", "WeB":"input", "ByteEnA":"input", "AddressA":"input", "DataInA":"input", "DataOutA":"output", "DataOutB":"output"},
                "connections":{
                    "Clk0":[1],"ClkEn0":["1"],"ReA":["1"],"ClkEn1":["0"],"WeB":["0"],"ByteEnA":["1","1"],
                    "AddressA":["1","1","1","1",2,3,4,5,6,7,8,9,10],
                    "DataInA":[100,101,102,103,104,105,106,107,"x","x","x","x","x","x","x","x","x","x"],
                    "DataOutA":(base..base+18).collect::<Vec<_>>(),
                    "DataOutB":(base+1000..base+1018).collect::<Vec<_>>()
                }
            })
        };
        json!({"modules":{"top":{"ports":{},"cells":{
            "a":ram(200),"b":ram(300),
            "consumer":{"type":"LUT", "port_directions":{"I":"input"}, "connections":{"I":[200,201,202,203,204,205,206,207,300,301,302,303,304,305,306,307]}}
        }}}})
    }

    #[test]
    fn refuses_shapes_outside_the_hardware_qualification() {
        let d = design();
        validate(&d, &options(), false).unwrap();
        for (path, value) in [
            ("/modules/top/cells/b/connections/Clk0/0", json!(2)),
            (
                "/modules/top/cells/b/parameters/PORTA_WIDTH",
                json!("01000"),
            ),
            ("/modules/top/cells/a/connections/ByteEnA/0", json!(500)),
            ("/modules/top/cells/a/connections/ClkEn0/0", json!(500)),
            ("/modules/top/cells/consumer/connections/I/0", json!(208)),
            ("/modules/top/cells/consumer/connections/I/0", json!(1200)),
        ] {
            let mut bad = d.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(validate(&bad, &options(), false).is_err(), "{path}");
        }
        let mut fast = options();
        fast.set("AGRV2K_SYSCLK", "100");
        assert!(validate(&d, &fast, false).is_err());
        let mut bad = d.clone();
        bad["modules"]["top"]["cells"]["b"]["attributes"]["BEL"] = json!("X13Y1_BRAM");
        assert!(validate(&bad, &options(), false).is_err());
        bad = d;
        bad["modules"]["top"]["cells"]["b"]["parameters"]["INIT_VAL"] = json!("01");
        assert!(validate(&bad, &options(), false).is_err());
    }

    #[test]
    fn emission_requires_placed_arrays_and_proven_constant_drivers() {
        let mut d = design();
        let mut opts = options();
        opts.set("AGRV2K_BRAM_HARDCONST", "1");
        assert!(validate(&d, &opts, true).is_err());
        d["modules"]["top"]["cells"]["one"] = json!({
            "type":"GENERIC_SLICE", "parameters":{"FF_USED":"0", "INIT":"1111111111111111"},
            "port_directions":{"F":"output"}, "connections":{"F":[900]}
        });
        for (name, y) in [("a", 4), ("b", 3)] {
            let c = &mut d["modules"]["top"]["cells"][name];
            c["attributes"]["NEXTPNR_BEL"] = json!(format!("X13Y{y}_BRAM"));
            c["connections"]["ByteEnA"] = json!([900, 900]);
            for port in ["ClkEn0", "ClkEn1", "ReA", "WeB"] {
                c["connections"].as_object_mut().unwrap().remove(port);
            }
        }
        validate(&d, &opts, true).unwrap();
        d["modules"]["top"]["cells"]["one"]["parameters"]["FF_USED"] = json!("1");
        assert!(validate(&d, &opts, true).is_err());
        d["modules"]["top"]["cells"]["one"]["parameters"]["FF_USED"] = json!("0");
        d["modules"]["top"]["cells"]["b"]["attributes"]["NEXTPNR_BEL"] = json!("X13Y4_BRAM");
        assert!(validate(&d, &opts, true).is_err());
    }

    #[test]
    fn hard_defaults_accept_only_disconnected_serialization_holes() {
        let mut d = design();
        let mut opts = options();
        opts.set("AGRV2K_BRAM_HARDCONST", "1");
        for (name, y) in [("a", 4), ("b", 3)] {
            let c = &mut d["modules"]["top"]["cells"][name];
            c["attributes"]["NEXTPNR_BEL"] = json!(format!("X13Y{y}_BRAM"));
            c["connections"]["ByteEnA"] = json!([900, 901]);
        }
        assert!(validate(&d, &opts, false).is_err());
        validate(&d, &opts, true).unwrap();
        d["modules"]["top"]["netnames"] = json!({"unresolved":{"bits":[900],"attributes":{}}});
        assert!(validate(&d, &opts, true).is_err());
    }

    #[test]
    fn release_policy_owns_only_the_bounded_read_composition() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/chipdb");
        let mut opts = options();
        opts.set("AGRV2K_PART", "AG32VF303KCU6");
        opts.set("AGRV2K_BRAM_SITE_READ_PATHS", "1");
        let error = crate::validate::claims::evaluate_policy(&opts, &data)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("AGRV2K_BRAM_SITE_READ_PATHS"));
        opts.set("AGRV2K_BRAM_MULTISITE", "1");
        crate::validate::claims::evaluate_policy(&opts, &data).unwrap();
    }
}
