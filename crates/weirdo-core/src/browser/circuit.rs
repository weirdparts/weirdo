//! A Diretta project's circuit: what its browser firmware can use, and the
//! design that the fabric engine builds from it.
use super::{Request, config};
use crate::fabric::{explain, report, request};
use anyhow::Result;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fmt::Write};
use weird_board_config::{
    Resolved, ag32,
    fabric::{self, Fabric},
};

/// Assembly with what the packaged runtime of a sketch or Python needs to know
/// about the circuit. `runtimes/ag32/src/browser.rs` reads it.
fn board_assembly(resolved: &Resolved, fabric: &Fabric) -> Result<String> {
    let connections = ag32::runtime_connections(resolved)?;
    let words = |words: &[u32]| {
        let words: Vec<_> = words.iter().map(u32::to_string).collect();
        words.join(",")
    };
    let mut out = format!(
        ".section .rodata.weird_board,\"a\"\n.balign 4\n.globl weird_board\nweird_board:\n\
         .word {},weird_circuit_bytes,connections,{}\nconnections:\n",
        words(&[
            fabric::clock_hz(fabric),
            fabric::uses_jtag_pins(fabric)?.into(),
            fabric::core_hz(fabric),
            fabric::usb_core(fabric).is_some().into(),
        ]),
        connections.len()
    );
    for connection in connections {
        writeln!(out, ".word {}", words(&connection))?;
    }
    out += ".weak weird_circuit_bytes\n\
         .section .text.weird_board_start,\"ax\"\n.globl weird_board_start\nweird_board_start:\n\
         addi sp,sp,-16\nsw ra,12(sp)\nsw s0,8(sp)\nmv s0,a0\n";
    if fabric.capture.is_some() {
        out += "call weird_start_capture\n";
    }
    for start in fabric::starts(fabric, resolved.board.console.baud)? {
        // Their drivers start these.
        if ["uart", "i2c", "can"]
            .iter()
            .any(|kind| start.core.starts_with(kind))
        {
            continue;
        }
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
    #[serde(default)]
    layout: String,
}

pub(super) fn plan(req: &Request) -> Result<Value> {
    let (resolved, packaged) = config::resolve(req)?;
    let Some(fabric) = &resolved.fabric else {
        return Ok(json!({}));
    };
    let design = fabric::design(fabric)?;
    if !req.explain.is_empty() {
        let slow = req
            .mapped
            .as_deref()
            .and_then(|mapped| serde_json::from_str(mapped).ok())
            .and_then(|mapped| report::too_slow(&design, &mapped, &req.explain));
        return Ok(json!({"text": slow.or_else(|| explain(&design, &req.explain))}));
    }
    if let Some(results) = &req.report {
        let mut report = report::report(
            fabric,
            &design,
            &serde_json::from_str(&results.mapped)?,
            &serde_json::from_str(&results.netlist)?,
            &results.log,
            &serde_json::from_str(&results.layout).unwrap_or_default(),
        );
        report.packaged = resolved.fabric == packaged.fabric;
        return Ok(json!({"text": report.text(), "report": report}));
    }
    let settings = request(fabric, &design);
    let rust = req.rust_project()?;
    Ok(json!({
        "board": rust.then(|| ag32::board_source(&resolved, false)).transpose()?,
        "assembly": (!rust).then(|| board_assembly(&resolved, fabric)).transpose()?,
        "links": (!rust).then(|| ag32::python_links(&resolved)).transpose()?,
        "linker": (!rust).then(|| ag32::linker(&resolved)).transpose()?,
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
