//! Parse the same arguments as the native CLI, then request explicit browser
//! operations. The core never owns a browser handle or opens a host path.
mod circuit;
mod config;
mod packages;
mod vhdl;
use crate::fabric::{
    blocks,
    built::Builder,
    compare::{Comparer, Recording},
    cover::{Coverage, Values},
    format,
    prove::{CLOCKS, Output, Prover},
    rules,
};
use crate::{BoardCommand, Cli, Command, PiocCommand, init::Runtime, pioc};
use anyhow::{Context, Result, bail, ensure};
use clap::{CommandFactory, Parser};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use weird_board_config::{
    BOARDS, Board, ProjectFile,
    fabric::{Assertions, Sources, assertions, is_source},
};

/// Start to prove `file`, or go on from `state` with what the last script left.
#[derive(Deserialize)]
struct Prove {
    file: Option<String>,
    clocks: Option<usize>,
    state: Option<Prover>,
    #[serde(default)]
    output: Output,
}

/// Compare `recording`, or go on from `state`.
#[derive(Deserialize)]
struct Compare {
    recording: Option<Recording>,
    state: Option<Comparer>,
    #[serde(default)]
    output: Output,
}

/// Check the circuit that the FPGA tools build with the testbenches in `files`,
/// or go on from `state`.
#[derive(Deserialize)]
struct Built {
    state: Option<Builder>,
    #[serde(default)]
    output: Output,
}

/// Mark the Verilog in `files`, or say what these simulations of it didn't reach.
#[derive(Deserialize)]
struct Cover {
    runs: Option<Vec<Covered>>,
}

/// Simulate the PIOC program with a name, or else the one at a line of a file.
#[derive(Deserialize)]
struct Pioc {
    path: String,
    line: usize,
    program: Option<String>,
}

/// Translate the VHDL in `files` for a simulation of `bench`, or say what is
/// wrong with it.
#[derive(Deserialize)]
struct Vhdl {
    bench: Option<String>,
}

#[derive(Deserialize)]
struct Covered {
    marks: Vec<String>,
    values: Vec<Values>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Request {
    args: Vec<String>,
    files: BTreeMap<String, String>,
    cwd: String,
    target: String,
    catalog: bool,
    inspect: bool,
    validate: bool,
    base: String,
    imported: Vec<String>,
    inputs: bool,
    circuit: bool,
    /// Verilog files to simulate, whose assertions Icarus does not know.
    assertions: BTreeMap<String, String>,
    prove: Option<Prove>,
    compare: Option<Compare>,
    built: Option<Built>,
    cover: Option<Cover>,
    vhdl: Option<Vhdl>,
    pioc: Option<Pioc>,
    /// List the PIOC programs in `files`.
    programs: bool,
    explain: String,
    /// The synthesized netlist of a circuit that is too slow, whose log that is.
    mapped: Option<String>,
    /// A timing rule to change in `weird.toml`.
    rule: Option<rules::Edit>,
    /// Verilog to format.
    format: Option<String>,
    report: Option<circuit::Results>,
    erase_response: Option<Vec<u8>>,
    binary: BTreeMap<String, Vec<u8>>,
}

impl Request {
    fn rust_project(&self) -> Result<bool> {
        let Some(text) = self.files.get("weird.toml") else {
            return Ok(false);
        };
        let (_, env) = ProjectFile::parse(text)?.select(None)?;
        Ok(env.framework == weird_board_config::Framework::Rust)
    }

    fn rust_ram(&self) -> Result<bool> {
        if self.target != "diretta" || !self.rust_project()? {
            return Ok(false);
        }
        let (_, env) = ProjectFile::parse(&self.files["weird.toml"])?.select(None)?;
        Ok(env.runtime == "none" && env.boot != weird_board_config::ag32::BOOT_USB)
    }

