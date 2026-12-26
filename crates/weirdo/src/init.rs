//! Project selection and creation. No hardware is opened by this module.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
};
use weird_board_config::{BOARDS, Board, ProjectFile};

use crate::toolchain::AG32_VERSION;

pub use weirdo_core::init::{CHIPS, Options, Runtime};

struct Selection {
    board: Board,
    custom: bool,
    runtime: Runtime,
}

// Numbered, line-based menus work with ordinary terminal line editing and avoid
// taking over raw mode. Tests supply a Cursor; production reads only on a TTY.
struct Prompt<R, W> {
    input: R,
    output: W,
    interactive: bool,
}
impl<R: BufRead, W: Write> Prompt<R, W> {
    fn choose(&mut self, title: &str, choices: &[&str], missing: &str) -> Result<usize> {
        ensure!(
            self.interactive,
            "{missing}; stdin and stderr must be terminals to prompt"
        );
        writeln!(self.output, "\n{title}")?;
        for (index, choice) in choices.iter().enumerate() {
            writeln!(self.output, "  {}. {choice}", index + 1)?;
        }
        loop {
            write!(self.output, "Choose 1-{} (q to cancel): ", choices.len())?;
            self.output.flush()?;
            let mut line = String::new();
            ensure!(
                self.input.read_line(&mut line)? != 0,
                "project creation canceled: end of input"
            );
            let answer = line.trim();
            ensure!(
                !answer.eq_ignore_ascii_case("q"),
                "project creation canceled"
            );
            if let Ok(index) = answer.parse::<usize>()
                && (1..=choices.len()).contains(&index)
            {
                return Ok(index - 1);
            }
            writeln!(self.output, "Enter a listed number, or q to cancel.")?;
        }
    }
}

pub fn run(options: &Options, board: Option<&str>) -> Result<()> {
    // Check even dangling symlinks and empty directories before asking anything.
    check_destination(&options.path)?;
    let stdin = io::stdin();
    let stderr = io::stderr();
    let interactive = stdin.is_terminal() && stderr.is_terminal();
    let mut prompt = Prompt {
        input: stdin.lock(),
        output: stderr.lock(),
        interactive,
    };
    let selected = select(options, board, &std::env::current_dir()?, &mut prompt)?;
    let board_path = create(&options.path, &selected)?;
    println!(
        "Created {} for {} using {} with executor = {:?}.",
        options.path.display(),
        selected.board.id,
        selected.runtime.framework(),
        selected.runtime.executor()
    );
    println!("Board definition: {board_path}. Run `weirdo build` from the project directory.");
    if selected.custom {
        println!("Check the board definition against your schematic before uploading.");
    }
    if selected.board.chip == "d121bbv" {
        println!("D121BBV has cross-build coverage only; hardware validation is pending.");
    }
    Ok(())
}

fn select<R: BufRead, W: Write>(
    options: &Options,
    board: Option<&str>,
    root: &Path,
    prompt: &mut Prompt<R, W>,
) -> Result<Selection> {
    // Validate explicit requests before prompting or creating any directories.
    ensure!(
        board.is_none() || (!options.custom && options.chip.is_none() && options.from.is_none()),
        "--board conflicts with --custom, --chip and --from"
    );
    ensure!(
        options.from.is_none() || options.custom,
        "--from requires --custom"
    );
    let mut custom = options.custom;
    let menu = board.is_none() && !custom;
    let mut board = board.map(str::to_owned);
    if board.is_none() && !custom {
        let mut choices: Vec<_> = BOARDS.iter().map(|b| b.name).collect();
        choices.push("Custom board...");
        let choice = prompt.choose(
            "Board",
            &choices,
            "select --board BOARD or --custom --chip CHIP",
        )?;
        if choice == BOARDS.len() {
            custom = true;
        } else {
            board = Some(BOARDS[choice].id.into());
        }
    }
    let board = if custom {
        custom_board(options, root, prompt)?
    } else {
        Board::load(board.as_deref().unwrap(), root)?
    };
    let runtime = if let Some(runtime) = options.runtime {
        runtime
    } else if weird_board_config::ag32::is_chip(&board.chip) && !menu {
        Runtime::Rust
    } else {
        let choices = if weird_board_config::ch32::is_chip(&board.chip) {
            vec![
                "Rust with Embassy (no_std, experimental)",
                "Rust without an executor (no_std, experimental)",
                "Arduino (experimental)",
            ]
        } else {
            vec![
                "Rust with Embassy (no_std)",
                "Rust without an executor (no_std)",
                "Arduino (experimental)",
                "MicroPython (experimental)",
            ]
        };
        let choice = prompt.choose(
            "Runtime",
            &choices,
            "select --runtime embassy, rust, arduino or micropython",
        )?;
        [
            Runtime::Embassy,
            Runtime::Rust,
            Runtime::Arduino,
            Runtime::Micropython,
        ][choice]
    };
    board.validate()?;
    ensure!(
        !weird_board_config::ch32::is_chip(&board.chip) || runtime != Runtime::Micropython,
        weird_board_config::ch32::MICROPYTHON_UNAVAILABLE
    );
    if weird_board_config::ag32::is_chip(&board.chip) {
        ensure!(
            runtime == Runtime::Rust || (board == Board::parse(weird_board_config::DIRETTA)?),
            "AG32 supports Rust, plus Embassy, Arduino and MicroPython on Diretta"
        );
    }
    Ok(Selection {
        board,
        custom,
        runtime,
    })
}

