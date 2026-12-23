//! Seed only the app's private Cargo home. An upgrade must never overlay a
//! running Cargo process or change a standalone installation's index.
use super::archive;
use anyhow::{Result, ensure};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub(super) fn cargo_home(home: &Path) -> Result<PathBuf> {
    let Some(bundle) = env::var_os("WEIRDO_BUNDLE") else {
        return Ok(home.join("cargo-home"));
    };
    let bundle = PathBuf::from(bundle);
    ensure!(bundle.is_absolute(), "WEIRDO_BUNDLE must be absolute");
    if !bundle.join("cargo.tar.gz").try_exists()? && !bundle.join("cargo.sha256").try_exists()? {
        return Ok(home.join("cargo-home"));
    }
    install(home, &bundle)
}

fn install(home: &Path, bundle: &Path) -> Result<PathBuf> {
    let hash = fs::read_to_string(bundle.join("cargo.sha256"))?;
    let hash = hash.trim();
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid bundled Cargo checksum"
    );
    let root = home.join("desktop-cargo");
    let dest = root.join(hash);
    if dest.is_dir() {
        return Ok(dest);
    }
    fs::create_dir_all(&root)?;
    let input = bundle.join("cargo.tar.gz");
    ensure!(
        archive::digest(&input)? == hash,
        "Damaged offline Cargo packages. Reinstall Weirdware."
    );
    let staging = tempfile::tempdir_in(&root)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(input)?));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        ensure!(
            entry.header().entry_type().is_file()
                && ["registry/cache", "registry/index", "git/db"]
                    .iter()
                    .any(|prefix| path.starts_with(prefix))
                && path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
            "Invalid bundled Cargo entry"
        );
        ensure!(
            entry.unpack_in(staging.path())?,
            "Invalid offline package path"
        );
    }
    // Concurrent releases can finish installing this exact seed first.
    if let Err(e) = fs::rename(staging.path(), &dest) {
        if !dest.is_dir() {
            return Err(e.into());
        }
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    fn seed(dir: &Path, name: &str) {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o644);
        h.set_size(4);
        h.set_cksum();
        tar.append_data(&mut h, name, &b"seed"[..]).unwrap();
        let data = tar.into_inner().unwrap().finish().unwrap();
        fs::write(dir.join("cargo.sha256"), archive::digest_bytes(&data)).unwrap();
        fs::write(dir.join("cargo.tar.gz"), data).unwrap();
    }
    #[test]
    fn atomic_cache() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let home = dir.join("home");
        seed(dir, "config.toml");
        assert!(install(&home, dir).is_err());
        seed(dir, "registry/cache/pkg.crate");
        fs::write(dir.join("cargo.tar.gz"), "corrupt")?;
        assert!(install(&home, dir).is_err());
        seed(dir, "registry/cache/pkg.crate");
        let dest = install(&home, dir)?;
        assert_eq!(fs::read(dest.join("registry/cache/pkg.crate"))?, b"seed");
        fs::write(dest.join("keep"), "local")?;
        assert!(install(&home, dir)?.join("keep").is_file());
        assert!(!home.join("cargo-home").exists());
        Ok(())
    }
}
