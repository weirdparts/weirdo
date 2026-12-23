//! Development driver for the device-database emitter:
//!
//! `agrv2k-emit --data <data dir> --out <dir> [--env KEY=VALUE]...`
//!
//! Options come from the process environment (`AGRV2K_*`), then `--env`.
//! `--data` is the data directory (`chipdb/`, `engine/`).
//!
//! `--manifest` also does what a build does after an emit: copy the runtime
//! tables into the devdb and write `.source_context` (the `--env` list, then
//! the build environment given as ordered `--context-env KEY=VALUE`, the
//! `--native-enable` / `--async-clear` graph flags and the table digests) and
//! `.source_sha256` (the cache fingerprint over the data and that context).
//! `--remeta <devdb>` only rewrites the tables and metadata of an existing
//! devdb into `--out` (a development aid).

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::time::Instant;
use weird_agrv2k::{Options, emit};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut options = Options::from_process_env();
    let (mut data, mut out) = (None::<PathBuf>, None::<PathBuf>);
    let mut quiet = false;
    let mut remeta = None;
    let mut check_control = None;
    let (mut manifest, mut native_enable, mut async_clear) = (false, false, false);
    let mut emit_env: Vec<String> = Vec::new();
    let mut context_env: Vec<(String, String)> = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().with_context(|| format!("{arg} needs {what}"));
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(value("a directory")?)),
            "--out" => out = Some(PathBuf::from(value("a directory")?)),
            "--env" => {
                let kv = value("KEY=VAL")?;
                let Some((k, v)) = kv.split_once('=') else {
                    bail!("agrv2k-emit: --env expects KEY=VAL, got {kv:?}");
                };
                options.set(k, v);
                emit_env.push(kv);
            }
            "--manifest" => manifest = true,
            "--context-env" => {
                let kv = value("KEY=VAL")?;
                let Some((k, v)) = kv.split_once('=') else {
                    bail!("agrv2k-emit: --context-env expects KEY=VAL, got {kv:?}");
                };
                context_env.push((k.to_string(), v.to_string()));
            }
            "--native-enable" => native_enable = true,
            "--async-clear" => async_clear = true,
            "--check-control" => check_control = Some(PathBuf::from(value("a devdb directory")?)),
            "--remeta" => remeta = Some(PathBuf::from(value("a devdb directory")?)),
            "-q" | "--quiet" => quiet = true,
            _ => bail!(
                "usage: agrv2k-emit --data <data dir> --out <dir> [--env KEY=VALUE]... [-q] [--manifest [--context-env KEY=VALUE]... [--native-enable] [--async-clear]] [--remeta <devdb>]"
            ),
        }
    }
    let data = std::path::absolute(data.context("pass --data <data dir>")?)?;
    let chipdb = data.join("chipdb");
    options.set("AGRV2K_DATA", chipdb.to_string_lossy().into_owned());
    let out = out.unwrap_or_else(|| PathBuf::from("uarch_db"));
    let t = Instant::now();
    let write_manifest = || -> Result<()> {
        if manifest {
            let context = emit::meta::emit_context(
                &emit_env,
                &context_env,
                native_enable,
                async_clear,
                &chipdb,
            )?;
            let fp = emit::meta::write_manifest(&out, &data.join("engine"), &chipdb, &context)?;
            println!("  manifest: {fp}");
        }
        Ok(())
    };
    if let Some(reference) = check_control {
        println!(
            "{}",
            emit::shared_control_graph::check_against(options, &data, &reference)?
        );
        return Ok(());
    }
    if let Some(tables) = remeta {
        let summary = emit::meta::remeta(options, &data, &tables, &out)?;
        println!(
            "agrv2k-emit: rewrote metadata in {} (env: {summary})",
            out.display()
        );
        return write_manifest();
    }
    let e = emit::emit(options, &data, &out)?;
    if !quiet {
        for line in &e.log {
            println!("{line}");
        }
    }
    println!("emit_uarch_db: wrote {}", out.display());
    println!(
        "  lutk={} wires={} bels={} belpins={} pips={}",
        e.lutk.map_or("None".to_string(), |k| k.to_string()),
        e.wires,
        e.bels,
        e.belpins,
        e.pips
    );
    if !e.env_summary.is_empty() {
        println!("  env: {}", e.env_summary);
    }
    write_manifest()?;
    eprintln!("agrv2k-emit: {:.2?}", t.elapsed());
    Ok(())
}
