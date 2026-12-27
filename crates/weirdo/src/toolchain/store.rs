//! Tools shared by every project, under `WEIRDO_HOME` (default `~/.weirdo`).
//!
//! `store/<key>/` holds immutable packages: verified archive extractions keyed
//! by SHA-256, or rust-installer output keyed by its component archive. Files
//! are read-only. `toolchains/<release>/<host>/` is a release view whose
//! packages are hard links into the store, so binaries keep ordinary paths
//! and identical files across releases occupy disk space once. On macOS, Rust
//! is copied instead, as clones where supported.
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const RECEIPT: &str = ".weirdo-artifact";
const USES: &str = ".weirdo-store";

pub fn home() -> Result<PathBuf> {
    let path = match env::var_os("WEIRDO_HOME").filter(|p| !p.is_empty()) {
        Some(path) => {
            let path = PathBuf::from(path);
            ensure!(path.is_absolute(), "WEIRDO_HOME must be an absolute path");
            path
        }
        None => directories::BaseDirs::new()
            .context("finding the home directory")?
            .home_dir()
            .join(".weirdo"),
    };
    fs::create_dir_all(&path)?;
    // rustc compares the MinGW linker path against its DOS-style sysroot
    // to decide whether to supply the bundled CRT. A verbatim Windows
    // prefix here makes that comparison fail even for our own linker.
    Ok(dunce::canonicalize(path)?)
}

/// Verified compressed downloads. Only needed again if a store entry is pruned.
pub fn downloads(home: &Path) -> PathBuf {
    home.join("downloads")
}
fn cache() -> Result<PathBuf> {
    Ok(directories::ProjectDirs::from("parts", "weird", "weirdo")
        .context("finding the user cache directory")?
        .cache_dir()
        .to_path_buf())
}

/// Installs hold this shared; prune holds it exclusively.
pub struct Lock(#[allow(dead_code)] fs::File);
impl Lock {
    fn open(home: &Path) -> Result<fs::File> {
        Ok(fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(home.join(".lock"))?)
    }
    pub fn shared(home: &Path) -> Result<Self> {
        let file = Self::open(home)?;
        file.lock_shared()
            .context("locking the shared tool store")?;
        Ok(Self(file))
    }
    pub fn exclusive(home: &Path) -> Result<Self> {
        let file = Self::open(home)?;
        if file.try_lock().is_err() {
            eprintln!("Waiting for other weirdo processes to finish installing tools");
            file.lock()?;
        }
        Ok(Self(file))
    }
}

/// Returns the complete store entry for `key`, creating it with `fill` if
/// needed. `fill` must create the given (absent) directory. Publication is an
/// atomic rename, so a present receipt means a complete package.
pub fn entry(home: &Path, key: &str, fill: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
    let store = home.join("store");
    let path = store.join(key);
    if path.join(RECEIPT).is_file() {
        return Ok(path);
    }
    ensure!(
        !path.exists(),
        "incomplete store entry {}; remove it and run weirdo sync",
        path.display()
    );
    fs::create_dir_all(&store)?;
    let temp = tempfile::Builder::new()
        .prefix(".partial-")
        .tempdir_in(&store)?;
    let package = temp.path().join("package");
    fill(&package)?;
    ensure!(package.is_dir(), "package was not created");
    fs::write(package.join(RECEIPT), key)?;
    read_only(&package)?;
    match fs::rename(&package, &path) {
        Ok(()) => Ok(path),
        // A concurrent install published the same package first.
        Err(_) if path.join(RECEIPT).is_file() => Ok(path),
        Err(error) => Err(error.into()),
    }
}

fn read_only(path: &Path) -> Result<()> {
    #[cfg(not(unix))]
    let _ = path;
    #[cfg(unix)]
    for entry in fs::read_dir(path)? {
        use std::os::unix::fs::PermissionsExt;
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            read_only(&entry.path())?;
        } else if kind.is_file() {
            let mode = entry.metadata()?.permissions().mode();
            fs::set_permissions(entry.path(), fs::Permissions::from_mode(mode & !0o222))?;
        }
    }
    Ok(())
}

/// Publishes a hard-linked copy of a store entry at `destination` atomically.
pub fn link(entry: &Path, destination: &Path) -> Result<()> {
    let parent = destination.parent().context("package parent")?;
    fs::create_dir_all(parent)?;
    let temp = tempfile::tempdir_in(parent)?;
    let staged = temp.path().join("package");
    merge(entry, &staged, false)?;
    fs::rename(staged, destination)?;
    Ok(())
}

