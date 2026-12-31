use super::*;
use clap::Parser;
use std::io::Cursor;

fn options(arguments: &[&str]) -> (Options, Option<String>) {
    let cli = crate::Cli::try_parse_from(arguments).unwrap();
    let crate::Command::Init(options) = cli.command else {
        panic!("expected init")
    };
    (options, cli.board)
}

fn resolve(arguments: &[&str], answers: &str, interactive: bool, root: &Path) -> Result<Selection> {
    let (options, board) = options(arguments);
    select(
        &options,
        board.as_deref(),
        root,
        &mut Prompt {
            input: Cursor::new(answers),
            output: Vec::new(),
            interactive,
        },
    )
}

#[test]
fn scripted_selection_requires_explicit_choices() {
    let root = Path::new(".");
    let args = ["weirdo", "init", "app"];
    assert!(
        resolve(&args, "1\n1\n", false, root)
            .err()
            .unwrap()
            .to_string()
            .contains("select --board")
    );
    let args = ["weirdo", "init", "app", "--board", "guition-jc4827q343"];
    assert!(
        resolve(&args, "1\n", false, root)
            .err()
            .unwrap()
            .to_string()
            .contains("select --runtime")
    );
    assert!(crate::Cli::try_parse_from(["weirdo", "init", "app", "--chip", "d121bav"]).is_err());
    assert!(
        resolve(
            &["weirdo", "init", "app", "--custom", "--chip", "d121bav"],
            "",
            false,
            root
        )
        .is_err()
    );
    let bare = resolve(
        &[
            "weirdo",
            "init",
            "app",
            "--custom",
            "--chip",
            "d121bbv",
            "--runtime",
            "rust",
        ],
        "",
        true,
        root,
    )
    .unwrap();
    assert_eq!(bare.runtime, Runtime::Rust);
    assert_eq!(bare.board.chip, "d121bbv");
}

