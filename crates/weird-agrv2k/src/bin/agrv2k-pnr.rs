//! Dev tool: run pack, place and route as `nextpnr-generic --uarch agrv2k`.
//!
//! `agrv2k-pnr [nextpnr options]` takes nextpnr's options (`-o k=v`,
//! `--json`, `--write`, `--top`, `--freq`, `--seed`, `--placer`,
//! `--placer-heap-*`, `--router`, `--no-tmdriv`, `--ignore-loops`,
//! `--timing-allow-fail`, `--force`, `--pack-only`, `--log` (ignored)) plus
//! `--set k=v` for a setting, `--router2-max-iter N` to give up on a
//! design that does not converge and `--place-timing-check` to stop before
//! routing a placement that misses timing, and reads the process environment.
//!
//! `agrv2k-pnr --meta <attempt.meta.json> [overrides]` replays a recorded
//! place-and-route attempt: its command line and environment, with `--json`
//! pointing at the `<attempt>.json` beside it and no `--write` unless given;
//! `AGRV2K_*`, `NPR_*` and `NEXTPNR_*` variables of the process override the
//! recorded ones. `ag32-fabric` records attempts when `AG32_FABRIC_REPLAY_DIR`
//! names a directory. Captured routing feedback is restored as a read-only
//! temporary input, so a replay never changes its original snapshot.

use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use weird_agrv2k::env::Env;
use weird_agrv2k::pnr::{PnrOptions, run};

struct FeedbackInput(PathBuf);

impl Drop for FeedbackInput {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn replay_environment(
    meta: &serde_json::Value,
) -> Result<(BTreeMap<String, String>, Option<FeedbackInput>)> {
    let mut vars: BTreeMap<_, _> = meta["environment"]
        .as_object()
        .context("meta has no environment")?
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
        .collect();
    let Some(feedback) = meta.get("routing_feedback").filter(|v| !v.is_null()) else {
        return Ok((vars, None));
    };
    let bytes = serde_json::to_vec(feedback)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "agrv2k-replay-feedback-{}-{stamp}.json",
        std::process::id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let input = FeedbackInput(path);
    file.write_all(&bytes)?;
    vars.insert(
        "AGRV2K_ROUTING_HEAT".into(),
        input.0.to_string_lossy().into_owned(),
    );
    vars.insert("AGRV2K_ROUTING_HEAT_READ_ONLY".into(), "1".into());
    Ok((vars, Some(input)))
}

fn parse(args: &[String], opts: &mut PnrOptions) -> Result<()> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .with_context(|| format!("{a} needs a value"))
                .cloned()
        };
        match a.as_str() {
            "--uarch" => {
                let u = val()?;
                if u != "agrv2k" {
                    bail!("only --uarch agrv2k is supported");
                }
            }
            "-o" | "--vopt" => {
                let v = val()?;
                let (k, v) = v.split_once('=').unwrap_or((v.as_str(), ""));
                opts.uarch_args.push((k.to_string(), v.to_string()));
            }
            "--set" => {
                let v = val()?;
                let (k, v) = v
                    .split_once('=')
                    .with_context(|| format!("--set {v}: expected key=value"))?;
                opts.settings.push((k.to_string(), v.to_string()));
            }
            "--json" => opts.json = PathBuf::from(val()?),
            "--write" => opts.write = Some(PathBuf::from(val()?)),
            "--top" => opts.top = Some(val()?),
            "--freq" => opts.freq_mhz = Some(val()?.parse()?),
            "--seed" => opts.seed = Some(val()?.parse()?),
            "--placer" => opts.placer = Some(val()?),
            "--router" => opts.router = Some(val()?),
            "--placer-heap-alpha" => opts.placer_heap_alpha = Some(val()?.parse()?),
            "--placer-heap-beta" => opts.placer_heap_beta = Some(val()?.parse()?),
            "--placer-heap-critexp" => opts.placer_heap_critexp = Some(val()?.parse()?),
            "--placer-heap-timingweight" => opts.placer_heap_timingweight = Some(val()?.parse()?),
            "--router2-max-iter" => opts.router2_max_iter = Some(val()?.parse()?),
            "--log" => {
                val()?;
            }
            "--no-tmdriv" => opts.no_tmdriv = true,
            "--ignore-loops" => opts.ignore_loops = true,
            "--timing-allow-fail" => opts.timing_allow_fail = true,
            "--force" => opts.force = true,
            "--pack-only" => opts.pack_only = true,
            "--place-timing-check" => opts.place_timing_check = true,
            _ => bail!("unsupported option '{a}'"),
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = PnrOptions {
        echo: true,
        ..PnrOptions::default()
    };
    let mut feedback_input = None;
    let (env, rest) = if args.first().map(String::as_str) == Some("--meta") {
        let path = args.get(1).context("--meta needs a file")?;
        let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        let cmd: Vec<String> = meta["command"]
            .as_array()
            .context("meta has no command")?
            .iter()
            .skip(1)
            .map(|v| v.as_str().unwrap_or_default().to_string())
            .collect();
        parse(&cmd, &mut opts)?;
        opts.write = None;
        opts.json = PathBuf::from(
            path.strip_suffix(".meta.json")
                .context("expected <attempt>.meta.json")?
                .to_string()
                + ".json",
        );
        let (vars, input) = replay_environment(&meta)?;
        feedback_input = input;
        let vars = vars.into_iter().chain(std::env::vars().filter(|(k, _)| {
            k.starts_with("NPR_") || k.starts_with("NEXTPNR_") || k.starts_with("AGRV2K_")
        }));
        (Env::from_vars(vars), &args[2..])
    } else {
        (Env::from_process(), &args[..])
    };
    parse(rest, &mut opts)?;
    let result = run(&opts, env);
    drop(feedback_input);
    let (arch, report) = match result {
        Ok(r) => r,
        Err(e) => {
            eprintln!("ERROR: {e:#}");
            std::process::exit(1);
        }
    };
    drop(arch);
    eprintln!();
    for (phase, secs) in &report.phases {
        eprintln!("phase {phase:>6}: {secs:8.2}s");
    }
    if let Some(s) = &report.router2 {
        eprintln!(
            "router2: {} iterations, {} arch-fail arcs, {:.2}s",
            s.iterations, s.arch_fail, s.seconds
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_feedback_is_restored_read_only_and_removed_after_use() {
        let meta = serde_json::json!({
            "environment": {"AGRV2K_ROUTING_HEAT":"/removed/scratch", "NPR_EXAMPLE":"kept"},
            "routing_feedback": {"schema":2,"nets":[["hot",2.0]]}
        });
        let before = meta.clone();
        let (vars, input) = replay_environment(&meta).unwrap();
        let path = PathBuf::from(&vars["AGRV2K_ROUTING_HEAT"]);
        assert_ne!(path, PathBuf::from("/removed/scratch"));
        assert_eq!(vars["AGRV2K_ROUTING_HEAT_READ_ONLY"], "1");
        assert_eq!(vars["NPR_EXAMPLE"], "kept");
        let contents: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(contents, meta["routing_feedback"]);
        assert_eq!(meta, before);
        drop(input);
        assert!(!path.exists());

        let (vars, input) =
            replay_environment(&serde_json::json!({"environment":{"NPR_EXAMPLE":"cold"}})).unwrap();
        assert!(input.is_none());
        assert!(!vars.contains_key("AGRV2K_ROUTING_HEAT"));
    }
}
