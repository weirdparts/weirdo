//! `weirdo compare`: run what `weirdo_core::fabric::compare` plans.
use crate::{
    prove::execute,
    sim::{self, Keep, Simulator},
    toolchain::Tools,
};
use anyhow::{Context, Result};
use std::{fs, path::Path};
use weird_board_config::Resolved;
use weirdo_core::fabric::{
    compare::{self, BENCH, Comparer, LOG},
    prove::Output,
};

/// Where the signals go in the project.
const WAVES: &str = "target/weirdo/compare.vcd";

pub fn run(root: &Path, tools: &Tools, r: &Resolved, recording: &Path, json: bool) -> Result<()> {
    let recording =
        serde_json::from_slice(&fs::read(recording)?).context("reading the recording")?;
    let cores = r.fabric.as_ref().context("the project has no circuit")?;
    let mut comparer = Comparer::new(cores, recording)?;
    let output = root.join("target/weirdo");
    fs::create_dir_all(&output)?;
    let work = tempfile::tempdir_in(&output)?;
    let prims = tools.ag32_fabric()?.data.join("synth/prims.v");
    fs::copy(prims, work.path().join("prims.v"))?;
    let simulator = Simulator::load()?;
    let mut project = sim::project_files(root);

    let mut last = Output::default();
    loop {
        let step = comparer.step(last)?;
        last = if let Some(run) = &step.run {
            if json {
                println!("{}", serde_json::json!({"title": run.title}));
            }
            execute(tools, work.path(), run)?
        } else if let Some(bench) = step.bench {
            project.insert(BENCH.into(), bench.into_bytes());
            let mut log = String::new();
            let mut print = |line: &str| log += &format!("{line}\n");
            let keep = Keep {
                waves: true,
                ..Keep::default()
            };
            let (_, files) =
                sim::run_bench(&simulator, root, &project, BENCH, keep, None, &mut print)?;
            let mut output = Output::default();
            output.files.insert(LOG.into(), log);
            if let Some(vcd) = files.into_values().next() {
                let vcd = String::from_utf8(vcd)?;
                output.files.insert(compare::WAVES.into(), vcd);
            }
            output
        } else {
            let result = step.result.context("the comparison has no result")?;
            if json {
                println!("{}", serde_json::json!({"result": result}));
            } else {
                println!("{}", result.text);
                if !result.unknown.is_empty() {
                    println!("Not recorded: {}", result.unknown.join(", "));
                }
                fs::write(root.join(WAVES), result.waves)?;
                eprintln!("Wrote {WAVES}");
            }
            return Ok(());
        };
    }
}
