mod backends;
mod built;
mod compare;
mod deploy;
mod device_lock;
mod flash;
mod foreign;
mod init;
mod libraries;
mod pioc;
mod project;
mod prove;
mod provision;
mod sdk;
mod serial;
mod sim;
mod symbols;
mod terminal;
mod toolchain;

use anyhow::{Context, Result, ensure};
use backends::{Loader, d121::D121};
use clap::Parser;
use project::Project;
use std::{collections::BTreeMap, fs, io::Write, path::PathBuf};

use weirdo_core::{
    BoardCommand, CacheCommand, Cli, Command, FlashConnection, InfoCommand, PiocCommand,
    fabric::{blocks, format},
};

fn port(cli: &Cli, project: &Project, board: &project::Board) -> Result<String> {
    if let Some(path) = cli.port.as_ref().or(project.config.upload.port.as_ref()) {
        return Ok(path.clone());
    }
    // Older firmware shares development USB IDs. Only auto-select the
    // configured product when the upload hints describe the running firmware.
    // A port or serial override can still select a previous firmware version.
    let product = board
        .usb
        .as_ref()
        .filter(|usb| Some(usb.vid) == board.upload.vid && Some(usb.pid) == board.upload.pid)
        .and_then(|usb| usb.product.as_deref());
    let ports = serial::ports()?;
    if board.id == "chiare" && product == Some("Chiare") {
        let mut matches = ports.iter().filter(|p| matches!(&p.port_type,
            serialport::SerialPortType::UsbPort(u) if backends::ch32::application(board,u)
                && project.config.upload.serial.as_ref().is_none_or(|s|u.serial_number.as_ref()==Some(s))));
        if let Some(port) = matches.next() {
            anyhow::ensure!(
                matches.next().is_none(),
                "Multiple Chiare boards. Select one with --port PATH"
            );
            return Ok(port.port_name.clone());
        }
    }
    serial::choose(
        &ports,
        board.upload.vid.ok_or_else(|| {
            anyhow::anyhow!("board has no USB hints; select --port from `weirdo ports`")
        })?,
        board.upload.pid.unwrap(),
        project.config.upload.serial.as_deref(),
        product,
    )
}
fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}
fn aria_info_only(cli: &Cli) -> Result<()> {
    ensure!(
        matches!(
            cli.command,
            Command::Info {
                initiate: false,
                command: None
            }
        ) && cli.port.is_none()
            && cli.device.is_none()
            && cli.environment.is_none(),
        "Aria currently supports only `weirdo --board aria info` with manual BOOT entry"
    );
    Ok(())
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let _station = match &cli.command {
        Command::Bootloader { install: true } => Some(device_lock::acquire("diretta")?),
        Command::Provision(_) => Some(device_lock::acquire("wch")?),
        Command::Info { .. } if cli.board.as_deref() == Some("aria") => {
            Some(device_lock::acquire("wch")?)
        }
        _ => None,
    };
    match &cli.command {
        Command::Bootloader { install } => {
            ensure!(
                cli.board.as_deref() == Some("diretta")
                    && cli.environment.is_none()
                    && cli.port.is_none()
                    && cli.device.is_none(),
                "use `weirdo --board diretta bootloader` without --env, --device or --port"
            );
            return backends::ag32_usb::bootloader(*install);
        }
        _ if cli.board.as_deref() == Some("aria") => {
            aria_info_only(&cli)?;
            return backends::wch::identify_aria();
        }
        Command::Libraries(command) => {
            ensure!(
                cli.board.is_none() && cli.port.is_none(),
                "library commands do not use --board or --port; select --env instead"
            );
            return libraries::run(
                command,
                cli.environment.as_deref(),
                &std::env::current_dir()?,
            );
        }
        Command::Init(options) => {
            ensure!(
                cli.environment.is_none() && cli.port.is_none(),
                "init does not use --env or --port; select --board and --runtime"
            );
            return init::run(options, cli.board.as_deref());
        }
        Command::Board {
            command: BoardCommand::Check { board },
        } => {
            let board = project::Board::load(board, &std::env::current_dir()?)?;
            println!(
                "Valid: {} / {}; Rust target {}. Logical pin routes checked; verify package bonding and PCB wiring against the schematic.",
                board.id,
                board.chip,
                board.target()
            );
            return Ok(());
        }
        Command::Board {
            command: BoardCommand::List,
        } => {
            for entry in weird_board_config::BOARDS {
                let b = project::Board::parse(entry.definition)?;
                let (ram_run, entry) = if weird_board_config::ch32::is_chip(&b.chip) {
                    (
                        "no",
                        "USB ISP. `weirdo flash` asks Weirdo firmware to enter it over 1200 baud; otherwise hold BOOT while connecting USB.",
                    )
                } else if weird_board_config::ag32::is_chip(&b.chip) {
                    (
                        "yes",
                        "USB-C. Double-tap RESET when prompted. Use run to try a program or flash to save it.",
                    )
                } else {
                    ("yes", reset())
                };
                let serial = if weird_board_config::ag32::is_chip(&b.chip) {
                    "uart0"
                } else {
                    "yes"
                };
                let flash = "yes";
                let debugger = if weird_board_config::ag32::is_chip(&b.chip) {
                    "yes"
                } else {
                    "no"
                };
                println!(
                    "{}  chip={}  ram-run={ram_run}  serial-terminal={serial}  flash={flash}  debugger={debugger}\n  {entry}",
                    b.id, b.chip
                );
            }
            return Ok(());
        }
        Command::Build { list: true, .. } => {
            for e in project::EXAMPLES {
                println!("{}", e.name);
            }
            return Ok(());
        }
        Command::Cache {
            command: CacheCommand::Prune,
        } => {
            ensure!(
                cli.environment.is_none() && cli.board.is_none() && cli.port.is_none(),
                "cache prune covers every project; it does not use --env, --board or --port"
            );
            return toolchain::prune();
        }
        Command::Chipdb { args } => {
            ensure!(
                cli.environment.is_none()
                    && cli.board.is_none()
                    && cli.port.is_none()
                    && cli.device.is_none(),
                "chipdb uses a source checkout and does not take project or connection options"
            );
            // Execute only the embedded reader, never code from the selected checkout.
            let status = std::process::Command::new("python3")
                .args(["-I", "-c", include_str!("chipdb.py")])
                .args(args)
                .status()
                .context("chipdb needs Python 3.11 or newer with sqlite3")?;
            std::process::exit(status.code().unwrap_or(1));
        }
        Command::Sim {
            testbench,
            waves,
            coverage,
            built: false,
            ..
        } => {
            ensure!(
                cli.environment.is_none() && cli.board.is_none() && cli.port.is_none(),
                "sim needs no board; it does not use --env, --board or --port"
            );
            return sim::run(testbench.as_deref(), *waves, *coverage);
        }
        Command::Fmt { files, check } => {
            let read =
                |path: &str| fs::read_to_string(path).with_context(|| format!("reading {path}"));
            let mut texts = BTreeMap::new();
            for path in files {
                texts.insert(path.clone(), read(path)?);
            }
            let mut root = PathBuf::new();
            if files.is_empty() {
                let project = Project::discover(cli.environment.as_deref(), cli.board.as_deref())?;
                root = project.root;
                for (path, bytes) in sim::project_files(&root) {
                    if format::is_formatted(&path) {
                        let text = String::from_utf8(bytes);
                        texts.insert(
                            path.clone(),
                            text.with_context(|| format!("{path} is no text"))?,
                        );
                    }
                }
            }
            let (changes, message) = format::files(&texts, *check)?;
            for (path, text) in changes {
                fs::write(root.join(path), text)?;
            }
            println!("{message}");
            return Ok(());
        }
        Command::Block { name } => {
            let Some(name) = name else {
                print!("{}", blocks::list());
                return Ok(());
            };
            let block = blocks::find(name)?;
            let project = Project::discover(cli.environment.as_deref(), cli.board.as_deref())?;
            ensure!(
                project.resolved.board.chip == "ag32vf303kcu6",
                "only Diretta has an FPGA for this block"
            );
            let path = project.root.join(block.path());
            ensure!(!path.exists(), "{} already exists", block.path());
            fs::create_dir_all(project.root.join("fabric"))?;
            fs::write(&path, block.text)?;
            println!("Wrote {}\n\n{}", block.path(), block.example().trim_end());
            return Ok(());
        }
        Command::Pioc { command } => {
            ensure!(
                cli.environment.is_none() && cli.board.is_none() && cli.port.is_none(),
                "pioc commands work on files; they do not use --env, --board or --port"
            );
            match command {
                PiocCommand::Asm {
                    source,
                    format,
                    name,
                    output,
                } => {
                    let bytes = pioc::assemble(source, *format, name.as_deref())?;
                    match output {
                        Some(path) => fs::write(path, bytes)?,
                        None => std::io::stdout().write_all(&bytes)?,
                    }
                }
                PiocCommand::Sim {
                    source,
                    program,
                    waves,
                } => pioc::simulate(source, program.as_deref(), *waves)?,
                PiocCommand::Disasm { input } => print!("{}", pioc::disassemble(input)?),
            }
            return Ok(());
        }
        Command::Provision(options) => {
            ensure!(
                cli.environment.is_none() && cli.port.is_none() && cli.device.is_none(),
                "provision uses the SDK's factory firmware and finds each board itself; it accepts --board but not --env, --port or --device"
            );
            return provision::run(options, cli.board.as_deref());
        }
        Command::Ports => {
            for p in serial::ports()? {
                match p.port_type {
                    serialport::SerialPortType::UsbPort(u) => println!(
                        "{}  USB {:04x}:{:04x}  serial={}  {}",
                        p.port_name,
                        u.vid,
                        u.pid,
                        u.serial_number.as_deref().unwrap_or("-"),
                        u.product.as_deref().unwrap_or("")
                    ),
                    _ => println!("{}  other", p.port_name),
                }
            }
            backends::wch::list_ports()?;
            return Ok(());
        }
        _ => (),
    }
    let diretta = cli.board.as_deref() == Some("diretta");
    let chiare = cli.board.as_deref() == Some("chiare");
    let board_only = matches!(cli.command, Command::Erase { .. })
        || (chiare
            && matches!(
                cli.command,
                Command::Monitor { .. }
                    | Command::Info { .. }
                    | Command::Flash { image: Some(_), .. }
                    | Command::Board {
                        command: BoardCommand::Config,
                    }
            ))
        || (diretta && matches!(cli.command, Command::Info { .. }));
    let mut project = if board_only
        && cli.environment.is_none()
        && !weird_board_config::discover(&std::env::current_dir()?)?
            .0
            .join("weird.toml")
            .is_file()
    {
        if diretta {
            backends::ag32_usb::board_project()?
        } else if chiare {
            init::chiare_project()?
        } else {
            provision::station_project(
                Some(cli.board.as_deref().unwrap_or(provision::STATION_BOARD)),
                Some(provision::STATION_BOARD),
            )?
        }
    } else {
        Project::discover(cli.environment.as_deref(), cli.board.as_deref())?
    };
    use weird_board_config::ag32::{BOOT_FLASH, BOOT_USB, BOOT_USB_SRAM};
    // The CLI passes the resolved layout to both the linker and the ELF checker.
    // Keep the project's on-disk settings intact, including for Cargo's runner.
    if project.resolved.boot == weird_board_config::ag32::BOOT_USB_PACKED
        || (project.resolved.boot == BOOT_USB
            && project.config.framework != weird_board_config::Framework::Rust)
    {
        ensure!(
            !matches!(cli.command, Command::Run { .. }),
            "use weirdo flash for this runtime. The temporary slot is only 8 KiB"
        );
    } else if matches!(project.resolved.boot.as_str(), BOOT_USB | BOOT_USB_SRAM) {
        let layout = match cli.command {
            Command::Run { .. } => Some(BOOT_USB_SRAM),
            Command::Flash { .. } => Some(BOOT_USB),
            _ => None,
        };
        if let Some(layout) = layout {
            project.resolved.boot = layout.into();
            project.resolved.validate()?;
        }
    }
    if let Command::Build { debug: true, .. } | Command::Flash { debug: true, .. } = cli.command {
        project.debug()?;
    }
    let board = &project.resolved.board;
    let family = if weird_board_config::ch32::is_chip(&board.chip) {
        "chiare"
    } else if weird_board_config::ag32::is_chip(&board.chip) {
        "diretta"
    } else {
        "d121"
    };
    if matches!(
        cli.command,
        Command::Board {
            command: BoardCommand::Config
        }
    ) && std::env::var("WEIRDO_OUTPUT").as_deref() == Ok("json-v1")
    {
        println!(
            "{}",
            serde_json::json!({"version":1,"event":"project","board":board.id,"chip":board.chip,
        "target":family,"boot":project.resolved.boot,"framework":project.config.framework,"executor":project.config.runtime,
        "environment":project.name,"usb":board.usb})
        );
        return Ok(());
    }
    let _device = match &cli.command {
        Command::Deploy(_)
        | Command::Fs(_)
        | Command::Run { .. }
        | Command::Flash { .. }
        | Command::Monitor { .. }
        | Command::Info { .. }
        | Command::Erase { .. }
        | Command::Dump { .. }
        | Command::OptionBytes { .. } => Some(device_lock::acquire(if family == "chiare" {
            "wch"
        } else {
            family
        })?),
        _ => None,
    };
    if matches!(
        cli.command,
        Command::Flash {
            replace_bootloader: true,
            ..
        }
    ) {
        ensure!(
            board.id == "diretta" && project.resolved.boot == BOOT_FLASH,
            "--replace-bootloader requires a Diretta ag32-flash environment"
        );
    }
    if matches!(cli.command, Command::Erase { all: true, .. }) {
        ensure!(
            board.id == "diretta" && weird_board_config::ag32::is_chip(&board.chip),
            "--all is only available for Diretta"
        );
    }
    if weird_board_config::ch32::is_chip(&board.chip) && ch32_command(&cli, &project)? {
        return Ok(());
    }
    if weird_board_config::ag32::is_chip(&board.chip) && ag32_command(&cli, &project)? {
        return Ok(());
    }
    ensure!(
        cli.device.is_none() || weird_board_config::ch32::is_chip(&board.chip),
        "--device is only for native WCH USB ISP; AG32 probe selection is not implemented"
    );
    match &cli.command {
        Command::Fs(options) => {
            let path = port(&cli, &project, board)?;
            deploy::files::run(&project, options, &path)?;
        }
        Command::Deploy(options) => {
            let files = deploy::prepare(&project, options)?;
            let path = port(&cli, &project, board)?;
            deploy::run(&project, options, files, &path)?;
        }
        Command::Board {
            command: BoardCommand::Config,
        } => println!("{}", toml::to_string_pretty(&project.resolved)?),
        Command::Board {
            command: BoardCommand::Linker { output },
        } => {
            ensure!(
                project.config.framework == weird_board_config::Framework::Rust,
                "foreign projects use separate loader and application linkers; exporting a custom linker is not supported yet"
            );
            let script = weird_board_config::generate::resolved_linker(&project.resolved)?;
            if let Some(path) = output {
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)?;
                file.write_all(script.as_bytes())?;
            } else {
                print!("{script}");
            }
        }
        Command::Build { example, .. } => {
            let artifact = project::build(&project, example.as_deref())?;
            if std::env::var("WEIRDO_OUTPUT").as_deref() == Ok("json-v1") {
                println!(
                    "{}",
                    serde_json::json!({
                        "version": 1, "event": "artifact", "path": artifact,
                        "board": project.resolved.board.id, "target":family, "boot": project.resolved.boot,
                        "environment": project.name,
                    })
                );
            }
        }
        Command::Prove { file, clocks, json } => {
            let tools = toolchain::Tools::ensure(
                &project.root,
                &project.config.toolchain,
                project.config.framework,
                false,
            )?;
            let fabric = project.resolved.fabric.as_ref();
            prove::run(
                &project.root,
                &tools,
                fabric,
                file.as_deref(),
                *clocks,
                *json,
            )?;
        }
        Command::Sim {
            testbench, json, ..
        } => {
            let tools = toolchain::Tools::ensure(
                &project.root,
                &project.config.toolchain,
                project.config.framework,
                false,
            )?;
            let fabric = project.resolved.fabric.as_ref();
            built::run(&project.root, &tools, fabric, testbench.as_deref(), *json)?;
        }
        Command::Compare { recording, json } => {
            let tools = toolchain::Tools::ensure(
                &project.root,
                &project.config.toolchain,
                project.config.framework,
                false,
            )?;
            compare::run(&project.root, &tools, &project.resolved, recording, *json)?;
        }
        Command::Circuit { json } => {
            let tools = toolchain::Tools::ensure(
                &project.root,
                &project.config.toolchain,
                project.config.framework,
                false,
            )?;
            let report =
                backends::ag32::report(&tools, &project::output(&project), &project.resolved)?;
            if *json {
                println!("{}", serde_json::to_string(&report)?);
            } else {
                print!("{}", report.text());
            }
        }
        Command::Flash {
            image,
            bin,
            connection,
            ..
        } => {
            ensure!(
                *bin || project.resolved.boot == "d121-spi-nor",
                "flash requires boot='d121-spi-nor'; select a persistent environment with --env"
            );
            let image = match image {
                Some(path) => path.clone(),
                None => project::build(&project, None)?,
            };
            if !bin && project.config.framework != weird_board_config::Framework::Rust {
                let application = foreign::prepare(&project, &project::read_image(&image)?)?;
                let stage = foreign::persistent_loader(&project)?;
                flash_session(
                    &cli,
                    &project,
                    connection,
                    FlashOperation::Application {
                        loader: &stage,
                        application: &application,
                    },
                )?;
                return Ok(());
            }
            let bytes = if *bin {
                flash::read_dump(&image, &project)?
            } else {
                ensure!(
                    project.resolved.boot == "d121-spi-nor",
                    "flash requires boot='d121-spi-nor' and its early recovery hook"
                );
                let bytes = project::prepare(&project, &project::read_image(&image)?)?;
                ensure!(
                    bytes.len() <= 0x20000,
                    "image exceeds D121 primary boot slot"
                );
                bytes
            };
            flash_session(&cli, &project, connection, FlashOperation::Program(&bytes))?;
        }
        Command::Info {
            command:
                Some(InfoCommand::Flash {
                    connection,
                    set_baud,
                }),
            ..
        } => {
            ensure!(
                set_baud.is_none_or(|b| [115200, 460800, 921600].contains(&b)),
                "unsupported agent baud"
            );
            ensure!(board.nor.is_some(), "board has no NOR profile");
            let bytes = if connection.attach {
                None
            } else {
                Some(flash::agent_image(&project)?)
            };
            let path = port(&cli, &project, board)?;
            let mut link = serial::Connection::open(
                &path,
                if connection.attach {
                    connection.baud
                } else {
                    115200
                },
            )?;
            if let Some(bytes) = bytes {
                flash::upload(&mut link, &bytes, connection.initiate)?;
            }
            let mut agent = flash::Agent::attach(&mut link)?;
            if !connection.attach && connection.baud != 115200 {
                agent.set_baud(connection.baud)?;
            }
            if let Some(baud) = set_baud {
                agent.set_baud(*baud)?;
            }
            println!(
                "NOR {:02x?}, {} bytes, sector {} bytes, agent v2",
                agent.id,
                agent.profile.capacity(),
                agent.profile.erase_size()
            );
        }
        Command::Dump { output, connection } => {
            flash_session(&cli, &project, connection, FlashOperation::Dump(output))?
        }
        Command::Erase { .. } => anyhow::bail!(
            "erase is for CH32 boards over USB ISP; {} has no erase command",
            board.chip
        ),
        Command::OptionBytes { .. } => anyhow::bail!(
            "option-bytes is for CH32X035 boards over USB ISP; {} has no option-byte support",
            board.chip
        ),
        Command::Monitor { baud, monitor } => {
            let baud = baud.unwrap_or(board.console.baud);
            let path = port(&cli, &project, board)?;
            eprintln!("{} on {path} at {baud} baud", board.id);
            let mut connection = serial::Connection::open(&path, baud)?;
            terminal::monitor(
                &mut connection,
                monitor.seconds,
                monitor.log.as_deref(),
                monitor.no_input,
                monitor.elf.as_deref(),
            )?;
        }
        Command::Info {
            initiate,
            command: None,
        } => {
            let path = port(&cli, &project, board)?;
            eprintln!("{} on {path}. {}", board.id, reset());
            let mut connection = serial::Connection::open(&path, 115200)?;
            let mut loader = loader(board, &mut connection);
            loader.connect(*initiate)?;
            let info = loader.info()?;
            println!(
                "{}\nBoot stage: {}\nProfile: {} / {}",
                info.description, info.boot_stage, board.id, board.chip
            );
        }
        Command::Run {
            image,
            example,
            initiate,
            no_monitor,
            monitor,
        } => {
            if let Some(log) = &monitor.log {
                ensure!(!log.exists(), "log already exists: {}", log.display());
            }
            let path = match image {
                Some(path) => path.clone(),
                None => project::build(&project, example.as_deref())?,
            };
            let foreign = project.config.framework != weird_board_config::Framework::Rust;
            let input = project::read_image(&path)?;
            let bytes = if foreign {
                foreign::prepare(&project, &input)?
            } else {
                project::prepare(&project, &input)?
            };
            // Build and validate both stages before opening the serial port.
            let stage = if foreign {
                Some(foreign::loader(&project)?)
            } else {
                None
            };
            ensure!(
                *no_monitor || board.uart() == 0,
                "console uses another UART; use --no-monitor and attach `weirdo monitor --port ...` to that UART separately"
            );
            let port = port(&cli, &project, board)?;
            eprintln!("{} on {port}. {}", board.id, reset());
            let mut connection = serial::Connection::open(&port, 115200)?;
            {
                let mut backend = loader(board, &mut connection);
                backend.connect(*initiate)?;
                backend.run_ram(stage.as_deref().unwrap_or(&bytes))?;
            }
            if foreign {
                connection.port.set_baud_rate(115200)?;
                foreign::upload(&mut *connection.port, &bytes)?;
            }
            if !no_monitor {
                connection.port.set_baud_rate(board.console.baud)?;
                terminal::monitor(
                    &mut connection,
                    monitor.seconds,
                    monitor.log.as_deref(),
                    monitor.no_input,
                    monitor
                        .elf
                        .as_deref()
                        .or_else(|| input.starts_with(b"\x7fELF").then_some(path.as_path())),
                )?;
            }
        }
        Command::Ports
        | Command::Bootloader { .. }
        | Command::Provision(_)
        | Command::Chipdb { .. }
        | Command::Pioc { .. }
        | Command::Block { .. }
        | Command::Fmt { .. }
        | Command::Cache { .. }
        | Command::Libraries(_)
        | Command::Init(_)
        | Command::Board {
            command: BoardCommand::List | BoardCommand::Check { .. },
        } => unreachable!(),
    }
    Ok(())
}
enum FlashOperation<'a> {
    Dump(&'a std::path::Path),
    Program(&'a [u8]),
    Application {
        loader: &'a [u8],
        application: &'a [u8],
    },
}
fn flash_session(
    cli: &Cli,
    project: &Project,
    options: &FlashConnection,
    operation: FlashOperation<'_>,
) -> Result<()> {
    ensure!(
        [115200, 460800, 921600].contains(&options.baud),
        "supported flash baud: 115200, 460800, 921600"
    );
    if let FlashOperation::Dump(path) = &operation {
        ensure!(!path.exists(), "backup already exists: {}", path.display());
    }
    ensure!(
        project.resolved.board.nor.is_some(),
        "board must declare its NOR wiring and device profile"
    );
    let agent = if options.attach {
        None
    } else {
        Some(flash::agent_image(project)?)
    };
    let path = port(cli, project, &project.resolved.board)?;
    let mut link =
        serial::Connection::open(&path, if options.attach { options.baud } else { 115200 })?;
    if let Some(bytes) = agent {
        eprintln!("{}", reset());
        flash::upload(&mut link, &bytes, options.initiate)?;
    }
    eprintln!("Querying flash agent");
    let mut agent = flash::Agent::attach(&mut link)?;
    eprintln!("Detected NOR {:02x?}", agent.id);
    if !options.attach && options.baud != 115200 {
        eprintln!("Switching flash transport to {} baud", options.baud);
        agent.set_baud(options.baud)?;
        eprintln!("Flash baud handshake passed");
    }
    match operation {
        FlashOperation::Application {
            loader,
            application,
        } => {
            let layout = project
                .resolved
                .flash
                .as_ref()
                .context("missing flash partitions")?;
            eprintln!(
                "Programming first stage at 0 and application at {:#x}; filesystem and secondary ROM slot are preserved",
                layout.application.offset
            );
            agent.program_application(layout, loader, application)?;
            println!("Flash verified. Tap RESET without BOOT to boot it.");
        }
        FlashOperation::Program(bytes) => {
            agent.program(bytes)?;
            println!("Flash verified. Tap RESET without BOOT to boot it.");
        }
        FlashOperation::Dump(path) => {
            agent.backup(path, project)?;
            println!(
                "Dump verified. Flash agent remains in SRAM at {} baud; use --attach to reuse it.",
                options.baud
            );
        }
    }
    Ok(())
}
fn loader<'a>(
    _board: &project::Board,
    connection: &'a mut serial::Connection,
) -> Box<dyn Loader + 'a> {
    Box::new(D121::new(connection))
}
fn reset() -> &'static str {
    "Hold BOOT, tap RESET, release BOOT. ROM uses UART0 PA0/PA1 at 115200; no automatic reset."
}

