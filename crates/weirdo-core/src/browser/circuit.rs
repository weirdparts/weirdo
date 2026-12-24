//! A Diretta project's circuit: what its browser firmware can use, and the
//! design that the fabric engine builds from it.
use super::{Request, config};
use crate::fabric::{explain, report, request};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use weird_board_config::{
    Framework, ag32,
    fabric::{self, Fabric},
};

/// Circuits the browser SDK has a handle for. The others connect processor
/// peripherals, whose drivers are only in the desktop SDK.
const CIRCUITS: [&str; 12] = [
    "adc0", "adc1", "adc2", "blink", "cmp", "cmp0", "dac0", "dac1", "gpio", "pwm", "scope", "usb0",
];

/// Settings under `[fabric]` that need other firmware than the packaged one,
/// as their keys and what to do about them.
pub(super) fn unsupported(
    fabric: &Fabric,
    packaged: &Fabric,
    framework: Framework,
) -> Vec<(Vec<String>, String)> {
    let mut out = vec![];
    let mut refuse = |keys: &[&str], message: String| {
        out.push((keys.iter().map(|k| k.to_string()).collect(), message));
    };
    if fabric == packaged {
        return out;
    }
    if framework == Framework::Micropython {
        refuse(
            &[],
            "MicroPython projects with their own circuit need desktop Weirdo.".into(),
        );
        return out;
    }
    if fabric.external_clock.is_some() {
        refuse(
            &["external_clock"],
            "A circuit clocked from a pin needs desktop Weirdo.".into(),
        );
    }
    if fabric.pll_input != packaged.pll_input {
        refuse(
            &["pll_input"],
            "Changing pll_input needs desktop Weirdo.".into(),
        );
    }
    let clock = fabric::clock_hz(packaged) / 1_000_000;
    if fabric::clock_hz(fabric) != clock * 1_000_000 {
        refuse(
            &["clock_mhz"],
            format!(
                "Browser builds run at {clock} MHz. Set clock_mhz = {clock}, or use desktop Weirdo."
            ),
        );
    }
    if fabric.cores.get("usb") != packaged.cores.get("usb") {
        refuse(
            &["cores", "usb"],
            "Keep the usb circuit from the starter. Uploads and Serial use it.".into(),
        );
    }
    let arduino = framework == Framework::Arduino;
    if arduino && fabric.cores.get("lights") != packaged.cores.get("lights") {
        refuse(
            &["cores", "lights"],
            "Keep the lights circuit from the starter. Browser Arduino builds use it for D2. Other pins need desktop Weirdo.".into(),
        );
    }
    for (name, core) in &fabric.cores {
        let library = core.core.as_deref();
        if let Some(kind) = library.filter(|kind| !CIRCUITS.contains(kind)) {
            refuse(
                &["cores", name, "core"],
                format!(
                    "The {kind} circuit needs desktop Weirdo. The browser SDK has no driver for it."
                ),
            );
        }
        // Registers take addresses in name order, and the packaged Arduino
        // runtime expects lights at the first one.
        if arduino
            && name.as_str() < "lights"
            && (core.registers != 0 || !matches!(library, None | Some("blink")))
        {
            refuse(
                &["cores", name],
                format!(
                    "Rename {name} so that it sorts after lights, such as my_{name}. Browser Arduino builds need lights at the first register address."
                ),
            );
        }
    }
    out
}

/// What the FPGA tools made of the circuit, for a report about it.
#[derive(serde::Deserialize)]
pub(super) struct Results {
    mapped: String,
    netlist: String,
    log: String,
}

pub(super) fn plan(req: &Request) -> Result<Value> {
    let (resolved, packaged) = config::resolve(req)?;
    let Some(fabric) = &resolved.fabric else {
        return Ok(json!({}));
    };
    let design = fabric::design(fabric)?;
    if !req.explain.is_empty() {
        return Ok(json!({"text": explain(&design, &req.explain)}));
    }
    if let Some(results) = &req.report {
        let mut report = report::report(
            fabric,
            &design,
            &serde_json::from_str(&results.mapped)?,
            &serde_json::from_str(&results.netlist)?,
            &results.log,
        );
        report.packaged = resolved.fabric == packaged.fabric;
        return Ok(json!({"text": report.text(), "report": report}));
    }
    let settings = request(fabric, &design);
    Ok(json!({
        "board": ag32::board_source(&resolved, false)?,
        "circuit": {
            // The browser firmware comes with this circuit's image.
            "packaged": resolved.fabric == packaged.fabric,
            "schematic": report::schematic(&design),
            "synthesis": report::synthesis(&settings),
            "files": design.files().into_iter().collect::<BTreeMap<_, _>>(),
            "pcf": design.pcf,
            "request": settings,
            "cores": fabric.cores.len(),
            "jtag": fabric::uses_jtag_pins(fabric)?,
            "addresses": fabric::addresses(fabric)?,
        },
    }))
}
