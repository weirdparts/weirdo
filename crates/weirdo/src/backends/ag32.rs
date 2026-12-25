//! AG32 volatile SRAM image validation, fabric builds and CMSIS-DAP execution.
//!
//! No flash operation is reachable from this backend. Fabric images are built
//! by the release's `ag32-fabric`; loading uses the AG32-aware OpenOCD, after
//! checking the target device ID.
use crate::toolchain::Tools;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::Path,
    process::{Command, ExitStatus, Stdio},
};
mod cache;
mod image;
mod layout;
pub use image::{image, packed_slots};
use weird_board_config::{
    Resolved,
    ag32::{FABRIC_STAGE, SRAM_START},
    fabric::{self, IMAGE_BYTES},
};
use weirdo_core::fabric as shared;

const DIAGNOSTIC_MAGIC: u32 = 0x4147_3332; // "AG32"
pub(super) const DEVICE_ID: u32 = 0x4020_0001;
/// Configuration status of an accepted fabric image.
const FABRIC_CONFIGURED: u32 = 0x000f_0002;

/// Windows releases have Yosys in a package of its own.
#[cfg(windows)]
fn windows_yosys(tools: &Tools, command: &mut Command) -> Result<()> {
    let suite = tools.root.join("yosys");
    let mut path = vec![suite.join("bin"), suite.join("lib")];
    path.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    command
        .env("PATH", std::env::join_paths(path)?)
        .env("XDG_CACHE_HOME", tools.root.join("cache"))
        .env("TCL_LIBRARY", suite.join("lib/tcl8.6"));
    Ok(())
}

/// The release's Yosys, without its output.
pub fn yosys(tools: &Tools) -> Result<Command> {
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new(tools.root.join("yosys/bin/yosys.exe"));
        windows_yosys(tools, &mut command)?;
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let engine = tools.ag32_fabric()?;
        let exe = engine.yosys.as_ref().unwrap_or(&engine.exe);
        let mut command = Command::new(exe);
        command.arg("yosys");
        if let Some(root) = exe.parent().and_then(Path::parent) {
            command.env("TCL_LIBRARY", root.join("share/tcl8.6"));
        }
        command
    };
    command.arg("-q");
    Ok(command)
}

/// Describe the project's circuit. Its speed is known once it is built.
pub fn report(tools: &Tools, output: &Path, r: &Resolved) -> Result<shared::report::Report> {
    let cores = r.fabric.as_ref().context("this project has no circuit")?;
    let design = fabric::design(cores)?;
    let engine = tools.ag32_fabric()?;
    let request = shared::request(cores, &design);
    let (key, dir) = cache::entry(
        output,
        &engine.identity,
        &design.files(),
        &design.pcf,
        &request,
    )?;
    // A circuit that is too slow has what the build measured.
    let dir = match cache::finished(&key, &dir) {
        Some(_) => dir,
        None => dir.join(MEASURED),
    };
    let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (log, layout) = (read("build.log"), read("layout.json"));
    // Yosys names cells after the path of their file. Synthesize the copy that
    // the build used, so that its log's names can be found.
    let built = (1..=8)
        .map(|seed| dir.join(format!("seed-{seed}")))
        .find(|seed| {
            !log.is_empty()
                && fs::read_to_string(seed.join("build.log")).is_ok_and(|own| own == log)
                && design.files().iter().all(|(name, text)| {
                    fs::read(seed.join(name)).is_ok_and(|own| own == text.as_bytes())
                })
        });
    fs::create_dir_all(output)?;
    let work = tempfile::tempdir_in(output)?;
    let work = work.path();
    for (name, text) in design.files() {
        fs::write(work.join(name), text)?;
    }
    fs::copy(engine.data.join("synth/prims.v"), work.join("prims.v"))?;
    let run = |args: &[&std::ffi::OsStr]| -> Result<()> {
        let result = yosys(tools)?
            .args(args)
            .current_dir(work)
            .envs(shared::report::synthesis(&request))
            .env("AGRV2K_YOSYS_JSON", work.join("mapped.json"))
            .output()
            .context("starting Yosys")?;
        if !result.status.success() {
            let log = String::from_utf8_lossy(&result.stderr);
            match shared::explain(&design, &log) {
                Some(error) => eprintln!("{error}"),
                None => eprint!("{log}"),
            }
            bail!("the circuit has a mistake");
        }
        Ok(())
    };
    let read = |name: &str| -> Result<serde_json::Value> {
        Ok(serde_json::from_slice(&fs::read(work.join(name))?)?)
    };
    let schematic = shared::report::schematic(&design);
    run(&["-p".as_ref(), schematic.as_ref()])?;
    let script = engine.data.join("synth/synth_pads.tcl");
    let mut args = vec!["-c".as_ref(), script.as_os_str()];
    let from = built.as_deref().unwrap_or(work);
    let files = design.files().into_iter().map(|(name, _)| from.join(name));
    let files: Vec<_> = files.collect();
    args.extend(files.iter().map(|file| file.as_os_str()));
    run(&args)?;
    Ok(shared::report::report(
        cores,
        &design,
        &read("mapped.json")?,
        &read("schematic.json")?,
        &log,
        &serde_json::from_str(&layout).unwrap_or_default(),
    ))
}

