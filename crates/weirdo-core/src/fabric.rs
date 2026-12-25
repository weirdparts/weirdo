//! What the fabric engine is asked to build, for the native CLI and the browser.
use serde_json::{Value, json};
use weird_board_config::fabric::{Bundle, Design, EnableMode, ExternalClock, Fabric};

pub mod blocks;
pub mod built;
pub mod chip;
pub mod compare;
pub mod cover;
pub mod crossing;
pub mod format;
pub mod prove;
pub mod report;
pub mod rules;
mod written;
pub use written::as_written;

/// Placement seeds built four at a time in parallel; the first to finish is
/// kept. The second wave runs only if the first builds nothing.
const SEED_WAVES: [[u32; 4]; 2] = [[1, 2, 3, 4], [5, 6, 7, 8]];
/// The fabric PLL runs at 300 MHz; USB takes 60 MHz from its second output.
const USB_DIVIDER: u32 = 5;
/// The RC oscillator's starting calibration, AGM's default. On the Diretta it
/// runs 2% fast; `fcb::OscillatorTrim` corrects it from the USB frames.
const OSCILLATOR_CALIBRATION: u32 = 72;

/// The external clock's choices that the engine has to support.
pub struct PinClock {
    pub buffer: u8,
    /// Original engines expect no buffer fields for the default (0, 1) pair.
    pub second_buffer: Option<u8>,
    pub combinational: bool,
}

pub fn pin_clock(fabric: &Fabric) -> PinClock {
    let clock = fabric.external_clock.as_ref();
    let buffer = clock.and_then(|clock| clock.buffer).unwrap_or_default();
    PinClock {
        buffer,
        second_buffer: clock
            .and_then(ExternalClock::io5_buffer)
            .filter(|&other| (buffer, other) != (0, 1)),
        combinational: clock
            .is_some_and(|clock| clock.enable_mode == Some(EnableMode::Combinational)),
    }
}

/// The `ag32-fabric build` request for `design`, without its directory.
pub fn request(fabric: &Fabric, design: &Design) -> Value {
    let pull_ups: Vec<&str> = design
        .pull_ups
        .split(',')
        .filter(|p| !p.is_empty())
        .collect();
    let mut request = json!({
        "format": 1,
        "sources": design.files().iter().map(|(name, _)| name).collect::<Vec<_>>(),
        "top": "top",
        "constraints": "board.pcf",
        "device": "AGRV2KQ32",
        "hse_mhz": 8,
        "sysclk_mhz": design.clock_mhz,
        "timing_mhz": design.timing_mhz,
        "core_instances": design.core_instances,
        "pull_ups": pull_ups,
        "usb_divider": design.usb.then_some(USB_DIVIDER),
        "oscillator_calibration": design.oscillator.then_some(OSCILLATOR_CALIBRATION),
        "dense": design.dense,
        "native_clock_enable": design.dense,
        "hard_carry": !design.lut_adders,
        // The lane-fed region otherwise takes every stage up to eight deep,
        // whole cores on one clock, and placement cannot fit it.
        "mcu_cone_depth": design.registered_lanes.then_some(4),
        "seed_waves": SEED_WAVES,
        "attempt_timeout": design.route_seconds,
    });
    if let Some(hz) = design.pin_clock_hz {
        let clock = pin_clock(fabric);
        request["pin_clock_hz"] = json!(hz);
        if clock.buffer != 0 {
            request["pin_clock_buffer"] = json!(clock.buffer);
        }
        if let Some(second) = design.pin_clock2_hz {
            request["pin_clock2_hz"] = json!(second);
        }
        if let Some(other) = clock.second_buffer {
            request["pin_clock2_buffer"] = json!(other);
        }
        if design.pin_enable5 {
            request["pin_clock_enable"] = json!(5);
            // Keep the existing registered request compatible with older engines.
            if clock.combinational {
                request["pin_clock_enable_mode"] = json!("combinational");
            }
        }
    }
    if design.allow_timing_failure {
        request["timing_allow_fail"] = Value::Bool(true);
    }
    for (setting, pins) in &design.pads {
        request[*setting] = json!(pins);
    }
    if !design.multicycle.is_empty() {
        request["multicycle"] = json!(design.multicycle);
    }
    if !design.false_paths.is_empty() {
        request["false_paths"] = json!(design.false_paths);
    }
    if !design.paths.is_empty() {
        request["paths"] = json!(design.paths);
    }
    if !design.input_delay_ns.is_empty() {
        request["input_delay_ns"] = json!(design.input_delay_ns);
    }
    if !design.output_delay_ns.is_empty() {
        request["output_delay_ns"] = json!(design.output_delay_ns);
    }
    request
}

/// Whether a build failed only because the circuit is too slow for its clock.
pub fn misses_timing(log: &str) -> bool {
    log.contains("timing target")
}

