//! Application/data files use explicit paths, separately from package ownership.
use super::{
    fs::{self, Filesystem},
    repl::Repl,
    transaction,
};
use crate::{project::Project, serial::Connection};
use anyhow::{Context, Result, ensure};
use std::io::Write;

use weirdo_core::deploy::files::Command;
pub use weirdo_core::deploy::files::Options;

fn path(path: &str) -> Result<()> {
    ensure!(
        path.starts_with('/') && path.len() <= 240,
        "use an absolute device path of at most 240 bytes"
    );
    if path == "/" {
        return Ok(());
    }
    ensure!(
        path[1..].split('/').all(|s| !s.is_empty()
            && s != "."
            && s != ".."
            && !s.starts_with(".weirdo")
            && s.bytes().all(|b| b.is_ascii_graphic() || b == b' ')),
        "invalid or reserved device path {path:?}"
    );
    Ok(())
}
fn mutable(fs: &mut impl Filesystem, path: &str) -> Result<()> {
    ensure!(path != "/", "cannot modify the filesystem root");
    // Pending package work must be resolved explicitly before general writes.
    ensure!(
        fs.read("/.weirdo-deploy/owner")?.is_none(),
        "unfinished package deployment; use weirdo deploy --recover first"
    );
    let (manifest, _) = transaction::load_manifest(fs)?;
    ensure!(
        !manifest.files.contains_key(path),
        "{path} belongs to weirdo deploy; update its declared library instead"
    );
    Ok(())
}
fn put(fs: &mut impl Filesystem, remote: &str, bytes: &[u8], force: bool) -> Result<()> {
    path(remote)?;
    mutable(fs, remote)?;
    let old = fs.read(remote)?;
    ensure!(
        force || old.is_none(),
        "{remote} exists; use --force to replace it"
    );
    let (parent, name) = remote.rsplit_once('/').context("invalid device path")?;
    let staged = format!("{parent}/.weirdo-upload-{name}");
    ensure!(staged.len() <= 255, "staging path is too long");
    ensure!(
        fs.read(&staged)?.is_none(),
        "unfinished upload at {staged}; inspect it through the REPL before retrying"
    );
    // Closing and read-back verification complete before the only operation
    // that replaces the application file. A failed transfer leaves old intact.
    fs.write(&staged, bytes).with_context(|| {
        format!("staging {remote}; old file unchanged, partial upload may remain at {staged}")
    })?;
    fs.rename(&staged, remote)?;
    ensure!(
        fs.read(remote)?.as_deref() == Some(bytes),
        "verification failed after replacing {remote}"
    );
    Ok(())
}
pub fn run(project: &Project, options: &Options, port: &str) -> Result<()> {
    ensure!(
        project.config.framework == weird_board_config::Framework::Micropython,
        "fs requires a MicroPython environment"
    );
    let remote = match &options.command {
        Command::Ls { path } => path,
        Command::Put { remote, .. }
        | Command::Get { remote, .. }
        | Command::Rm { remote }
        | Command::Mkdir { remote } => remote,
    };
    path(remote)?;
    // Validate/read local input before interrupting an application.
    let input = if let Command::Put { local, .. } = &options.command {
        ensure!(
            std::fs::metadata(local)?.len() <= fs::MAX_FILE as u64,
            "file exceeds 4 MiB limit"
        );
        Some(std::fs::read(local)?)
    } else {
        None
    };
    if let Command::Get { local, force, .. } = &options.command {
        ensure!(
            *force || !local.exists(),
            "local destination exists; use --force"
        );
    }
    eprintln!("Connecting to MicroPython on {port}; interrupting the application.");
    let mut r = Repl::connect(Connection::open(port, project.resolved.board.console.baud)?)?;
    // On transport failure, never send a second command whose framing could
    // turn it into input for an unfinished mutation.
    match &options.command {
        Command::Ls { path } => {
            for name in r.list(path)? {
                println!("{name}");
            }
        }
        Command::Put { remote, force, .. } => {
            put(&mut r, remote, input.as_deref().unwrap(), *force)?
        }
        Command::Get {
            remote,
            local,
            force,
        } => {
            let bytes = r.read(remote)?.context("device file does not exist")?;
            let parent = local
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            temp.write_all(&bytes)?;
            temp.as_file().sync_all()?;
            if *force {
                temp.persist(local)?;
            } else {
                temp.persist_noclobber(local)?;
            }
        }
        Command::Rm { remote } => {
            mutable(&mut r, remote)?;
            r.remove(remote)?;
        }
        Command::Mkdir { remote } => {
            mutable(&mut r, remote)?;
            r.mkdir(remote)?;
        }
    }
    r.finish(options.restart)?;
    eprintln!(
        "{}",
        if options.restart {
            "Soft reset requested."
        } else {
            "MicroPython is at the REPL; use weirdo monitor."
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::tests::Disk;
    #[test]
    fn refuses_unsafe_paths() {
        for p in [
            "main.py",
            "/../main.py",
            "/x//y",
            "/.weirdo-packages.json",
            "/x/.weirdo-upload-y",
            "/x\ny",
        ] {
            assert!(path(p).is_err(), "{p}");
        }
        for p in ["/main.py", "/data/a b.bin", "/", "/quote'file"] {
            path(p).unwrap();
        }
    }
    #[test]
    fn staged_upload_preserves_old_file_on_every_pre_rename_failure() -> Result<()> {
        let mut original = Disk::default();
        original.write("/main.py", b"old")?;
        assert!(put(&mut original.clone(), "/main.py", b"new", false).is_err());
        let mut complete = original.clone();
        complete.mutations = 0;
        put(&mut complete, "/main.py", b"new", true)?;
        for fail in 1..=complete.mutations {
            let mut disk = original.clone();
            disk.mutations = 0;
            disk.fail_at = Some(fail);
            assert!(put(&mut disk, "/main.py", b"new", true).is_err());
            assert_eq!(disk.read("/main.py")?.unwrap(), b"old");
        }
        assert_eq!(complete.read("/main.py")?.unwrap(), b"new");
        Ok(())
    }
}
