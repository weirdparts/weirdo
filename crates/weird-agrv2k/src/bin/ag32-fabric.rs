//! The AG32 fabric toolchain as weirdo runs it.
//!
//! `ag32-fabric --version` prints the release date.
//! `ag32-fabric --capabilities` reports supported optional request profiles as JSON.
//!
//! `ag32-fabric build REQUEST.json [--data DIR]` builds the design the request
//! describes (see [`weird_agrv2k::build::request`]), trying the placement
//! seeds in order, as many at once as the widest wave; the first image wins
//! and is written to `fabric.bin` in the request's `directory`, with its log
//! in `build.log`, where it sits on the chip in `layout.json`, and every seed's
//! in `seed-N/`. The data directory
//! defaults to `../data` beside the executable's `bin/`.

use anyhow::{Context, Result, bail, ensure};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use weird_agrv2k::build::{BuildFailure, BuildRequest, FabricRequest, build};

fn default_data() -> Result<PathBuf> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let root = exe
        .parent()
        .and_then(Path::parent)
        .context("executable location")?;
    Ok(root.join("data"))
}

/// The build's wall time per phase, as a log line.
fn phases(report: &weird_agrv2k::build::BuildReport) -> String {
    let parts: Vec<String> = report
        .phases
        .iter()
        .map(|(name, secs)| format!("{name} {secs:.1} s"))
        .collect();
    format!("\n[build] time: {}", parts.join(", "))
}

type SeedResult = (u32, PathBuf, Result<weird_agrv2k::build::BuildOutput>);

fn start_seed<'s>(
    scope: &'s std::thread::Scope<'s, '_>,
    request: &FabricRequest,
    data: &Path,
    seed: u32,
    cancel: &Arc<AtomicBool>,
    sender: &mpsc::Sender<SeedResult>,
) -> Result<()> {
    let directory = &request.directory;
    let work = directory.join(format!("seed-{seed}"));
    fs::create_dir_all(&work)?;
    for file in request.files() {
        let to = work.join(file);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(directory.join(file), &to).with_context(|| format!("copying {file}"))?;
    }
    let mut build_request = BuildRequest::new(request.project(&work), data, work.join("tmp"));
    build_request.seed = Some(seed);
    build_request.attempt_timeout = request.attempt_timeout;
    build_request.no_native_clock_enable = !request.native_clock_enable;
    build_request.no_hard_carry = !request.hard_carry;
    build_request.env = request.options.clone();
    if request.options.get("AGRV2K_PIN_CLOCK0").map(String::as_str) == Some("1") {
        build_request.cap = 0;
    }
    build_request.cancel = Some(cancel.clone());
    // One seed runs at a time, so a browser can show its steps.
    build_request.echo = cfg!(target_family = "wasm");
    let sender = sender.clone();
    weird_agrv2k::parallel::spawn(scope, move || {
        fs::create_dir_all(&build_request.work_dir).ok();
        let result = build(&build_request);
        let _ = sender.send((seed, work, result));
    });
    Ok(())
}

/// The worst ratio of reached to target frequency in a build log, if it has
/// any frequency line.
fn timing_score(log: &str) -> Option<f64> {
    log.lines()
        .filter(|line| line.contains("Max frequency for clock"))
        .filter_map(|line| {
            let (_, rest) = line.split_once("': ")?;
            let reached: f64 = rest.split_whitespace().next()?.parse().ok()?;
            let target: f64 = rest
                .split(" at ")
                .nth(1)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()?;
            (target > 0.0).then_some(reached / target)
        })
        .reduce(f64::min)
}

