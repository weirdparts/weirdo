//! A Diretta project's circuit: what its browser firmware can use, and the
//! design that the fabric engine builds from it.
use super::{Request, config};
use crate::fabric::{explain, report, request};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fmt::Write};
use weird_board_config::{
    Resolved, ag32,
    fabric::{self, Fabric},
};

/// Assembly with what the packaged runtime of a sketch or Python needs to know
/// about the circuit. `runtimes/ag32/src/browser.rs` reads it.
fn board_assembly(resolved: &Resolved, fabric: &Fabric) -> Result<String> {
    let lights = fabric::addresses(fabric)?
        .into_iter()
        .find_map(|(name, address)| (name == "lights").then_some(address))
        .context("missing the lights circuit")?;
    let pads = ag32::runtime_pins(resolved)?.map(|pad| pad.to_string());
    let words = [
        fabric::clock_hz(fabric),
        fabric::uses_jtag_pins(fabric)?.into(),
        lights,
        fabric.capture.is_some().into(),
    ]
    .map(|word| word.to_string());
    let mut out = format!(
        ".section .rodata.weird_board,\"a\"\n.balign 4\n.globl weird_board\nweird_board:\n.word {},weird_circuit_bytes\n.byte {}\n\
         .weak weird_circuit_bytes\n\
         .section .text.weird_board_start,\"ax\"\n.globl weird_board_start\nweird_board_start:\n\
         addi sp,sp,-16\nsw ra,12(sp)\nsw s0,8(sp)\nmv s0,a0\n",
        words.join(","),
        pads.join(",")
    );
    for start in fabric::starts(fabric, resolved.board.console.baud)? {
        if start.clock {
            out += "mv a0,s0\n";
        }
        for (index, argument) in start.arguments.iter().enumerate() {
            let register = index + usize::from(start.clock);
            writeln!(out, "li a{register},{argument}")?;
        }
        writeln!(out, "call weird_start_{}", start.core)?;
    }
    out += "lw ra,12(sp)\nlw s0,8(sp)\naddi sp,sp,16\nret\n";
    Ok(out)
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
    let rust = req.rust_project()?;
    Ok(json!({
        "board": rust.then(|| ag32::board_source(&resolved, false)).transpose()?,
        "assembly": (!rust).then(|| board_assembly(&resolved, fabric)).transpose()?,
        "clock_hz": fabric::clock_hz(fabric),
        "usb": fabric.cores.values().any(|core| core.core.as_deref() == Some("usb0")),
        "circuit": {
            // The browser firmware comes with this circuit's image.
            "packaged": resolved.fabric == packaged.fabric,
            "schematic": report::schematic(&design),
            "synthesis": report::synthesis(&settings),
            "files": design.files().into_iter().collect::<BTreeMap<_, _>>(),
            "pcf": design.pcf,
            "request": settings,
            "cores": fabric.cores.len(),
            "addresses": fabric::addresses(fabric)?,
        },
    }))
}