/// The request that finds the slowest path of a circuit that misses its
/// timing. One placement is enough to see it.
pub fn measurement(mut request: Value) -> Value {
    request["seed_waves"] = json!([[1]]);
    request["timing_allow_fail"] = Value::Bool(true);
    request
}

/// Yosys' error in a build log, at its line in the project's own Verilog.
pub fn explain(design: &Bundle, log: &str) -> Option<String> {
    if log.contains("two-array RAM qualification") {
        let capture = if design.verilog.contains("module weird_capture") {
            ", and [fabric.capture] uses it"
        } else {
            ""
        };
        return Some(format!(
            "error: the circuit needs more than one memory block. Diretta has one at this clock{capture}."
        ));
    }
    let line = log.lines().rev().find(|line| line.contains("ERROR: "))?;
    let (_, message) = line.split_once("ERROR: ")?;
    let at = design
        .files()
        .iter()
        .find_map(|(file, _)| {
            let (_, rest) = line.split_once(&format!("{file}:"))?;
            let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
            design.locate(file, digits.parse().ok()?)
        })
        .or_else(|| {
            // Later checks only name things, such as "module `\\a' in cell `\\b'".
            // The last name is the innermost one.
            let names: Vec<&str> = message
                .split("`\\")
                .skip(1)
                .filter_map(|rest| rest.split('\'').next())
                .collect();
            names.iter().rev().find_map(|name| {
                let word = |c: char| !(c.is_ascii_alphanumeric() || c == '_');
                design.files().iter().find_map(|(file, verilog)| {
                    verilog
                        .lines()
                        .enumerate()
                        .filter(|(_, text)| text.split(word).any(|part| part == *name))
                        .find_map(|(index, _)| design.locate(file, index + 1))
                })
            })
        });
    Some(match at {
        Some((path, line)) => format!("{path}:{line}: error: {message}"),
        None => format!("error: {message}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use weird_board_config::fabric::design;

    #[test]
    fn yosys_errors_name_the_project_file() {
        let mut fabric: Fabric = toml::from_str(
            "[cores.a]\ncore='gpio'\npins={p0='IO18'}\n[cores.b]\nsource='fabric/b.v'\nmodule='b'\n[cores.c]\nsource='fabric/c.v'\nmodule='c'\n",
        )
        .unwrap();
        fabric
            .read_sources(
                &|path| {
                    Ok(format!(
                        "\nmodule {}(input clk);\nendmodule\n\n",
                        path.file_stem().unwrap().display()
                    ))
                },
                &Default::default(),
            )
            .unwrap();
        let design = design(&fabric).unwrap();
        assert_eq!(request(&fabric, &design)["sources"], json!(["top.v"]));
        let line = 1 + design
            .verilog
            .lines()
            .position(|line| line == "module c(input clk);")
            .unwrap();
        assert_eq!(
            explain(
                &design,
                &format!("[build]\n/w/top.v:{line}: ERROR: syntax error\nerror: synth failed")
            )
            .unwrap(),
            "fabric/c.v:2: error: syntax error"
        );
        assert_eq!(explain(&design, "top.v:1: ERROR: x").unwrap(), "error: x");
        assert_eq!(explain(&design, "error: no route"), None);
        assert_eq!(
            explain(&design, "ERROR: Module `\\x' is not used in module `\\b'.").unwrap(),
            "fabric/b.v:2: error: Module `\\x' is not used in module `\\b'."
        );
    }

    #[test]
    fn system_verilog_goes_in_a_file_of_its_own() {
        let mut fabric: Fabric = toml::from_str(
            "[cores.a]\nsource='fabric/a.sv'\nmodule='a'\n[cores.b]\nsource='fabric/b.v'\nmodule='b'\n[cores.c]\nsource='fabric/c.sv'\nmodule='c'\n",
        )
        .unwrap();
        fabric
            .read_sources(
                &|path| {
                    Ok(format!(
                        "module {}(input clk);\nendmodule\n",
                        path.file_stem().unwrap().display()
                    ))
                },
                &Default::default(),
            )
            .unwrap();
        let design = design(&fabric).unwrap();
        assert_eq!(
            request(&fabric, &design)["sources"],
            json!(["top.v", "top.sv"])
        );
        assert_eq!(
            design.system_verilog,
            "module a(input clk);\nendmodule\nmodule c(input clk);\nendmodule\n"
        );
        assert!(!design.verilog.contains("module a"));
        assert_eq!(
            explain(&design, "/w/top.sv:3: ERROR: syntax error").unwrap(),
            "fabric/c.sv:1: error: syntax error"
        );
        assert_eq!(
            explain(&design, "/w/top.v:1: ERROR: syntax error").unwrap(),
            "fabric/b.v:1: error: syntax error"
        );
        assert_eq!(
            explain(&design, "ERROR: no module `\\c'").unwrap(),
            "fabric/c.sv:1: error: no module `\\c'"
        );
    }
}
