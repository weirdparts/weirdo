//! Browser libraries are vendored Arduino sources. Keep the ordinary desktop
//! path declaration and lockfile so the exported project builds off-site.
use super::{Request, print};
use crate::{
    arduino,
    libraries::{Command, Section},
    lock::{self, Graph, LockFile, Package},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use weird_board_config::{Environment, Library, ProjectFile};

fn library_path(path: &str) -> Result<()> {
    let name = path
        .strip_prefix("libraries/")
        .context("Use a folder under libraries/")?;
    ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "Use libraries/<folder> inside the project."
    );
    Ok(())
}

fn graph(req: &Request, env: &Environment) -> Result<Graph> {
    let metadata = |path: &Path| {
        req.files
            .get(path.to_str().context("Invalid metadata path")?)
            .with_context(|| format!("Missing {}", path.display()))
    };
    let mut g = Graph {
        framework: env.framework,
        toolchain: env.toolchain.version.clone(),
        declarations: lock::declarations(env, |p| Ok(metadata(p)?.as_bytes().to_vec()))?,
        roots: env.libraries.keys().cloned().collect(),
        packages: BTreeMap::new(),
    };
    for (name, source) in &env.libraries {
        let path = source
            .path
            .as_ref()
            .context("Browser projects use vendored Arduino libraries.")?;
        library_path(path.to_str().context("Invalid path")?)?;
        let text = metadata(&path.join("library.properties"))?;
        let entry = arduino::local(text)?;
        ensure!(&entry.name == name, "Expected {name}, found {}", entry.name);
        let mut dependencies = BTreeMap::new();
        for dep in entry.dependencies {
            let key = dep.name;
            let src = env
                .libraries
                .get(&key)
                .with_context(|| format!("{name} depends on {key}. Add {key} first."))?;
            if let Some(version) = dep.version {
                let actual = arduino::local(metadata(
                    &src.path
                        .as_ref()
                        .context("Expected vendored library")?
                        .join("library.properties"),
                )?)?
                .version;
                ensure!(
                    actual == version.trim_start_matches('=').trim(),
                    "{name} requests {key} ({version}). Use the desktop resolver for complex version ranges."
                )
            }
            dependencies.insert(key, src.clone());
        }
        g.packages.insert(
            name.clone(),
            Package {
                source: source.clone(),
                version: Some(entry.version),
                metadata_sha256: Some(lock::hash(text.as_bytes())),
                archive: None,
                dependencies,
                files: BTreeMap::new(),
            },
        );
    }
    lock::validate_graph(&g, env)?;
    Ok(g)
}