fn custom_board<R: BufRead, W: Write>(
    options: &Options,
    root: &Path,
    prompt: &mut Prompt<R, W>,
) -> Result<Board> {
    let mut copied = options
        .from
        .as_deref()
        .map(|b| Board::load(b, root))
        .transpose()?;
    let chip = match options
        .chip
        .as_deref()
        .or(copied.as_ref().map(|b| b.chip.as_str()))
    {
        Some(chip) => chip.to_owned(),
        None => {
            let n = prompt.choose(
                "Chip",
                &[
                    "D121BAV",
                    "D121BBV (cross-build only; hardware untested)",
                    "CH32X035G8U6, QFN28 (experimental)",
                    "CH32X035C8T6, LQFP48 (experimental)",
                    "AG32VF303KCU6, QFN32 (experimental, volatile SRAM)",
                ],
                "select --chip d121bav, d121bbv, ch32x035g8u6, ch32x035c8t6 or ag32vf303kcu6, or --from BOARD",
            )?;
            CHIPS[n].into()
        }
    };
    ensure!(CHIPS.contains(&chip.as_str()), "unsupported chip {chip}");
    // Optional copying is prompted only while interactively selecting a chip.
    // Fully specified commands never gain an extra prompt for optional fields.
    if options.chip.is_none() && options.from.is_none() {
        let matching: Vec<_> = BOARDS
            .iter()
            .filter(|b| Board::parse(b.definition).is_ok_and(|b| b.chip == chip))
            .collect();
        let mut choices = vec!["Minimal board; edit wiring from the schematic"];
        choices.extend(matching.iter().map(|b| b.name));
        let n = prompt.choose("Start from", &choices, "select --chip or --from")?;
        if n != 0 {
            copied = Some(Board::parse(matching[n - 1].definition)?);
        }
    }
    let mut board = if let Some(board) = copied {
        ensure!(
            board.chip == chip,
            "copied board uses {}; --chip {chip} does not match",
            board.chip
        );
        board
    } else {
        if weird_board_config::ch32::is_chip(&chip) {
            Board::parse(&format!(
                "schema = 1\nid = \"custom-board\"\nchip = {chip:?}\nrecovery = \"swd\"\n[console]\nperipheral = \"usb-cdc\"\nbaud = 115200\n[usb]\nvid = 0x1209\npid = 0x0001\nsupply_mv = 3300\n[upload]\nvid = 0x1209\npid = 0x0001\nreset = \"usb-cdc-1200\"\n",
            ))?
        } else if weird_board_config::ag32::is_chip(&chip) {
            Board::parse(&format!(
                "schema = 1\nid = \"custom-board\"\nchip = {chip:?}\nrecovery = \"swd\"\n[upload]\nreset = \"swd\"\n[console]\nperipheral = \"none\"\nbaud = 115200\n"
            ))?
        } else {
            Board::parse(&format!(
                "schema = 1\nid = \"custom-board\"\nchip = {chip:?}\n\n[upload]\nreset = \"manual-boot-reset\"\n\n[console]\nperipheral = \"uart0\"\ntx = \"PA0\"\nrx = \"PA1\"\nbaud = 115200\n"
            ))?
        }
    };
    board.id = "custom-board".into();
    Ok(board)
}

