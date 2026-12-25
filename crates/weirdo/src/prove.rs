//! `weirdo prove`: run the proofs that `weirdo_core::fabric::prove` plans.
use crate::{backends::ag32::yosys, sim, toolchain::Tools};
use anyhow::{Context, Result, bail};
use std::{
    fs,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use weird_board_config::fabric::{Fabric, Sources};
use weirdo_core::fabric::prove::{Output, Prover, Run};

/// Where the signals of a failure go in the project.
const OUTPUT: &str = "target/weirdo/prove";

pub fn execute(tools: &Tools, work: &Path, run: &Run) -> Result<Output> {
    for (name, text) in &run.files {
        fs::write(work.join(name), text)?;
    }
    for name in &run.read {
        let _ = fs::remove_file(work.join(name));
    }
    let log = work.join("yosys.txt");
    let mut child = yosys(tools)?
        .args(["-p", &run.script])
        .current_dir(work)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log)?)
        .spawn()
        .context("starting Yosys")?;
    let start = Instant::now();
    let mut pause = Duration::from_millis(2);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > Duration::from_secs(run.seconds) {
            child.kill()?;
            child.wait()?;
            return Ok(Output {
                timeout: true,
                ..Output::default()
            });
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
    };
    let mut output = Output::default();
    if !status.success() {
        output.error = Some(String::from_utf8_lossy(&fs::read(&log)?).into_owned());
        return Ok(output);
    }
    for name in &run.read {
        if let Ok(bytes) = fs::read(work.join(name)) {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            output.files.insert(name.clone(), text);
        }
    }
    Ok(output)
}

pub fn run(
    root: &Path,
    tools: &Tools,
    fabric: Option<&Fabric>,
    file: Option<&str>,
    clocks: usize,
    json: bool,
) -> Result<()> {
    let read = |path: &str| fs::read_to_string(root.join(path)).ok();
    let mut sources = Sources::new(sim::verilog(&sim::project_files(root)), &read);
    let mut prover = Prover::new(&mut sources, fabric, file, clocks)?;
    let output = root.join("target/weirdo");
    fs::create_dir_all(&output)?;
    let work = tempfile::tempdir_in(&output)?;
    let prims = tools.ag32_fabric()?.data.join("synth/prims.v");
    fs::copy(prims, work.path().join("prims.v"))?;

    let mut last = Output::default();
    let mut failed = false;
    loop {
        let step = prover.step(last)?;
        if let (true, Some(circuit)) = (json, &step.circuit) {
            println!("{}", serde_json::to_string(circuit)?);
        }
        for check in &step.checks {
            failed |= !check.good();
            if json {
                println!("{}", serde_json::to_string(check)?);
                continue;
            }
            println!("{}", check.print);
            if let Some(trace) = &check.trace {
                let stem = Path::new(&check.at.path).file_stem().unwrap_or_default();
                let name = format!("{}-{}.vcd", stem.to_string_lossy(), check.at.line);
                fs::create_dir_all(root.join(OUTPUT))?;
                fs::write(root.join(OUTPUT).join(&name), trace)?;
                eprintln!("Wrote {OUTPUT}/{name}");
            }
        }
        if let Some(problem) = step.problem {
            failed = true;
            println!(
                "{}",
                if json {
                    serde_json::json!({"problem": problem}).to_string()
                } else {
                    problem
                }
            );
        }
        let Some(next) = step.run else { break };
        if json {
            println!("{}", serde_json::json!({"title": next.title}));
        }
        last = execute(tools, work.path(), &next)?;
    }
    if failed && !json {
        bail!("not everything could be proved");
    }
    Ok(())
}
