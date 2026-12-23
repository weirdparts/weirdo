//! Host-only adapters. Cargo owns manifest editing, resolution, and its cache.
use crate::toolchain::Tools;
use anyhow::{Context, Result, ensure};
use cargo_metadata::MetadataCommand;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command as Process,
};
use weird_board_config::Environment;
mod arduino;
pub mod foreign;
mod micropython;
mod store;

pub use weirdo_core::libraries::{Command, Network, Section, Selection};

fn apply_network(options: &Network, command: &mut Process, locked: bool) {
    if options.locked || locked {
        command.arg("--locked");
    }
    if options.offline {
        command.arg("--offline");
    }
}
fn apply_section(options: &Section, command: &mut Process) {
    if options.dev {
        command.arg("--dev");
    }
    if options.build {
        command.arg("--build");
    }
    if let Some(target) = &options.target {
        command.arg("--target").arg(target);
    }
}

struct Application {
    root: PathBuf,
    manifest: PathBuf,
    workspace_manifest: PathBuf,
    package: String,
    config: Environment,
    tools: Tools,
}
impl Application {
    fn discover(
        start: &Path,
        environment: Option<&str>,
        selection: &Selection,
        install: impl FnOnce(
            &Path,
            &weird_board_config::Toolchain,
            weird_board_config::Framework,
            bool,
        ) -> Result<Tools>,
    ) -> Result<Self> {
        let (root, file) = weird_board_config::discover(start)?;
        let (name, config) = file.select(environment)?;
        ensure!(
            config.framework == weird_board_config::Framework::Rust,
            "library commands currently manage Cargo dependencies only; foreign runtime libraries are not implemented"
        );
        ensure!(
            matches!(config.runtime.as_str(), "none" | "embassy"),
            "library commands currently support Rust with executor='none' or 'embassy'"
        );
        let path = config.manifest_path.as_ref().context(
            "library commands require an application manifest_path in weird.toml; create an application with `weirdo init`",
        )?;
        let manifest = root
            .join(path)
            .canonicalize()
            .context("finding application Cargo.toml")?;
        // --no-deps neither resolves nor downloads dependencies. In particular, this
        // must work before a new project has a lockfile or valid hardware wiring.
        let tools = install(
            &root,
            &config.toolchain,
            config.framework,
            selection.network.offline,
        )?;
        let cargo = tools.cargo()?;
        let mut metadata_command = MetadataCommand::new();
        metadata_command.cargo_path(cargo.get_program());
        for (key, value) in cargo.get_envs() {
            if let Some(value) = value {
                metadata_command.env(key, value);
            } else {
                metadata_command.env_remove(key);
            }
        }
        let metadata = metadata_command
            .current_dir(&root)
            .manifest_path(&manifest)
            .no_deps()
            .other_options(vec!["--offline".into()])
            .exec()
            .context("reading Cargo workspace metadata")?;
        let members = metadata.workspace_packages();
        let package = if let Some(name) = &selection.package {
            members
                .iter()
                .copied()
                .find(|p| p.name.as_str() == name)
                .with_context(|| format!("no workspace member named {name}"))?
        } else if let Some(package) = members
            .iter()
            .copied()
            .find(|p| p.manifest_path.as_std_path() == manifest)
        {
            package
        } else {
            ensure!(
                members.len() == 1,
                "configured manifest is a virtual workspace; select --package from: {}",
                members
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            members[0]
        };
        let manifest = package.manifest_path.clone().into_std_path_buf();
        let workspace_manifest = metadata
            .workspace_root
            .join("Cargo.toml")
            .into_std_path_buf();
        eprintln!(
            "Environment {name}: {}\nCargo.lock: {} (shared by the workspace)",
            manifest.display(),
            workspace_manifest.with_file_name("Cargo.lock").display()
        );
        Ok(Self {
            root,
            manifest,
            workspace_manifest,
            package: package.name.to_string(),
            config,
            tools,
        })
    }

    fn cargo(&self, operation: &str) -> Result<Process> {
        let mut command = self.tools.cargo()?;
        command
            .current_dir(&self.root)
            .arg(operation)
            .arg("--manifest-path")
            .arg(&self.manifest);
        Ok(command)
    }
}

// Dependency commands can run before pin assignments or clocks are valid.
// Compose just enough of the board to select the correct target and SDK.
fn chip_selector(root: &Path, config: &Environment) -> Result<String> {
    let (mut board, _) = weird_board_config::compose::board(&config.board, root)?;
    if let Some(overrides) = &config.board_overrides {
        weird_board_config::compose::merge(&mut board, toml::Value::Table(overrides.clone()));
    }
    Ok(board
        .get("chip")
        .and_then(toml::Value::as_str)
        .context("board needs a chip for the firmware dependency tree")?
        .to_owned())
}

pub fn run(operation: &Command, environment: Option<&str>, start: &Path) -> Result<()> {
    run_with(operation, environment, start, Tools::ensure)
}

fn sync(
    start: &Path,
    environment: Option<&str>,
    network: &Network,
    install: impl FnOnce(
        &Path,
        &weird_board_config::Toolchain,
        weird_board_config::Framework,
        bool,
    ) -> Result<Tools>,
) -> Result<()> {
    let (root, file) = weird_board_config::discover(start)?;
    ensure!(
        root.join("weird.toml").is_file(),
        "no weird.toml found; run sync inside a Weirdo project"
    );
    let (name, config) = file.select(environment)?;
    let tools = install(&root, &config.toolchain, config.framework, network.offline)?;
    let chip = chip_selector(&root, &config).unwrap_or_default();
    let target = weird_board_config::firmware_target(&chip, &config.runtime);
    let ch32 = weird_board_config::ch32::is_chip(&chip);
    tools.ensure_target(target)?;
    if ch32 {
        tools.wch_helper()?;
    }
    if config.framework != weird_board_config::Framework::Rust {
        foreign::sync(&root, &name, &config, network)?;
    }
    let manifests = if config.framework == weird_board_config::Framework::Rust {
        vec![match &config.manifest_path {
            Some(path) => root.join(path),
            None => crate::sdk::examples_manifest()?,
        }]
    } else if weird_board_config::ag32::is_chip(&chip) {
        vec![crate::sdk::root()?.join("runtimes/ag32/Cargo.toml")]
    } else if ch32 {
        vec![crate::sdk::root()?.join("runtimes/ch32/Cargo.toml")]
    } else {
        let sdk = crate::sdk::root()?;
        vec![
            sdk.join("runtimes/d121/Cargo.toml"),
            sdk.join("crates/weirdo/firmware/d121/Cargo.toml"),
        ]
    };
    for manifest in manifests {
        let mut command = tools.cargo()?;
        command
            .current_dir(&root)
            .args(["fetch", "--target", target, "--manifest-path"])
            .arg(manifest);
        apply_network(network, &mut command, false);
        ensure!(command.status()?.success(), "dependency sync failed");
    }
    eprintln!(
        "Project dependencies are ready; tools are shared in {}",
        tools.root.display()
    );
    Ok(())
}

fn run_with(
    operation: &Command,
    environment: Option<&str>,
    start: &Path,
    install: impl FnOnce(
        &Path,
        &weird_board_config::Toolchain,
        weird_board_config::Framework,
        bool,
    ) -> Result<Tools>,
) -> Result<()> {
    if let Command::Sync(selection) = operation {
        return sync(start, environment, selection, install);
    }
    let (root, file) = weird_board_config::discover(start)?;
    let (name, config) = file.select(environment)?;
    if config.framework != weird_board_config::Framework::Rust {
        return foreign::run(operation, &root, &name, &config, start);
    }
    if let Command::Add(o) = operation {
        ensure!(
            o.url.is_none(),
            "--url is for foreign libraries; use Cargo --git for Rust"
        );
    }
    let dependencies = match operation {
        Command::Add(o) => &o.dependencies[..],
        Command::Remove(o) => &o.dependencies[..],
        Command::Lock(o) => &o.dependencies[..],
        _ => &[],
    };
    ensure!(
        dependencies
            .iter()
            .all(|name| !name.is_empty() && !name.starts_with('-')),
        "dependency names must be nonempty and cannot start with '-'"
    );
    if let Command::Lock(o) = operation {
        ensure!(
            o.precise.is_none() || o.dependencies.len() == 1,
            "--precise requires exactly one dependency"
        );
    }
    let selection = operation.selection();
    let app = Application::discover(start, environment, selection, install)?;
    let mut command = match operation {
        Command::Add(o) => {
            let mut c = app.cargo("add")?;
            c.args(&o.dependencies).arg("--package").arg(&app.package);
            if let Some(path) = &o.path {
                // Cargo runs at the project root to pick up project configuration,
                // but user-supplied paths retain normal command-line semantics.
                c.arg("--path").arg(
                    start
                        .join(path)
                        .canonicalize()
                        .context("finding local dependency")?,
                );
            }
            for (flag, value) in [
                ("--git", &o.git),
                ("--branch", &o.branch),
                ("--tag", &o.tag),
                ("--rev", &o.rev),
                ("--registry", &o.registry),
                ("--rename", &o.rename),
            ] {
                if let Some(value) = value {
                    c.arg(flag).arg(value);
                }
            }
            for feature in &o.features {
                c.arg("--features").arg(feature);
            }
            for (flag, enabled) in [
                ("--no-default-features", o.no_default_features),
                ("--default-features", o.default_features),
                ("--optional", o.optional),
                ("--no-optional", o.no_optional),
            ] {
                if enabled {
                    c.arg(flag);
                }
            }
            apply_section(&o.section, &mut c);
            c
        }
        Command::Remove(o) => {
            let mut c = app.cargo("remove")?;
            c.args(&o.dependencies).arg("--package").arg(&app.package);
            apply_section(&o.section, &mut c);
            c
        }
        Command::Sync(_) => unreachable!("sync is dispatched before library discovery"),
        Command::Lock(o) => {
            let mut c = app.cargo("update")?;
            if o.upgrade {
                c.args(&o.dependencies);
            } else {
                c.arg("--workspace");
            }
            if let Some(precise) = &o.precise {
                c.arg("--precise").arg(precise);
            }
            c
        }
        Command::Tree(o) => {
            let mut features = app.config.features.clone();
            let chip = if app.config.board.is_empty() {
                eprintln!(
                    "No board selected; tree includes only explicitly selected application features."
                );
                String::new()
            } else {
                chip_selector(&app.root, &app.config)?
            };
            let target = weird_board_config::firmware_target(&chip, &app.config.runtime);
            if !chip.is_empty() {
                features.push(chip);
            }
            features.extend(o.features.clone());
            let mut c = app.cargo("tree")?;
            c.arg("--package")
                .arg(&app.package)
                .arg("--target")
                .arg(target)
                .arg("--no-default-features")
                .arg("--edges")
                .arg(&o.edges)
                .arg("--prefix")
                .arg(&o.prefix);
            for feature in features {
                c.arg("--features").arg(feature);
            }
            if let Some(invert) = &o.invert {
                c.arg("--invert").arg(invert);
            }
            if let Some(depth) = o.depth {
                c.arg("--depth").arg(depth.to_string());
            }
            c
        }
    };
    let locked = matches!(operation, Command::Tree(_));
    apply_network(&selection.network, &mut command, locked);
    if locked {
        ensure!(
            app.workspace_manifest
                .with_file_name("Cargo.lock")
                .is_file(),
            "Cargo.lock is missing; run `weirdo lock` first"
        );
    }
    // Native Cargo editing is not transactional. On failure, identify changed
    // files rather than claiming success or overwriting concurrent user edits.
    let mut paths = vec![
        app.manifest,
        app.workspace_manifest.clone(),
        app.workspace_manifest.with_file_name("Cargo.lock"),
    ];
    paths.sort();
    paths.dedup();
    let before: Vec<_> = paths.iter().map(fs::read).collect();
    let status = command.status().context("starting Cargo")?;
    if !status.success() {
        for (path, before) in paths.iter().zip(before) {
            if before.ok() != fs::read(path).ok() {
                eprintln!(
                    "Cargo changed {} before failing; review this file.",
                    path.display()
                );
            }
        }
        anyhow::bail!("Cargo failed ({status}); see its diagnostic above");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