fn check_destination(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("checking project destination"),
        Ok(_) => bail!("destination already exists: {}", path.display()),
    }
}

fn create(path: &Path, selection: &Selection) -> Result<String> {
    create_with(path, selection, crate::sdk::export)
}

fn create_with(
    path: &Path,
    selection: &Selection,
    export: impl FnOnce(&Path) -> Result<()>,
) -> Result<String> {
    selection.board.validate()?;
    check_destination(path)?;
    let path = std::path::absolute(path)?;
    let parent = path.parent().context("project needs a parent directory")?;
    // Require a real parent, so cancellation/failure leaves no scaffolding behind.
    ensure!(
        parent.is_dir(),
        "parent directory does not exist: {}",
        parent.display()
    );
    let staging = tempfile::Builder::new()
        .prefix(".weirdo-init-")
        .tempdir_in(parent)?;
    let board_path = write_project(staging.path(), selection)?;
    if !selection.runtime.foreign() {
        export(&staging.path().join("vendor/weird-hal"))?;
    }
    publish(staging.path(), &path)
        .context("publishing project without replacing an existing destination")?;
    Ok(board_path)
}

fn publish(source: &Path, destination: &Path) -> Result<()> {
    // Ordinary Unix rename replaces an existing empty directory. Use an atomic
    // no-replace rename, including against a destination created while exporting.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE)?;
    }
    // Windows rename already refuses an existing destination.
    #[cfg(windows)]
    fs::rename(source, destination)?;
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (source, destination);
        bail!("atomic project creation is supported on Linux, macOS and Windows");
    }
    Ok(())
}

