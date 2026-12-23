//! Project package deployment over the running VM, independent of chip loaders.
pub mod files;
mod fs;
mod repl;
#[cfg(test)]
mod tests;
mod transaction;

use crate::{
    libraries::foreign::{self, Deployment},
    project::Project,
    serial::Connection,
};
use anyhow::{Context, Result, ensure};
use repl::Repl;
use transaction::Manifest;
use weird_board_config::Framework;

pub use weirdo_core::deploy::Options;

pub fn prepare(project: &Project, options: &Options) -> Result<Option<Deployment>> {
    ensure!(
        project.config.framework == Framework::Micropython,
        "deploy requires a MicroPython environment"
    );
    if options.recover {
        return Ok(None);
    }
    let deployment = foreign::deployment(
        &project.root,
        &project.name,
        &project.config,
        options.offline,
    )?;
    ensure!(
        deployment.files.len() <= 4096,
        "deployment exceeds 4096 package files"
    );
    for (path, bytes) in &deployment.files {
        transaction::package_path(path)?;
        ensure!(
            bytes.len() <= fs::MAX_FILE,
            "package file exceeds 4 MiB: {path}"
        );
    }
    Ok(Some(deployment))
}
fn mpy_check(bytes: &[u8], runtime: u32, small_int_bits: u32) -> Result<()> {
    ensure!(
        runtime != 0,
        "this firmware cannot import .mpy files; deploy .py sources or update the MicroPython firmware once"
    );
    ensure!(bytes.len() >= 4 && bytes[0] == b'M', "invalid .mpy header");
    ensure!(
        bytes[1] as u32 == runtime & 255,
        ".mpy format version differs from the running VM"
    );
    ensure!(
        bytes[2] == 0,
        "native/architecture-specific .mpy files are not supported; compile portable bytecode"
    );
    ensure!(
        bytes[3] as u32 <= small_int_bits,
        ".mpy small-integer width exceeds the running VM"
    );
    Ok(())
}
pub fn run(
    project: &Project,
    options: &Options,
    deployment: Option<Deployment>,
    port: &str,
) -> Result<()> {
    eprintln!(
        "Connecting to MicroPython on {port}; interrupting the application (no BOOT/reset sequence)."
    );
    let mut repl = Repl::connect(Connection::open(port, project.resolved.board.console.baud)?)
        .context("entering MicroPython; close other serial monitors and boot the installed MicroPython firmware")?;
    let result = (|| -> Result<()> {
        let identity = repl.exec(
            "import sys\nassert sys.implementation[0]=='micropython'\nprint(sys.implementation)\n",
        )?;
        eprintln!("{}", identity.trim());
        if transaction::recover(&mut repl)? {
            eprintln!("Recovered the previous deployment transaction.");
        }
        if let Some(deployment) = deployment {
            let caps = repl.exec("import sys\nprint(sys.implementation[3] if len(sys.implementation)>3 and isinstance(sys.implementation[3],int) else 0)\nprint(getattr(sys,'maxsize',1073741823))\nprint('/lib' in sys.path)\n")?;
            let lines: Vec<_> = caps.lines().collect();
            ensure!(lines.len() == 3, "invalid MicroPython capability response");
            let mpy = lines[0].parse()?;
            let max: u64 = lines[1].parse()?;
            let bits = (u64::BITS - max.leading_zeros() + 1).min(31);
            for (path, bytes) in &deployment.files {
                if path.ends_with(".mpy") {
                    mpy_check(bytes, mpy, bits).with_context(|| format!("checking {path}"))?;
                }
            }
            let bootstrap = lines[2] != "True" && !deployment.files.is_empty();
            if bootstrap {
                eprintln!(
                    "Firmware needs /lib on sys.path; installing a managed boot.py (existing user files are refused)."
                );
            }
            let count = transaction::apply(
                &mut repl,
                deployment
                    .files
                    .into_iter()
                    .map(|(p, b)| (format!("/lib/{p}"), b))
                    .collect(),
                Manifest {
                    schema: 1,
                    environment: project.name.clone(),
                    packages: deployment.packages,
                    ..Default::default()
                },
                bootstrap,
            )?;
            eprintln!(
                "Deployed and verified {count} changed files; obsolete managed files removed."
            );
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            repl.finish(!options.no_restart)?;
            eprintln!(
                "{}",
                if options.no_restart {
                    "MicroPython is at the REPL. Use weirdo monitor to connect."
                } else {
                    "MicroPython soft reset requested; use weirdo monitor for application output."
                }
            );
            Ok(())
        }
        Err(error) => {
            // Don't continue filesystem mutations over a transport whose command
            // framing may be lost. The next connection performs journal recovery.
            let _ = repl.finish(false);
            Err(error.context("deployment stopped; application was not restarted. If files were staged, reconnect with `weirdo deploy --recover` before running Python"))
        }
    }
}
