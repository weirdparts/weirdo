//! AG32 volatile SRAM image validation, fabric builds and CMSIS-DAP execution.
//!
//! No flash operation is reachable from this backend. Fabric images are built
//! by the release's `ag32-fabric`; loading uses the AG32-aware OpenOCD, after
//! checking the target device ID.
use crate::toolchain::Tools;
use anyhow::{Context, Result, ensure};
use std::{fs, path::Path, process::Command};
mod cache;
mod image;
pub use image::{image, packed_slots};
use weird_board_config::{
    Resolved,
    ag32::{FABRIC_STAGE, SRAM_START},
    fabric::{self, IMAGE_BYTES},
};

const DIAGNOSTIC_MAGIC: u32 = 0x4147_3332; // "AG32"
pub(super) const DEVICE_ID: u32 = 0x4020_0001;
/// Configuration status of an accepted fabric image.
const FABRIC_CONFIGURED: u32 = 0x000f_0002;
/// Placement seeds built four at a time in parallel; the first to finish is
/// kept. The second wave runs only if the first builds nothing.
const FABRIC_SEED_WAVES: [[u32; 4]; 2] = [[1, 2, 3, 4], [5, 6, 7, 8]];
/// The fabric PLL runs at 300 MHz; USB takes 60 MHz from its second output.
const USB_DIVIDER: u32 = 5;
/// The RC oscillator's starting calibration, AGM's default. On the Diretta it
/// runs 2% fast; `fcb::OscillatorTrim` corrects it from the USB frames.
const OSCILLATOR_CALIBRATION: u32 = 72;