#[test]
fn only_diretta_starts_with_automatic_usb_uploads() {
    for (args, usb) in [
        (&["--board", "diretta"][..], true),
        (
            &["--custom", "--chip", "ag32vf303kcu6", "--runtime", "rust"][..],
            false,
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut command = vec!["weirdo", "init", "app"];
        command.extend_from_slice(args);
        let selection = resolve(&command, "", false, root.path()).unwrap();
        write_project(root.path(), &selection).unwrap();
        let manifest = fs::read_to_string(root.path().join("weird.toml")).unwrap();
        let (_, config) = ProjectFile::parse(&manifest).unwrap().select(None).unwrap();
        let resolved = weird_board_config::resolve(root.path(), &config).unwrap();
        if usb {
            assert_eq!(resolved.boot, weird_board_config::ag32::BOOT_USB_SRAM);
            let fabric = resolved.fabric.unwrap();
            assert_eq!(fabric.cores.len(), 1);
            assert_eq!(fabric.cores["usb"].core.as_deref(), Some("usb0"));
        } else {
            assert_eq!(resolved.boot, weird_board_config::ag32::BOOT);
            assert!(resolved.fabric.is_none());
        }
    }
}

#[test]
fn menus_select_catalog_custom_and_copied_boards_and_handle_invalid_input() {
    let root = Path::new(".");
    let args = ["weirdo", "init", "app"];
    let named = resolve(&args, "0\nwrong\n1\n2\n", true, root).unwrap();
    assert_eq!(named.board, Board::parse(weird_board_config::Q343).unwrap());
    assert!(!named.custom);
    assert_eq!(named.runtime, Runtime::Rust);
    let diretta = resolve(
        &[
            "weirdo",
            "init",
            "app",
            "--board",
            "diretta",
            "--runtime",
            "rust",
        ],
        "",
        false,
        root,
    )
    .unwrap();
    assert_eq!(diretta.board.chip, "ag32vf303kcu6");
    assert_eq!(diretta.runtime, Runtime::Rust);
    let default = resolve(
        &["weirdo", "init", "app", "--board", "diretta"],
        "",
        false,
        root,
    )
    .unwrap();
    assert_eq!(default.runtime, Runtime::Rust);
    let pico = resolve(&args, "2\n1\n", true, root).unwrap();
    assert_eq!(
        pico.board,
        Board::parse(weird_board_config::CH32_PICO).unwrap()
    );
    assert!(!pico.custom);
    assert_eq!(pico.runtime, Runtime::Embassy);
    let logica = resolve(&args, "4\n3\n", true, root).unwrap();
    assert!(!logica.custom);
    assert_eq!(logica.board.id, "logica");
    assert_eq!(logica.runtime, Runtime::Arduino);
    let custom = resolve(&args, "5\n2\n1\n1\n", true, root).unwrap();
    assert!(custom.custom);
    assert_eq!(custom.board.chip, "d121bbv");
    assert!(custom.board.display.is_none());
    let lqfp = resolve(&args, "5\n4\n1\n1\n", true, root).unwrap();
    assert_eq!(lqfp.board.chip, "ch32x035c8t6");
    let copied = resolve(&args, "5\n1\n2\n1\n", true, root).unwrap();
    assert_eq!(copied.board.id, "custom-board");
    assert!(copied.board.display.is_some());
    for input in ["", "q\n", "1\n", "1\nq\n"] {
        assert!(
            resolve(&args, input, true, root)
                .err()
                .unwrap()
                .to_string()
                .contains("canceled")
        );
    }
}

#[test]
fn conflicting_flags_fail_before_generation() {
    for tail in [
        vec!["--board", "guition-jc4827q343", "--custom"],
        vec!["--board", "guition-jc4827q343", "--chip", "d121bav"],
        vec!["--from", "guition-jc4827q343"],
        vec!["--chip", "unknown"],
        vec!["--runtime", "unknown"],
    ] {
        let mut args = vec!["weirdo", "init", "app"];
        args.extend(tail);
        assert!(crate::Cli::try_parse_from(args).is_err());
    }
    assert!(
        resolve(
            &[
                "weirdo",
                "init",
                "app",
                "--custom",
                "--from",
                "guition-jc4827q343",
                "--chip",
                "d121bbv",
                "--runtime",
                "rust"
            ],
            "",
            false,
            Path::new(".")
        )
        .err()
        .unwrap()
        .to_string()
        .contains("does not match")
    );
}

#[test]
fn foreign_templates_are_relocatable_complete_projects_without_unused_cargo_sdk() {
    for (runtime, file) in [("arduino", "main.cpp"), ("micropython", "main.py")] {
        let temp = tempfile::tempdir().unwrap();
        let selected = resolve(
            &[
                "weirdo",
                "init",
                "app",
                "--board",
                "guition-jc4827q343",
                "--runtime",
                runtime,
            ],
            "",
            false,
            temp.path(),
        )
        .unwrap();
        let app = temp.path().join("app");
        create_with(&app, &selected, |_| {
            panic!("foreign builds use the bundled SDK")
        })
        .unwrap();
        let moved = temp.path().join("moved app");
        fs::rename(app, &moved).unwrap();
        let (name, config) =
            ProjectFile::parse(&fs::read_to_string(moved.join("weird.toml")).unwrap())
                .unwrap()
                .select(None)
                .unwrap();
        let resolved = weird_board_config::resolve(&moved, &config).unwrap();
        assert!(config.experimental);
        assert!(config.features.is_empty());
        assert_eq!(resolved.board, selected.board);
        crate::foreign::validate(&crate::project::Project {
            root: moved.clone(),
            name,
            config,
            resolved,
        })
        .unwrap();
        assert!(moved.join("src").join(file).is_file());
        assert!(!moved.join("Cargo.toml").exists());
        assert!(!moved.join("vendor").exists());
    }
    for (answer, expected) in [
        ("1\n3\n", Runtime::Arduino),
        ("1\n4\n", Runtime::Micropython),
    ] {
        assert_eq!(
            resolve(&["weirdo", "init", "app"], answer, true, Path::new("."))
                .unwrap()
                .runtime,
            expected
        );
    }
}

#[test]
fn copying_resolves_inheritance_and_generated_project_survives_source_removal() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("revision.toml"), "extends = \"guition-jc4827q343\"\n[console]\nperipheral = \"uart2\"\ntx = \"PA4\"\nrx = \"PA5\"\n").unwrap();
    let selected = resolve(
        &[
            "weirdo",
            "init",
            "app",
            "--custom",
            "--from",
            "revision.toml",
            "--runtime",
            "rust",
        ],
        "",
        false,
        temp.path(),
    )
    .unwrap();
    let app = temp.path().join("app");
    create_with(&app, &selected, |_| Ok(())).unwrap();
    fs::remove_file(temp.path().join("revision.toml")).unwrap();
    let moved = temp.path().join("moved app");
    fs::rename(app, &moved).unwrap();
    let project =
        ProjectFile::parse(&fs::read_to_string(moved.join("weird.toml")).unwrap()).unwrap();
    let (_, env) = project.select(None).unwrap();
    assert_eq!(env.toolchain.version, "2026.10.31");
    assert!(
        fs::read_to_string(moved.join(".gitignore"))
            .unwrap()
            .lines()
            .any(|line| line == "/.weirdo/")
    );
    assert!(!moved.join(".weirdo").exists());
    let resolved = weird_board_config::resolve(&moved, &env).unwrap();
    assert_eq!(resolved.board, selected.board);
    assert_eq!(resolved.runtime, "none");
    assert_eq!(resolved.memory.stack_size, 4096);
    assert!(
        !fs::read_to_string(moved.join("boards/custom.toml"))
            .unwrap()
            .contains("extends")
    );
}

