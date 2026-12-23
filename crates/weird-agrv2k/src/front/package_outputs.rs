//! Package routes checked on the large package bond maps.
use super::pcf::{Pcf, iob_matches};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

use crate::emit::device::package_outputs;

pub(crate) fn check_pins(device: &str, pcf: &Pcf) -> Result<()> {
    let pins = package_outputs(device);
    ensure!(!pins.is_empty(), "unknown large package");
    let mut seen = HashSet::new();
    for pin in pcf.values() {
        ensure!(
            pins.contains_key(pin) && seen.insert(pin),
            "{device} PCF assigns package pins outside its I/O profile or repeats a pin: {pin}"
        );
    }
    Ok(())
}

pub(crate) fn from_options(device: &str, options: &crate::options::Options) -> Result<Pcf> {
    let pcf = options
        .env("AGRV2K_PCF_JSON")
        .map(serde_json::from_str::<std::collections::BTreeMap<String, String>>)
        .transpose()
        .context("invalid package PCF")?
        .unwrap_or_default()
        .into_iter()
        .collect();
    check_pins(device, &pcf)?;
    Ok(pcf)
}

pub(crate) fn check_module(module: &Value, device: &str, pcf: &Pcf, routed: bool) -> Result<()> {
    if pcf.is_empty() {
        return super::checks::require_pad_free(module, device);
    }
    check_pins(device, pcf)?;
    let pins = package_outputs(device);
    let ports = module["ports"]
        .as_object()
        .context("missing package ports")?;
    let cells = module["cells"]
        .as_object()
        .context("missing package cells")?;
    let inputs = crate::emit::inputs::package_inputs(device);
    let enables = crate::emit::enables::package_enables(device);
    let mut receivers = HashMap::new();
    let mut owners = HashMap::new();
    let mut pads = HashSet::new();
    ensure!(
        ports.len() == pcf.len(),
        "{device} requires a PCF assignment for each scalar port"
    );
    for (port, pin) in pcf {
        let port_desc = &module["ports"][port];
        ensure!(
            matches!(
                port_desc["direction"].as_str(),
                Some("input" | "output" | "inout")
            ) && port_desc["bits"]
                .as_array()
                .is_some_and(|a| a.len() == 1 && a[0].is_i64()),
            "{device} package pin {pin} requires a scalar port"
        );
        // Yosys names a scalar bidirectional cell port[0]. The router
        // drops its PAD net, leaving only that name for identification.
        let mut matches = iob_matches(module, port);
        if routed && port_desc["direction"] == "inout" {
            matches.extend(iob_matches(module, &format!("{port}[0]")));
        }
        let [name] = matches.as_slice() else {
            anyhow::bail!("expected one pad cell for {port}");
        };
        let cell = &cells[name];
        let attrs = &cell["attributes"];
        let conns = cell["connections"]
            .as_object()
            .context("missing pad connections")?;
        let connected = |port: &str| {
            conns
                .get(port)
                .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
        };
        let input = port_desc["direction"] != "output";
        let output = port_desc["direction"] != "input";
        let enabled = connected("EN");
        ensure!(
            connected("O") == input
                && connected("I") == output
                && (!enabled || output)
                && (!(input && output) || enabled)
                && conns
                    .keys()
                    .all(|p| matches!(p.as_str(), "I" | "EN" | "O" | "PAD") || !connected(p)),
            "{device} {pin} inconsistent pad direction or enable"
        );
        let bel = if enabled {
            enables
                .get(pin)
                .context("package pin has no enable route")?
                .bel(input)
        } else if input {
            inputs.get(pin).context("package input has no route")?.bel()
        } else {
            pins[pin].bel()
        };
        ensure!(
            attrs["NEXTPNR_BEL"] == bel.as_str()
                && attrs.get("BEL").is_none_or(|v| v == bel.as_str()),
            "{device} {pin} requires {bel}"
        );
        if !routed {
            ensure!(
                cell["connections"]["PAD"] == port_desc["bits"],
                "pad cell for {port} has another top-level connection"
            );
        }
        ensure!(pads.insert(name.clone()), "duplicate package pad cell");
        let signal = |p: &str, direction: &str| -> Result<Option<i64>> {
            let bits = conns[p].as_array().context("invalid pad signal")?;
            ensure!(
                bits.len() == 1 && cell["port_directions"][p] == direction,
                "{device} {pin} requires a scalar {p} connection"
            );
            // The isolation pass materializes a LUT for constant tristate data.
            if !routed && p == "I" && enabled && matches!(bits[0].as_str(), Some("0" | "1")) {
                return Ok(None);
            }
            Ok(Some(
                bits[0].as_i64().context("expected a connected pad net")?,
            ))
        };
        if input {
            let [root, dst] = inputs[pin].wires();
            receivers.insert(root, (signal("O", "output")?.unwrap(), dst));
        }
        if output && let Some(bit) = signal("I", "input")? {
            let [src, feed, dst] = pins[pin].wires();
            owners.insert(dst, (bit, src, feed));
        }
        if enabled {
            let [src, feed, dst] = enables[pin].wires();
            owners.insert(dst, (signal("EN", "input")?.unwrap(), src, feed));
        }
    }
    ensure!(
        cells
            .iter()
            .all(|(name, c)| c["type"] != "GENERIC_IOB" || pads.contains(name)),
        "{device} has an unassigned package I/O cell"
    );
    if routed {
        check_routes(module, &owners)?;
        check_input_routes(module, &receivers, &inputs)?;
    }
    Ok(())
}

