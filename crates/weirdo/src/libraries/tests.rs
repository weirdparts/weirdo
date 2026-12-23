use super::*;
use clap::Parser;
use tempfile::{TempDir, tempdir};

fn operation(args: &[&str]) -> Command {
    let cli =
        crate::Cli::try_parse_from(std::iter::once("weirdo").chain(args.iter().copied())).unwrap();
    let crate::Command::Libraries(command) = cli.command else {
        panic!("expected library command")
    };
    command
}

#[test]
fn micropython_commands_preserve_manifest_inheritance_and_lock_live_sources() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(root.join("lib/sensor.py"), "VALUE=1\n");
    write(
        root.join("weird.toml"),
        "# user comment\nschema=1\ndefault_env='child'\n[env.base]\nframework='micropython'\n[env.base.libraries]\n'local.sensor'={path='lib'}\n[env.child]\nextends='base'\n",
    );
    invoke(root, &["lock", "--offline"]).unwrap();
    let locked = fs::read(root.join("weird.lock")).unwrap();
    invoke(root, &["tree", "--offline"]).unwrap();
    write(root.join("lib/sensor.py"), "VALUE=2\n");
    invoke(root, &["lock", "--offline", "--locked"]).unwrap();
    assert_eq!(fs::read(root.join("weird.lock")).unwrap(), locked);
    let (_, file) = weird_board_config::discover(root).unwrap();
    let (name, config) = file.select(None).unwrap();
    foreign::stage(root, &name, &config, &root.join("staged")).unwrap();
    assert_eq!(
        fs::read(root.join("staged/sensor.py")).unwrap(),
        b"VALUE=2\n"
    );
    write(root.join("lib/package.json"), r#"{"version":"1"}"#);
    assert!(
        invoke(root, &["lock", "--offline", "--locked"])
            .unwrap_err()
            .to_string()
            .contains("stale")
    );
    invoke(root, &["lock", "--offline"]).unwrap();
    invoke(root, &["remove", "local.sensor", "--offline"]).unwrap();
    let (_, file) = weird_board_config::discover(root).unwrap();
    assert!(file.select(None).unwrap().1.libraries.is_empty());
    assert!(
        file.select(Some("base"))
            .unwrap()
            .1
            .libraries
            .contains_key("local.sensor")
    );
    let text = fs::read_to_string(root.join("weird.toml")).unwrap();
    assert!(text.starts_with("# user comment"));
    invoke(root, &["add", "sensor", "--path", "lib", "--offline"]).unwrap();
    assert!(
        weird_board_config::discover(root)
            .unwrap()
            .1
            .select(None)
            .unwrap()
            .1
            .libraries
            .contains_key("sensor")
    );
    assert!(
        invoke(
            root,
            &["add", "bad", "--path", "lib", "--offline", "--locked"]
        )
        .is_err()
    );
}
fn invoke(root: &Path, args: &[&str]) -> Result<()> {
    run_with(&operation(args), None, root, |_, _, _, _| {
        Ok(Tools::for_test())
    })
}
fn write(path: impl AsRef<Path>, contents: &str) {
    fs::create_dir_all(path.as_ref().parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}
fn library(root: &Path, name: &str) {
    write(
        root.join("Cargo.toml"),
        &format!(
            "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\nextra = []\n"
        ),
    );
    write(
        root.join("src/lib.rs"),
        "#![no_std]\npub const VALUE: u32 = 7;\n",
    );
}
fn fixture() -> TempDir {
    let dir = tempdir().unwrap();
    library(&dir.path().join("app"), "test-app");
    write(
        dir.path().join("app/weird.toml"),
        "schema = 1\n[env.test]\nmanifest_path = \"Cargo.toml\"\nboard = \"unfinished.toml\"\nfeatures = [\"extra\"]\n",
    );
    // Intentionally lacks the required console and all physical wiring fields.
    write(dir.path().join("app/unfinished.toml"), "chip = \"extra\"\n");
    library(&dir.path().join("dependency"), "local-dep");
    dir
}
#[test]
fn sync_without_a_project_does_not_install_tools() {
    let root = tempdir().unwrap();
    let error = run_with(&operation(&["sync"]), None, root.path(), |_, _, _, _| {
        panic!("tools must not be installed outside a project")
    })
    .unwrap_err();
    assert!(error.to_string().contains("no weird.toml"));
    assert!(!root.path().join(".weirdo").exists());
}
fn manifest(path: &Path) -> toml::Value {
    toml::from_str(&fs::read_to_string(path.join("Cargo.toml")).unwrap()).unwrap()
}

#[test]
fn local_edits_work_from_subdirectories_and_keep_relative_paths_comments_and_locks() {
    let dir = fixture();
    let app = dir.path().join("app");
    let original = fs::read_to_string(app.join("Cargo.toml")).unwrap();
    write(
        app.join("Cargo.toml"),
        &format!("# Keep this comment\n{original}"),
    );
    let source = app.join("src");
    invoke(
        &source,
        &[
            "add",
            "--path",
            "../../dependency",
            "--rename",
            "utility",
            "--optional",
            "--no-default-features",
            "--features",
            "extra",
            "--offline",
        ],
    )
    .unwrap();
    let doc = manifest(&app);
    assert_eq!(
        doc["dependencies"]["utility"]["package"].as_str(),
        Some("local-dep")
    );
    assert_eq!(
        doc["dependencies"]["utility"]["path"].as_str(),
        Some("../dependency")
    );
    assert_eq!(
        doc["dependencies"]["utility"]["optional"].as_bool(),
        Some(true)
    );
    assert_eq!(
        doc["dependencies"]["utility"]["default-features"].as_bool(),
        Some(false)
    );
    assert!(
        fs::read_to_string(app.join("Cargo.toml"))
            .unwrap()
            .starts_with("# Keep this comment")
    );
    let lock = fs::read(app.join("Cargo.lock")).unwrap();
    invoke(&app, &["sync", "--offline"]).unwrap();
    invoke(
        &app,
        &[
            "tree",
            "--offline",
            "--features",
            "utility",
            "--invert",
            "local-dep",
        ],
    )
    .unwrap();
    invoke(&app, &["lock", "--offline"]).unwrap();
    assert_eq!(fs::read(app.join("Cargo.lock")).unwrap(), lock);
    let moved = dir.path().join("moved app");
    fs::rename(&app, &moved).unwrap();
    invoke(&moved, &["remove", "utility", "--offline"]).unwrap();
    assert!(
        manifest(&moved)
            .get("dependencies")
            .and_then(|t| t.get("utility"))
            .is_none()
    );
    assert!(
        !fs::read_to_string(moved.join("Cargo.lock"))
            .unwrap()
            .contains("local-dep")
    );
    invoke(&moved, &["sync", "--offline"]).unwrap();
}

#[test]
fn target_dev_and_build_sections_remain_native_cargo_declarations() {
    let dir = fixture();
    let app = dir.path().join("app");
    for section in ["--dev", "--build"] {
        invoke(
            &app,
            &[
                "add",
                "--path",
                "../dependency",
                section,
                "--target",
                "cfg(unix)",
                "--offline",
            ],
        )
        .unwrap();
        let key = if section == "--dev" {
            "dev-dependencies"
        } else {
            "build-dependencies"
        };
        assert!(
            manifest(&app)["target"]["cfg(unix)"][key]
                .get("local-dep")
                .is_some()
        );
        invoke(
            &app,
            &[
                "remove",
                "local-dep",
                section,
                "--target",
                "cfg(unix)",
                "--offline",
            ],
        )
        .unwrap();
        invoke(&app, &["sync", "--offline"]).unwrap();
    }
}

#[test]
fn locked_sync_and_tree_reject_missing_or_stale_locks_without_changing_files() {
    let dir = fixture();
    let app = dir.path().join("app");
    assert!(
        invoke(&app, &["tree", "--offline"])
            .unwrap_err()
            .to_string()
            .contains("lock` first")
    );
    invoke(&app, &["lock", "--offline"]).unwrap();
    let lock = fs::read(app.join("Cargo.lock")).unwrap();
    let original = fs::read_to_string(app.join("Cargo.toml")).unwrap();
    write(
        app.join("Cargo.toml"),
        &format!("{original}\n[dependencies]\nlocal-dep = {{ path = \"../dependency\" }}\n"),
    );
    for args in [
        vec!["sync", "--locked", "--offline"],
        vec!["tree", "--offline"],
        vec!["lock", "--locked", "--offline"],
    ] {
        assert!(invoke(&app, &args).is_err());
        assert_eq!(fs::read(app.join("Cargo.lock")).unwrap(), lock);
    }
    invoke(&app, &["lock", "--offline"]).unwrap();
    invoke(&app, &["sync", "--offline"]).unwrap();
    assert!(
        fs::read_to_string(app.join("Cargo.lock"))
            .unwrap()
            .contains("local-dep")
    );
}

#[test]
fn virtual_workspaces_require_a_member_and_preserve_inherited_dependencies() {
    let dir = fixture();
    let root = dir.path().join("workspace");
    for name in ["one", "two"] {
        library(&root.join(name), name);
    }
    write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"one\", \"two\"]\nresolver = \"3\"\n[workspace.dependencies]\nlocal-dep = { path = \"../dependency\", features = [\"extra\"] }\n",
    );
    write(
        root.join("weird.toml"),
        "schema = 1\n[env.test]\nmanifest_path = \"Cargo.toml\"\n",
    );
    let original = fs::read(root.join("Cargo.toml")).unwrap();
    assert!(
        invoke(&root, &["add", "local-dep", "--offline"])
            .unwrap_err()
            .to_string()
            .contains("select --package")
    );
    assert!(!root.join("Cargo.lock").exists());
    assert!(
        invoke(
            &root,
            &["add", "local-dep", "--package", "missing", "--offline"]
        )
        .is_err()
    );
    invoke(
        &root,
        &["add", "local-dep", "--package", "two", "--offline"],
    )
    .unwrap();
    assert_eq!(
        manifest(&root.join("two"))["dependencies"]["local-dep"]["workspace"].as_bool(),
        Some(true)
    );
    assert!(manifest(&root.join("one")).get("dependencies").is_none());
    assert_eq!(fs::read(root.join("Cargo.toml")).unwrap(), original);
    // A member manifest avoids ambiguous root/default-member selection.
    write(
        root.join("weird.toml"),
        "schema = 1\n[env.test]\nmanifest_path = \"one/Cargo.toml\"\n",
    );
    invoke(&root, &["add", "local-dep", "--offline"]).unwrap();
    assert_eq!(
        manifest(&root.join("one"))["dependencies"]["local-dep"]["workspace"].as_bool(),
        Some(true)
    );
    invoke(
        &root,
        &["remove", "local-dep", "--package", "two", "--offline"],
    )
    .unwrap();
    assert_eq!(fs::read(root.join("Cargo.toml")).unwrap(), original);
    assert_eq!(
        manifest(&root.join("one"))["dependencies"]["local-dep"]["workspace"].as_bool(),
        Some(true)
    );
}