fn write_project(root: &Path, selection: &Selection) -> Result<String> {
    fs::create_dir(root.join("boards"))?;
    fs::create_dir(root.join("src"))?;
    let board_path = if selection.custom {
        "boards/custom.toml".into()
    } else {
        format!("boards/{}.toml", selection.board.id)
    };
    let ch32_comment = format!(
        "# {} custom board. Verify pins and independent SWD recovery.\n",
        selection.board.chip.to_ascii_uppercase()
    );
    let comment = if selection.custom && weird_board_config::ch32::is_chip(&selection.board.chip) {
        ch32_comment.as_str()
    } else if selection.custom && weird_board_config::ag32::is_chip(&selection.board.chip) {
        "# Verify the pin assignments and independent SWD recovery on your board.\n"
    } else if selection.custom {
        "# Verify wiring against the schematic before uploading.\n# Minimal scaffolds use the D121 ROM UART0 route; edit for your console.\n# USB hints are optional and identify the adapter, not the chip.\n"
    } else {
        "# Local board snapshot; SDK updates do not change this definition.\n"
    };
    let mut definition = toml::Value::try_from(&selection.board)?;
    let fields = definition.as_table_mut().unwrap();
    // Leave unused sections absent so the user can add them without duplicate
    // TOML tables. Defaults come from the SDK pinned in this same project.
    for (name, unused) in [
        ("upload", selection.board.upload == Default::default()),
        ("clocks", selection.board.clocks == Default::default()),
        ("psram", selection.board.psram == Default::default()),
        ("buses", selection.board.buses.is_empty()),
        ("pins", selection.board.pins.is_empty()),
    ] {
        if unused {
            fields.remove(name);
        }
    }
    fs::write(
        root.join(&board_path),
        format!("{comment}{}", toml::to_string_pretty(&definition)?),
    )?;
    if weird_board_config::ch32::is_chip(&selection.board.chip) {
        if selection.runtime == Runtime::Arduino {
            write_ch32_arduino_project(root, selection, &board_path)?;
        } else {
            write_ch32_project(root, selection, &board_path)?;
        }
        return Ok(board_path);
    }
    if weird_board_config::ag32::is_chip(&selection.board.chip) {
        write_ag32_project(root, selection, &board_path)?;
        return Ok(board_path);
    }
    if selection.runtime.foreign() {
        write_foreign_project(root, selection, &board_path)?;
        return Ok(board_path);
    }
    let project = format!(
        "schema = 1\ndefault_env = \"prototype\"\n\n[toolchain]\nversion = \"2026.10.31\"\n\n[env.prototype]\nboard = {board_path:?}\nexecutor = {:?}\nboot = \"d121-rom-sram\"\nmanifest_path = \"Cargo.toml\"\nbin = \"app\"\n\n[env.prototype.memory]\nstack_size = 4096\nheap_size = 0\n",
        selection.runtime.executor()
    );
    let (_, environment) = ProjectFile::parse(&project)?.select(None)?;
    weird_board_config::resolve(root, &environment)?;
    fs::write(root.join("weird.toml"), project)?;
    let (hal_feature, dependency, source) = match selection.runtime {
        Runtime::Embassy => (
            "embassy-time-driver",
            "embassy-executor = { version = \"0.10.0\", features = [\"platform-riscv32\", \"executor-thread\"] }\n",
            include_str!("templates/embassy.rs"),
        ),
        Runtime::Rust => ("rt", "", include_str!("templates/rust.rs")),
        Runtime::Arduino | Runtime::Micropython => {
            unreachable!("runtime checked before generation")
        }
    };
    let manifest = format!(
        include_str!("templates/Cargo.toml.txt"),
        chip = selection.board.chip,
        hal_feature = hal_feature,
        executor_dependency = dependency,
    );
    fs::write(root.join("Cargo.toml"), manifest)?;
    fs::create_dir_all(root.join(".cargo"))?;
    fs::write(
        root.join(".cargo/config.toml"),
        "[build]\ntarget = \"riscv32imac-unknown-none-elf\"\n\n[target.riscv32imac-unknown-none-elf]\nrunner = [\"weirdo\", \"--env\", \"prototype\", \"run\"]\n",
    )?;
    fs::write(root.join("src/main.rs"), source)?;
    fs::write(
        root.join("rust-toolchain.toml"),
        include_str!("../../../rust-toolchain.toml"),
    )?;
    fs::write(
        root.join("build.rs"),
        "fn main() {\n    weird_board_config::configure().expect(\"invalid board configuration\");\n}\n",
    )?;
    fs::write(root.join(".gitignore"), "/target/\n/.weirdo/\n")?;
    fs::write(
        root.join("README.md"),
        format!(
            "# Firmware application\n\nBoard: `{}`. Chip: `{}`. Executor: `{}`. Both Rust templates use `no_std`.\n\nEdit `{board_path}` for wiring and `weird.toml` for build settings.\nThe console example writes a message once per second; it does not initialize\nthe display or external memory.\n\n```sh\nweirdo board check {board_path}\nweirdo sync\nweirdo build\n# Enter download mode using the board's BOOT/RESET sequence.\nweirdo --port PORT run --initiate\n```\n\nUse `weirdo ports` to find PORT. This application runs in SRAM and leaves\nflash unchanged. ROM download uses UART0 PA0/PA1; application console wiring\ncomes from the board definition.\n\nThe SDK is pinned under `vendor/weird-hal` using relative Cargo paths.\nKeep Cargo.lock after the first build. Later Weirdo builds use `--locked`.\nUse `weirdo add NAME@VERSION` and `weirdo remove NAME` to edit Cargo.toml.\nAfter manual dependency edits, run `weirdo lock`, then `weirdo sync`.\n`weirdo tree` shows the selected firmware dependency graph.\n",
            selection.board.id,
            selection.board.chip,
            selection.runtime.executor()
        ),
    )?;
    Ok(board_path)
}