/// Where a build leaves what it knows about a circuit that is too slow.
const MEASURED: &str = "measured";

/// Find the slowest path of a circuit that misses its timing.
fn measure(
    tools: &Tools,
    output: &Path,
    r: &Resolved,
    design: &fabric::Design,
    request: &Path,
) -> Result<String> {
    eprintln!("The circuit is too slow. Looking for its slowest path");
    let request: serde_json::Value = serde_json::from_slice(&fs::read(request)?)?;
    let from = Path::new(request["directory"].as_str().context("no directory")?);
    let dir = from.join(MEASURED);
    fs::create_dir_all(&dir)?;
    for name in design
        .files()
        .iter()
        .map(|(name, _)| *name)
        .chain(["board.pcf"])
    {
        fs::copy(from.join(name), dir.join(name))?;
    }
    let mut request = shared::measurement(request);
    request["directory"] = serde_json::json!(dir);
    let input = dir.join("request.json");
    fs::write(&input, serde_json::to_vec_pretty(&request)?)?;
    let status = place(tools, &input, Stdio::null())?;
    ensure!(status.success(), "the circuit has no placement");
    let report = report(tools, output, r)?;
    report.rule_problems().for_each(|line| eprintln!("{line}"));
    report.too_slow.context("the circuit is fast enough")
}

/// Run the engine on a request. Its layout is a bonus.
fn place(tools: &Tools, request: &Path, messages: Stdio) -> Result<ExitStatus> {
    let engine = tools.ag32_fabric()?;
    let mut command = Command::new(&engine.exe);
    command
        .arg("build")
        .arg(request)
        .arg("--data")
        .arg(&engine.data)
        .stderr(messages);
    #[cfg(windows)]
    if engine.exe.starts_with(&tools.root) {
        windows_yosys(tools, &mut command)?;
    }
    if let Some(yosys) = &engine.yosys {
        command.env("AG32_FABRIC_YOSYS", yosys);
    }
    let dir = request.parent().context("request without a directory")?;
    let _ = fs::remove_file(dir.join("layout.json"));
    // Only the chip view needs it, so a build goes on without it.
    let kept = layout::keep(dir, &mut command);
    let status = command.status();
    if status.as_ref().is_ok_and(ExitStatus::success)
        && let Err(error) = kept.and_then(|()| layout::write(dir))
    {
        eprintln!("The circuit is built, but its chip view is missing: {error:#}");
    }
    layout::clean(dir);
    status.with_context(|| format!("starting {}", engine.exe.display()))
}

/// Say which signals a register can catch while they change. The netlist of the
/// circuit as written stays with its image, so that the next build has it.
fn warn(
    tools: &Tools,
    engine: &crate::toolchain::ag32::Fabric,
    cores: &fabric::Fabric,
    design: &fabric::Design,
    dir: &Path,
) -> Result<()> {
    let kept = dir.join("written.json");
    if !kept.is_file() {
        let work = tempfile::tempdir_in(dir)?;
        for (name, text) in design.files() {
            fs::write(work.path().join(name), text)?;
        }
        fs::copy(
            engine.data.join("synth/prims.v"),
            work.path().join("prims.v"),
        )?;
        let result = yosys(tools)?
            .args(["-p", &shared::report::schematic(design)])
            .current_dir(work.path())
            .output()?;
        ensure!(result.status.success(), "Yosys did not read the circuit");
        fs::rename(work.path().join("schematic.json"), &kept)?;
    }
    let netlist = shared::as_written(serde_json::from_slice(&fs::read(kept)?)?);
    for warning in shared::crossing::warnings(cores, design, &netlist) {
        eprintln!("{warning}");
    }
    Ok(())
}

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
    let shared::PinClock {
        buffer,
        second_buffer,
        combinational,
    } = shared::pin_clock(cores);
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

    cache::build(
        output,
        &engine.identity,
        &design.files(),
        &design.pcf,
        shared::request(cores, &design),
        |request_path| {
            eprintln!("Building fabric ({} cores)", cores.cores.len());
            let status = place(tools, request_path, Stdio::inherit())?;
            if !status.success() {
                let log = request_path.with_file_name("seed-1").join("build.log");
                let log = fs::read_to_string(log).unwrap_or_default();
                let slow = shared::misses_timing(&log)
                    .then(|| measure(tools, output, r, &design, request_path).ok())
                    .flatten();
                if let Some(error) = slow.or_else(|| shared::explain(&design, &log)) {
                    eprintln!("{error}");
                }
                bail!("the fabric did not build");
            }
            Ok(())
        },
    )
    .inspect(|image| {
        // The image is good without them.
        if let Some(dir) = image.path.parent() {
            let _ = warn(tools, &engine, cores, &design, dir);
            if !fabric::timing_rules(cores).is_empty()
                && let Ok(report) = report(tools, output, r)
            {
                report.rule_problems().for_each(|line| eprintln!("{line}"));
            }
        }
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
