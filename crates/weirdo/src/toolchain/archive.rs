//! Verified downloads and atomic extraction, shared by compiler and source packages.
use super::store;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub flat: bool,
}

pub(crate) fn digest_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn digest(path: &Path) -> Result<String> {
    let mut input = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

impl Artifact {
    pub fn download(&self, cache: &Path, offline: bool) -> Result<PathBuf> {
        ensure!(
            self.sha256.len() == 64 && self.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid artifact checksum"
        );
        ensure!(
            self.url.starts_with("https://"),
            "tool downloads require HTTPS"
        );
        fs::create_dir_all(cache)?;
        let path = cache.join(&self.sha256);
        if path.is_file() && digest(&path)? == self.sha256 {
            return Ok(path);
        }
        // A signed desktop distribution can carry the same pinned archives.
        // Keep these outside the mutable cache so pruning can never delete them.
        if let Some(bundle) = std::env::var_os("WEIRDO_BUNDLE") {
            let bundle = PathBuf::from(bundle);
            ensure!(bundle.is_absolute(), "WEIRDO_BUNDLE must be absolute");
            let bundled = bundle.join("downloads").join(&self.sha256);
            if bundled.try_exists()? {
                ensure!(
                    digest(&bundled)? == self.sha256,
                    "damaged bundled tool archive: {}",
                    self.url
                );
                return Ok(bundled);
            }
        }
        ensure!(
            !offline,
            "tool archive is not cached (offline): {}",
            self.url
        );
        let mirrors = mirrors(&self.url);
        for url in &mirrors {
            match self.fetch(cache, url, 120) {
                Ok(temp) => {
                    temp.persist(&path).map_err(|e| e.error)?;
                    return Ok(path);
                }
                Err(error) => eprintln!("Mirror unavailable: {error}"),
            }
        }
        let temp = self.fetch(cache, &self.url, 900)?;
        temp.persist(&path).map_err(|e| e.error)?;
        Ok(path)
    }

    fn fetch(&self, cache: &Path, url: &str, timeout: u64) -> Result<tempfile::NamedTempFile> {
        eprintln!("Downloading {url}");
        let mut temp = tempfile::NamedTempFile::new_in(cache)?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(timeout)))
            .build()
            .into();
        let mut response = match agent.get(url).call() {
            Err(ureq::Error::StatusCode(404)) if github_release(url).is_some() => {
                private_release(&agent, url)?
            }
            response => response.context("downloading tool archive")?,
        };
        let size = io::copy(
            &mut response
                .body_mut()
                .as_reader()
                .take(2 * 1024 * 1024 * 1024 + 1),
            &mut temp,
        )?;
        ensure!(size <= 2 * 1024 * 1024 * 1024, "tool archive exceeds 2 GiB");
        temp.flush()?;
        ensure!(
            digest(temp.path())? == self.sha256,
            "SHA-256 mismatch for {url}; archive was not installed"
        );
        temp.as_file().sync_all()?;
        Ok(temp)
    }

    pub fn unpack(&self, archive: &Path, destination: &Path) -> Result<()> {
        let file = fs::File::open(archive)?;
        #[cfg(windows)]
        if self.url.ends_with(".zip") {
            // Only SHA-256 pinned upstream ZIPs reach this point. Use the
            // system bsdtar by absolute path, never a project-provided tar.
            let tar = PathBuf::from(std::env::var_os("SystemRoot").context("missing SystemRoot")?)
                .join("System32/tar.exe");
            fs::create_dir_all(destination)?;
            return super::run(
                std::process::Command::new(tar)
                    .arg("-xf")
                    .arg(archive)
                    .arg("-C")
                    .arg(destination),
            );
        }
        let reader: Box<dyn Read> = if self.url.ends_with(".tar.xz") {
            Box::new(lzma_rust2::XzReader::new(file, false))
        } else {
            Box::new(flate2::read::GzDecoder::new(file))
        };
        if self.url.contains("/oss-cad-suite-build/") {
            return unpack_filtered(reader, destination, true);
        }
        unpack(reader, destination)
    }

    /// Links the verified package into a release view, extracting it into the
    /// shared store first if no other release has.
    pub fn install(&self, tools: &super::Tools, destination: &Path) -> Result<()> {
        if fs::read_to_string(destination.join(store::RECEIPT))
            .ok()
            .as_deref()
            == Some(&self.sha256)
        {
            return tools.uses(&self.sha256);
        }
        ensure!(
            !destination.exists(),
            "incomplete or changed package {}; remove it and run weirdo sync",
            destination.display()
        );
        let entry = store::entry(&tools.home, &self.sha256, |package| {
            let archive = self.download(&tools.cache, tools.offline)?;
            if self.flat {
                return self.unpack(&archive, package);
            }
            let temp = tempfile::tempdir_in(package.parent().context("package parent")?)?;
            self.unpack(&archive, temp.path())?;
            let mut entries = fs::read_dir(temp.path())?.collect::<io::Result<Vec<_>>>()?;
            ensure!(
                entries.len() == 1 && entries[0].file_type()?.is_dir(),
                "archive must contain one package directory"
            );
            fs::rename(entries.remove(0).path(), package)?;
            Ok(())
        })?;
        store::link(&entry, destination)?;
        tools.uses(&self.sha256)
    }
}