fn write_foreign_project(root: &Path, selection: &Selection, board_path: &str) -> Result<()> {
    let framework = selection.runtime.framework();
    let project = format!(
        include_str!("templates/foreign.toml.txt"),
        framework = framework,
        board_path = board_path,
    );
    let (name, config) = ProjectFile::parse(&project)?.select(None)?;
    let resolved = weird_board_config::resolve(root, &config)?;
    crate::foreign::validate(&crate::project::Project {
        root: root.into(),
        name,
        config,
        resolved,
    })?;
    fs::write(root.join("weird.toml"), project)?;
    let (file, source) = match selection.runtime {
        Runtime::Arduino => ("main.cpp", include_str!("templates/arduino.cpp")),
        Runtime::Micropython => ("main.py", include_str!("templates/micropython.py")),
        _ => unreachable!("foreign project selected"),
    };
    fs::write(root.join("src").join(file), source)?;
    fs::write(root.join(".gitignore"), "/target/\n/.weirdo/\n")?;
    fs::write(
        root.join("README.md"),
        format!(
            include_str!("templates/foreign-readme.md.txt"),
            framework = framework,
            chip = selection.board.chip,
            board = selection.board.id,
            board_path = board_path,
            source = file,
        ),
    )?;
    Ok(())
}

const CH32_CATALOG_LAYOUT: &str = "\n# The catalog board reserves no flash: the whole chip is application and data.\n[env.prototype.flash.application]\noffset = 0\nsize = 61440\n\n[env.prototype.flash.filesystem]\noffset = 61440\nsize = 2048\n";

/// Custom boards may carry factory calibration or update partitions, so their
/// scaffold claims only 28 KiB (40 KiB for LQFP48 Arduino, which needs it). Catalog boards have no reserved flash: they get
/// a 60 KiB application and a 2 KiB data partition for `board::storage`/LittleFS.
fn ch32_flash_layout(selection: &Selection) -> &'static str {
    let lqfp48 = weird_board_config::ch32::Package::of(&selection.board.chip)
        == Some(weird_board_config::ch32::Package::Lqfp48);
    if selection.custom && lqfp48 && selection.runtime == Runtime::Arduino {
        // The LQFP48 runtime always links I2C and SPI; its default sketch is about 32 KB.
        "\n# Reduce this to preserve existing partitions; the default sketch needs about 32 KiB.\n[env.prototype.flash.application]\noffset = 0\nsize = 40960\n"
    } else if selection.custom {
        "\n# Reduce this to preserve any existing calibration/update partitions.\n[env.prototype.flash.application]\noffset = 0\nsize = 28672\n"
    } else {
        CH32_CATALOG_LAYOUT
    }
}