fn check_section(section: &Section) -> Result<()> {
    ensure!(
        !section.dev && !section.build && section.target.is_none(),
        "Cargo sections require a Rust project."
    );
    Ok(())
}
pub(super) fn plan(req: &Request, command: Option<&Command>) -> Result<Value> {
    let manifest = req.files.get("weird.toml").context("Missing weird.toml")?;
    let (name, mut env) = ProjectFile::parse(manifest)?.select(None)?;
    let original = env.libraries.clone();
    if env.framework == weird_board_config::Framework::Micropython {
        ensure!(
            req.target == "diretta"
                && env.libraries.is_empty()
                && !req.files.contains_key("weird.lock"),
            "Use flat Python modules under src/ without a package lock."
        );
        return match command {
            None => Ok(json!({"action":"inputs","roots":[]})),
            Some(Command::Sync(_)) => Ok(json!({"action":"sync"})),
            _ => anyhow::bail!(
                "Put local MicroPython modules under src/. Package resolution requires the desktop CLI."
            ),
        };
    }
    let mut locked = command.is_none();
    if let Some(op) = command {
        if let Command::Sync(network) = op {
            locked = network.locked
        } else {
            let sel = op.selection();
            ensure!(
                sel.package.is_none(),
                "--package requires a Cargo workspace."
            );
            locked = sel.network.locked;
        }
        match op {
            Command::Add(o) => {
                check_section(&o.section)?;
                ensure!(
                    !locked
                        && o.git.is_none()
                        && o.registry.is_none()
                        && o.rename.is_none()
                        && o.features.is_empty()
                        && !o.no_default_features
                        && !o.default_features
                        && !o.optional
                        && !o.no_optional,
                    "Use a library name with --path or a registry version, without Cargo flags or --locked."
                );
                ensure!(
                    !o.dependencies.is_empty()
                        && ((o.url.is_none() && o.path.is_none()) || o.dependencies.len() == 1),
                    "Specify one library name with --path or --url."
                );
                // All downloaded dependencies become ordinary path roots so
                // desktop Weirdo can reopen the entire graph offline. Resolve
                // explicit pins before following metadata from the archives.
                let mut queue = std::collections::VecDeque::new();
                for spec in &o.dependencies {
                    let (key, version) = spec
                        .rsplit_once('@')
                        .map_or((spec.as_str(), None), |(n, v)| (n, Some(v.to_owned())));
                    queue.push_back((key.to_owned(), version, true));
                }
                let mut visited = std::collections::BTreeSet::new();
                while let Some((key, version, explicit)) = queue.pop_front() {
                    ensure!(
                        !key.is_empty()
                            && !key.starts_with('-')
                            && !key.chars().any(char::is_control)
                            && version.as_ref().is_none_or(|v| !v.is_empty()),
                        "Invalid library specifier {key}"
                    );
                    if !visited.insert(key.clone()) {
                        ensure!(!explicit, "Duplicate library {key}");
                        continue;
                    }
                    let url = o.url.as_ref().filter(|_| explicit);
                    ensure!(
                        url.is_none() || version.is_none(),
                        "ZIP URLs do not take a version."
                    );
                    let path = if let Some(path) = o.path.as_ref().filter(|_| explicit) {
                        ensure!(version.is_none(), "Local libraries do not take a version.");
                        req.path(path)?
                    } else if !explicit && env.libraries.contains_key(&key) {
                        // Existing roots are checked against every incoming
                        // constraint when graph() validates the complete set.
                        continue;
                    } else {
                        format!("libraries/{}", key.replace(' ', "_"))
                    };
                    library_path(&path)?;
                    let Some(text) = req.files.get(&format!("{path}/library.properties")) else {
                        ensure!(
                            o.path.is_none() && (explicit || o.url.is_none()),
                            "Missing {key}. Add the dependency first or provide {path}/library.properties."
                        );
                        return Ok(
                            json!({"action":"fetch","name":key,"version":version,"url":url,"folder":path,"offline":o.selection.network.offline}),
                        );
                    };
                    let entry = arduino::local(text)?;
                    ensure!(entry.name == key, "Expected {key}, found {}", entry.name);
                    ensure!(
                        version.is_none_or(|v| v == entry.version)
                            && (url.is_none() || req.imported.contains(&path)),
                        "Existing library differs. Choose a different source folder."
                    );
                    for dep in entry.dependencies {
                        let required = dep
                            .version
                            .map(|v| v.trim_start_matches('=').trim().to_owned());
                        ensure!(
                            required
                                .as_ref()
                                .is_none_or(|v| v.starts_with(|ch: char| ch.is_ascii_digit())),
                            "Use the desktop resolver for complex version ranges on {}.",
                            dep.name
                        );
                        queue.push_back((dep.name, required, false));
                    }
                    env.libraries.insert(
                        key,
                        Library {
                            path: Some(path.into()),
                            version: None,
                            url: None,
                        },
                    );
                }
            }
            Command::Remove(o) => {
                check_section(&o.section)?;
                ensure!(!locked, "Remove changes declarations. Omit --locked.");
                for key in &o.dependencies {
                    ensure!(
                        env.libraries.remove(key).is_some(),
                        "Library {key} is not declared."
                    )
                }
            }
            Command::Lock(o) => ensure!(
                o.precise.is_none() && o.dependencies.is_empty(),
                "Vendored libraries use their local version. Select another path with add."
            ),
            Command::Tree(_) => locked = true,
            Command::Sync(_) => (),
        }
    }
    let graph = graph(req, &env)?;
    let old = req.files.get("weird.lock");
    let needs_lock =
        !env.libraries.is_empty() || old.is_some() || matches!(command, Some(Command::Lock(_)));
    let mut lock = match old {
        Some(text) => toml::from_str::<LockFile>(text).context("Invalid weird.lock")?,
        None => LockFile {
            schema: 1,
            env: BTreeMap::new(),
        },
    };
    ensure!(lock.schema == 1, "Unsupported weird.lock schema.");
    if locked && needs_lock {
        old.context("Missing weird.lock. Run weirdo lock.")?;
        ensure!(
            lock.env.get(&name) == Some(&graph),
            "Stale weird.lock. Run weirdo lock."
        );
    }
    if command.is_none() {
        let roots: Vec<_> = env
            .libraries
            .values()
            .filter_map(|v| v.path.as_ref())
            .collect();
        return Ok(json!({"action":"inputs","roots":roots}));
    }
    if let Some(Command::Tree(o)) = command {
        ensure!(
            o.features.is_empty() && o.edges == "normal,build" && o.prefix == "indent",
            "These tree flags require Cargo."
        );
        let text = lock::tree(&graph, o)?;
        return Ok(print(if text.is_empty() {
            "No matching dependencies."
        } else {
            &text
        }));
    }
    let mut changes = BTreeMap::new();
    if matches!(command, Some(Command::Add(_) | Command::Remove(_))) {
        // Edit the chosen environment in place. Preserve comments, formatting,
        // board overrides and other environments, including inherited roots.
        let mut doc: toml_edit::DocumentMut = manifest.parse()?;
        let section = doc["env"][&name]
            .as_table_like_mut()
            .context("Expected an environment table")?;
        if !section.contains_key("libraries") {
            section.insert("libraries", toml_edit::Item::Table(toml_edit::Table::new()));
        }
        let table = section
            .get_mut("libraries")
            .and_then(|i| i.as_table_like_mut())
            .context("Expected a libraries table")?;
        for key in original
            .keys()
            .filter(|key| !env.libraries.contains_key(*key))
        {
            table.remove(key);
        }
        for (key, source) in &env.libraries {
            if original.get(key) == Some(source) {
                continue;
            }
            let mut item = toml_edit::InlineTable::new();
            item.insert(
                "path",
                source
                    .path
                    .as_ref()
                    .context("Missing path")?
                    .to_string_lossy()
                    .as_ref()
                    .into(),
            );
            table.insert(key, toml_edit::value(item));
        }
        let inherited = ProjectFile::parse(&doc.to_string())?
            .select(None)?
            .1
            .libraries;
        for key in inherited
            .keys()
            .filter(|key| !env.libraries.contains_key(*key))
        {
            let section = doc["env"][&name]
                .as_table_like_mut()
                .context("Expected an environment table")?;
            if !section.contains_key("remove") {
                section.insert("remove", toml_edit::value(toml_edit::Array::new()));
            }
            section
                .get_mut("remove")
                .and_then(|v| v.as_array_mut())
                .context("Expected remove array")?
                .push(format!("libraries.{}", toml::Value::String(key.clone())));
        }
        let text = doc.to_string();
        ensure!(
            ProjectFile::parse(&text)?.select(None)?.1.libraries == env.libraries,
            "Review inherited libraries before updating the project."
        );
        changes.insert("weird.toml", text);
    }
    if needs_lock && !locked {
        lock.env.insert(name, graph);
        let text = format!(
            "# Generated by weirdo. Commit this file.\n{}",
            toml::to_string_pretty(&lock)?
        );
        if old != Some(&text) {
            changes.insert("weird.lock", text);
        }
    }
    let sync = matches!(command, Some(Command::Sync(_)));
    Ok(
        json!({"action":"packages","changes":changes,"message":format!("{} Arduino libraries selected.",env.libraries.len()),"sync":sync}),
    )
}