// These hosts can stall for the entire first build. Use the same verified
// archives as CI and keep the pinned upstream URL as the final fallback.
fn mirrors(url: &str) -> Vec<String> {
    if let Some(path) = url.strip_prefix("https://ziglang.org/download/") {
        if let Some((_, file)) = path.split_once('/')
            && file.starts_with("zig-")
            && !file.contains('/')
        {
            return ["https://zig.squirl.dev", "https://pkg.earth/zig"]
                .map(|host| format!("{host}/{file}?source=weirdparts-weirdo"))
                .into();
        }
    } else if let Some(file) = url.strip_prefix("https://ftp.gnu.org/gnu/make/") {
        return vec![format!("https://mirrors.kernel.org/gnu/make/{file}")];
    }
    Vec::new()
}

/// Owner, repository, tag and file of a GitHub release asset URL.
fn github_release(url: &str) -> Option<[&str; 4]> {
    let rest = url.strip_prefix("https://github.com/")?;
    let [owner, repo, "releases", "download", tag, name] = rest.split('/').collect::<Vec<_>>()[..]
    else {
        return None;
    };
    Some([owner, repo, tag, name])
}

/// A release asset of a private repository, through the GitHub API with the
/// token in GH_TOKEN or GITHUB_TOKEN, or the GitHub CLI's.
fn private_release(agent: &ureq::Agent, url: &str) -> Result<ureq::http::Response<ureq::Body>> {
    let [owner, repo, tag, name] = github_release(url).context("not a GitHub release")?;
    let token = ["GH_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|t| !t.is_empty()))
        .or_else(|| {
            let out = std::process::Command::new("gh")
                .args(["auth", "token", "--hostname", "github.com"])
                .output()
                .ok()?;
            let token = String::from_utf8(out.stdout).ok()?.trim().to_string();
            (out.status.success() && !token.is_empty()).then_some(token)
        })
        .with_context(|| {
            format!(
                "{url} was not found; if its repository is private, set GH_TOKEN or sign in with `gh auth login`"
            )
        })?;
    let auth = format!("Bearer {token}");
    let release: serde_json::Value = serde_json::from_str(
        &agent
            .get(format!(
                "https://api.github.com/repos/{owner}/{repo}/releases/tags/{tag}"
            ))
            .header("Authorization", &auth)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "weirdo")
            .call()
            .with_context(|| format!("looking up release {tag} of {owner}/{repo}"))?
            .body_mut()
            .read_to_string()?,
    )?;
    let asset = release["assets"]
        .as_array()
        .and_then(|assets| assets.iter().find(|a| a["name"] == name))
        .and_then(|a| a["url"].as_str())
        .with_context(|| format!("release {tag} of {owner}/{repo} has no {name}"))?;
    // The asset redirects to storage that refuses the token; redirects drop it.
    agent
        .get(asset)
        .header("Authorization", &auth)
        .header("Accept", "application/octet-stream")
        .header("User-Agent", "weirdo")
        .call()
        .with_context(|| format!("downloading {name} of {owner}/{repo} {tag}"))
}

fn relative(path: &Path) -> bool {
    path.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}