fn write_ag32_project(root: &Path, selection: &Selection, board_path: &str) -> Result<()> {
    let diretta = selection.board == Board::parse(weird_board_config::DIRETTA)?;
    let embassy = selection.runtime == Runtime::Embassy;
    let executor = selection.runtime.executor();
    let python = selection.runtime == Runtime::Micropython;
    let saved = embassy || selection.runtime.foreign();
    let framework = selection.runtime.framework();
    let files = if selection.runtime.foreign() {
        "source_dir = \"src\"\n"
    } else {
        "manifest_path = \"Cargo.toml\"\nbin = \"app\"\n"
    };
    let boot = if python {
        "boot = \"ag32-usb-packed\"\n[env.prototype.memory]\nstack_size = 16384\n"
    } else if saved {
        "boot = \"ag32-usb\"\n"
    } else if diretta {
        ""
    } else {
        "boot = \"ag32-dap-sram\"\n"
    };
    let mut usb = String::new();
    if diretta {
        if !saved {
            usb.push_str(
                "\n# Remove this section to free the USB clock and use RESET for uploads.",
            );
        }
        usb.push_str("\n[env.prototype.fabric.cores.usb]\ncore = \"usb0\"\n");
    }
    if saved {
        usb.push_str(
            "\n[env.prototype.fabric.cores.lights]\ncore = \"gpio\"\npins = { p0 = \"IO18\" }\n",
        );
    }
    let examples = if saved {
        ""
    } else {
        "\n# FPGA cores, as fields of `board::init().fabric`. Library cores: blink, pwm, uart0.\n# [env.prototype.fabric.cores.led]\n# core = \"blink\"\n# pins = { out = \"IO18\" }\n#\n# [env.prototype.fabric.cores.console]\n# core = \"uart0\"\n# pins = { tx = \"U0_TX\", rx = \"U0_RX\" }\n"
    };
    let project = format!(
        "schema = 1\ndefault_env = \"prototype\"\n\n[toolchain]\nversion = \"{AG32_VERSION}\"\n\n[env.prototype]\nboard = {board_path:?}\nframework = \"{framework}\"\nexperimental = true\nexecutor = \"{executor}\"\n{files}{boot}{usb}{examples}"
    );
    let (_name, config) = ProjectFile::parse(&project)?.select(None)?;
    let resolved = weird_board_config::resolve(root, &config)?;
    ensure!(
        resolved.runtime == executor
            && resolved.boot
                == if python {
                    weird_board_config::ag32::BOOT_USB_PACKED
                } else if saved {
                    weird_board_config::ag32::BOOT_USB
                } else if diretta {
                    weird_board_config::ag32::BOOT_USB_SRAM
                } else {
                    weird_board_config::ag32::BOOT
                },
        "invalid AG32 project selection"
    );
    fs::write(root.join("weird.toml"), project)?;
    if python {
        fs::write(
            root.join("src/main.py"),
            include_str!("templates/diretta.py"),
        )?;
        fs::write(root.join(".gitignore"), "/target/\n/.weirdo/\n")?;
        fs::write(
            root.join("README.md"),
            include_str!("templates/diretta-micropython.md"),
        )?;
        return Ok(());
    }
    if selection.runtime == Runtime::Arduino {
        fs::write(
            root.join("src/main.cpp"),
            include_str!("templates/ch32-arduino.cpp"),
        )?;
        fs::write(root.join(".gitignore"), "/target/\n/.weirdo/\n")?;
        fs::write(
            root.join("README.md"),
            include_str!("templates/diretta-arduino.md"),
        )?;
        return Ok(());
    }
    let (feature, dependencies, source) = if embassy {
        (
            "embassy-time-driver",
            "embassy-executor = { version = \"0.10.0\", features = [\"platform-spin\", \"executor-thread\"] }\n",
            include_str!("templates/ag32-embassy.rs"),
        )
    } else {
        ("rt", "", include_str!("templates/ag32-rust.rs"))
    };
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\nexclude = [\"vendor/weird-hal\"]\n\n[features]\ndefault = [\"ag32vf303kcu6\"]\nag32vf303kcu6 = [\"weird-hal/ag32vf303kcu6\"]\n\n[dependencies]\n{dependencies}weird-hal = {{ path = \"vendor/weird-hal\", default-features = false, features = [\"ag32vf303kcu6\", \"{feature}\"] }}\n\n[build-dependencies]\nweird-board-config = {{ path = \"vendor/weird-hal/crates/weird-board-config\" }}\n\n[profile.release]\nopt-level = \"s\"\nlto = true\ncodegen-units = 1\ndebug = 2\npanic = \"abort\"\n"
    );
    fs::write(root.join("Cargo.toml"), manifest)?;
    fs::write(root.join("src/main.rs"), source)?;
    fs::write(
        root.join("build.rs"),
        "fn main() { weird_board_config::configure().expect(\"invalid board configuration\"); }\n",
    )?;
    fs::create_dir_all(root.join(".cargo"))?;
    fs::write(
        root.join(".cargo/config.toml"),
        if embassy {
            format!("[build]\ntarget = {:?}\n", resolved.target())
        } else {
            format!(
                "[build]\ntarget = \"{target}\"\n\n[target.{target}]\nrunner = [\"weirdo\", \"--env\", \"prototype\", \"run\", \"--no-monitor\"]\n",
                target = resolved.target()
            )
        },
    )?;
    fs::write(root.join(".gitignore"), "/target/\n/.weirdo/\n")?;
    let readme = if embassy {
        include_str!("templates/diretta-embassy.md").to_owned()
    } else if diretta {
        include_str!("templates/diretta.md").to_owned()
    } else {
        format!(
            "# AG32 Rust application\n\nEdit `{board_path}` for wiring and `weird.toml` for FPGA cores.\n\nRun `weirdo run --no-monitor` through a CMSIS-DAP probe. Reset clears the SRAM program. To save it, set `boot = \"ag32-flash\"` and run `weirdo flash`. Set up independent SWD recovery first.\n\nSee the [AG32 guide](https://docs.weirdware.net/hal/board-files/#ag32-boards).\n"
        )
    };
    fs::write(root.join("README.md"), readme)?;
    Ok(())
}

