//! Yosys synthesis with `synth/synth_pads.tcl`.

use anyhow::{Context, Result, anyhow, bail};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Environment variables `synth_pads.tcl` and its helpers read; the flow
/// sets exactly the ones it wants and clears the rest.
pub const SYNTH_ENV_KEYS: [&str; 12] = [
    "AGRV2K_YOSYS_LUT_K",
    "AGRV2K_YOSYS_JSON",
    "AGRV2K_YOSYS_TOP",
    "AGRV2K_SHARED_CONTROL_ENABLE",
    "AGRV2K_CORE_INSTANCES",
    "AGRV2K_CARRY_SEGMENTS",
    "AGRV2K_HW_CARRY",
    "AGRV2K_SHARED_CONTROL_SRST_RECOVERY",
    "AGRV2K_SHARED_CONTROL_MINCE",
    "AGRV2K_ABC9",
    "AGRV2K_ABC9_AREA",
    "AGRV2K_INTERNAL_PORTS",
];

/// How to start Yosys, when it is not the `yosys` on `PATH`.
struct Yosys {
    program: PathBuf,
    args: Vec<String>,
    env: Vec<(String, PathBuf)>,
}

static YOSYS: std::sync::OnceLock<Yosys> = std::sync::OnceLock::new();

/// Run Yosys as `program args...` with `env` (for example an executable that
/// links it in); otherwise synthesis runs the `yosys` on `PATH`.
pub fn use_yosys(program: PathBuf, args: &[&str], env: &[(&str, PathBuf)]) {
    let _ = YOSYS.set(Yosys {
        program,
        args: args.iter().map(|a| a.to_string()).collect(),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    });
}

/// Find an executable on `PATH`.
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&path)
        .map(|d| d.join(name.as_str()))
        .find(|p| p.is_file())
}

/// Run `yosys -q -c <synth_dir>/synth_pads.tcl <sources>` writing `out`.
///
/// `vars` are the synthesis knobs (keys from [`SYNTH_ENV_KEYS`] other than
/// the three `AGRV2K_YOSYS_*`, which are derived here).
pub fn run_yosys(
    synth_dir: &Path,
    sources: &[PathBuf],
    top: Option<&str>,
    out: &Path,
    vars: &BTreeMap<String, String>,
) -> Result<()> {
    let (yosys, mut cmd) = match YOSYS.get() {
        Some(y) => {
            let mut cmd = Command::new(&y.program);
            cmd.args(&y.args).envs(y.env.iter().map(|(k, v)| (k, v)));
            (y.program.clone(), cmd)
        }
        None => {
            let yosys = which("yosys")
                .ok_or_else(|| anyhow!("synth: cannot start 'yosys': not found on PATH"))?;
            (yosys.clone(), Command::new(yosys))
        }
    };
    cmd.arg("-q")
        .arg("-c")
        .arg(synth_dir.join("synth_pads.tcl"))
        .args(sources);
    for key in SYNTH_ENV_KEYS {
        cmd.env_remove(key);
    }
    cmd.envs(vars);
    cmd.env("AGRV2K_YOSYS_LUT_K", "4")
        .env("AGRV2K_YOSYS_JSON", out)
        .env("AGRV2K_YOSYS_TOP", top.unwrap_or(""));
    let r = cmd
        .output()
        .with_context(|| format!("synth: cannot start '{}'", yosys.display()))?;
    if !r.status.success() {
        let tail = |b: &[u8]| {
            let t = String::from_utf8_lossy(b).into_owned();
            let n = t.chars().count();
            t.chars().skip(n.saturating_sub(1500)).collect::<String>()
        };
        bail!(
            "{}\n{}\nerror: synth failed",
            tail(&r.stdout),
            tail(&r.stderr)
        );
    }
    Ok(())
}