/// Build the project's fabric image, or reuse the one built from the same
/// design. Returns `None` for a project with no `[fabric]`.
///
/// The image is built by the release's `ag32-fabric` with its strict flow
/// for the QFN-32 part.
pub fn fabric(tools: &Tools, output: &Path, r: &Resolved) -> Result<Option<cache::Image>> {
    let Some(cores) = &r.fabric else {
        return Ok(None);
    };
    let design = fabric::design(cores)?;
    let combinational = cores
        .external_clock
        .as_ref()
        .is_some_and(|clock| clock.enable_mode == Some(fabric::EnableMode::Combinational));
    let buffer = cores
        .external_clock
        .as_ref()
        .and_then(|clock| clock.buffer)
        .unwrap_or_default();
    // Original engines expect no buffer fields for the default (0, 1) pair.
    let second_buffer = cores
        .external_clock
        .as_ref()
        .and_then(fabric::ExternalClock::io5_buffer)
        .filter(|&other| (buffer, other) != (0, 1));
    let engine = tools.ag32_fabric()?;
    if let Some(hz) = design.pin_clock_hz {
        let capability = Command::new(&engine.exe).arg("--capabilities").output()?;
        let capabilities =
            serde_json::from_slice::<serde_json::Value>(&capability.stdout).unwrap_or_default();
        let pin = &capabilities["pin_clock"];
        ensure!(
            capability.status.success()
                && capabilities["format"] == 1
                && pin["device"] == "AGRV2KQ32"
                && pin["pin"] == 21
                && (!design.pin_enable5 || combinational || pin["registered_enable_pin"] == 5),
            "the selected fabric engine does not support the PIN21 external clock with the requested enable settings. Select a toolchain with pin-clock support or a current source engine"
        );
        ensure!(
            buffer == 0
                || pin["single_clock_buffers"]
                    .as_array()
                    .is_some_and(|buffers| buffers.iter().any(|n| *n == buffer)),
            "the selected fabric engine lacks PIN21 buffer {buffer}. Select a current development engine"
        );
        ensure!(
            buffer == 0
                || !design.pin_enable5
                || pin["gated_buffers"]
                    .as_array()
                    .is_some_and(|buffers| buffers.iter().any(|n| *n == buffer)),
            "the selected fabric engine lacks IO5 gating on PIN21 buffer {buffer}. Select a current development engine"
        );
        ensure!(
            !combinational || pin["combinational_enable_pin"] == 5,
            "the selected fabric engine lacks combinational IO5 gating. Select a current development engine"
        );
        ensure!(
            !design.pin_clock5 || pin["second_pin"] == 5,
            "the selected fabric engine lacks an independent IO5 clock. Select a current development engine"
        );
        if let Some(other) = second_buffer {
            ensure!(
                pin["independent_clock_buffers"]
                    .as_array()
                    .is_some_and(|buffers| [buffer, other]
                        .iter()
                        .all(|n| buffers.iter().any(|b| b == n))),
                "the selected fabric engine lacks independent PIN21 and IO5 buffers {buffer} and {other}. Select a current development engine"
            );
        }
        if let Some(second) = design.pin_clock2_hz {
            let limit = pin["second_max_hz"].as_u64().unwrap_or_default();
            ensure!(
                u64::from(second) <= limit,
                "the selected fabric engine lacks IO5 burst support at {second} Hz. Select a current development engine"
            );
        }
        let max_hz = pin["max_hz"].as_u64().unwrap_or_default();
        ensure!(
            u64::from(hz) <= max_hz,
            "the selected fabric engine does not support the PIN21 external clock at {hz} Hz. Its advertised limit is {max_hz} Hz. Select a newer engine"
        );
    }

    let pull_ups: Vec<&str> = design
        .pull_ups
        .split(',')
        .filter(|p| !p.is_empty())
        .collect();
    let mut request = serde_json::json!({
        "format": 1,
        "sources": ["top.v"],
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
        "seed_waves": FABRIC_SEED_WAVES,
        "attempt_timeout": design.route_seconds,
    });
    if let Some(hz) = design.pin_clock_hz {
        request["pin_clock_hz"] = serde_json::json!(hz);
        if buffer != 0 {
            request["pin_clock_buffer"] = serde_json::json!(buffer);
        }
        if let Some(second) = design.pin_clock2_hz {
            request["pin_clock2_hz"] = serde_json::json!(second);
        }
        if let Some(other) = second_buffer {
            request["pin_clock2_buffer"] = serde_json::json!(other);
        }
        if design.pin_enable5 {
            request["pin_clock_enable"] = serde_json::json!(5);
            // Keep the existing registered request compatible with older engines.
            if combinational {
                request["pin_clock_enable_mode"] = serde_json::json!("combinational");
            }
        }
    }
    if design.allow_timing_failure {
        request["timing_allow_fail"] = serde_json::Value::Bool(true);
    }
    for (setting, pins) in &design.pads {
        request[*setting] = serde_json::json!(pins);
    }
    if !design.multicycle.is_empty() {
        request["multicycle"] = serde_json::json!(design.multicycle);
    }
    if !design.false_paths.is_empty() {
        request["false_paths"] = serde_json::json!(design.false_paths);
    }
    if !design.paths.is_empty() {
        request["paths"] = serde_json::json!(design.paths);
    }
    if !design.input_delay_ns.is_empty() {
        request["input_delay_ns"] = serde_json::json!(design.input_delay_ns);
    }
    if !design.output_delay_ns.is_empty() {
        request["output_delay_ns"] = serde_json::json!(design.output_delay_ns);
    }
    cache::build(
        output,
        &engine.identity,
        &design.verilog,
        &design.pcf,
        request,
        |request_path| {
            eprintln!("Building fabric ({} cores)", cores.cores.len());
            let mut command = Command::new(&engine.exe);
            command
                .arg("build")
                .arg(request_path)
                .arg("--data")
                .arg(&engine.data);
            #[cfg(windows)]
            if engine.exe.starts_with(&tools.root) {
                let suite = tools.root.join("yosys");
                let mut path = vec![suite.join("bin"), suite.join("lib")];
                path.extend(std::env::split_paths(
                    &std::env::var_os("PATH").unwrap_or_default(),
                ));
                command
                    .env("PATH", std::env::join_paths(path)?)
                    .env("XDG_CACHE_HOME", tools.root.join("cache"))
                    .env("TCL_LIBRARY", suite.join("lib/tcl8.6"));
            }
            if let Some(yosys) = &engine.yosys {
                command.env("AG32_FABRIC_YOSYS", yosys);
            }
            let status = command
                .status()
                .with_context(|| format!("starting {}", engine.exe.display()))?;
            ensure!(status.success(), "the fabric did not build");
            Ok(())
        },
    )
    .inspect(|image| {
        if std::env::var("WEIRDO_OUTPUT").as_deref() == Ok("json-v1") {
            println!(
                "{}",
                serde_json::json!({"version":1, "event":"fabric", "path":image.path})
            );
        }
    })
    .map(Some)
}

/// Read the target identity without writing target memory.
pub fn info(tools: &Tools) -> Result<()> {
    let id = super::ag32_flash::Flasher::connect(tools)?.device_id()?;
    println!("DEVICE_ID = {id:#010x}  (AGRV2K OK)");
    Ok(())
}