#[test]
fn creation_preserves_existing_destinations_and_cleans_up_failed_exports() {
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("app");
    let selected = resolve(
        &[
            "weirdo",
            "init",
            "app",
            "--custom",
            "--chip",
            "d121bav",
            "--runtime",
            "embassy",
        ],
        "",
        false,
        temp.path(),
    )
    .unwrap();
    assert!(
        create_with(&destination, &selected, |path| {
            fs::create_dir_all(path)?;
            fs::write(path.join("partial"), "incomplete")?;
            bail!("simulated export failure")
        })
        .is_err()
    );
    assert!(!destination.exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    // An empty directory appearing during export must not be replaced either.
    assert!(
        create_with(&destination, &selected, |_| {
            fs::create_dir(&destination)?;
            Ok(())
        })
        .is_err()
    );
    assert!(destination.is_dir());
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
    fs::write(destination.join("keep"), "user file").unwrap();
    assert!(create_with(&destination, &selected, |_| panic!("must not export")).is_err());
    assert_eq!(
        fs::read_to_string(destination.join("keep")).unwrap(),
        "user file"
    );
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn dangling_destination_symlink_is_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("app");
    std::os::unix::fs::symlink("missing", &destination).unwrap();
    assert!(check_destination(&destination).is_err());
    assert_eq!(fs::read_link(destination).unwrap(), Path::new("missing"));
}

#[test]
fn logica_projects_include_the_led_usb_and_boot_button() {
    let root = tempfile::tempdir().unwrap();
    for runtime in ["rust", "embassy", "arduino", "micropython"] {
        let selected = resolve(
            &[
                "weirdo",
                "init",
                "app",
                "--board",
                "logica",
                "--runtime",
                runtime,
            ],
            "",
            false,
            root.path(),
        );
        if runtime == "micropython" {
            assert!(
                selected
                    .err()
                    .unwrap()
                    .to_string()
                    .contains(weird_board_config::ch32::MICROPYTHON_UNAVAILABLE)
            );
            continue;
        }
        let dest = root.path().join(runtime);
        fs::create_dir(&dest).unwrap();
        let path = write_project(&dest, &selected.unwrap()).unwrap();
        assert_eq!(path, "boards/logica.toml");
        let (_, project) = weird_board_config::discover(&dest).unwrap();
        let (_, env) = project.select(None).unwrap();
        let resolved = weird_board_config::resolve(&dest, &env).unwrap();
        if runtime == "arduino" {
            assert_eq!(
                resolved.identity().unwrap(),
                logica_project().unwrap().resolved.identity().unwrap()
            );
        }
        // The debugger answers over the USB console.
        let mut debugged = crate::project::Project {
            root: dest,
            name: "prototype".into(),
            resolved: resolved.clone(),
            config: env,
        };
        debugged.debug().unwrap();
        assert!(debugged.config.debug);
        debugged.resolved.board.usb = None;
        assert!(debugged.debug().is_err());
        let board = resolved.board;
        assert_eq!(board, Board::parse(weird_board_config::LOGICA).unwrap());
        assert_eq!(board.id, "logica");
        assert_eq!(board.chip, "ch32x035g8u6");
        let led = &board.pins["status_led"];
        assert!(led.active_high && led.pin == "PB12");
        let boot = board.boot_button.unwrap();
        assert!(boot.active_high && boot.pin == "PC17");
        assert_eq!(board.console.peripheral, "usb-cdc");
        let usb = board.usb.unwrap();
        assert_eq!(usb.product.as_deref(), Some("Logica"));
        assert_eq!(usb.supply_mv, 3300);
        assert_eq!(
            (board.upload.vid, board.upload.pid),
            (Some(usb.vid), Some(usb.pid))
        );
        assert_eq!(board.upload.reset.as_deref(), Some("usb-cdc-1200"));
        let flash = resolved.flash.unwrap();
        assert_eq!(flash.application.size, 60 * 1024);
        let data = flash.filesystem.unwrap();
        assert_eq!((data.offset, data.size), (60 * 1024, 2 * 1024));
    }
}

#[test]
fn ch32_pico_catalog_projects_build_for_the_lqfp48_part() {
    let root = tempfile::tempdir().unwrap();
    for runtime in ["embassy", "rust", "arduino"] {
        let selected = resolve(
            &[
                "weirdo",
                "init",
                "app",
                "--board",
                "ch32-pico",
                "--runtime",
                runtime,
            ],
            "",
            false,
            root.path(),
        )
        .unwrap();
        assert!(!selected.custom);
        let destination = root.path().join(runtime);
        create_with(&destination, &selected, |p| {
            fs::create_dir_all(p).map_err(Into::into)
        })
        .unwrap();
        let board = fs::read_to_string(destination.join("boards/ch32-pico.toml")).unwrap();
        assert!(board.starts_with("# Local board snapshot"), "{board}");
        let (_, project) = weird_board_config::discover(&destination).unwrap();
        let (_, env) = project.select(None).unwrap();
        let r = weird_board_config::resolve(&destination, &env).unwrap();
        assert_eq!(r.board.chip, "ch32x035c8t6");
        assert_eq!(r.board.target(), weird_board_config::ch32::TARGET);
        assert_eq!(r.board.usb_pd.as_ref().unwrap().max_mv, 5000);
        let flash = r.flash.as_ref().unwrap();
        assert_eq!(flash.application.size, 61440);
        assert_eq!(flash.filesystem.as_ref().unwrap().offset, 61440);
        if runtime != "arduino" {
            let manifest = fs::read_to_string(destination.join("Cargo.toml")).unwrap();
            assert!(
                manifest.contains("default = [\"ch32x035c8t6\"]")
                    && manifest.contains("ch32x035c8t6 = [\"weird-hal/ch32x035c8t6\"]"),
                "{manifest}"
            );
            assert!(
                fs::read_to_string(destination.join("README.md"))
                    .unwrap()
                    .contains("CH32X035C8T6")
            );
        } else {
            assert!(
                fs::read_to_string(destination.join("README.md"))
                    .unwrap()
                    .contains("`Wire` (I2C1")
            );
        }
    }
    assert!(
        resolve(
            &[
                "weirdo",
                "init",
                "app",
                "--board",
                "ch32-pico",
                "--runtime",
                "micropython"
            ],
            "",
            false,
            root.path()
        )
        .is_err()
    );
}

#[test]
fn ch32_custom_layouts_fit_their_default_application() {
    let root = tempfile::tempdir().unwrap();
    for (chip, runtime, size) in [
        ("ch32x035g8u6", "arduino", 28672),
        ("ch32x035c8t6", "arduino", 40960),
        ("ch32x035c8t6", "embassy", 28672),
    ] {
        let selected = resolve(
            &[
                "weirdo",
                "init",
                "app",
                "--custom",
                "--chip",
                chip,
                "--runtime",
                runtime,
            ],
            "",
            false,
            root.path(),
        )
        .unwrap();
        let destination = root.path().join(format!("{chip}-{runtime}"));
        create_with(&destination, &selected, |p| {
            fs::create_dir_all(p).map_err(Into::into)
        })
        .unwrap();
        let (_, project) = weird_board_config::discover(&destination).unwrap();
        let (_, env) = project.select(None).unwrap();
        let r = weird_board_config::resolve(&destination, &env).unwrap();
        assert_eq!(r.flash.unwrap().application.size, size, "{chip} {runtime}");
    }
}

#[test]
fn ch32_custom_projects_select_the_upstream_target_and_refuse_micropython() {
    let root = tempfile::tempdir().unwrap();
    for runtime in ["embassy", "rust"] {
        let selected = resolve(
            &[
                "weirdo",
                "init",
                "app",
                "--custom",
                "--chip",
                "ch32x035g8u6",
                "--runtime",
                runtime,
            ],
            "",
            false,
            root.path(),
        )
        .unwrap();
        let destination = root.path().join(runtime);
        create_with(&destination, &selected, |p| {
            fs::create_dir_all(p).map_err(Into::into)
        })
        .unwrap();
        let (_, project) = weird_board_config::discover(&destination).unwrap();
        let (_, env) = project.select(None).unwrap();
        let r = weird_board_config::resolve(&destination, &env).unwrap();
        assert_eq!(r.board.target(), weird_board_config::ch32::TARGET);
        assert_eq!(r.boot, weird_board_config::ch32::BOOT);
        assert_eq!(r.board.console.peripheral, "usb-cdc");
        assert_eq!(r.board.usb.as_ref().unwrap().supply_mv, 3300);
        assert!(
            fs::read_to_string(destination.join("src/main.rs"))
                .unwrap()
                .contains("board::usb_console")
        );
        assert_eq!(r.flash.unwrap().application.size, 28672);
        assert!(
            fs::read_to_string(destination.join(".gitignore"))
                .unwrap()
                .contains("/.weirdo/")
        );
        assert!(
            fs::read_to_string(destination.join(".cargo/config.toml"))
                .unwrap()
                .contains("\"flash\"")
        );
        assert!(
            !fs::read_to_string(destination.join("README.md"))
                .unwrap()
                .contains("UART0")
        );
    }
    let args = |runtime| {
        [
            "weirdo",
            "init",
            "app",
            "--custom",
            "--chip",
            "ch32x035g8u6",
            "--runtime",
            runtime,
        ]
    };
    let error = resolve(&args("micropython"), "", false, root.path())
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("66362 bytes"), "{error}");
    let selected = resolve(&args("arduino"), "", false, root.path()).unwrap();
    let destination = root.path().join("arduino");
    create_with(&destination, &selected, |p| {
        fs::create_dir_all(p).map_err(Into::into)
    })
    .unwrap();
    let (_, project) = weird_board_config::discover(&destination).unwrap();
    let (_, env) = project.select(None).unwrap();
    assert_eq!(env.framework, weird_board_config::Framework::Arduino);
    let r = weird_board_config::resolve(&destination, &env).unwrap();
    assert_eq!(r.boot, weird_board_config::ch32::BOOT);
    assert_eq!(r.flash.unwrap().application.size, 28672);
    assert!(
        fs::read_to_string(destination.join("src/main.cpp"))
            .unwrap()
            .contains("Serial.begin")
    );
    assert!(!destination.join("Cargo.toml").exists());
}