/// Select the transport from the resolved boot mode before opening a device.
fn ag32_command(cli: &Cli, project: &Project) -> Result<bool> {
    use backends::{ag32, ag32_usb};
    use weird_board_config::ag32::{BOOT, BOOT_FLASH, BOOT_USB, BOOT_USB_PACKED, BOOT_USB_SRAM};
    let boot = project.resolved.boot.as_str();
    let usb = matches!(boot, BOOT_USB | BOOT_USB_PACKED | BOOT_USB_SRAM);
    let board = &project.resolved.board;
    ensure!(
        cli.device.is_none(),
        "--device is only for native WCH USB ISP"
    );
    let ensure_tools = || {
        toolchain::Tools::ensure(
            &project.root,
            &project.config.toolchain,
            project.config.framework,
            false,
        )
    };
    let loader_port = cli
        .port
        .as_deref()
        .or(project.config.upload.port.as_deref());
    // The UART console is independent of the loader's temporary USB port.
    let console = project
        .resolved
        .fabric
        .as_ref()
        .is_some_and(|fabric| fabric.has_uart0());
    let open_console = || -> Result<serial::Connection> {
        ensure!(
            console,
            "this AG32 project has no console: add a `uart0` core under [fabric.cores], or use `weirdo run --no-monitor`"
        );
        let path = cli
            .port
            .as_ref()
            .or(project.config.upload.port.as_ref())
            .context(
                "select the serial adapter wired to the UART pins with --port; see `weirdo ports`",
            )?;
        eprintln!(
            "{} console on {path} at {} baud",
            board.id, board.console.baud
        );
        serial::Connection::open(path, board.console.baud)
    };
    match &cli.command {
        Command::Info {
            initiate,
            command: None,
        } => {
            ensure!(!initiate, "AG32 identification does not use --initiate");
            if usb {
                ag32_usb::info(loader_port)?;
                return Ok(true);
            }
            ensure!(
                cli.port.is_none(),
                "AG32 debug transport is CMSIS-DAP, not a serial port"
            );
            ag32::info(&ensure_tools()?)?;
        }
        Command::Run {
            image,
            example,
            initiate,
            no_monitor,
            monitor,
        } => {
            ensure!(!initiate, "AG32 SRAM loading does not use --initiate");
            ensure!(
                matches!(boot, BOOT | BOOT_USB_SRAM),
                "this environment boots from flash; write it with `weirdo flash`, or set boot = \"{}\" to run from SRAM",
                if usb { BOOT_USB_SRAM } else { BOOT }
            );
            ensure!(
                !*no_monitor
                    || (monitor.log.is_none() && monitor.elf.is_none() && !monitor.no_input),
                "monitor options do not apply with --no-monitor"
            );
            ensure!(
                usb || !*no_monitor || cli.port.is_none(),
                "AG32 loads over CMSIS-DAP; --port selects the console and does not apply with --no-monitor"
            );
            ensure!(
                !usb || (monitor.seconds.is_none()
                    && monitor.log.is_none()
                    && monitor.elf.is_none()
                    && !monitor.no_input),
                "the USB loader disconnects after upload. Use `weirdo monitor` separately for a UART0 console"
            );
            let mut connection = if usb || *no_monitor {
                None
            } else {
                Some(open_console()?)
            };
            let path = match image {
                Some(path) => path.clone(),
                None => project::build(project, example.as_deref())?,
            };
            let bytes = ag32::validate_path(&project.resolved, &path)?;
            let tools = ensure_tools()?;
            let fabric = ag32::fabric(&tools, &project::output(project), &project.resolved)?;
            if usb {
                ag32_usb::upload(
                    loader_port,
                    boot,
                    &bytes,
                    fabric.as_ref().map(|image| image.bytes.as_slice()),
                )?;
                return Ok(true);
            }
            let external_clock = project
                .resolved
                .fabric
                .as_ref()
                .and_then(|fabric| fabric.external_clock.as_ref());
            ag32::run(
                &tools,
                &bytes,
                fabric.as_ref().map(|image| image.bytes.as_slice()),
                external_clock,
            )?;
            if let Some(connection) = &mut connection {
                terminal::monitor(
                    connection,
                    monitor.seconds,
                    monitor.log.as_deref(),
                    monitor.no_input,
                    monitor.elf.as_deref(),
                )?;
            }
        }
        Command::Flash {
            image,
            bin,
            connection,
            replace_bootloader,
            debug: _,
        } => {
            use weird_board_config::ag32::{FABRIC_FLASH, FLASH_START};
            ensure!(
                boot != BOOT_FLASH || board.id != "diretta" || *replace_bootloader,
                "direct SWD flashing removes Diretta's USB loader. Use ag32-usb to preserve it, or pass --replace-bootloader to proceed"
            );
            ensure!(
                matches!(boot, BOOT_FLASH | BOOT_USB | BOOT_USB_PACKED),
                "this environment runs from SRAM and has no persistent recovery path of its own; set boot = \"{BOOT_FLASH}\" in weird.toml to write it to flash. No target operation was attempted"
            );
            ensure!(
                image.is_none() && !bin,
                "AG32 flash writes the project it builds; an image argument is not supported"
            );
            ensure!(
                !connection.attach && !connection.initiate && (usb || cli.port.is_none()),
                "--attach and --initiate do not apply to AG32 flash; --port requires ag32-usb"
            );
            let elf = project::build(project, None)?;
            let program = ag32::validate_path(&project.resolved, &elf)?;
            if boot == BOOT_USB_PACKED {
                let (first, second) = ag32::packed_slots(&program)?;
                ag32_usb::upload(loader_port, BOOT_USB, first, Some(second))?;
                return Ok(true);
            }
            let tools = ensure_tools()?;
            let fabric = ag32::fabric(&tools, &project::output(project), &project.resolved)?
                .map(|image| image.bytes);
            if usb {
                ag32_usb::upload(loader_port, boot, &program, fabric.as_deref())?;
                return Ok(true);
            }
            let flasher = backends::ag32_flash::Flasher::connect(&tools)?;
            if !flasher.boots_from_flash()? {
                eprintln!(
                    "Warning: BOOT0 reads high on this board, so its ROM stays in the UART loader and will not start the program at power-up."
                );
            }
            // The program goes last: until it is complete the board starts
            // nothing, and SWD can always erase and rewrite.
            eprintln!("Erasing the program area");
            flasher.erase(FLASH_START, program.len() as u32)?;
            if let Some(fabric) = &fabric {
                eprintln!(
                    "Writing {} bytes of fabric at {FABRIC_FLASH:#x}",
                    fabric.len()
                );
                flasher.erase(FABRIC_FLASH, fabric.len() as u32)?;
                flasher.write(FABRIC_FLASH, fabric)?;
            }
            eprintln!(
                "Writing {} bytes of program at {FLASH_START:#x}",
                program.len()
            );
            flasher.write(FLASH_START, &program)?;
            flasher.restart()?;
            println!(
                "Flashed and verified {}. Use `weirdo erase --yes` to remove it.",
                board.id
            );
        }
        Command::Erase { yes, initiate, all } => {
            use weird_board_config::ag32::{FLASH_SIZE, FLASH_START};
            ensure!(!initiate, "--initiate does not apply to AG32 erase");
            if usb && !all {
                ensure!(
                    *yes,
                    "erase removes the saved program and circuit. The USB loader stays installed. Repeat with --yes to erase."
                );
                ag32_usb::erase(loader_port)?;
                return Ok(true);
            }
            ensure!(cli.port.is_none(), "--port does not apply to SWD erase");
            ensure!(
                *yes,
                "this erases all of main flash (program and fabric image); pass --yes"
            );
            ensure!(
                board.id != "diretta" || *all,
                "full SWD erase removes Diretta's USB loader. Use a USB project to erase only the application, or pass --all --yes for a full erase"
            );
            let flasher = backends::ag32_flash::Flasher::connect(&ensure_tools()?)?;
            flasher.erase(FLASH_START, FLASH_SIZE)?;
            println!(
                "Erased and checked {} main flash. Option bytes were not touched.",
                board.id
            );
        }
        Command::Dump { .. } => {
            anyhow::bail!(
                "AG32 dump is unavailable: bulk reads of programmed flash over SWD are not reliable. No target operation was attempted"
            );
        }
        Command::OptionBytes { .. } => anyhow::bail!(
            "option bytes are a CH32X035 concept; AG32 option bytes are unsupported. No target operation was attempted"
        ),
        Command::Monitor { baud, monitor } => {
            ensure!(
                baud.is_none_or(|baud| baud == board.console.baud),
                "the program sets UART0 to the board's console baud, {}",
                board.console.baud
            );
            let mut connection =
                if usb
                    && !console
                    && project.resolved.fabric.as_ref().is_some_and(|f| {
                        f.cores.values().any(|c| c.core.as_deref() == Some("usb0"))
                    })
                {
                    ag32_usb::monitor(loader_port, board.console.baud)?
                } else {
                    open_console()?
                };
            terminal::monitor(
                &mut connection,
                monitor.seconds,
                monitor.log.as_deref(),
                monitor.no_input,
                monitor.elf.as_deref(),
            )?;
        }
        Command::Deploy(_) | Command::Fs(_) => {
            anyhow::bail!("Diretta uses frozen Python modules. Save changes with weirdo flash")
        }
        Command::Info {
            command: Some(_), ..
        } => anyhow::bail!("AG32 has no serial flash agent; `info flash` is unavailable"),
        Command::Build { .. }
        | Command::Circuit { .. }
        | Command::Prove { .. }
        | Command::Compare { .. }
        | Command::Board { .. }
        | Command::Ports
        | Command::Bootloader { .. }
        | Command::Provision(_)
        | Command::Chipdb { .. }
        | Command::Pioc { .. }
        | Command::Sim { .. }
        | Command::Block { .. }
        | Command::Fmt { .. }
        | Command::Cache { .. }
        | Command::Libraries(_)
        | Command::Init(_) => return Ok(false),
    }
    ensure!(
        board.chip == "ag32vf303kcu6",
        "unsupported AG32 part {}",
        board.chip
    );
    Ok(true)
}