fn ch32_arduino_manifest(board_path: &str, layout: &str) -> String {
    format!(
        "schema = 1\ndefault_env = \"prototype\"\n\n[toolchain]\nversion = \"2026.11.02\"\n\n[env.prototype]\nboard = {board_path:?}\nframework = \"arduino\"\nexperimental = true\nexecutor = \"none\"\nboot = \"ch32-internal-flash\"\nsource_dir = \"src\"\nfeatures = []\n{}",
        layout
    )
}

/// Standalone Chiare commands use the same layout as the default sketch.
/// Do not apply a factory image or inherit another CH32 board's settings.
pub fn chiare_project() -> Result<crate::project::Project> {
    let root = std::env::current_dir()?;
    let manifest = ch32_arduino_manifest("chiare", CH32_CATALOG_LAYOUT);
    let (name, config) = ProjectFile::parse(&manifest)?.select(None)?;
    let resolved = weird_board_config::resolve(&root, &config)?;
    Ok(crate::project::Project {
        root,
        name,
        config,
        resolved,
    })
}

fn write_ch32_arduino_project(root: &Path, selection: &Selection, board_path: &str) -> Result<()> {
    ensure!(
        selection.board.usb.is_some() && selection.board.console.peripheral == "usb-cdc",
        "CH32 Arduino uses the USB CDC console; configure [usb] and a usb-cdc console in the source board definition"
    );
    let project = ch32_arduino_manifest(board_path, ch32_flash_layout(selection));
    let (name, config) = ProjectFile::parse(&project)?.select(None)?;
    let resolved = weird_board_config::resolve(root, &config)?;
    crate::foreign::validate(&crate::project::Project {
        root: root.into(),
        name,
        config,
        resolved,
    })?;
    fs::write(root.join("weird.toml"), project)?;
    fs::write(
        root.join("src/main.cpp"),
        include_str!("templates/ch32-arduino.cpp"),
    )?;
    fs::write(root.join(".gitignore"), "/target/\n/.weirdo/\n")?;
    fs::write(
        root.join("README.md"),
        format!(
            "# Arduino application (experimental)\n\nBoard: `{}`. Chip: `{}`. Edit `src/main.cpp`, `{board_path}` for wiring and\n`weird.toml` for the flash budget. The sketch echoes USB serial input and\nblinks the board's `status_led` pin when one is named.\n\n```sh\nweirdo sync\nweirdo build\nweirdo --port PORT flash --initiate\n```\n\n`Serial` is the USB CDC console; output is discarded while no terminal is\nopen. Named board pins are available as `WEIRD_PIN_<ROLE>` pad numbers\n(port * 32 + pin). GPIO, timing, the watchdog, `weird::Uart`, analogRead,\nanalogWrite, attachInterrupt and `weird::Storage` are implemented.{buses}\nThe USB interrupt keeps 1200-baud ROM entry available while the sketch runs.\nA panic or CPU trap resets the chip; the third consecutive crash enters ROM\nISP so it can be reflashed. Keep PC18/PC19 available for SWD recovery.\n",
            selection.board.id,
            selection.board.chip,
            buses = if weird_board_config::ch32::Package::of(&selection.board.chip)
                == Some(weird_board_config::ch32::Package::Lqfp48)
            {
                "\n`Wire` (I2C1, also as a `begin(address)` target) and `SPI` (SPI1 on\nPA5/PA7/PA6 or PA11/PA10/PA9) are available; they default to the board's\n`[buses.i2c1]` and `[spi.spi1]` routes when declared."
            } else {
                "\nQFN28 has no usable I2C route; SPI returns WEIRD_NOT_SUPPORTED."
            }
        ),
    )?;
    Ok(())
}