fn check_input_routes(
    module: &Value,
    receivers: &HashMap<String, (i64, String)>,
    pins: &indexmap::IndexMap<String, crate::emit::inputs::Input>,
) -> Result<()> {
    let sources: HashSet<_> = pins.values().map(|p| p.wires()[0].clone()).collect();
    let mut used = HashSet::new();
    for net in module["netnames"]
        .as_object()
        .context("missing routed nets")?
        .values()
    {
        let route = net["attributes"].get("ROUTING");
        if !route
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("_InputMUX"))
        {
            continue;
        }
        let (edges, roots) = crate::validate::special_routes::route_edges(route)?;
        for root in roots.intersection(&sources) {
            let (bit, dst) = receivers
                .get(root)
                .context("unassigned package input root")?;
            ensure!(
                net["bits"]
                    .as_array()
                    .is_some_and(|a| a.len() == 1 && a[0].as_i64() == Some(*bit))
                    && edges.contains(&(root.clone(), dst.clone()))
                    && edges.iter().filter(|(src, _)| src == root).count() == 1
                    && edges.iter().filter(|(_, to)| to == dst).count() == 1
                    && !roots.contains(dst),
                "wrong routed input entry or net for {root}"
            );
            used.insert(root.clone());
        }
        ensure!(
            edges
                .iter()
                .all(|(s, t)| (!sources.contains(s) || roots.contains(s)) && !sources.contains(t)),
            "package input must be a routing root"
        );
    }
    ensure!(used.len() == receivers.len(), "missing package input route");
    Ok(())
}