/// Dispatch native USB operations before the D121 UART/agent path.
fn ch32_command(cli: &Cli, project: &Project) -> Result<bool> {
    use backends::ch32;
    let board = &project.resolved.board;
    let mut layout = false;
    let mut option_bytes = None;
    let mut erase = false;
    let (initiate, image) = match &cli.command {
        Command::Info {
            initiate,
            command: None,
        } => (*initiate, None),
        Command::Info {
            command:
                Some(InfoCommand::Flash {
                    connection,
                    set_baud,
                }),
            ..
        } => {
            ensure!(
                !connection.attach && set_baud.is_none(),
                "CH32 uses native USB ISP, not a serial flash agent"
            );
            layout = true;
            (connection.initiate, None)
        }
        Command::Flash {
            image,
            bin,
            connection,
            ..
        } => {
            ensure!(
                !bin && !connection.attach,
                "CH32 requires a checked ELF; raw dumps and D121 --attach are not supported"
            );
            let path = match image {
                Some(path) => path.clone(),
                None => project::build(project, None)?,
            };
            (
                connection.initiate,
                Some(project::prepare(project, &project::read_image(&path)?)?),
            )
        }
        Command::OptionBytes {
            reset_pin,
            reset_delay,
            write,
            initiate,
        } => {
            ch32::option_bytes_request(board, reset_pin.as_deref())?;
            option_bytes = Some((reset_pin.as_deref(), reset_delay.as_deref(), *write));
            (*initiate, None)
        }
        Command::Erase { yes, initiate, .. } => {
            ensure!(
                *yes,
                "erase removes the application and all stored data from {}. Afterwards the board is silent on USB until its next power-up, when the ROM loader appears for about 10 seconds (then flash it with `weirdo flash`, started before plugging in). Repeat with --yes to erase. No device was opened",
                board.id
            );
            erase = true;
            (*initiate, None)
        }
        Command::Dump { .. } => anyhow::bail!(
            "WCH USB ISP does not expose code-flash readback; use an SWD programmer for a backup. No device was opened"
        ),
        Command::Run { .. } => anyhow::bail!(
            "CH32 USB ISP programs internal flash and cannot run SRAM images; use weirdo flash. A working independent SWD recovery path is required"
        ),
        Command::Monitor { .. } => {
            ensure!(
                board.console.peripheral != "none",
                "this board has no serial console configured"
            );
            return Ok(false);
        }
        _ => return Ok(false),
    };
    let tools = toolchain::Tools::ensure(
        &project.root,
        &project.config.toolchain,
        project.config.framework,
        false,
    )?;
    tools.ensure_target(board.target())?;
    let helper = tools.wch_helper()?;
    // Without --initiate, a board whose running application answers the
    // 1200-baud trigger is still entered automatically when no ROM loader is
    // present yet. Otherwise wait for manual entry (BOOT at power-up).
    let automatic = !initiate
        && cli.device.is_none()
        && board.upload.reset.as_deref() == Some("usb-cdc-1200")
        && ch32::count(&helper)? == 0;
    let (initiate, path) = if initiate || cli.port.is_some() {
        (true, Some(port(cli, project, board)?))
    } else if automatic {
        match port(cli, project, board) {
            Ok(path) => {
                eprintln!("Found the running application on {path}; requesting USB ISP");
                (true, Some(path))
            }
            Err(_) => (false, None),
        }
    } else {
        (false, None)
    };
    ch32::enter(&helper, board, path.as_deref(), initiate)?;
    if erase {
        ch32::erase(&helper, &board.chip, cli.device.as_deref())?;
        println!(
            "Erased. The board is now blank and silent on USB. At each power-up the ROM loader appears for about 10 seconds: start `weirdo flash` (or `weirdo provision`), then plug the board in"
        );
    } else if let Some((reset_pin, delay, write)) = option_bytes {
        ch32::option_bytes(
            &helper,
            &board.chip,
            cli.device.as_deref(),
            reset_pin,
            delay,
            write,
        )?;
    } else if let Some(bytes) = image {
        ch32::flash(
            &helper,
            board,
            cli.device.as_deref(),
            &bytes,
            project.resolved.flash.as_ref().unwrap().application.size,
        )?;
    } else {
        ch32::info(&helper, &board.chip, cli.device.as_deref())?;
        if layout {
            let flash = project.resolved.flash.as_ref().unwrap();
            let app = &flash.application;
            println!(
                "application 0x{:05x}..0x{:05x} ({} bytes): flash erases and programs only the image's pages here",
                app.offset,
                app.offset + app.size,
                app.size
            );
            if let Some(data) = &flash.filesystem {
                println!(
                    "data 0x{:05x}..0x{:05x} ({} bytes): raw board::storage partition, preserved by flash",
                    data.offset,
                    data.offset + data.size,
                    data.size
                );
            }
            println!(
                "preserved: all other flash up to 0x{:05x}; USB ISP cannot read it back",
                weird_board_config::ch32::FLASH_SIZE
            );
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn aria_cannot_start_a_programming_session() {
        let check = |args: &[&str]| {
            let cli =
                Cli::try_parse_from(["weirdo", "--board", "aria"].iter().chain(args)).unwrap();
            aria_info_only(&cli)
        };
        check(&["info"]).unwrap();
        for args in [
            &["flash"][..],
            &["erase", "--yes"],
            &["info", "flash"],
            &["info", "--initiate"],
            &["--port", "port", "info"],
            &["--device", "1234", "info"],
            &["--env", "test", "info"],
            &["init", "app"],
            &["option-bytes"],
        ] {
            assert!(check(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn command_tree_is_valid() {
        Cli::command().debug_assert();
        assert!(Cli::try_parse_from(["weirdo", "pack", "app.elf", "app.aic"]).is_err());
        assert!(Cli::try_parse_from(["weirdo", "monitor", "--seconds", "3"]).is_ok());
        assert!(Cli::try_parse_from(["weirdo", "run", "image.aic", "--example", "touch"]).is_err());
        assert!(Cli::try_parse_from(["weirdo", "option-bytes"]).is_ok());
        assert!(
            Cli::try_parse_from(["weirdo", "option-bytes", "--reset-pin", "gpio", "--write"])
                .is_ok()
        );
        assert!(Cli::try_parse_from(["weirdo", "option-bytes", "--write"]).is_err());
        assert!(Cli::try_parse_from(["weirdo", "option-bytes", "--reset-pin", "nrst"]).is_err());
        assert!(Cli::try_parse_from(["weirdo", "option-bytes", "--reset-delay", "1ms"]).is_err());
        assert!(Cli::try_parse_from(["weirdo", "erase", "--yes"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "weirdo",
                "provision",
                "--loop",
                "--erase-first",
                "--image",
                "welcome",
                "--log",
                "station.csv",
                "--wait",
                "5"
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["weirdo", "chipdb", "validate"]).is_ok());
        for help in [
            Cli::command().render_help(),
            Cli::command().render_long_help(),
        ] {
            let help = help.to_string();
            assert!(!help.contains("provision"), "{help}");
            assert!(!help.contains("chipdb"), "{help}");
        }
        // Provisioning writes only RST_MODE, to the board definition's value; no flag changes it.
        for flag in ["--write", "--reset-pin", "--write-option-bytes"] {
            assert!(Cli::try_parse_from(["weirdo", "provision", flag]).is_err());
        }
    }

    #[test]
    fn grouped_commands_preserve_selection_and_transport_options() {
        let cli = Cli::try_parse_from([
            "weirdo",
            "--board",
            "guition-jc4827q343",
            "--port",
            "/not-a-port",
            "info",
            "flash",
            "--attach",
            "--baud",
            "115200",
            "--set-baud",
            "460800",
        ])
        .unwrap();
        assert_eq!(cli.board.as_deref(), Some("guition-jc4827q343"));
        assert_eq!(cli.port.as_deref(), Some("/not-a-port"));
        assert!(matches!(
            cli.command,
            Command::Info {
                command: Some(InfoCommand::Flash {
                    set_baud: Some(460800),
                    connection: FlashConnection {
                        attach: true,
                        baud: 115200,
                        ..
                    }
                }),
                ..
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["weirdo", "info", "--initiate"])
                .unwrap()
                .command,
            Command::Info {
                initiate: true,
                command: None
            }
        ));
        let cli = Cli::try_parse_from(["weirdo", "board", "config", "--env", "custom"]).unwrap();
        assert_eq!(cli.environment.as_deref(), Some("custom"));
        assert!(matches!(
            cli.command,
            Command::Board {
                command: BoardCommand::Config
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["weirdo", "build", "--list"])
                .unwrap()
                .command,
            Command::Build {
                list: true,
                example: None,
                debug: false,
            }
        ));
        assert!(Cli::try_parse_from(["weirdo", "build", "interactive", "--list"]).is_err());
        assert!(Cli::try_parse_from(["weirdo", "info", "--initiate", "flash"]).is_err());
        for command in [
            "debug",
            "boards",
            "examples",
            "config",
            "linker",
            "flash-info",
        ] {
            let error = Cli::try_parse_from(["weirdo", command]).err().unwrap();
            assert_eq!(error.kind(), clap::error::ErrorKind::InvalidSubcommand);
        }
    }

    #[test]
    fn dump_is_an_explicit_command() {
        assert!(matches!(
            Cli::try_parse_from(["weirdo", "flash"]).unwrap().command,
            Command::Flash {
                image: None,
                bin: false,
                ..
            }
        ));
        assert!(Cli::try_parse_from(["weirdo", "flash", "--bin"]).is_err());
        assert!(Cli::try_parse_from(["weirdo", "flash", "--debug"]).is_ok());
        assert!(Cli::try_parse_from(["weirdo", "flash", "image.aic", "--debug"]).is_err());
        assert!(matches!(
            Cli::try_parse_from(["weirdo", "flash", "image.aic"])
                .unwrap()
                .command,
            Command::Flash { bin: false, .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["weirdo", "dump", "factory.bin"])
                .unwrap()
                .command,
            Command::Dump { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["weirdo", "flash", "--bin", "factory.bin"])
                .unwrap()
                .command,
            Command::Flash { bin: true, .. }
        ));
        for args in [
            vec!["weirdo", "backup", "old.bin"],
            vec!["weirdo", "restore", "factory.bin"],
            vec!["weirdo", "flash", "--bin"],
            vec!["weirdo", "flash", "image.aic", "--backup", "old.bin"],
            vec!["weirdo", "flash", "image.aic", "--reuse-backup"],
            vec![
                "weirdo",
                "restore",
                "factory.bin",
                "--save-current",
                "old.bin",
            ],
        ] {
            assert!(Cli::try_parse_from(args).is_err());
        }
    }
}
