//! Installed-CLI SDK sources, with an explicit override for HAL development.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

include!(concat!(env!("OUT_DIR"), "/sdk.rs"));

pub(crate) fn fingerprint() -> String {
    let mut hash = Sha256::new();
    for &(name, data) in FILES {
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((data.len() as u64).to_le_bytes());
        hash.update(data);
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn verify(path: &Path) -> Result<()> {
    for &(name, data) in FILES {
        ensure!(
            fs::read(path.join(name)).with_context(|| format!("reading cached SDK {name}"))?
                == data,
            "cached SDK file changed: {}. Use WEIRDO_SDK for an editable checkout, or remove this cache directory to recreate it",
            path.join(name).display()
        );
    }
    Ok(())
}

/// Write to a new destination only. Generated projects vendor the SDK so their
/// Cargo paths survive moving the project or clearing the global CLI cache.
pub fn export(path: &Path) -> Result<()> {
    ensure!(
        !path.exists(),
        "SDK destination already exists: {}",
        path.display()
    );
    fs::create_dir_all(path)?;
    write_files(path)
}
fn write_files(path: &Path) -> Result<()> {
    for &(name, data) in FILES {
        let output = path.join(name);
        fs::create_dir_all(output.parent().unwrap())?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)?;
        file.write_all(data)?;
    }
    Ok(())
}
fn cached(base: &Path) -> Result<PathBuf> {
    let path = base.join(fingerprint());
    if !path.exists() {
        fs::create_dir_all(base)?;
        let temp = tempfile::Builder::new()
            .prefix("extract-")
            .tempdir_in(base)?;
        write_files(temp.path())?;
        match fs::rename(temp.path(), &path) {
            Ok(()) => {}
            // A concurrent invocation may have installed the same SDK first.
            Err(_) if path.is_dir() => {}
            Err(error) => return Err(error.into()),
        }
    }
    verify(&path)?;
    Ok(path)
}
pub fn root() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("WEIRDO_SDK") {
        let path = PathBuf::from(path)
            .canonicalize()
            .context("resolving WEIRDO_SDK")?;
        for file in [
            "Cargo.toml",
            "crates/weird-board-config/Cargo.toml",
            "examples/d121/Cargo.toml",
            "crates/weirdo/firmware/d121/Cargo.toml",
        ] {
            ensure!(path.join(file).is_file(), "WEIRDO_SDK is missing {file}");
        }
        return Ok(path);
    }
    let dirs = directories::ProjectDirs::from("parts", "weird", "weirdo")
        .context("finding the user cache directory")?;
    cached(&dirs.cache_dir().join("sdk"))
}
pub fn examples_manifest() -> Result<PathBuf> {
    Ok(root()?.join("examples/d121/Cargo.toml"))
}

pub fn payloads_manifest() -> Result<PathBuf> {
    Ok(root()?.join("crates/weirdo/firmware/d121/Cargo.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_sdk_is_complete_reusable_and_never_overwrites_edits() {
        let temp = tempfile::tempdir().unwrap();
        let root = cached(temp.path()).unwrap();
        assert!(
            root.join("crates/weirdo/firmware/d121/src/bin/flash-agent.rs")
                .is_file()
        );
        assert!(
            root.join("crates/weird-board-config/templates/link.x")
                .is_file()
        );
        assert!(root.join("LICENSE-MIT").is_file());
        assert!(root.join("runtimes/d121/src/lib.rs").is_file());
        assert!(root.join("runtimes/micropython/port/Makefile").is_file());
        assert!(
            root.join("runtimes/micropython/upstream_softtimer.c")
                .is_file()
        );
        assert!(root.join("runtimes/arduino/core/Print.h").is_file());
        assert!(
            root.join("crates/weirdo/firmware/d121/src/bin/ram-loader.rs")
                .is_file()
        );
        assert!(!root.join("docs/internal/development/firmware").exists());
        assert!(!root.join("examples/d121/src/agents").exists());
        assert!(!root.join("examples/d121/src/diagnostics").exists());
        assert_eq!(cached(temp.path()).unwrap(), root);
        fs::write(root.join("Cargo.toml"), "local changes").unwrap();
        assert!(cached(temp.path()).is_err());
        assert_eq!(
            fs::read_to_string(root.join("Cargo.toml")).unwrap(),
            "local changes"
        );
    }
    #[test]
    fn exported_sdk_has_no_dependency_on_cache_location() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("sdk");
        export(&source).unwrap();
        let moved = temp.path().join("moved sdk");
        fs::rename(&source, &moved).unwrap();
        verify(&moved).unwrap();
        assert!(!moved.join("crates/weird-agrv2k").exists());
        for file in ["Cargo.toml", "Cargo.lock"] {
            assert!(
                !fs::read_to_string(moved.join(file))
                    .unwrap()
                    .contains("weird-agrv2k")
            );
        }
        assert!(export(&moved).is_err());
    }
}