fn git(root: &Path, args: &[&str]) -> String {
    let result = Process::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

#[test]
fn git_revisions_and_explicit_upgrades_use_the_native_lock() {
    let dir = fixture();
    let app = dir.path().join("app");
    let dep = dir.path().join("dependency");
    git(&dep, &["init", "-b", "main"]);
    git(&dep, &["add", "."]);
    git(
        &dep,
        &[
            "-c",
            "user.name=Weirdo test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "initial",
        ],
    );
    let rev = git(&dep, &["rev-parse", "HEAD"]);
    let url = format!("file://{}", dep.display());
    invoke(&app, &["add", "--git", &url, "--rev", &rev]).unwrap();
    assert_eq!(
        manifest(&app)["dependencies"]["local-dep"]["rev"].as_str(),
        Some(rev.as_str())
    );
    invoke(&app, &["sync", "--offline"]).unwrap();
    invoke(&app, &["remove", "local-dep", "--offline"]).unwrap();
    invoke(&app, &["add", "--git", &url, "--branch", "main"]).unwrap();
    write(
        dep.join("src/lib.rs"),
        "#![no_std]\npub const VALUE: u32 = 8;\n",
    );
    git(&dep, &["add", "."]);
    git(
        &dep,
        &[
            "-c",
            "user.name=Weirdo test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "update",
        ],
    );
    let next = git(&dep, &["rev-parse", "HEAD"]);
    let before = fs::read(app.join("Cargo.lock")).unwrap();
    invoke(&app, &["lock"]).unwrap();
    invoke(&app, &["sync"]).unwrap();
    assert_eq!(fs::read(app.join("Cargo.lock")).unwrap(), before);
    invoke(&app, &["lock", "--upgrade", "local-dep"]).unwrap();
    assert!(
        fs::read_to_string(app.join("Cargo.lock"))
            .unwrap()
            .contains(&next)
    );
    invoke(
        &app,
        &[
            "lock",
            "--upgrade",
            "local-dep",
            "--precise",
            &rev,
            "--offline",
        ],
    )
    .unwrap();
    assert!(
        fs::read_to_string(app.join("Cargo.lock"))
            .unwrap()
            .contains(&rev)
    );
}

#[test]
fn selection_does_not_fall_back_to_an_sdk_and_invalid_flags_are_rejected() {
    let dir = tempdir().unwrap();
    assert!(
        invoke(dir.path(), &["add", "anything"])
            .unwrap_err()
            .to_string()
            .contains("weirdo init")
    );
    for args in [
        vec!["add"],
        vec!["remove"],
        vec!["add", "lib", "--rev", "deadbeef"],
        vec!["add", "--git", "url", "--path", "path"],
        vec!["lock", "dependency"],
        vec!["lock", "--upgrade", "--locked"],
        vec!["add", "lib", "--dev", "--build"],
    ] {
        assert!(crate::Cli::try_parse_from(std::iter::once("weirdo").chain(args)).is_err());
    }
}

#[test]
fn offline_missing_sources_and_native_edit_failures_are_not_reported_as_success() {
    let dir = fixture();
    let app = dir.path().join("app");
    invoke(&app, &["lock", "--offline"]).unwrap();
    let lock = fs::read(app.join("Cargo.lock")).unwrap();
    let original = fs::read(app.join("Cargo.toml")).unwrap();
    // Cargo rejects requested manifest changes when --locked is passed.
    assert!(
        invoke(
            &app,
            &["add", "--path", "../dependency", "--locked", "--offline"]
        )
        .is_err()
    );
    assert_eq!(fs::read(app.join("Cargo.lock")).unwrap(), lock);
    assert_eq!(fs::read(app.join("Cargo.toml")).unwrap(), original);
    let lock = fs::read(app.join("Cargo.lock")).unwrap();
    // Empty local registry replacement makes this independent of the user's cache.
    fs::create_dir(app.join("empty-registry")).unwrap();
    write(
        app.join(".cargo/config.toml"),
        "[source.crates-io]\nreplace-with = \"empty\"\n[source.empty]\ndirectory = \"empty-registry\"\n",
    );
    assert!(invoke(&app, &["add", "nonexistent-library@1", "--offline"]).is_err());
    assert_eq!(fs::read(app.join("Cargo.lock")).unwrap(), lock);
    assert!(
        invoke(&app, &["add", "--", "--manifest-path"])
            .unwrap_err()
            .to_string()
            .contains("cannot start")
    );
}

#[test]
fn environments_select_manifests_without_loading_hardware() {
    let dir = fixture();
    let root = dir.path();
    write(
        root.join("weird.toml"),
        "schema = 1\n[env.first]\nmanifest_path = \"app/Cargo.toml\"\nboard = \"not-created-yet.toml\"\n[env.second]\nmanifest_path = \"dependency/Cargo.toml\"\nexecutor = \"none\"\n",
    );
    assert!(
        invoke(root, &["lock", "--offline"])
            .unwrap_err()
            .to_string()
            .contains("select --env")
    );
    let operation = operation(&["lock", "--offline"]);
    run_with(&operation, Some("first"), root, |_, _, _, _| {
        Ok(Tools::for_test())
    })
    .unwrap();
    assert!(root.join("app/Cargo.lock").is_file());
    assert!(!root.join("dependency/Cargo.lock").exists());
    run_with(&operation, Some("second"), root, |_, _, _, _| {
        Ok(Tools::for_test())
    })
    .unwrap();
    assert!(root.join("dependency/Cargo.lock").is_file());
}
