//! Recoverable file replacement. Journal and backups survive a lost connection.
//! This is not a filesystem-wide atomic commit: power loss requires recovery
//! before running Python against the package set again.
use super::fs::{Filesystem, MAX_FILE};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const MANIFEST: &str = "/.weirdo-packages.json";
const DIR: &str = "/.weirdo-deploy";
const OWNER: &[u8] = b"weirdo deployment transaction v1\n";
const JOURNAL: &str = "/.weirdo-deploy/journal";
const COMMITTED: &str = "/.weirdo-deploy/committed";
pub const BOOTSTRAP: &[u8] = b"# Managed by weirdo deploy for firmware without /lib on sys.path.\nimport sys\nif '/lib' not in sys.path:\n    sys.path.insert(1, '/lib')\n";

#[derive(Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub environment: String,
    pub packages: BTreeMap<String, serde_json::Value>,
    pub files: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    before: Option<String>,
    after: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    schema: u32,
    entries: Vec<Entry>,
}
pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn digest(bytes: &Option<Vec<u8>>) -> Option<String> {
    bytes.as_deref().map(hash)
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn package_path(path: &str) -> Result<()> {
    ensure!(
        path.len() <= 240 && (path.ends_with(".py") || path.ends_with(".mpy")),
        "invalid module path {path:?}"
    );
    ensure!(
        path.split('/').all(|p| !p.is_empty()
            && p != "."
            && p != ".."
            && !p.starts_with('.')
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_- .".contains(&b))
            && !p.ends_with(' ')),
        "unsafe module path {path:?}"
    );
    Ok(())
}
fn managed_path(path: &str) -> Result<()> {
    if path == "/boot.py" {
        return Ok(());
    }
    package_path(
        path.strip_prefix("/lib/")
            .context("manifest path is outside /lib")?,
    )
}
fn journal_path(path: &str) -> Result<()> {
    if path == MANIFEST {
        return Ok(());
    }
    managed_path(path)
}
fn parents(fs: &mut impl Filesystem, path: &str) -> Result<()> {
    for (i, _) in path.match_indices('/').skip(1) {
        fs.mkdir(&path[..i])?;
    }
    Ok(())
}
fn slot(prefix: &str, i: usize) -> String {
    format!("{DIR}/{prefix}{i}")
}
fn cleanup(fs: &mut impl Filesystem) -> Result<()> {
    let names = fs.list(DIR)?;
    // Never recursively delete unknown device contents, even inside our reserved directory.
    for name in &names {
        ensure!(
            matches!(
                name.as_str(),
                "owner" | "journal" | "journal.tmp" | "committed" | "restore"
            ) || name
                .strip_prefix(['n', 'b'])
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())),
            "unexpected transaction file {name:?}; inspect it manually"
        );
    }
    for name in names
        .iter()
        .filter(|n| !matches!(n.as_str(), "owner" | "journal" | "committed"))
    {
        fs.remove(&format!("{DIR}/{name}"))?;
    }
    fs.remove(JOURNAL)?;
    fs.remove(COMMITTED)?;
    fs.remove(&format!("{DIR}/owner"))?;
    fs.rmdir(DIR)
}
pub fn recover(fs: &mut impl Filesystem) -> Result<bool> {
    let owner = fs.read(&format!("{DIR}/owner"))?;
    if owner.is_none() {
        // The directory may be absent or left empty by a power loss during cleanup.
        // mkdir validates an existing path without claiming its contents.
        fs.mkdir(DIR)?;
        ensure!(
            fs.list(DIR)?.is_empty(),
            "unrecognized {DIR}; refusing to overwrite it"
        );
        fs.rmdir(DIR)?;
        return Ok(false);
    }
    ensure!(
        owner.as_deref() == Some(OWNER),
        "unrecognized deployment transaction owner"
    );
    if fs.read(COMMITTED)?.as_deref() == Some(b"1") {
        cleanup(fs)?;
        return Ok(true);
    }
    if let Some(bytes) = fs.read(JOURNAL)? {
        let journal: Journal =
            serde_json::from_slice(&bytes).context("reading interrupted deployment journal")?;
        ensure!(
            journal.schema == 1 && journal.entries.len() <= 4098,
            "unsupported deployment journal"
        );
        let mut paths = BTreeSet::new();
        // Validate every backup before restoring anything. A modified or corrupt
        // journal must not cause partial deletion or writes outside managed paths.
        for (i, e) in journal.entries.iter().enumerate() {
            journal_path(&e.path)?;
            ensure!(
                paths.insert(&e.path) && e.before.iter().chain(&e.after).all(|s| valid_hash(s)),
                "invalid journal entry"
            );
            let current = digest(&fs.read(&e.path)?);
            ensure!(
                current == e.before || current == e.after || current.is_none(),
                "file changed after interrupted deployment: {}",
                e.path
            );
            if let Some(h) = &e.before {
                ensure!(
                    digest(&fs.read(&slot("b", i))?).as_ref() == Some(h),
                    "missing or damaged recovery backup: {}",
                    e.path
                );
            }
        }
        for (i, e) in journal.entries.iter().enumerate() {
            if e.before.is_some() {
                let bytes = fs.read(&slot("b", i))?.unwrap();
                fs.write(&format!("{DIR}/restore"), &bytes)?;
                parents(fs, &e.path)?;
                fs.rename(&format!("{DIR}/restore"), &e.path)?;
            } else {
                fs.remove(&e.path)?;
            }
        }
        // Make cleanup restartable after rollback too. Backups are no longer
        // required once this marker is durably closed.
        fs.write(COMMITTED, b"1")?;
    }
    cleanup(fs)?;
    Ok(true)
}
pub fn load_manifest(fs: &mut impl Filesystem) -> Result<(Manifest, Option<Vec<u8>>)> {
    let bytes = fs.read(MANIFEST)?;
    let manifest = match &bytes {
        Some(b) => serde_json::from_slice(b).context("invalid device package manifest")?,
        None => Manifest {
            schema: 1,
            ..Default::default()
        },
    };
    ensure!(
        manifest.schema == 1 && manifest.files.len() <= 4097,
        "unsupported device manifest"
    );
    let mut paths = BTreeSet::new();
    for (path, h) in &manifest.files {
        managed_path(path)?;
        ensure!(
            valid_hash(h) && paths.insert(path.to_lowercase()),
            "invalid device manifest entry"
        );
    }
    Ok((manifest, bytes))
}
pub fn apply(
    fs: &mut impl Filesystem,
    mut desired: BTreeMap<String, Vec<u8>>,
    mut next: Manifest,
    bootstrap: bool,
) -> Result<usize> {
    let (old, old_manifest) = load_manifest(fs)?;
    if bootstrap || old.files.contains_key("/boot.py") {
        desired.insert("/boot.py".into(), BOOTSTRAP.to_vec());
    }
    ensure!(desired.len() <= 4097, "too many deployment files");
    let mut names = BTreeSet::new();
    let mut imports = BTreeSet::new();
    let mut checked_roots = BTreeSet::new();
    for (path, bytes) in &desired {
        managed_path(path)?;
        ensure!(
            bytes.len() <= MAX_FILE && names.insert(path.to_lowercase()),
            "file size/path collision: {path}"
        );
        if let Some(stem) = path
            .strip_suffix(".py")
            .or_else(|| path.strip_suffix(".mpy"))
        {
            let module = stem.strip_suffix("/__init__").unwrap_or(stem);
            ensure!(
                imports.insert(module.to_lowercase()),
                "multiple files declare module {module}"
            );
            if let Some(relative) = path.strip_prefix("/lib/") {
                let top = relative.split('/').next().unwrap();
                let top = top
                    .strip_suffix(".py")
                    .or_else(|| top.strip_suffix(".mpy"))
                    .unwrap_or(top);
                if checked_roots.insert(top.to_owned()) {
                    for suffix in [".py", ".mpy", "/__init__.py", "/__init__.mpy"] {
                        let root_module = format!("/{top}{suffix}");
                        ensure!(
                            fs.read(&root_module)?.is_none(),
                            "application module shadows /lib: {root_module}"
                        );
                    }
                }
            }
            let other = if path.ends_with(".py") {
                format!("{stem}.mpy")
            } else {
                format!("{stem}.py")
            };
            ensure!(
                !desired.contains_key(&other),
                "both source and bytecode declare module {stem}"
            );
            ensure!(
                old.files.contains_key(&other) || fs.read(&other)?.is_none(),
                "unmanaged module would shadow deployment: {other}"
            );
        }
    }
    next.files = desired.iter().map(|(p, b)| (p.clone(), hash(b))).collect();
    next.schema = 1;
    let mut changes = Vec::new();
    let paths: BTreeSet<_> = old.files.keys().chain(desired.keys()).cloned().collect();
    for path in paths {
        let before = fs.read(&path)?;
        let current = digest(&before);
        ensure!(
            current.is_none() || current.as_ref() == old.files.get(&path),
            "refusing to change unmanaged or modified file {path}; move it aside or restore its deployed contents first"
        );
        let after = desired.remove(&path);
        if before != after {
            changes.push((path, before, after));
        }
    }
    let next_bytes = serde_json::to_vec(&next)?;
    if old_manifest.as_ref() != Some(&next_bytes) {
        changes.push((MANIFEST.into(), old_manifest, Some(next_bytes)));
    }
    if changes.is_empty() {
        return Ok(0);
    }
    fs.mkdir(DIR)?;
    ensure!(
        fs.list(DIR)?.is_empty(),
        "unfinished deployment; run recovery first"
    );
    fs.write(&format!("{DIR}/owner"), OWNER)?;
    let mut journal = Journal {
        schema: 1,
        entries: vec![],
    };
    for (i, (path, before, after)) in changes.iter().enumerate() {
        if let Some(b) = before {
            fs.write(&slot("b", i), b)?;
        }
        if let Some(b) = after {
            fs.write(&slot("n", i), b)?;
        }
        journal.entries.push(Entry {
            path: path.clone(),
            before: digest(before),
            after: digest(after),
        });
    }
    fs.write(&format!("{JOURNAL}.tmp"), &serde_json::to_vec(&journal)?)?;
    fs.rename(&format!("{JOURNAL}.tmp"), JOURNAL)?;
    for (i, (path, _, after)) in changes.iter().enumerate() {
        parents(fs, path)?;
        if after.is_some() {
            fs.rename(&slot("n", i), path)?;
        } else {
            fs.remove(path)?;
        }
        ensure!(fs.read(path)? == *after, "verification failed for {path}");
    }
    fs.write(COMMITTED, b"1")?;
    cleanup(fs)?;
    Ok(changes
        .iter()
        .filter(|(path, _, _)| path != MANIFEST)
        .count())
}