#[test]
fn diretta_runtimes_preserve_boot_and_usb() {
    use weird_board_config::ag32;
    for (runtime, source) in [
        ("embassy", "main.rs"),
        ("arduino", "main.cpp"),
        ("micropython", "main.py"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let selection = resolve(
            &[
                "weirdo",
                "init",
                "app",
                "--board",
                "diretta",
                "--runtime",
                runtime,
            ],
            "",
            false,
            root,
        )
        .unwrap();
        write_project(root, &selection).unwrap();
        assert!(root.join("src").join(source).is_file());
        let project = fs::read_to_string(root.join("weird.toml")).unwrap();
        let (name, mut config) = ProjectFile::parse(&project).unwrap().select(None).unwrap();
        let resolved = weird_board_config::resolve(root, &config).unwrap();
        assert_eq!(
            resolved.boot,
            if runtime == "micropython" {
                ag32::BOOT_USB_PACKED
            } else {
                ag32::BOOT_USB
            }
        );
        assert_eq!(resolved.manual_upload(true), None);
        assert!(
            ag32::board_source(&resolved, true)
                .unwrap()
                .contains(".with_loader_reset()")
        );
        if runtime == "embassy" {
            assert_eq!(resolved.target(), "riscv32imc-unknown-none-elf");
        }
        if selection.runtime.foreign() {
            let lights = ag32::runtime_connections(&resolved).unwrap()[0];
            assert_eq!(lights, [0, 0x6000_0000, 0xffff_ff12, !0, !0, !0]);
            let mut extra = resolved.clone();
            let cores = &mut extra.fabric.as_mut().unwrap().cores;
            let bank = cores.get_mut("lights").unwrap();
            bank.pins.insert("p7".into(), "IO7".into());
            assert_eq!(
                ag32::runtime_connections(&extra).unwrap()[0][3],
                0x07ff_ffff
            );
            extra.fabric.as_mut().unwrap().cores.remove("lights");
            assert_eq!(
                ag32::runtime_connections(&extra).unwrap(),
                Vec::<[u32; 6]>::new()
            );
            crate::foreign::validate(&crate::project::Project {
                root: root.into(),
                name,
                config: config.clone(),
                resolved,
            })
            .unwrap();
        }
        // The debugger needs a program in flash and the USB circuit.
        let mut debugged = crate::project::Project {
            root: root.into(),
            name: "prototype".into(),
            resolved: weird_board_config::resolve(root, &config).unwrap(),
            config: config.clone(),
        };
        let python = config.framework == weird_board_config::Framework::Micropython;
        assert_eq!(debugged.debug().is_err(), python);
        assert_eq!(debugged.config.debug, !python);
        assert!(crate::project::objects(&debugged).ends_with("debug") || python);
        debugged.resolved.fabric.as_mut().unwrap().cores.clear();
        assert!(debugged.debug().is_err());
        config.boot = ag32::BOOT_USB_SRAM.into();
        assert!(weird_board_config::resolve(root, &config).is_err());
        config.boot = debugged.resolved.boot.clone();
        // Every runtime also works without USB, at a clock that USB can't use.
        let fabric = config.fabric.as_mut().unwrap();
        fabric.cores.remove("usb");
        fabric.clock_mhz = Some(124);
        weird_board_config::resolve(root, &config).unwrap();
        assert!(
            resolve(
                &[
                    "weirdo",
                    "init",
                    "app",
                    "--custom",
                    "--chip",
                    "ag32vf303kcu6",
                    "--runtime",
                    runtime
                ],
                "",
                false,
                root
            )
            .is_err()
        );
    }
}