/// Hard-links `from` into `to`, creating directories as needed. Later files
/// replace earlier ones, as sequential rust-installer runs would; with
/// `installer`, its component list and log are concatenated instead.
///
/// rustc finds its libraries from its own path. For a file with several links,
/// macOS may report the path of the store entry, which has no `std`. So the
/// files of `installer` packages are copied there.
pub fn merge(from: &Path, to: &Path, installer: bool) -> Result<()> {
    fn walk(from: &Path, to: &Path, top: bool, installer: bool) -> Result<()> {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let name = entry.file_name();
            if installer && top && name == RECEIPT {
                continue;
            }
            let (source, target) = (entry.path(), to.join(&name));
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&source, &target, false, installer)?;
            } else if kind.is_symlink() {
                if target.symlink_metadata().is_ok() {
                    fs::remove_file(&target)?;
                }
                #[cfg(unix)]
                std::os::unix::fs::symlink(fs::read_link(&source)?, &target)?;
            } else if installer
                && (name == "components" || name == "install.log")
                && from.ends_with("lib/rustlib")
            {
                // Concatenate into a private copy; never append through a link.
                let mut bytes = fs::read(&target).unwrap_or_default();
                bytes.extend(fs::read(&source)?);
                let _ = fs::remove_file(&target);
                fs::write(&target, bytes)?;
            } else {
                if target.symlink_metadata().is_ok() {
                    fs::remove_file(&target)?;
                }
                let copy = installer && cfg!(target_os = "macos");
                if copy || fs::hard_link(&source, &target).is_err() {
                    // Another filesystem: copy (a clone where supported).
                    fs::copy(&source, &target)?;
                }
            }
        }
        Ok(())
    }
    walk(from, to, true, installer)
}

/// Copies a file without sharing it with the store and leaves it writable.
/// `fs::copy` clones on APFS and reflink-capable Linux filesystems.
pub fn copy_writable(from: &Path, to: &Path) -> Result<()> {
    if to.symlink_metadata().is_ok() {
        fs::remove_file(to)?;
    }
    fs::copy(from, to)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(to)?.permissions().mode();
        fs::set_permissions(to, fs::Permissions::from_mode(mode | 0o200))?;
    }
    Ok(())
}

/// Replaces a file in a release view without writing through a store link.
pub fn replace(path: &Path, contents: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("file parent")?)?;
    temp.write_all(contents)?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Records that a release view links `key`, so prune keeps it.
pub fn uses(view: &Path, key: &str) -> Result<()> {
    let path = view.join(USES);
    let text = fs::read_to_string(&path).unwrap_or_default();
    if !text.lines().any(|line| line == key) {
        replace(&path, format!("{text}{key}\n").as_bytes())?;
    }
    Ok(())
}

fn hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Remembers which projects use which releases so prune can keep them.
pub fn register(home: &Path, project: &Path, release: &str) -> Result<()> {
    let projects = home.join("projects");
    fs::create_dir_all(&projects)?;
    let path = projects.join(hash(&project.to_string_lossy()));
    let text = fs::read_to_string(&path).unwrap_or_default();
    let project = project.to_string_lossy();
    let mut lines: Vec<&str> = text.lines().collect();
    if lines.first() != Some(&project.as_ref()) {
        lines = vec![&project];
    }
    if lines[1..].contains(&release) {
        return Ok(());
    }
    lines.push(release);
    replace(&path, format!("{}\n", lines.join("\n")).as_bytes())
}

#[derive(Default)]
struct Freed {
    bytes: u64,
    items: usize,
}
impl Freed {
    /// Removes a tree, counting files whose last link it removes.
    fn remove(&mut self, path: &Path) -> Result<()> {
        fn size(path: &Path) -> u64 {
            let Ok(entries) = fs::read_dir(path) else {
                return 0;
            };
            entries
                .filter_map(|e| e.ok())
                .map(|e| match e.file_type() {
                    Ok(kind) if kind.is_dir() => size(&e.path()),
                    Ok(kind) if kind.is_file() => e.metadata().map_or(0, |m| {
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::MetadataExt;
                            if m.nlink() > 1 {
                                return 0;
                            }
                        }
                        m.len()
                    }),
                    _ => 0,
                })
                .sum()
        }
        let metadata = path.symlink_metadata()?;
        if metadata.is_dir() {
            self.bytes += size(path);
            fs::remove_dir_all(path)?;
        } else {
            self.bytes += metadata.len();
            fs::remove_file(path)?;
        }
        self.items += 1;
        Ok(())
    }
}

fn names(path: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(path) else {
        return vec![];
    };
    let mut names: Vec<_> = entries
        .filter_map(|e| e.ok())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    names.sort();
    names
}

