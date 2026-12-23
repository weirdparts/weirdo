//! Arduino CLI resolves dependency constraints and installs upstream archives.
use super::{
    foreign::{File, Graph, Package},
    store::{self, Store},
};
use crate::toolchain::Tools;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use weird_board_config::{Environment, Framework, Library};

use weirdo_core::arduino::{Entry, Requirement};
#[derive(Deserialize, Serialize)]
struct Index {
    libraries: Vec<Entry>,
}
#[derive(Deserialize)]
struct Resolution {
    dependencies: Vec<Resolved>,
}
#[derive(Deserialize)]
struct Resolved {
    name: String,
    version_required: String,
}

fn tools(root: &Path, config: &Environment, offline: bool) -> Result<Tools> {
    ensure!(
        matches!(
            config.toolchain.version.as_str(),
            "2026.10.31" | "2026.11.02"
        ),
        "Arduino libraries require [toolchain] version = \"2026.10.31\""
    );
    Tools::ensure(root, &config.toolchain, Framework::Arduino, offline)
}
fn native(command: &mut std::process::Command) -> Result<Vec<u8>> {
    let output = command.output().context("starting Arduino CLI")?;
    ensure!(
        output.status.success(),
        "Arduino CLI failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}
fn local(path: &Path) -> Result<Entry> {
    let text = fs::read_to_string(path.join("library.properties"))
        .context("local Arduino library needs library.properties")?;
    weirdo_core::arduino::local(&text)
}

pub(super) fn resolve(
    root: &Path,
    config: &Environment,
    cache: &Store,
    old: Option<&Graph>,
    upgrade: &[String],
    all: bool,
    graph: &mut Graph,
) -> Result<()> {
    let tools = tools(root, config, cache.offline)?;
    let work = tempfile::tempdir()?;
    let index_bytes = cache
        .get(
            "https://downloads.arduino.cc/libraries/library_index.json",
            None,
        )?
        .1;
    let mut index: Index = serde_json::from_slice(&index_bytes)?;
    let mut local_entries = BTreeMap::new();
    let mut remote_archives = BTreeMap::new();
    for (name, source) in &config.libraries {
        ensure!(
            !name.contains('@'),
            "Arduino library names cannot contain @"
        );
        if let Some(path) = &source.path {
            let entry = local(&root.join(path))?;
            ensure!(
                entry.name == *name,
                "library key {name:?} must match library.properties name {:?}",
                entry.name
            );
            local_entries.insert(name.clone(), entry);
        } else if let Some(url) = &source.url {
            let pinned = old
                .and_then(|g| g.packages.get(name))
                .filter(|p| p.source == *source && !all && !upgrade.contains(name))
                .and_then(|p| p.archive.as_ref());
            let url = if let Some(pin) = pinned {
                pin.url.clone()
            } else if url.starts_with("github:") {
                let raw = super::micropython::rewrite(url, source.version.as_deref(), cache)?;
                let parts: Vec<_> = raw
                    .trim_start_matches("https://raw.githubusercontent.com/")
                    .trim_end_matches('/')
                    .split('/')
                    .collect();
                ensure!(
                    parts.len() == 3,
                    "Arduino github: source must name a repository, without a subdirectory"
                );
                format!(
                    "https://github.com/{}/{}/archive/{}.zip",
                    parts[0], parts[1], parts[2]
                )
            } else {
                ensure!(
                    source.version.is_none(),
                    "zip URLs use content hashes, not version selectors"
                );
                url.clone()
            };
            let (sha, bytes) = cache.get(&url, pinned.map(|p| p.sha256.as_str()))?;
            let zip = work
                .path()
                .join(format!("{}.zip", store::hash(name.as_bytes())));
            fs::write(&zip, bytes)?;
            let workspace = work
                .path()
                .join(format!("inspect-{}", store::hash(name.as_bytes())));
            native(
                tools
                    .arduino(&workspace)?
                    .args(["lib", "install", "--zip-path", "--no-deps"])
                    .arg(&zip),
            )?;
            let dirs = fs::read_dir(workspace.join("user/libraries"))?
                .collect::<std::io::Result<Vec<_>>>()?;
            ensure!(
                dirs.len() == 1,
                "archive must install exactly one Arduino library"
            );
            let entry = local(&dirs[0].path())?;
            ensure!(
                entry.name == *name,
                "library key must match archive name {:?}",
                entry.name
            );
            remote_archives.insert(name.clone(), File { url, sha256: sha });
            local_entries.insert(name.clone(), entry);
        }
    }
    index
        .libraries
        .retain(|e| !local_entries.contains_key(&e.name));
    index.libraries.extend(local_entries.values().cloned());
    let mut selections: BTreeMap<String, Option<String>> = BTreeMap::new();
    if !all && let Some(old) = old {
        let mut reachable = BTreeSet::new();
        let mut pending: Vec<_> = config.libraries.keys().cloned().collect();
        while let Some(name) = pending.pop() {
            if reachable.insert(name.clone())
                && let Some(package) = old.packages.get(&name)
            {
                pending.extend(package.dependencies.keys().cloned());
            }
        }
        for (name, p) in &old.packages {
            if reachable.contains(name)
                && !upgrade.contains(name)
                && config.libraries.get(name).is_none_or(|s| s == &p.source)
            {
                selections.insert(name.clone(), p.version.clone());
            }
        }
    }
    for name in upgrade {
        ensure!(
            config.libraries.contains_key(name)
                || old.is_some_and(|g| g.packages.contains_key(name)),
            "unknown library {name}"
        );
    }
    for (name, source) in &config.libraries {
        if let Some(entry) = local_entries.get(name) {
            selections.insert(name.clone(), Some(entry.version.clone()));
        } else if !selections.contains_key(name) || source.version.is_some() {
            selections.insert(name.clone(), source.version.clone());
        }
    }
    // `lib deps` resolves one root. Give the native solver a derived root with
    // all requested constraints so it solves one graph, not independent trees.
    const ROOT: &str = "__weirdo_project_graph__";
    ensure!(
        !config.libraries.contains_key(ROOT),
        "reserved library name {ROOT}"
    );
    index.libraries.retain(|entry| entry.name != ROOT);
    index.libraries.push(Entry {
        name: ROOT.into(),
        version: "0.0.0".into(),
        url: "https://example.invalid/graph.zip".into(),
        checksum: format!("SHA-256:{}", "0".repeat(64)),
        dependencies: selections
            .iter()
            .map(|(name, version)| Requirement {
                name: name.clone(),
                version: version.as_ref().map(|v| format!("={v}")),
            })
            .collect(),
        other: BTreeMap::new(),
    });
    let resolve = work.path().join("resolve");
    let mut command = tools.arduino(&resolve)?;
    store::write(
        &tools.arduino_data(&resolve).join("library_index.json"),
        &serde_json::to_vec(&index)?,
    )?;
    command.args(["--json", "lib", "deps", ROOT]);
    let result: Resolution = serde_json::from_slice(&native(&mut command)?)?;
    let selected: BTreeMap<_, _> = result
        .dependencies
        .into_iter()
        .map(|r| (r.name, r.version_required))
        .collect();
    for (name, version) in &selections {
        if let Some(version) = version {
            ensure!(
                selected.get(name) == Some(version),
                "Arduino resolver changed pinned {name}@{version}; use an explicit upgrade or compatible declarations"
            );
        }
    }
    let entries: BTreeMap<_, _> = index
        .libraries
        .into_iter()
        .filter(|e| selected.get(&e.name) == Some(&e.version))
        .map(|e| (e.name.clone(), e))
        .collect();
    struct LockedSources<'a> {
        declarations: &'a BTreeMap<String, Library>,
        archives: &'a BTreeMap<String, File>,
    }
    fn visit(
        name: &str,
        entries: &BTreeMap<String, Entry>,
        graph: &mut Graph,
        stack: &mut BTreeSet<String>,
        sources: &LockedSources<'_>,
        root: &Path,
        cache: &Store,
    ) -> Result<()> {
        ensure!(!stack.contains(name), "Arduino dependency cycle at {name}");
        if graph.packages.contains_key(name) {
            return Ok(());
        }
        ensure!(
            stack.len() < 64 && graph.packages.len() < 1024,
            "Arduino dependency graph exceeds limits"
        );
        stack.insert(name.into());
        let entry = entries
            .get(name)
            .with_context(|| format!("Arduino resolver omitted {name}"))?;
        let source = sources.declarations.get(name).cloned().unwrap_or(Library {
            version: Some(entry.version.clone()),
            url: None,
            path: None,
        });
        let mut deps = BTreeMap::new();
        for dep in &entry.dependencies {
            visit(&dep.name, entries, graph, stack, sources, root, cache)?;
            deps.insert(dep.name.clone(), graph.packages[&dep.name].source.clone());
        }
        let archive = if source.path.is_some() {
            None
        } else if let Some(file) = sources.archives.get(name) {
            Some(file.clone())
        } else {
            let sha = entry
                .checksum
                .strip_prefix("SHA-256:")
                .context("Arduino library checksum must be SHA-256")?;
            let url = entry.url.replace("http://", "https://");
            cache.get(&url, Some(sha))?;
            Some(File {
                url,
                sha256: sha.into(),
            })
        };
        let metadata = if let Some(path) = &source.path {
            fs::read(root.join(path).join("library.properties"))?
        } else {
            serde_json::to_vec(entry)?
        };
        graph.packages.insert(
            name.into(),
            Package {
                source,
                version: Some(entry.version.clone()),
                metadata_sha256: Some(store::hash(&metadata)),
                archive,
                dependencies: deps,
                files: BTreeMap::new(),
            },
        );
        stack.remove(name);
        Ok(())
    }
    for name in config.libraries.keys() {
        visit(
            name,
            &entries,
            graph,
            &mut BTreeSet::new(),
            &LockedSources {
                declarations: &config.libraries,
                archives: &remote_archives,
            },
            root,
            cache,
        )?;
    }
    Ok(())
}

pub(super) fn materialize(
    root: &Path,
    config: &Environment,
    graph: &Graph,
    cache: &Store,
    destination: &Path,
) -> Result<()> {
    if graph.packages.is_empty() {
        return Ok(());
    }
    let tools = tools(root, config, cache.offline)?;
    let work = tempfile::tempdir()?;
    let workspace = work.path().join("install");
    for (name, p) in &graph.packages {
        if let Some(path) = &p.source.path {
            crate::foreign::copy_sources(
                &root.join(path),
                &workspace
                    .join("user/libraries")
                    .join(store::hash(name.as_bytes())),
                &mut Vec::new(),
            )?;
        } else {
            let a = p.archive.as_ref().context("Arduino lock lacks archive")?;
            let bytes = cache.get(&a.url, Some(&a.sha256))?.1;
            let zip = work.path().join(format!("{}.zip", a.sha256));
            fs::write(&zip, bytes)?;
            native(
                tools
                    .arduino(&workspace)?
                    .args(["lib", "install", "--zip-path", "--no-deps"])
                    .arg(zip),
            )?;
        }
    }
    let mut installed = BTreeSet::new();
    for directory in fs::read_dir(workspace.join("user/libraries"))? {
        let directory = directory?;
        ensure!(
            directory.file_type()?.is_dir(),
            "unexpected entry in prepared Arduino libraries"
        );
        let entry = local(&directory.path())?;
        let expected = graph
            .packages
            .get(&entry.name)
            .context("archive installed an undeclared Arduino library")?;
        ensure!(
            expected.version.as_deref() == Some(entry.version.as_str())
                && installed.insert(entry.name),
            "installed Arduino library version/name disagrees with weird.lock"
        );
    }
    ensure!(
        installed.len() == graph.packages.len(),
        "Arduino library installation is incomplete"
    );
    crate::foreign::copy_sources(
        &workspace.join("user/libraries"),
        destination,
        &mut Vec::new(),
    )?;
    Ok(())
}