/// Load a validated image into SRAM, run it, and read its diagnostic mailbox.
///
/// This is a single attempt. It never retries a failed write and never touches
/// flash or option bytes.
pub fn run(
    tools: &Tools,
    image: &[u8],
    fabric: Option<&[u8]>,
    external_clock: Option<&fabric::ExternalClock>,
) -> Result<()> {
    ensure!(
        image.len() <= (FABRIC_STAGE - SRAM_START) as usize,
        "AG32 image exceeds the SRAM below the staged fabric"
    );
    let expected = if fabric.is_some() { 6 } else { 4 };
    // The program loads the staged fabric and waits for its PLL.
    let run_ms = if fabric.is_some() { 800 } else { 300 };
    let words = super::ag32_flash::Flasher::connect(tools)?
        .run_in_sram(image, fabric, expected, run_ms)
        .context("AG32 SRAM session failed; target state is unknown and was not retried")?;
    ensure!(
        words[0] == DIAGNOSTIC_MAGIC && words[1] == DEVICE_ID,
        "AG32 execution diagnostic mismatch: {:08x?}; expected AG32 and device {DEVICE_ID:#010x}",
        words
    );
    ensure!(
        (SRAM_START..SRAM_START + weird_board_config::ag32::SRAM_SIZE).contains(&words[3]),
        "AG32 diagnostic PC {:#010x} is outside SRAM",
        words[3]
    );
    println!(
        "AG32 RISC-V running: device {:#010x}, misa {:#010x}, PC {:#010x}",
        words[1], words[2], words[3]
    );
    if fabric.is_some() {
        ensure!(
            words[4] == FABRIC_CONFIGURED,
            "the fabric image was not accepted: configuration status {:#010x}; the program stopped before using it",
            words[4]
        );
        if let Some(clock) = external_clock {
            if let Some(other) = clock.io5_buffer() {
                let primary = clock.buffer.unwrap_or_default();
                println!(
                    "Fabric configured with independent PIN21 and IO5 clocks on buffers {primary} and {other}"
                );
            } else if let Some(buffer @ 1..=4) = clock.buffer {
                let gate = match (&clock.enable, clock.enable_mode.as_ref()) {
                    (None, _) => "",
                    (_, Some(fabric::EnableMode::Combinational)) => " and combinational IO5 gating",
                    _ => " and registered IO5 gating",
                };
                println!("Fabric configured with PIN21 clock buffer {buffer}{gate}");
            } else if clock.enable_mode == Some(fabric::EnableMode::Combinational) {
                println!("Fabric configured with combinational IO5 gating on PIN21");
            } else {
                println!("Fabric configured; autonomous cores use the external PIN21 clock");
            }
        } else if words[5] & 3 == 2 {
            println!("Fabric configured, clocked from its PLL");
        } else {
            println!(
                "Fabric configured, but its PLL did not lock (CLK_CNTL {:#x}); cores run from the internal oscillator",
                words[5]
            );
        }
    }
    Ok(())
}

/// Validate a path only; useful for host-side tests without hardware.
pub fn validate_path(r: &Resolved, path: &Path) -> Result<Vec<u8>> {
    let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    ensure!(data.len() <= 64 * 1024 * 1024, "image exceeds 64 MiB");
    image(r, &data)
}

#[test]
fn fabric_format_matches_firmware() {
    use weird_hal_agm::fabric::{CONFIGURED, IMAGE_WORDS};
    assert_eq!(IMAGE_WORDS, 24_986);
    assert_eq!(IMAGE_BYTES as usize, IMAGE_WORDS * size_of::<u32>());
    assert_eq!(FABRIC_CONFIGURED, CONFIGURED);
}

#[test]
fn packed_transfers_exclude_the_commit_sector() {
    use weird_board_config::ag32::{USB_APP, USB_FABRIC, USB_RECORD};
    let mut image = vec![0xff; (USB_FABRIC - USB_APP + IMAGE_BYTES) as usize];
    let (program, vm) = packed_slots(&image).unwrap();
    assert_eq!(program.len(), (USB_RECORD - USB_APP) as usize);
    assert_eq!(vm.len(), IMAGE_BYTES as usize);
    assert!(packed_slots(&image[1..]).is_err());
    image[(USB_RECORD - USB_APP) as usize] = 0;
    assert!(packed_slots(&image).is_err());
}