/// Removes releases, store entries, helper builds and caches that no
/// registered project still uses.
pub fn prune() -> Result<()> {
    let home = home()?;
    let _lock = Lock::exclusive(&home)?;
    let mut freed = Freed::default();
    let mut releases = BTreeSet::new();
    for (_, record) in names(&home.join("projects")) {
        let text = fs::read_to_string(&record).unwrap_or_default();
        let mut lines = text.lines();
        let Some(project) = lines.next().map(PathBuf::from) else {
            freed.remove(&record)?;
            continue;
        };
        let Ok(config) = fs::read_to_string(project.join("weird.toml")) else {
            freed.remove(&record)?;
            continue;
        };
        match weird_board_config::ProjectFile::parse(&config) {
            Ok(file) => {
                releases.insert(file.toolchain.version.clone());
                if lines.any(|line| line != file.toolchain.version) {
                    let pinned = format!("{}\n{}\n", project.display(), file.toolchain.version);
                    replace(&record, pinned.as_bytes())?;
                }
            }
            // Keep everything for a project that is temporarily unparsable.
            Err(_) => releases.extend(lines.map(str::to_owned)),
        }
    }
    let mut keys = BTreeSet::new();
    for (release, path) in names(&home.join("toolchains")) {
        if !releases.contains(&release) {
            eprintln!("Removing unused toolchain {release}");
            freed.remove(&path)?;
            continue;
        }
        for (_, view) in names(&path) {
            let uses = fs::read_to_string(view.join(USES)).unwrap_or_default();
            keys.extend(uses.lines().map(str::to_owned));
        }
    }
    for (key, path) in names(&home.join("store")) {
        if !keys.contains(&key) {
            freed.remove(&path)?;
        }
    }
    // Archives are only read to create store entries; every kept key exists.
    for (_, path) in names(&downloads(&home)) {
        freed.remove(&path)?;
    }
    // Other Weirdo versions re-extract their embedded SDK on demand.
    let current = crate::sdk::fingerprint();
    for (name, path) in names(&cache()?.join("sdk")) {
        if name != current {
            freed.remove(&path)?;
        }
    }
    println!(
        "Removed {} items, freeing {:.1} MiB. Shared tools: {}",
        freed.items,
        freed.bytes as f64 / (1024.0 * 1024.0),
        home.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn store_entries_are_shared_read_only_links() {
        let home = tempfile::tempdir().unwrap();
        let mut calls = 0;
        let mut fill = |p: &Path| {
            calls += 1;
            fs::create_dir_all(p.join("bin"))?;
            fs::write(p.join("bin/tool"), "tool")?;
            Ok(())
        };
        let a = entry(home.path(), "k", &mut fill).unwrap();
        let b = entry(home.path(), "k", &mut fill).unwrap();
        assert_eq!((a.clone(), calls), (b, 1));
        assert!(fs::write(a.join("bin/tool"), "changed").is_err());
        let view = home.path().join("view/tool");
        link(&a, &view).unwrap();
        assert_eq!(fs::read_to_string(view.join(RECEIPT)).unwrap(), "k");
        // Replacing a view file never changes the shared package.
        replace(&view.join("bin/tool"), b"local").unwrap();
        assert_eq!(fs::read_to_string(a.join("bin/tool")).unwrap(), "tool");
        copy_writable(&a.join("bin/tool"), &view.join("copy")).unwrap();
        fs::write(view.join("copy"), "edit").unwrap();
    }
    #[test]
    fn installer_components_merge_like_sequential_installs() {
        let home = tempfile::tempdir().unwrap();
        let component = |name: &str| {
            entry(home.path(), name, |p| {
                fs::create_dir_all(p.join("lib/rustlib"))?;
                fs::write(p.join("lib/rustlib/components"), format!("{name}\n"))?;
                fs::write(p.join(format!("lib/rustlib/manifest-{name}")), "")?;
                fs::write(p.join("lib/rustlib/rust-installer-version"), "3")?;
                Ok(())
            })
            .unwrap()
        };
        let prefix = home.path().join("rust");
        merge(&component("rustc"), &prefix, true).unwrap();
        merge(&component("cargo"), &prefix, true).unwrap();
        assert_eq!(
            fs::read_to_string(prefix.join("lib/rustlib/components")).unwrap(),
            "rustc\ncargo\n"
        );
        assert!(prefix.join("lib/rustlib/manifest-cargo").is_file());
        assert!(!prefix.join(RECEIPT).exists());
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::MetadataExt;
            let manifest = prefix.join("lib/rustlib/manifest-rustc");
            assert_eq!(fs::metadata(manifest).unwrap().nlink(), 1);
        }
        assert_eq!(
            fs::read_to_string(home.path().join("store/rustc/lib/rustlib/components")).unwrap(),
            "rustc\n"
        );
    }
    #[test]
    fn registry_records_each_release_once() {
        let home = tempfile::tempdir().unwrap();
        let project = Path::new("/p");
        for release in ["a", "a", "b"] {
            register(home.path(), project, release).unwrap();
        }
        let (_, record) = names(&home.path().join("projects")).remove(0);
        assert_eq!(fs::read_to_string(record).unwrap(), "/p\na\nb\n");
    }
}
