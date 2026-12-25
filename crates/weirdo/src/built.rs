//! `weirdo sim --built`: run what `weirdo_core::fabric::built` plans.
use crate::{
    backends::ag32::yosys,
    prove::execute,
    sim::{self, Keep, Simulator},
    toolchain::Tools,
};
use anyhow::{Context, Result, bail};
use std::{fs, path::Path};
use weird_board_config::fabric::Fabric;
use weirdo_core::fabric::{
    built::{BEFORE, Builder, Comparison, DESIGN, MAPPED, Outcome, Synthesis},
    compare::{LOG, WAVES},
    prove::Output,
};

/// Run the engine's synthesis script on one module.
fn synthesize(tools: &Tools, work: &Path, run: &Synthesis) -> Result<Output> {
    fs::write(work.join("part.il"), &run.source)?;
    let script = tools.ag32_fabric()?.data.join("synth/synth_pads.tcl");
    let result = yosys(tools)?
        .arg("-c")
        .args([script.as_path(), Path::new("part.il")])
        .current_dir(work)
        .envs(&run.settings)
        .env("AGRV2K_YOSYS_JSON", work.join(MAPPED))
        .output()
        .context("starting Yosys")?;
    let mut output = Output::default();
    if result.status.success() {
        let mapped = fs::read_to_string(work.join(MAPPED))?;
        output.files.insert(MAPPED.into(), mapped);
    } else {
        output.error = Some(String::from_utf8_lossy(&result.stderr).into_owned());
    }
    Ok(output)
}

fn check(
    root: &Path,
    tools: &Tools,
    simulator: &Simulator,
    fabric: Option<&Fabric>,
    bench: &str,
    json: bool,
) -> Result<Comparison> {
    let project = sim::project_files(root);
    let texts = project.iter().filter_map(|(path, bytes)| {
        let text = String::from_utf8(bytes.clone()).ok()?;
        Some((path.clone(), text))
    });
    let mut builder = Builder::new(texts.collect(), fabric)?;
    let folder = root.join("target/weirdo");
    fs::create_dir_all(&folder)?;
    let work = tempfile::tempdir_in(&folder)?;
    let prims = tools.ag32_fabric()?.data.join("synth/prims.v");
    fs::copy(prims, work.path().join("prims.v"))?;

    let title = |title: &str| {
        if json {
            println!("{}", serde_json::json!({"title": title}));
        } else {
            eprintln!("{title}");
        }
    };
    let mut before = None;
    let mut last = Output::default();
    loop {
        let step = builder.step(last)?;
        last = if let Some(run) = &step.run {
            title(&run.title);
            execute(tools, work.path(), run)?
        } else if let Some(run) = &step.synthesis {
            title(&run.title);
            synthesize(tools, work.path(), run)?
        } else if let Some(files) = step.simulate {
            title(match files.is_empty() {
                true => "Simulating the Verilog",
                false => "Simulating the built circuit",
            });
            let mut project = project.clone();
            project.extend(files.into_iter().map(|(p, text)| (p, text.into_bytes())));
            let mut log = String::new();
            let mut print = |line: &str| log += &format!("{line}\n");
            let keep = Keep {
                waves: true,
                design: true,
            };
            let (_, mut files) =
                sim::run_bench(simulator, root, &project, bench, keep, None, &mut print)?;
            let mut output = Output::default();
            output.files.insert(LOG.into(), log);
            if let Some(design) = files.remove(DESIGN) {
                let design = String::from_utf8_lossy(&design).into_owned();
                output.files.insert(DESIGN.into(), design);
            }
            let vcd = files.into_values().find(|text| text.starts_with(b"$date"));
            if let Some(vcd) = vcd {
                let vcd = String::from_utf8(vcd)?;
                match before.take() {
                    None => before = Some(vcd),
                    Some(before) => {
                        output.files.insert(BEFORE.into(), before);
                        output.files.insert(WAVES.into(), vcd);
                    }
                }
            }
            output
        } else {
            return step.result.context("the check has no result");
        };
    }
}

pub fn run(
    root: &Path,
    tools: &Tools,
    fabric: Option<&Fabric>,
    file: Option<&str>,
    json: bool,
) -> Result<()> {
    let benches = sim::choose(&sim::project_files(root), file)?;
    let simulator = Simulator::load()?;
    let mut failed = false;
    for bench in &benches {
        if !json {
            eprintln!("Checking {bench}");
        }
        let result = match check(root, tools, &simulator, fabric, bench, json) {
            Err(error) if benches.len() > 1 => {
                println!("{bench}: {error:#}");
                failed = true;
                continue;
            }
            result => result?,
        };
        if json {
            println!("{}", serde_json::json!({"result": result}));
            continue;
        }
        failed |= result.outcome != Outcome::Same;
        println!("{}", result.text);
        let folder = root.join(sim::OUTPUT);
        fs::create_dir_all(&folder)?;
        let write = |name: &str, text: &str| -> Result<()> {
            fs::write(folder.join(name), text)?;
            eprintln!("Wrote {}/{name}", sim::OUTPUT);
            Ok(())
        };
        for (module, text) in &result.netlists {
            write(&format!("{module}_built.v"), text)?;
        }
        if let Some(waves) = &result.waves {
            let stem = Path::new(bench).file_stem().unwrap_or_default();
            write(&format!("{}_built.vcd", stem.to_string_lossy()), waves)?;
        }
    }
    if failed {
        bail!("the built circuit does not do the same as the Verilog");
    }
    Ok(())
}