fn write_ch32_project(root: &Path, selection: &Selection, board_path: &str) -> Result<()> {
    ensure!(
        !selection.runtime.foreign(),
        "CH32 foreign runtimes are unavailable"
    );
    ensure!(
        selection.board.usb.is_some(),
        "CH32 templates include USB from startup; configure [usb] and a usb-cdc console in the source board definition"
    );
    let chip = &selection.board.chip;
    let part = chip.to_ascii_uppercase();
    let layout_note = if selection.custom {
        "The initial application partition is conservatively limited to 28 KiB; check\nyour existing firmware's layout before changing it."
    } else {
        "The catalog board reserves no flash: `weird.toml` assigns 60 KiB to the\napplication and the last 2 KiB to `board::storage`."
    };
    fs::write(
        root.join("weird.toml"),
        format!(
            "schema = 1\ndefault_env = \"prototype\"\n\n[toolchain]\nversion = \"2026.11.02\"\n\n[env.prototype]\nboard = {board_path:?}\nframework = \"rust\"\nexperimental = true\nexecutor = {:?}\nboot = \"ch32-internal-flash\"\nmanifest_path = \"Cargo.toml\"\nbin = \"app\"\n{}",
            selection.runtime.executor(),
            ch32_flash_layout(selection)
        ),
    )?;
    let (feature, dependency, source) = if selection.runtime == Runtime::Embassy {
        (
            "embassy-time-driver",
            "embassy-executor = { version = \"0.10.0\", features = [\"platform-spin\", \"executor-thread\"] }\n",
            include_str!("templates/ch32-embassy.rs"),
        )
    } else {
        ("rt", "", include_str!("templates/ch32-rust.rs"))
    };
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\nexclude = [\"vendor/weird-hal\"]\n\n[features]\ndefault = [{chip:?}]\n{chip} = [\"weird-hal/{chip}\"]\n\n[dependencies]\nweird-hal = {{ path = \"vendor/weird-hal\", default-features = false, features = [{feature:?}, \"usb\", \"panic-handler\"] }}\n{dependency}\n[build-dependencies]\nweird-board-config = {{ path = \"vendor/weird-hal/crates/weird-board-config\" }}\n\n[profile.release]\nopt-level = \"s\"\nlto = true\ncodegen-units = 1\ndebug = 2\n"
        ),
    )?;
    fs::write(root.join("src/main.rs"), source)?;
    fs::write(
        root.join("build.rs"),
        "fn main() { weird_board_config::configure().expect(\"invalid board configuration\"); }\n",
    )?;
    fs::write(root.join(".gitignore"), "/target/\n/.weirdo/\n")?;
    fs::create_dir_all(root.join(".cargo"))?;
    fs::write(
        root.join(".cargo/config.toml"),
        "[build]\ntarget = \"riscv32imc-unknown-none-elf\"\n\n[target.riscv32imc-unknown-none-elf]\nrunner = [\"weirdo\", \"--env\", \"prototype\", \"flash\"]\n",
    )?;
    fs::write(
        root.join("README.md"),
        format!(
            "# CH32 Rust application\n\nExperimental {part} project using upstream ch32-hal and QingKe startup.\nEdit `{board_path}` for wiring and `weird.toml` for memory reservations.\nThe template initializes the 48 MHz internal clock and interrupt-driven USB\nCDC. It echoes terminal input and enters ROM ISP when opened at 1200 baud.\nA panic or CPU trap resets the chip and is reported on the next connection;\nthe third consecutive crash enters ROM ISP instead, so it can be reflashed.\nVerify `[usb].supply_mv` against the MCU supply, and use your allocated VID/PID\nfor distribution. The scaffold uses development-only pid.codes test IDs.\nAdd your application using `weird_hal::chip` peripherals.\n\n```sh\nweirdo sync\nweirdo build\n# Enter the hardware ROM ISP loader first.\nweirdo info\nweirdo flash\n```\n\nFlashing replaces the application in internal flash. It is not a RAM upload.\nKeep PC18/PC19 available for SWD and establish a working WCH-Link recovery path\nbefore replacing firmware. `recovery = 'swd'` describes the wiring; it does not\nprove that a programmer is connected. USB ISP cannot back up code flash.\n{layout_note}\n\nUse `weirdo flash --initiate` to request ROM ISP from a running CDC application.\nThe USB interrupt services recovery even if the application stops polling.\nIt cannot recover erased firmware or code that disables interrupts. The driver\nis experimental and still needs physical qualification before deployment.\n\nUse `--device UID` to select among multiple native USB ISP devices. A USB serial\nnumber is not a chip UID. Cargo runner integration invokes persistent `flash`.\nThe SDK is stored in `vendor/weird-hal`; commit Cargo.lock after the first build.\n"
        ),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