/// Seeds run in request order, as many at once as the widest wave; a failed
/// seed's place goes to the next one at once, and the first image stops the
/// rest. With a timing miss allowed, an image that misses is kept only as a
/// candidate: the other seeds still run, and the one closest to its targets
/// wins unless a seed meets them.
fn run(request: &FabricRequest, data: &Path) -> Result<()> {
    let allow_miss = request
        .options
        .get("AGRV2K_TIMING_ALLOW_FAIL")
        .is_some_and(|v| v == "1");
    let directory = &request.directory;
    let image = directory.join("fabric.bin");
    let seeds: Vec<u32> = request.seed_waves.iter().flatten().copied().collect();
    // Without threads a seed runs to its end before the next starts.
    let width = if cfg!(target_family = "wasm") {
        1
    } else {
        request.seed_waves.iter().map(Vec::len).max().unwrap_or(1)
    };
    eprintln!(
        "Building fabric (placement seeds {}, {width} at a time)",
        seeds
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut winner = None;
    let mut candidate: Option<(f64, u32, PathBuf, Vec<u8>)> = None;
    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, results) = mpsc::channel();
    std::thread::scope(|scope| -> Result<()> {
        let mut queue = seeds.iter().copied();
        let mut running = 0;
        // What stops synthesis is the same for every seed.
        let mut hopeless = false;
        for seed in queue.by_ref().take(width) {
            start_seed(scope, request, data, seed, &cancel, &sender)?;
            running += 1;
        }
        while running > 0 {
            let (seed, work, result) = results.recv()?;
            running -= 1;
            let (log, bytes, layout) = match result {
                Ok(out) => (
                    out.report.log.join("\n") + &phases(&out.report),
                    Some(out.image),
                    Some(out.layout),
                ),
                Err(error) => match error.downcast_ref::<BuildFailure>() {
                    Some(failure) => {
                        hopeless |= failure.message.ends_with("synth failed");
                        (
                            format!(
                                "{}{}\nerror: {}",
                                failure.report.log.join("\n"),
                                phases(&failure.report),
                                failure.message
                            ),
                            None,
                            None,
                        )
                    }
                    None => (format!("error: {error:#}"), None, None),
                },
            };
            if let Some(layout) = layout {
                fs::rename(layout, work.join("layout.json"))?;
            }
            let score = timing_score(&log);
            fs::write(work.join("build.log"), log + "\n")?;
            let _ = fs::remove_dir_all(work.join("tmp"));
            if let Some(bytes) = bytes
                && winner.is_none()
            {
                let score = score.unwrap_or(f64::INFINITY);
                if !allow_miss || score >= 1.0 {
                    cancel.store(true, Ordering::Relaxed);
                    winner = Some((seed, work, bytes));
                } else if candidate.as_ref().is_none_or(|(best, ..)| score > *best) {
                    candidate = Some((score, seed, work, bytes));
                }
            }
            if winner.is_none()
                && !hopeless
                && let Some(seed) = queue.next()
            {
                start_seed(scope, request, data, seed, &cancel, &sender)?;
                running += 1;
            }
        }
        Ok(())
    })?;
    if winner.is_none()
        && let Some((score, seed, work, bytes)) = candidate
    {
        eprintln!(
            "No placement seed met timing; seed {seed} came closest ({:.0}% of its target)",
            score * 100.0
        );
        winner = Some((seed, work, bytes));
    }
    if let Some((seed, work, bytes)) = winner {
        eprintln!("Fabric built with placement seed {seed}");
        for file in ["build.log", "layout.json"] {
            fs::copy(work.join(file), directory.join(file))?;
        }
        let staged = directory.join("fabric.bin.tmp");
        fs::write(&staged, &bytes)?;
        fs::rename(staged, &image)?;
        return Ok(());
    }
    let first = request.seed_waves[0][0];
    let log =
        fs::read_to_string(directory.join(format!("seed-{first}/build.log"))).unwrap_or_default();
    let reason = log
        .lines()
        .rev()
        .find(|line| line.to_ascii_lowercase().contains("error"))
        .unwrap_or("no error line");
    bail!(
        "the fabric did not build: {reason}\nlogs: {}",
        directory.join("seed-*/build.log").display()
    );
}

/// Yosys's own command line (`ag32-fabric yosys ARGS...`), linked in.
#[cfg(feature = "yosys")]
fn yosys(args: &[String]) -> ! {
    use std::ffi::{CString, c_char, c_int};
    unsafe extern "C" {
        fn weird_yosys_main(argc: c_int, argv: *mut *mut c_char) -> c_int;
    }
    let args: Vec<CString> = std::iter::once("yosys")
        .chain(args.iter().map(String::as_str))
        .map(|a| CString::new(a).expect("argument with a NUL byte"))
        .collect();
    let mut argv: Vec<*mut c_char> = args
        .iter()
        .map(|a| a.as_ptr().cast_mut())
        .chain(std::iter::once(std::ptr::null_mut()))
        .collect();
    // SAFETY: argv is a NULL-terminated array of NUL-terminated strings that
    // outlive the call; Yosys runs once in this process.
    let code = unsafe { weird_yosys_main(args.len() as c_int, argv.as_mut_ptr()) };
    std::process::exit(code)
}

