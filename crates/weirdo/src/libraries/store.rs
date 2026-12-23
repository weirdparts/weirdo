//! Content-addressed package files. Locks name the bytes, not just a download URL.
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

pub(super) use weirdo_core::lock::hash;

pub(super) fn relative(path: &str) -> Result<&Path> {
    ensure!(
        !path.is_empty() && !path.contains(['\\', ':']) && !path.chars().any(char::is_control),
        "invalid package path {path:?}"
    );
    let p = Path::new(path);
    ensure!(
        p.components().all(|c| matches!(c, Component::Normal(_)))
            && !path
                .split('/')
                .any(|c| c.is_empty() || c == "." || c == ".."),
        "unsafe package path {path:?}"
    );
    Ok(p)
}

pub(super) fn url(value: &str) -> Result<url::Url> {
    let url = url::Url::parse(value).context("invalid package URL")?;
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "package URLs require HTTPS without credentials or fragments"
    );
    Ok(url)
}

pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("file parent")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub(super) struct Store {
    pub root: PathBuf,
    pub offline: bool,
}
impl Store {
    pub fn new(offline: bool) -> Result<Self> {
        Ok(Self {
            root: directories::ProjectDirs::from("parts", "weird", "weirdo")
                .context("finding package cache")?
                .cache_dir()
                .join("libraries"),
            offline,
        })
    }
    pub fn get(&self, location: &str, expected: Option<&str>) -> Result<(String, Vec<u8>)> {
        url(location)?;
        if let Some(sha) = expected {
            ensure!(
                sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid locked SHA-256"
            );
            let path = self.root.join("files").join(sha);
            if path.is_file() {
                let bytes = fs::read(path)?;
                ensure!(
                    hash(&bytes) == sha,
                    "package cache checksum mismatch for {location}"
                );
                return Ok((sha.into(), bytes));
            }
        } else if self.offline {
            let pointer = self.root.join("requests").join(hash(location.as_bytes()));
            let sha = fs::read_to_string(pointer)
                .with_context(|| format!("package metadata not cached (offline): {location}"))?;
            return self.get(location, Some(&sha));
        }
        ensure!(!self.offline, "package not cached (offline): {location}");
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        let mut response = agent
            .get(location)
            .header("User-Agent", "weirdo")
            .call()
            .with_context(|| format!("fetching {location}"))?;
        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(64 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 64 * 1024 * 1024,
            "package file exceeds 64 MiB: {location}"
        );
        let sha = hash(&bytes);
        ensure!(
            expected.is_none_or(|e| e == sha),
            "package checksum mismatch for {location}; locked content was not replaced"
        );
        write(&self.root.join("files").join(&sha), &bytes)?;
        write(
            &self.root.join("requests").join(hash(location.as_bytes())),
            sha.as_bytes(),
        )?;
        Ok((sha, bytes))
    }
}