fn check_routes(module: &Value, owners: &HashMap<String, (i64, String, String)>) -> Result<()> {
    let mut active = HashSet::new();
    for net in module["netnames"]
        .as_object()
        .context("missing routed nets")?
        .values()
    {
        let route = net["attributes"].get("ROUTING");
        if !route
            .and_then(Value::as_str)
            .is_some_and(|r| r.contains("_IOMUX"))
        {
            continue;
        }
        let (edges, roots) = crate::validate::special_routes::route_edges(route)?;
        ensure!(
            !roots.iter().any(|r| r.contains("_IOMUX")),
            "output mux cannot be a routing root"
        );
        for (src, dst) in &edges {
            if !dst.contains("_IOMUX") {
                continue;
            }
            let (bit, upstream, feeder) = owners
                .get(dst)
                .context("route uses an unassigned package output mux")?;
            ensure!(
                net["bits"]
                    .as_array()
                    .is_some_and(|a| a.len() == 1 && a[0].as_i64() == Some(*bit))
                    && src == feeder
                    && !roots.contains(feeder)
                    && edges.iter().filter(|(_, to)| to == feeder).count() == 1
                    && edges.contains(&(upstream.clone(), feeder.clone())),
                "wrong routed feeder or net for {dst}"
            );
            ensure!(
                active.insert(dst.clone()),
                "duplicate package output route for {dst}"
            );
        }
    }
    ensure!(active.len() == owners.len(), "missing package output route");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn package_pins_exclude_gaps_and_repeated_assignments() {
        for (device, ranges) in [
            (
                "AGRV2KL64",
                vec![2..=2, 8..=11, 14..=17, 20..=31, 33..=47, 49..=59, 61..=62],
            ),
            (
                "AGRV2KL100",
                vec![
                    1..=5,
                    7..=7,
                    15..=18,
                    23..=26,
                    29..=48,
                    51..=72,
                    76..=93,
                    95..=98,
                ],
            ),
        ] {
            for pin in 0..=101 {
                let pcf = Pcf::from([("q".to_owned(), format!("PIN_{pin}"))]);
                assert_eq!(
                    check_pins(device, &pcf).is_ok(),
                    ranges.iter().any(|range| range.contains(&pin)),
                    "{device} pin {pin}"
                );
            }
            let repeated = Pcf::from([
                ("a".to_owned(), "PIN_23".to_owned()),
                ("b".to_owned(), "PIN_23".to_owned()),
            ]);
            assert!(check_pins(device, &repeated).is_err());
        }
        assert!(check_pins("AGRV2KL48", &Pcf::default()).is_err());
    }

    #[test]
    fn package_input_requires_a_single_owned_entry() {
        let pcf = Pcf::from([("q".to_owned(), "PIN_2".to_owned())]);
        let route = "X22Y2_InputMUX06;;1;X21Y2_RMUX39;X22Y2_InputMUX06.X21Y2_RMUX39;1";
        let module = json!({
            "ports": {"q": {"direction": "input", "bits": [2]}},
            "cells": {"pad.q": {"type": "GENERIC_IOB", "attributes": {"NEXTPNR_BEL": "X22Y2_IPAD3"},
                "connections": {"PAD": [], "O": [3]}, "port_directions": {"PAD": "inout", "O": "output"}}},
            "netnames": {"in": {"bits": [3], "attributes": {"ROUTING": route}}}
        });
        let validate = |m: &Value| check_module(m, "AGRV2KL64", &pcf, true);
        validate(&module).unwrap();
        for (pointer, bad) in [
            ("/ports/q/direction", json!("inout")),
            ("/cells/pad.q/attributes/NEXTPNR_BEL", json!("X22Y2_OPAD3")),
            ("/cells/pad.q/connections", json!({"O":[3],"I":[4]})),
            ("/netnames/in/bits", json!([4])),
            (
                "/netnames/in/attributes/ROUTING",
                json!(route.replace("RMUX39", "RMUX38")),
            ),
            (
                "/netnames/in/attributes/ROUTING",
                json!(route.replace("X22Y2_InputMUX06;;1;", "")),
            ),
            (
                "/netnames/in/attributes/ROUTING",
                json!(format!(
                    "{route};X21Y2_RMUX40;X22Y2_InputMUX06.X21Y2_RMUX40;1"
                )),
            ),
            (
                "/netnames/in/attributes/ROUTING",
                json!("X22Y2_InputMUX06;;1"),
            ),
            ("/netnames/in/attributes/ROUTING", json!("")),
        ] {
            let mut changed = module.clone();
            *changed.pointer_mut(pointer).unwrap() = bad;
            assert!(validate(&changed).is_err(), "{pointer}");
        }
    }

    #[test]
    fn routed_pad_requires_the_owner_and_both_feeder_edges() {
        let pcf = Pcf::from([("q".to_owned(), "PIN_30".to_owned())]);
        let route = "X19Y13_RMUX24;X19Y9_RMUX19.X19Y13_RMUX24;1;X19Y13_IOMUX01;X19Y13_RMUX24.X19Y13_IOMUX01;1;X19Y9_RMUX19;;1";
        let module = json!({
            "ports": {"q": {"direction": "output", "bits": [2]}},
            "cells": {"pad.q": {"type": "GENERIC_IOB", "attributes": {"NEXTPNR_BEL": "X19Y13_OPAD1"},
                "connections": {"PAD": [], "I": [3]}, "port_directions": {"PAD": "inout", "I": "input"}}},
            "netnames": {"out": {"bits": [3], "attributes": {"ROUTING": route}}}
        });
        let validate = |m: &Value| check_module(m, "AGRV2KL100", &pcf, true);
        validate(&module).unwrap();
        for (pointer, bad) in [
            ("/ports/q/direction", json!("input")),
            ("/cells/pad.q/attributes/NEXTPNR_BEL", json!("X19Y13_OPAD0")),
            ("/netnames/out/bits", json!([4])),
            (
                "/netnames/out/attributes/ROUTING",
                json!(route.replace("X19Y9_RMUX19", "X19Y9_RMUX85")),
            ),
            (
                "/netnames/out/attributes/ROUTING",
                json!(route.replace("X19Y13_IOMUX01", "X19Y13_IOMUX00")),
            ),
            (
                "/netnames/out/attributes/ROUTING",
                json!("X19Y13_IOMUX01;;1"),
            ),
        ] {
            let mut changed = module.clone();
            *changed.pointer_mut(pointer).unwrap() = bad;
            assert!(validate(&changed).is_err(), "{pointer}");
        }
        assert!(check_module(&module, "AGRV2KL64", &pcf, true).is_err());
    }
    #[test]
    fn bidirectional_pad_requires_independent_data_enable_and_readback() {
        let pcf = Pcf::from([("q".to_owned(), "PIN_30".to_owned())]);
        let data = "X19Y9_RMUX19;;1;X19Y13_RMUX24;X19Y9_RMUX19.X19Y13_RMUX24;1;X19Y13_IOMUX01;X19Y13_RMUX24.X19Y13_IOMUX01;1";
        let enable = "X19Y9_RMUX92;;1;X19Y13_RMUX28;X19Y9_RMUX92.X19Y13_RMUX28;1;X19Y13_IOMUX05;X19Y13_RMUX28.X19Y13_IOMUX05;1";
        let read = "X19Y13_InputMUX02;;1;X19Y11_RMUX14;X19Y13_InputMUX02.X19Y11_RMUX14;1";
        let module = json!({
            "ports": {"q": {"direction": "inout", "bits": [2]}},
            "cells": {"pad.q[0]": {"type": "GENERIC_IOB", "attributes": {"NEXTPNR_BEL": "X19Y13_IOB1"},
                "connections": {"PAD": [], "I": [3], "EN": [4], "O":[5]},
                "port_directions": {"PAD": "inout", "I": "input", "EN":"input", "O":"output"}}},
            "netnames": {"d": {"bits":[3],"attributes":{"ROUTING":data}},
                         "e": {"bits":[4],"attributes":{"ROUTING":enable}},
                         "r": {"bits":[5],"attributes":{"ROUTING":read}}}
        });
        let validate = |m: &Value| check_module(m, "AGRV2KL100", &pcf, true);
        validate(&module).unwrap();
        for (pointer, bad) in [
            ("/ports/q/direction", json!("output")),
            (
                "/cells/pad.q[0]/attributes/NEXTPNR_BEL",
                json!("X19Y13_OEPAD1"),
            ),
            ("/cells/pad.q[0]/connections/EN", json!([])),
            ("/cells/pad.q[0]/connections/EN", json!([3])),
            ("/cells/pad.q[0]/connections/O", json!([])),
            ("/cells/pad.q[0]/port_directions/EN", json!("output")),
            (
                "/netnames/e/attributes/ROUTING",
                json!(enable.replace("RMUX92", "RMUX19")),
            ),
            (
                "/netnames/e/attributes/ROUTING",
                json!(enable.replace("RMUX28", "RMUX24")),
            ),
            (
                "/netnames/e/attributes/ROUTING",
                json!(enable.replace("IOMUX05", "IOMUX01")),
            ),
            ("/netnames/e/attributes/ROUTING", json!("X19Y13_IOMUX05;;1")),
            ("/netnames/r/attributes/ROUTING", json!("")),
        ] {
            let mut changed = module.clone();
            *changed.pointer_mut(pointer).unwrap() = bad;
            assert!(validate(&changed).is_err(), "{pointer}");
        }
    }
}