/// Synthesis runs the Yosys linked into `exe`, an ag32-fabric release's, with
/// that release's `share/`: this executable's own if Yosys is linked in, else
/// the one `AG32_FABRIC_YOSYS` names, else the `yosys` on `PATH`.
fn use_linked_yosys() -> Result<()> {
    let exe = if cfg!(feature = "yosys") {
        std::env::current_exe()?
    } else if let Some(exe) = std::env::var_os("AG32_FABRIC_YOSYS") {
        PathBuf::from(exe)
    } else {
        return Ok(());
    };
    let exe = exe
        .canonicalize()
        .with_context(|| format!("resolving {}", exe.display()))?;
    let root = exe
        .parent()
        .and_then(Path::parent)
        .context("executable location")?;
    ensure!(
        root.join("share/yosys").is_dir(),
        "no Yosys data at {}",
        root.join("share/yosys").display()
    );
    weird_agrv2k::front::synth::use_yosys(
        exe.clone(),
        &["yosys"],
        &[("TCL_LIBRARY", root.join("share/tcl8.6"))],
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        #[cfg(feature = "yosys")]
        Some("yosys") => yosys(&args[1..]),
        Some("--version") => {
            println!("ag32-fabric {}", weird_agrv2k::VERSION);
            Ok(())
        }
        Some("--capabilities") => {
            println!(
                "{}",
                serde_json::json!({
                    "format": 1,
                    "pad_free_packages": ["AGRV2KL64", "AGRV2KL100"],
                    "fixed_inputs": {
                        "AGRV2KL64": weird_agrv2k::emit::inputs::fixed_input_pins("AGRV2KL64"),
                        "AGRV2KL100": weird_agrv2k::emit::inputs::fixed_input_pins("AGRV2KL100"),
                    },
                    "dynamic_outputs": {
                        "AGRV2KL64": weird_agrv2k::emit::enables::enabled_pins("AGRV2KL64"),
                        "AGRV2KL100": weird_agrv2k::emit::enables::enabled_pins("AGRV2KL100"),
                    },
                    "bidirectional": {
                        "AGRV2KL64": weird_agrv2k::emit::enables::enabled_pins("AGRV2KL64"),
                        "AGRV2KL100": weird_agrv2k::emit::enables::enabled_pins("AGRV2KL100"),
                    },
                    "fixed_outputs": {
                        "AGRV2KL64": weird_agrv2k::emit::device::fixed_output_pins("AGRV2KL64"),
                        "AGRV2KL100": weird_agrv2k::emit::device::fixed_output_pins("AGRV2KL100"),
                    },
                    "top_outputs": {
                        "AGRV2KL64": weird_agrv2k::emit::device::top_output_pins("AGRV2KL64"),
                        "AGRV2KL100": weird_agrv2k::emit::device::top_output_pins("AGRV2KL100"),
                    },
                    "large_left_outputs": {
                        "AGRV2KL64": weird_agrv2k::emit::device::left_output_pins("AGRV2KL64"),
                        "AGRV2KL100": weird_agrv2k::emit::device::left_output_pins("AGRV2KL100"),
                    },
                    "left_outputs": {"device": "AGRV2KL48", "pins": [25, 26, 27, 28]},
                    "pin_clock": {"device": "AGRV2KQ32", "pin": 21, "single_clock_buffers": [0,1,2,3,4], "gated_buffers": [0,1,2,3,4], "max_hz": weird_agrv2k::clockbram::pin_entry::MAX_HZ, "registered_enable_pin": 5, "combinational_enable_pin": 5, "logic_tiles": 132, "sdp18_site": "X13Y4_BRAM", "split18_system_hz": 10_000_000, "second_pin": 5, "independent_clock_buffers": [0,1,2,3,4], "max_clock_domains": 3, "second_max_hz": weird_agrv2k::clockbram::enable_entry::SECOND_MAX_HZ, "max_common_arrays": 4, "max_split_arrays": 4, "per_site_clock_order": true, "external_ram_sites": ["X13Y1_BRAM","X13Y2_BRAM","X13Y3_BRAM","X13Y4_BRAM"]}
                })
            );
            Ok(())
        }
        Some("build") => {
            let path = args
                .get(1)
                .context("usage: ag32-fabric build REQUEST.json [--data DIR]")?;
            let data = match args.get(2).map(String::as_str) {
                Some("--data") => PathBuf::from(args.get(3).context("--data needs a directory")?),
                Some(other) => bail!("unsupported option '{other}'"),
                None => default_data()?,
            };
            ensure!(
                data.join("chipdb").is_dir(),
                "no fabric data at {}",
                data.display()
            );
            use_linked_yosys()?;
            let request = FabricRequest::parse(
                &fs::read_to_string(path).with_context(|| format!("reading {path}"))?,
            )?;
            run(&request, &data)
        }
        _ => bail!("usage: ag32-fabric --version | ag32-fabric build REQUEST.json [--data DIR]"),
    }
}
