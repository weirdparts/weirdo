//! Where a built circuit sits on the FPGA. The engine writes `layout.json`
//! since releases after 2026.12.10. An older one deletes the routed netlist
//! that it is read from, so keep that for it.
use anyhow::{Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const KEPT: &str = "kept";
const ATTEMPTS: &str = "attempts";

#[cfg(unix)]
fn link(target: &Path, link: &Path) -> Result<()> {
    Ok(std::os::unix::fs::symlink(target, link)?)
}

/// A junction, which needs no special rights as a symbolic link does.
#[cfg(windows)]
fn link(target: &Path, link: &Path) -> Result<()> {
    let result = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([link, target])
        .output()?;
    anyhow::ensure!(result.status.success(), "could not link {}", link.display());
    Ok(())
}

fn seeds(dir: &Path) -> impl Iterator<Item = (u32, PathBuf)> {
    (1..=8).map(move |seed| (seed, dir.join(format!("seed-{seed}"))))
}

/// The engine removes each seed's `tmp`. It is a link, so its files stay.
pub fn keep(dir: &Path, engine: &mut Command) -> Result<()> {
    clean(dir);
    if cfg!(not(feature = "layout")) {
        return Ok(());
    }
    for (_, seed) in seeds(dir) {
        fs::create_dir_all(seed.join(KEPT))?;
        link(&seed.join(KEPT), &seed.join("tmp"))?;
    }
    engine.env("AG32_FABRIC_REPLAY_DIR", dir.join(ATTEMPTS));
    Ok(())
}

pub fn clean(dir: &Path) {
    for (_, seed) in seeds(dir) {
        let tmp = seed.join("tmp");
        let _ = fs::remove_file(&tmp).or_else(|_| fs::remove_dir(&tmp));
        let _ = fs::remove_dir_all(seed.join(KEPT));
        // Only if the seed was not tried.
        let _ = fs::remove_dir(seed);
    }
    let _ = fs::remove_dir_all(dir.join(ATTEMPTS));
}

/// The last of a directory's paths whose names fit.
fn last(dir: &Path, fits: impl Fn(&str) -> bool) -> Option<PathBuf> {
    let paths = fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path());
    paths
        .filter(|path| path.file_name().and_then(|n| n.to_str()).is_some_and(&fits))
        .max()
}

/// Write `layout.json` from what `keep` saved, unless the engine did.
pub fn write(dir: &Path) -> Result<()> {
    let output = dir.join("layout.json");
    if output.exists() {
        return Ok(());
    }
    let Ok(log) = fs::read(dir.join("build.log")) else {
        return Ok(());
    };
    let found = seeds(dir)
        .find(|(_, seed)| fs::read(seed.join("build.log")).is_ok_and(|own| own == log))
        .and_then(|(seed, own)| {
            let run = last(&own.join(KEPT), |name| name.starts_with("agrv2k_build_"))?;
            let routed = last(&run, |name| name.ends_with(".validated-routed.json"))?;
            let start = format!("seed{seed}-");
            let attempt = last(&dir.join(ATTEMPTS), |name| {
                name.starts_with(&start) && name.ends_with(".meta.json")
            })?;
            Some((routed, attempt))
        });
    let Some((routed, attempt)) = found else {
        return Ok(());
    };
    let layout = read(&routed, &attempt).context("reading where the circuit sits on the FPGA")?;
    Ok(fs::write(output, layout)?)
}

#[cfg(feature = "layout")]
fn read(routed: &Path, attempt: &Path) -> Result<String> {
    Ok(weird_agrv2k::layout::read(routed, attempt)?.to_string())
}

#[cfg(not(feature = "layout"))]
fn read(_: &Path, _: &Path) -> Result<String> {
    anyhow::bail!("this build of weirdo has no FPGA engine")
}