    fn path(&self, name: &Path) -> Result<String> {
        let mut parts = Vec::new();
        let text = name.to_str().context("Expected a UTF-8 workspace path")?;
        ensure!(!text.contains(['\\', ':']), "Expected a workspace path");
        if !text.starts_with('/') {
            parts.extend(self.cwd.split('/').filter(|s| !s.is_empty()));
        }
        for p in text.split('/') {
            match p {
                "" | "." => (),
                ".." => {
                    parts.pop().context("Path outside the project")?;
                }
                _ => parts.push(p),
            }
        }
        Ok(parts.join("/"))
    }
    fn read(&self, path: &Path) -> Result<String> {
        let key = self.path(path)?;
        self.files
            .get(&key)
            .cloned()
            .with_context(|| format!("No such project file: {key}"))
    }
    fn board(&self, name: &str) -> Result<Board> {
        match BOARDS.iter().find(|entry| entry.id == name) {
            Some(entry) => Board::parse(entry.definition),
            None => Board::parse(&self.read(Path::new(name))?),
        }
    }
}
fn catalog(cmd: &clap::Command) -> Value {
    let mut children = serde_json::Map::new();
    for child in cmd.get_subcommands().filter(|c| !c.is_hide_set()) {
        children.insert(child.get_name().into(), catalog(child));
    }
    let flags: Vec<_> = cmd
        .get_arguments()
        .filter(|a| !a.is_hide_set())
        .filter_map(|a| a.get_long().map(|v| format!("--{v}")))
        .collect();
    json!({"commands":children,"flags":flags})
}
fn print(text: impl AsRef<str>) -> Value {
    json!({"text":text.as_ref().trim_end()})
}

pub fn execute(bytes: &[u8]) -> Result<Value> {
    let mut req: Request = serde_json::from_slice(bytes)?;
    if let Some(response) = req.erase_response {
        use weird_flash_protocol::diretta as wire;
        let p = wire::Packet::decode(wire::RESPONSE, &response)
            .context("Invalid USB erase acknowledgement.")?;
        ensure!(
            p.seq == 1 && p.offset == 0x4020_0001 && p.data.is_empty(),
            "Wrong Diretta identity or sequence."
        );
        ensure!(
            p.op == wire::OK,
            "Loader refused the erase or failed to verify it (status {}).",
            p.op
        );
        return Ok(print(
            "Erased the saved program and circuit. Diretta Boot is ready for upload.",
        ));
    }
    if !req.assertions.is_empty() {
        let mut problems = Vec::new();
        for (path, text) in &mut req.assertions {
            for (line, message) in assertions(path, text, Assertions::Simulate) {
                problems.push(json!({"path":path,"line":line+1,"column":1,"message":message,"severity":"warning"}));
            }
        }
        return Ok(json!({"files":req.assertions,"problems":problems}));
    }
    if let Some(Pioc {
        path,
        line,
        program,
    }) = req.pioc.take()
    {
        let run = |pick| pioc::simulate(Path::new(&path), pick, &mut |file| req.read(file));
        let named = program
            .as_deref()
            .and_then(|name| run(pioc::Pick::Name(name)).ok());
        return Ok(json!(match named {
            Some(done) => done,
            None => run(pioc::Pick::Line(line))?,
        }));
    }
    if req.programs {
        return Ok(json!(pioc::list(&req.files)));
    }
    if let Some(vhdl) = req.vhdl.take() {
        return vhdl::translate(req.files, vhdl.bench.as_deref());
    }
    if let Some(prove) = req.prove.take() {
        let mut prover = match prove.state {
            Some(state) => state,
            None => {
                let verilog = req.files.iter().filter(|(path, _)| is_source(path));
                let verilog = verilog.map(|(path, text)| (path.clone(), text.clone()));
                let read = |path: &str| req.files.get(path).cloned();
                let mut sources = Sources::new(verilog.collect(), &read);
                // The assertions don't need a project that builds.
                let resolved = match config::resolve(&req) {
                    Err(error) if prove.file.as_deref() == Some(rules::MANIFEST) => {
                        return Err(error);
                    }
                    resolved => resolved.ok(),
                };
                Prover::new(
                    &mut sources,
                    resolved.as_ref().and_then(|(r, _)| r.fabric.as_ref()),
                    prove.file.as_deref(),
                    prove.clocks.unwrap_or(CLOCKS),
                )?
            }
        };
        let step = prover.step(prove.output)?;
        return Ok(json!({"state":prover,"step":step}));
    }
    if let Some(compare) = req.compare.take() {
        let mut comparer = match compare.state {
            Some(state) => state,
            None => {
                let (resolved, _) = config::resolve(&req)?;
                let fabric = resolved.fabric.context("The project has no circuit.")?;
                let recording = compare.recording.context("No recording to compare.")?;
                Comparer::new(&fabric, recording)?
            }
        };
        let step = comparer.step(compare.output)?;
        return Ok(json!({"state":comparer,"step":step}));
    }
    if let Some(built) = req.built.take() {
        let mut builder = match built.state {
            Some(state) => state,
            None => {
                let resolved = config::resolve(&req).ok();
                let fabric = resolved.as_ref().and_then(|(r, _)| r.fabric.as_ref());
                Builder::new(req.files, fabric)?
            }
        };
        let step = builder.step(built.output)?;
        return Ok(json!({"state":builder,"step":step}));
    }
    if let Some(cover) = req.cover {
        let mut coverage = Coverage::default();
        coverage.mark(&mut req.files);
        let Some(runs) = cover.runs else {
            return Ok(json!({"files":req.files}));
        };
        for run in &runs {
            coverage.add(run.marks.iter().map(String::as_str), &run.values);
        }
        let report = coverage.report();
        return Ok(json!({"report":report,"text":report.text()}));
    }
    if let Some(rule) = &req.rule {
        let manifest = req
            .files
            .get(rules::MANIFEST)
            .context("Missing weird.toml")?;
        return Ok(json!({"text":rules::edit(manifest, rule)?}));
    }
    if let Some(text) = &req.format {
        return Ok(json!({"text":format::format(text)?}));
    }
    if req.inspect {
        return config::inspect(&req);
    }
    if req.validate {
        return config::validate(&req);
    }
    if req.circuit {
        config::require(&req)?;
        return circuit::plan(&req);
    }
    if req.inputs {
        config::require(&req)?;
        if req.rust_project()? {
            return Ok(json!({"action":"inputs", "roots":[]}));
        }
        let mut inputs = packages::plan(&req, None)?;
        // MicroPython has no C++ to include them.
        inputs["headers"] = json!(pioc::headers(&req.files)?);
        return Ok(inputs);
    }
    if req.catalog {
        let mut cmd = Cli::command();
        cmd.build();
        return Ok(catalog(&cmd));
    }
    if req.args.is_empty() {
        req.args.push("--help".into())
    }
    let cli = match Cli::try_parse_from(
        std::iter::once("weirdo").chain(req.args.iter().map(String::as_str)),
    ) {
        Ok(cli) => cli,
        Err(e) if !e.use_stderr() => return Ok(print(e.to_string())),
        Err(e) => bail!("{}", e.to_string().trim_end()),
    };
    ensure!(
        cli.port.is_none() && cli.device.is_none(),
        "Select the device in the browser picker instead of using --port or --device."
    );
    let target = cli.board.as_deref().unwrap_or(&req.target);
    if target == "aria" {
        ensure!(
            matches!(
                cli.command,
                Command::Info {
                    initiate: false,
                    command: None
                }
            ) && cli.environment.is_none(),
            "Aria supports only weirdo --board aria info with manual BOOT entry."
        );
        return Ok(json!({"action":"info","target":"aria"}));
    }
    if let Some(selected) = cli.environment.as_deref() {
        let (name, _) =
            ProjectFile::parse(req.files.get("weird.toml").context("Missing weird.toml")?)?
                .select(None)?;
        ensure!(
            selected == name,
            "The active browser environment is {name}. Change default_env in weird.toml to switch."
        );
    }
    if !req.base.is_empty()
        && matches!(
            cli.command,
            Command::Build { .. }
                | Command::Circuit { .. }
                | Command::Run { .. }
                | Command::Flash { .. }
                | Command::Erase { .. }
                | Command::Libraries(_)
        )
    {
        config::require(&req)?;
    }
    match cli.command {
        Command::Board {
            command: BoardCommand::Check { board },
        } => {
            if board.ends_with(".toml") {
                let path = req.path(Path::new(&board))?;
                if !req.files.contains_key(&path) {
                    return Ok(json!({"action":"read","path":path,"file":board,"binary":false}));
                }
            }
            let b = req.board(&board)?;
            return Ok(print(format!(
                "Valid: {} / {}; Rust target {}. Logical pin routes checked; verify package bonding and PCB wiring against the schematic.",
                b.id,
                b.chip,
                b.target()
            )));
        }
        Command::Board {
            command: BoardCommand::List,
        } => return Ok(json!({"action":"boards"})),
        Command::Ports => return Ok(json!({"action":"ports"})),
        Command::Pioc { command } => {
            return match command {
                PiocCommand::Asm {
                    source,
                    format,
                    name,
                    output,
                } => {
                    let bytes =
                        pioc::assemble(&source, format, name.as_deref(), |file| req.read(file))?;
                    if let Some(path) = output {
                        Ok(
                            json!({"action":"write","path":req.path(&path)?,"bytes":bytes,"binary": format==pioc::Format::Bin}),
                        )
                    } else {
                        ensure!(
                            format != pioc::Format::Bin,
                            "Use -o name.bin for binary output."
                        );
                        Ok(print(String::from_utf8(bytes)?))
                    }
                }
                PiocCommand::Sim {
                    source,
                    program,
                    waves,
                } => {
                    let path = req.path(&source)?;
                    let pick = program
                        .as_deref()
                        .map_or(pioc::Pick::Only, pioc::Pick::Name);
                    let done = pioc::simulate(Path::new(&path), pick, &mut |file| req.read(file))?;
                    Ok(json!({"action":"pioc","waves":waves,"simulation":done}))
                }
                PiocCommand::Disasm { input } => {
                    let path = req.path(&input)?;
                    if let Some(data) = req.binary.get(&path) {
                        Ok(print(pioc::disassemble(data)?))
                    } else {
                        ensure!(
                            path.to_ascii_lowercase().ends_with(".bin"),
                            "Expected a .bin file"
                        );
                        Ok(json!({"action":"read","path":path,"file":input,"binary":true}))
                    }
                }
            };
        }
        Command::Cache { .. } => return Ok(json!({"action":"prune"})),
        _ => {}
    }
    ensure!(
        matches!(target, "logica" | "diretta"),
        "Unknown browser board: {target}"
    );
    match cli.command {
        Command::Init(options) => {
            ensure!(
                cli.environment.is_none()
                    && !options.custom
                    && options.chip.is_none()
                    && options.from.is_none(),
                "Use a named board and a project name in the browser."
            );
            let runtime = options.runtime.unwrap_or(Runtime::Arduino);
            ensure!(
                runtime != Runtime::Micropython || target == "diretta",
                "Choose Arduino, Rust or Embassy on either board, or MicroPython on Diretta."
            );
            let runtime = match runtime {
                Runtime::Embassy => "embassy",
                _ => runtime.framework(),
            };
            let name = options.path.to_str().unwrap_or("").trim();
            ensure!(
                !name.is_empty() && !name.starts_with(['-', '.']) && !name.contains(['/', '\\']),
                "Use a simple project name."
            );
            return Ok(json!({"action":"init","target":target,"name":name,"runtime":runtime}));
        }
        Command::Info {
            command: None,
            initiate,
        } => {
            ensure!(
                !initiate || (target == "logica" && target == req.target),
                "--initiate is only available for the active Logica project."
            );
            return Ok(json!({"action":"info","target":target,"initiate":initiate}));
        }
        Command::Board {
            command: ref op @ (BoardCommand::Config | BoardCommand::Linker { .. }),
        } => {
            ensure!(
                target == req.target,
                "Select the matching board project before exporting its configuration."
            );
            let (_, env) =
                ProjectFile::parse(req.files.get("weird.toml").context("Missing weird.toml")?)?
                    .select(cli.environment.as_deref())?;
            let resolved = weird_board_config::resolve_files(
                &env,
                req.files
                    .get(&env.board)
                    .context("Missing board snapshot")?,
                &req.files,
            )?;
            if let BoardCommand::Linker { output } = op {
                ensure!(
                    env.framework == weird_board_config::Framework::Rust,
                    "Only Rust and Embassy projects export a linker script."
                );
                ensure!(
                    output.is_none(),
                    "Omit the output path to print the linker script here."
                );
                return Ok(print(weird_board_config::generate::resolved_linker(
                    &resolved,
                )?));
            }
            return Ok(print(toml::to_string_pretty(&resolved)?));
        }
        Command::Run {
            image: Some(file),
            initiate: false,
            monitor,
            ..
        } if target == "diretta" && target == req.target => {
            ensure!(
                monitor.elf.is_none()
                    && monitor.log.is_none()
                    && monitor.seconds.is_none()
                    && !monitor.no_input,
                "Open the monitor separately after USB upload."
            );
            return Ok(json!({"action":"image","file":file,"ram":true}));
        }
        Command::Run {
            image: None,
            initiate: false,
            monitor,
            ..
        } if target == req.target && req.rust_ram()? => {
            ensure!(
                monitor.elf.is_none()
                    && monitor.log.is_none()
                    && monitor.seconds.is_none()
                    && !monitor.no_input,
                "Open the monitor separately after USB upload."
            );
            return Ok(json!({"action":"run"}));
        }
        Command::Run { .. } => bail!(
            "weirdo run loads a program into RAM. Select RAM for bare-metal Diretta Rust. Use weirdo flash to review an upload."
        ),
        Command::Erase { yes, all, initiate } => {
            ensure!(
                yes,
                "weirdo erase requires --yes. This removes the saved program and its data. No device was opened."
            );
            ensure!(
                target == req.target && !all,
                "Only the active board's USB erase is available. Full SWD erase requires the desktop CLI."
            );
            if target == "diretta" {
                use weird_flash_protocol::diretta as wire;
                ensure!(!initiate, "Choose Diretta Boot directly for erase.");
                let mut bytes = [0; wire::FRAME];
                let packet = wire::Packet {
                    seq: 1,
                    offset: 0,
                    op: wire::ERASE,
                    data: &[],
                }
                .encode(wire::REQUEST, &mut bytes);
                return Ok(json!({"action":"erase","target":target,"packet":packet}));
            }
            return Ok(
                json!({"action":"erase","target":target,"initiate":initiate,"sectors":weird_board_config::ch32::FLASH_SIZE/1024}),
            );
        }
        Command::Info {
            command:
                Some(crate::InfoCommand::Flash {
                    connection,
                    set_baud,
                }),
            ..
        } => {
            ensure!(
                target == "logica"
                    && target == req.target
                    && !connection.attach
                    && set_baud.is_none(),
                "info flash requires the Logica USB ISP environment."
            );
            let (_, env) =
                ProjectFile::parse(req.files.get("weird.toml").context("Missing project")?)?
                    .select(None)?;
            let layout = env.flash.context("Missing flash layout")?;
            let message = format!(
                "Application: {} bytes. Data: {} bytes. USB ISP cannot read back flash.",
                layout.application.size,
                layout.filesystem.map_or(0, |p| p.size)
            );
            return Ok(
                json!({"action":"info","target":target,"initiate":connection.initiate,"layout":message}),
            );
        }
        Command::OptionBytes {
            reset_pin,
            write,
            initiate,
            ..
        } => {
            ensure!(
                target == "logica" && target == req.target && reset_pin.is_none() && !write,
                "Option-byte changes are unavailable on these boards. Logica supports read-only inspection."
            );
            return Ok(json!({"action":"info","target":target,"initiate":initiate,"options":true}));
        }
        Command::Dump { .. } => {
            bail!("Neither board's USB loader supports a full flash backup. No device was opened.")
        }
        Command::Bootloader { .. } => bail!(
            "Bootloader builds require the desktop toolchain. Installation requires an SWD probe."
        ),
        Command::Deploy(_) | Command::Fs(_) => {
            bail!(
                "Diretta uses frozen Python modules with no writable filesystem. Logica has no MicroPython runtime."
            )
        }
        _ => {}
    }
    ensure!(
        target == req.target,
        "This project targets {}. Create a matching project with weirdo init.",
        if req.target == "logica" {
            "Logica"
        } else {
            "Diretta"
        }
    );
    match cli.command {
        Command::Build { list: true, .. } => Ok(print(
            "No bundled examples for browser projects. Use weirdo init for a blink sketch.",
        )),
        Command::Libraries(crate::libraries::Command::Sync(network)) if req.rust_project()? => {
            ensure!(
                !network.locked,
                "Checking Cargo.lock requires desktop Weirdo."
            );
            Ok(json!({"action":"sync"}))
        }
        Command::Libraries(_) if req.rust_project()? => {
            bail!(
                "Use desktop Weirdo to change Cargo dependencies. The browser uses the starter SDK."
            )
        }
        Command::Build { debug: true, .. } | Command::Flash { debug: true, .. } => {
            bail!("Select Debug in the toolbar to build and upload with the debugger.")
        }
        Command::Build { example: None, .. } => Ok(json!({"action":"build"})),
        Command::Circuit { json } => {
            ensure!(
                target == "diretta" && target == req.target,
                "Only Diretta has an FPGA. Open a Diretta project to see its circuit."
            );
            Ok(json!({"action":"circuit","json":json}))
        }
        Command::Prove {
            file,
            clocks,
            json: false,
        } => {
            ensure!(
                target == "diretta" && target == req.target,
                "Only Diretta has an FPGA. Open a Diretta project to prove its circuit."
            );
            Ok(json!({"action":"prove","file":file,"clocks":clocks}))
        }
        Command::Block { name } => {
            let Some(name) = name else {
                return Ok(print(blocks::list().trim_end()));
            };
            ensure!(
                target == "diretta" && target == req.target,
                "Only Diretta has an FPGA. Open a Diretta project to add a block."
            );
            let block = blocks::find(&name)?;
            Ok(json!({
                "action": "write",
                "path": block.path(),
                "bytes": block.text.as_bytes(),
                "binary": false,
                "note": block.example().trim_end(),
            }))
        }
        Command::Fmt { files, check } => {
            let named = files.iter().map(|path| req.path(Path::new(path)));
            let named = named.collect::<Result<Vec<_>>>()?;
            let all = req.files.iter().filter(|(path, _)| {
                format::is_formatted(path)
                    && (path.starts_with("fabric/") || path.starts_with("src/"))
            });
            let files = match named.is_empty() {
                true => all
                    .map(|(path, text)| (path.clone(), text.clone()))
                    .collect(),
                false => named
                    .into_iter()
                    .map(|path| {
                        let text = req.files.get(&path);
                        let text = text.with_context(|| format!("{path}: no such file"))?;
                        Ok((path, text.clone()))
                    })
                    .collect::<Result<BTreeMap<_, _>>>()?,
            };
            let (changes, message) = format::files(&files, check)?;
            Ok(json!({"action":"packages","changes":changes,"message":message,"sync":false}))
        }
        Command::Sim {
            testbench,
            waves,
            coverage,
            built,
            json: _,
        } => {
            ensure!(
                target == "diretta" && target == req.target,
                "Only Diretta has an FPGA. Open a Diretta project to simulate its circuit."
            );
            Ok(
                json!({"action":"sim","testbench":testbench,"waves":waves,"coverage":coverage,"built":built}),
            )
        }
        Command::Flash {
            image,
            bin: false,
            replace_bootloader: false,
            debug: false,
            hide_usb_warning,
            connection,
        } => {
            ensure!(
                !hide_usb_warning,
                "Turn off the USB warning in Settings, or in the warning itself."
            );
            ensure!(
                connection.baud == 460800 && !connection.attach,
                "Choose the loader in Serial to review this upload."
            );
            ensure!(
                !connection.initiate,
                "Use weirdo flash, then Start loader in Serial to restart the board."
            );
            if let Some(file) = image {
                return Ok(json!({"action":"image","file":file,"ram":false}));
            }
            ensure!(
                !req.rust_ram()?,
                "This Diretta Rust project targets RAM. Use weirdo run."
            );
            Ok(json!({"action":"flash"}))
        }
        Command::Monitor { baud, monitor } => {
            let baud = baud.unwrap_or(115200);
            ensure!(
                baud != 1200,
                "1200 baud restarts the board. Use Serial to start the loader."
            );
            ensure!(
                baud > 0 && monitor.seconds.is_none_or(|s| s > 0 && s <= 2147483),
                "Invalid baud rate or duration."
            );
            ensure!(
                monitor.elf.is_none(),
                "ELF symbol decoding requires the desktop CLI."
            );
            Ok(
                json!({"action":"monitor","target":target,"baud":baud,"seconds":monitor.seconds,"noInput":monitor.no_input,"log":monitor.log}),
            )
        }
        Command::Libraries(ref op) => packages::plan(&req, Some(op)),
        _ => bail!("These options require the desktop CLI. No device was opened."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(target: &str, args: &[&str]) -> Result<Value> {
        execute(&serde_json::to_vec(&json!({"target":target,"args":args}))?)
    }

    #[test]
    fn shared_grammar_and_completion() {
        Cli::command().debug_assert();
        let root = execute(br#"{"catalog":true}"#).unwrap();
        let commands = &root["commands"];
        assert!(commands["fs"]["commands"]["put"].is_object());
        assert!(commands.get("provision").is_none());
        assert!(commands.get("chipdb").is_none());
        assert!(run("logica", &["monitor", "--baud", "abc"]).is_err());
    }

    #[test]
    fn hardware_boundaries() {
        assert!(run("aria", &["info"]).is_ok());
        assert!(run("aria", &["flash"]).is_err());
        assert!(run("logica", &["erase"]).is_err());
        assert!(run("diretta", &["erase", "--yes", "--all"]).is_err());
        assert!(run("diretta", &["flash", "--board", "logica"]).is_err());
        assert!(run("logica", &["run", "app"]).is_err());
        assert_eq!(run("diretta", &["run", "app"]).unwrap()["ram"], true);
        assert_eq!(run("diretta", &["flash", "app"]).unwrap()["ram"], false);
        assert!(run("logica", &["monitor", "--baud", "1200"]).is_err());
    }

    #[test]
    fn paths_stay_in_the_workspace() {
        let req = Request {
            cwd: "src".into(),
            ..Default::default()
        };
        assert_eq!(
            req.path(Path::new("../boards/logica.toml")).unwrap(),
            "boards/logica.toml"
        );
        for path in ["../../outside", "/../outside", r"..\outside", "C:/path"] {
            assert!(req.path(Path::new(path)).is_err());
        }
        assert!(run("diretta", &["board", "config"]).is_err());
    }
}