fn unpack(reader: impl Read, destination: &Path) -> Result<()> {
    unpack_filtered(reader, destination, false)
}

fn unpack_filtered(reader: impl Read, destination: &Path, yosys_only: bool) -> Result<()> {
    fs::create_dir_all(destination)?;
    let mut archive = tar::Archive::new(reader);
    let mut total = 0u64;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        ensure!(relative(&path), "unsafe archive path: {}", path.display());
        if yosys_only {
            // Omit unrelated FPGA tools and the bundled Python distribution.
            let Some(path) = path.strip_prefix("oss-cad-suite").ok() else {
                continue;
            };
            if !(path.starts_with("share/yosys")
                || path.starts_with("lib/tcl8.6")
                || path.starts_with("license")
                || path == Path::new("bin/yosys.exe")
                || path == Path::new("bin/yosys-abc.exe")
                || (matches!(path.parent(), Some(p) if p == Path::new("lib") || p == Path::new("bin"))
                    && path.extension().is_some_and(|e| e == "dll")))
            {
                continue;
            }
        }
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() {
            continue;
        }
        ensure!(
            kind.is_file() || kind.is_dir() || kind.is_symlink() || kind.is_hard_link(),
            "unsupported archive entry {} ({kind:?})",
            path.display()
        );
        if let Some(link) = entry.link_name()? {
            // Symlinks are relative to their parent; hard links to the archive root.
            let mut depth = if kind.is_symlink() {
                path.parent().map_or(0, |p| p.components().count())
            } else {
                0
            };
            for component in link.components() {
                match component {
                    Component::Normal(_) => depth += 1,
                    Component::CurDir => (),
                    Component::ParentDir if depth > 0 => depth -= 1,
                    _ => anyhow::bail!("archive link escapes its destination"),
                }
            }
        }
        total = total
            .checked_add(entry.size())
            .context("archive size overflow")?;
        ensure!(
            total <= 4 * 1024 * 1024 * 1024,
            "expanded archive exceeds 4 GiB"
        );
        // tar checks ancestors to prevent writes through escaping symlinks.
        ensure!(
            entry.unpack_in(destination)?,
            "archive entry escaped destination"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternate_sources_are_limited_to_pinned_tool_hosts() {
        let zig = mirrors("https://ziglang.org/download/0.16.0/zig-x86_64-linux-0.16.0.tar.xz");
        assert_eq!(zig.len(), 2);
        assert!(
            zig.iter().all(
                |url| url.ends_with("/zig-x86_64-linux-0.16.0.tar.xz?source=weirdparts-weirdo")
            )
        );
        assert_eq!(
            mirrors("https://ftp.gnu.org/gnu/make/make-4.4.1.tar.gz"),
            ["https://mirrors.kernel.org/gnu/make/make-4.4.1.tar.gz"]
        );
        assert!(
            mirrors("https://github.com/weirdparts/weirdo/releases/download/v0.1.0/tool")
                .is_empty()
        );
        assert!(mirrors("https://example.org/ziglang.org/download/0.16.0/zig-test").is_empty());
    }
    #[test]
    fn rejects_bad_cache_offline_and_unsafe_links() {
        let temp = tempfile::tempdir().unwrap();
        let a = Artifact {
            url: "https://example.invalid/a.tar.gz".into(),
            sha256: "a".repeat(64),
            flat: false,
        };
        fs::write(temp.path().join(&a.sha256), "corrupt").unwrap();
        assert!(a.download(temp.path(), true).is_err());
        assert!(!relative(Path::new("../escape")));
        assert!(!relative(Path::new("/escape")));
        let mut bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut bytes);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            builder
                .append_link(&mut header, "root/link", "../../escape")
                .unwrap();
            builder.finish().unwrap();
        }
        assert!(unpack(&bytes[..], &temp.path().join("extract")).is_err());
    }
    #[test]
    fn cached_archive_needs_no_network() {
        let temp = tempfile::tempdir().unwrap();
        let bytes = b"verified bytes";
        let sha256 = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        fs::write(temp.path().join(&sha256), bytes).unwrap();
        let a = Artifact {
            url: "https://example.invalid/a.tar.gz".into(),
            sha256,
            flat: false,
        };
        assert!(a.download(temp.path(), true).is_ok());
    }
}
