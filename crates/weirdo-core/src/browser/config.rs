//! Resolve drafts using desktop semantics, then check what the installed
//! browser pack can actually build. Never choose hardware from an edit.
use super::Request;
use crate::fabric::rules::{Listed, listed};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use weird_board_config::{
    Board, Environment, Framework, ProjectFile, Resolved, ch32,
    fabric::{Recorder, design, recorder},
    resolve_files, resolve_snapshot,
};

const PROJECT: &str = "weird.toml";

fn selected(text: &str) -> Result<(String, Environment)> {
    ProjectFile::parse(text)?.select(None)
}

pub(super) fn inspect(req: &Request) -> Result<Value> {
    let (name, env) = selected(req.files.get(PROJECT).context("Missing weird.toml")?)?;
    let target = match env.board.as_str() {
        "boards/logica.toml" => "logica",
        "boards/diretta.toml" => "diretta",
        _ => bail!("Open a project with boards/logica.toml or boards/diretta.toml."),
    };
    let runtime = match env.framework {
        Framework::Arduino => "arduino",
        Framework::Micropython => "micropython",
        Framework::Rust if env.runtime == "embassy" => "embassy",
        Framework::Rust => "rust",
    };
    Ok(json!({"target":target,"runtime":runtime,"environment":name}))
}

#[derive(Serialize)]
struct Diagnostic {
    path: String,
    line: usize,
    column: usize,
    message: String,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct Report {
    diagnostics: Vec<Diagnostic>,
    environment: String,
    wrong_board: bool,
    rust_flash: bool,
    /// The signals of `[fabric.capture]`.
    capture: Option<Recorder>,
    /// Pins that the program can record, on a CH32.
    pins: Option<Pins>,
    /// The rules of `[fabric.timing]`.
    rules: Vec<Listed>,
    /// Whether the board definition has `[pioc]`, on a CH32.
    pioc: Option<bool>,
    /// `live = true` lets the IDE change the PIOC's program on the board.
    live: bool,
}

#[derive(Serialize)]
struct Pins {
    /// `capture = true` puts the recorder in the program.
    on: bool,
    /// Every pin except those of USB, with its name on the board.
    names: Vec<(&'static str, Option<String>)>,
    /// The pins that IO0 and IO1 of the PIOC are on.
    pioc: [Option<String>; 2],
}

fn pins(env: &Environment, board: &Board) -> Option<Pins> {
    // A recording goes out over the USB console.
    board.usb.as_ref()?;
    let package = ch32::Package::of(&board.chip)?;
    let pioc = board.pioc.as_ref();
    let pioc = pioc.map_or_else(Default::default, |p| [p.io0.clone(), p.io1.clone()]);
    let named = |pin: &str| {
        let own = board.pins.iter().find(|(_, p)| p.pin == pin);
        let io = pioc.iter().position(|io| io.as_deref() == Some(pin));
        own.map(|(name, _)| name.clone())
            .or_else(|| io.map(|n| format!("PIOC IO{n}")))
    };
    Some(Pins {
        on: env.capture,
        names: package
            .pins()
            .iter()
            .filter(|pin| !matches!(**pin, "PC16" | "PC17"))
            .map(|pin| (*pin, named(pin)))
            .collect(),
        pioc,
    })
}

fn diagnostic(path: &str, text: &str, offset: usize, message: String) -> Diagnostic {
    let before = &text[..text.floor_char_boundary(offset.min(text.len()))];
    let line = 1 + before.bytes().filter(|b| *b == b'\n').count();
    let column = 1 + before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .encode_utf16()
        .count();
    Diagnostic {
        path: path.to_owned(),
        line,
        column,
        message,
    }
}

fn parse_error(path: &str, text: &str, error: anyhow::Error) -> Diagnostic {
    if let Some(e) = error.downcast_ref::<toml::de::Error>() {
        let offset = e.span().map_or_else(
            || {
                e.message()
                    .split('`')
                    .nth(1)
                    .and_then(|k| text.find(k))
                    .unwrap_or(0)
            },
            |s| s.start,
        );
        return diagnostic(path, text, offset, e.message().to_owned());
    }
    diagnostic(path, text, 0, format!("{error:#}"))
}

fn field(path: &str, text: &str, keys: &[&str], message: String) -> Diagnostic {
    let mut offset = 0;
    if let Ok(doc) = toml_edit::Document::parse(text) {
        let mut item = doc.as_item();
        for key in keys {
            let Some(child) = item.get(*key) else { break };
            item = child;
            if let Some(span) = item.span() {
                offset = span.start
            }
        }
    }
    diagnostic(path, text, offset, message)
}

/// Which list of `[fabric.capture]` an error is about.
fn capture_list(manifest: &str, environment: &str, error: &str) -> &'static str {
    let named = || {
        let doc = toml_edit::Document::parse(manifest).ok()?;
        let capture = doc
            .get("env")?
            .get(environment)?
            .get("fabric")?
            .get("capture")?;
        let mut names = capture.get("controls")?.as_array()?.iter();
        Some(names.any(|name| name.as_str().is_some_and(|name| error.contains(name))))
    };
    match named() {
        Some(true) => "controls",
        _ => "signals",
    }
}

// Compare normalized values. Return the specific differing keys for Monaco.
fn differences(a: &Value, b: &Value, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    if a == b || out.len() >= 32 {
        return;
    }
    if a.is_object() || b.is_object() {
        let empty = serde_json::Map::new();
        let left = a.as_object().unwrap_or(&empty);
        let right = b.as_object().unwrap_or(&empty);
        if left.is_empty() && right.is_empty() {
            out.push(prefix.clone());
            return;
        }
        for key in left
            .keys()
            .chain(right.keys().filter(|k| !left.contains_key(*k)))
        {
            prefix.push(key.clone());
            differences(&a[key], &b[key], prefix, out);
            prefix.pop();
        }
    } else {
        out.push(prefix.clone())
    }
}

/// The settings that the browser pack for `env` was built with.
fn packaged(req: &Request, env: &Environment) -> Result<(Environment, bool)> {
    let (_, mut base) = selected(&req.base)?;
    // Both USB layouts use the same bare Rust starter and USB-only fabric.
    // Resolve against the requested packaged layout, keeping every other
    // setting subject to the normal snapshot comparison.
    let rust_flash = req.target == "diretta"
        && base.framework == Framework::Rust
        && base.runtime == "none"
        && env.boot == weird_board_config::ag32::BOOT_USB;
    if rust_flash {
        base.boot.clone_from(&env.boot);
    }
    Ok((base, rust_flash))
}

/// The board that the browser pack was built for. A sketch on Logica can have
/// the PIOC.
fn definition(req: &Request, env: &Environment, board: &str) -> Result<String> {
    match req.target.as_str() {
        "logica"
            if env.framework == Framework::Arduino
                && toml::from_str::<Board>(board).is_ok_and(|board| board.pioc.is_some()) =>
        {
            Ok([weird_board_config::LOGICA, weird_board_config::LOGICA_PIOC].concat())
        }
        "logica" => Ok(weird_board_config::LOGICA.into()),
        "diretta" => Ok(weird_board_config::DIRETTA.into()),
        _ => bail!("Unsupported browser board"),
    }
}

/// A checked project, and the starter its firmware is packaged from.
pub(super) fn resolve(req: &Request) -> Result<(Resolved, Resolved)> {
    let (_, env) = selected(req.files.get(PROJECT).context("Missing weird.toml")?)?;
    let (base, _) = packaged(req, &env)?;
    let text = req.files.get(&env.board).context("Missing board file")?;
    Ok((
        resolve_files(&env, text, &req.files)?,
        resolve_snapshot(&base, &definition(req, &env, text)?)?,
    ))
}

fn check(req: &Request) -> Result<Report> {
    let manifest = req.files.get(PROJECT).context("Missing weird.toml")?;
    let (name, env) = match selected(manifest) {
        Ok(pair) => pair,
        Err(err) => {
            return Ok(Report {
                diagnostics: vec![parse_error(PROJECT, manifest, err)],
                ..Report::default()
            });
        }
    };
    let (base, rust_flash) = packaged(req, &env)?;
    let path = base.board.as_str();
    ensure!(
        path == format!("boards/{}.toml", req.target),
        "Mismatched SDK and board"
    );
    let text = req.files.get(path).context("Missing board file")?;
    let board: Board = match toml::from_str(text) {
        Ok(b) => b,
        Err(e) => {
            return Ok(Report {
                diagnostics: vec![parse_error(path, text, e.into())],
                environment: name,
                ..Report::default()
            });
        }
    };
    let expected = resolve_snapshot(&base, &definition(req, &env, text)?)?;
    let mut actual = resolve_files(&env, text, &req.files);
    let mut diagnostics = vec![];
    let mut capture = None;
    let mut rules = vec![];
    if let Ok(resolved) = &mut actual
        && let Some(fabric) = &resolved.fabric
    {
        rules = listed(fabric, manifest);
        match design(fabric).and_then(|_| recorder(fabric)) {
            Ok(found) => capture = found,
            Err(error) => {
                let error = format!("{error:#}");
                let list = capture_list(manifest, &name, &error);
                let at = ["env", &name, "fabric", "capture", list];
                diagnostics.push(field(PROJECT, manifest, &at, error));
            }
        }
        // The rest of the circuit is the project's own.
        resolved.fabric.clone_from(&expected.fabric);
    }
    // Older projects capitalize the name.
    if let Ok(resolved) = &mut actual
        && let Some(product) = resolved
            .board
            .usb
            .as_mut()
            .and_then(|usb| usb.product.as_mut())
    {
        product.make_ascii_lowercase();
    }
    let expected_board = serde_json::to_value(&expected.board)?;
    let mut project_diff = vec![];
    // These fields are compiled into Resolved. Compare their effective
    // values below, including any board overrides and inferred boot mode.
    let settings = |env: &Environment| -> Result<Value> {
        let mut value = serde_json::to_value(env)?;
        let map = value.as_object_mut().context("Invalid environment")?;
        for field in [
            "libraries",
            "board_overrides",
            "boot",
            "memory",
            "flash",
            "fabric",
            "executor",
            "capture",
            "live",
        ] {
            map.remove(field);
        }
        Ok(value)
    };
    let input = settings(&env)?;
    let reference = settings(&base)?;
    differences(&input, &reference, &mut vec![], &mut project_diff);
    if env.toolchain != base.toolchain {
        diagnostics.push(field(
            PROJECT,
            manifest,
            &["toolchain", "version"],
            format!(
                "The browser SDK requires toolchain {}.",
                base.toolchain.version
            ),
        ));
    }
    let mut board_diff = vec![];
    // Comparing typed results is the gate. Computing changed keys below
    // only explains that decision, even for fields omitted on serialization.
    let incompatible = input != reference || actual.as_ref().ok() != Some(&expected);
    let resolved_error = actual.as_ref().err().map(|e| format!("{e:#}"));
    match actual {
        Ok(resolved) => {
            let mut differences_out = vec![];
            differences(
                &serde_json::to_value(&resolved)?,
                &serde_json::to_value(&expected)?,
                &mut vec![],
                &mut differences_out,
            );
            for mut keys in differences_out {
                if keys.first().is_some_and(|k| k == "board") {
                    keys.remove(0);
                    board_diff.push(keys);
                } else {
                    project_diff.push(keys)
                }
            }
        }
        Err(_) => {
            differences(
                &serde_json::to_value(&board)?,
                &expected_board,
                &mut vec![],
                &mut board_diff,
            );
            let mut diff = vec![];
            differences(
                &serde_json::to_value(&env)?,
                &serde_json::to_value(&base)?,
                &mut vec![],
                &mut diff,
            );
            for keys in diff {
                if !project_diff.contains(&keys)
                    && keys[0] != "libraries"
                    && !(keys[0] == "fabric" && expected.fabric.is_some())
                {
                    project_diff.push(keys)
                }
            }
        }
    }
    for mut keys in board_diff {
        let mut overrides = env.board_overrides.as_ref().and_then(|t| t.get(&keys[0]));
        for k in &keys[1..] {
            overrides = overrides.and_then(|v| v.get(k))
        }
        if overrides.is_some() {
            keys.insert(0, "board_overrides".into());
            project_diff.push(keys);
        } else {
            let expected_value = keys.iter().fold(&expected_board, |value, key| &value[key]);
            let hint = if expected_value.is_null() {
                "Remove this setting or export for a desktop build.".to_string()
            } else {
                format!("Use {expected_value} or export for a desktop build.")
            };
            let message = format!(
                "{} differs from the {} browser SDK. {hint} {}",
                keys.join("."),
                req.target,
                resolved_error.as_deref().unwrap_or("")
            );
            diagnostics.push(field(
                path,
                text,
                &keys.iter().map(String::as_str).collect::<Vec<_>>(),
                message,
            ));
        }
    }
    for keys in project_diff {
        let mut parts = vec!["env", name.as_str()];
        parts.extend(keys.iter().map(String::as_str));
        let message = format!(
            "{} is incompatible with this browser SDK. {}",
            keys.join("."),
            resolved_error
                .as_deref()
                .unwrap_or("Restore this setting or export for a desktop build.")
        );
        diagnostics.push(field(PROJECT, manifest, &parts, message));
    }
    if diagnostics.is_empty() && incompatible {
        // Circuit errors name their core or setting first.
        let error = resolved_error.as_deref().unwrap_or_default();
        let setting = error.strip_prefix("[fabric] ").unwrap_or(error);
        let setting = setting.split([' ', '=']).next().unwrap_or_default();
        let at = if error.starts_with("[fabric.capture]") {
            ["capture", capture_list(manifest, &name, error)]
        } else if error.starts_with("[fabric.external_clock]") {
            ["external_clock", ""]
        } else if matches!(setting, "clock_mhz" | "core_mhz" | "external_clock") {
            [setting, ""]
        } else {
            let core = error.strip_prefix("fabric core ");
            [
                "cores",
                core.and_then(|e| e.split(':').next()).unwrap_or_default(),
            ]
        };
        diagnostics.push(field(
            PROJECT,
            manifest,
            &["env", &name, "fabric", at[0], at[1]],
            resolved_error.clone().unwrap_or_else(|| {
                "The resolved configuration requires a different browser SDK.".into()
            }),
        ));
    }
    Ok(Report {
        diagnostics,
        environment: name,
        rust_flash,
        capture,
        pins: pins(&env, &board),
        pioc: ch32::Package::of(&board.chip).map(|_| board.pioc.is_some()),
        live: env.live,
        rules,
        wrong_board: board.id != expected.board.id || board.chip != expected.board.chip,
    })
}

pub(super) fn require(req: &Request) -> Result<()> {
    let report = check(req)?;
    if let Some(first) = report.diagnostics.first() {
        bail!(
            "{}:{}:{}: {}",
            first.path,
            first.line,
            first.column,
            first.message
        )
    }
    Ok(())
}

pub(super) fn validate(req: &Request) -> Result<Value> {
    let mut report = check(req)?;
    if report.diagnostics.is_empty()
        && !req.rust_project()?
        && let Err(error) = super::packages::plan(req, None)
    {
        report.diagnostics.push(field(
            PROJECT,
            &req.files[PROJECT],
            &["env", &report.environment, "libraries"],
            format!("{error:#}"),
        ));
    }
    Ok(serde_json::to_value(report)?)
}

#[cfg(test)]
mod tests {
    use super::super::execute;
    use serde_json::{Value, json};

    const EDGES: &str = "module edges(input clk, input bus_we, input [0:0] bus_addr, input [31:0] bus_wdata, output [31:0] bus_rdata, input pulse);\nassign bus_rdata = 0;\nendmodule\n";
    const CORE: &str = "\n[env.prototype.fabric.cores.edges]\nsource = \"fabric/edges.v\"\nmodule = \"edges\"\nregisters = 2\ninputs = { pulse = \"IO26\" }\n";

    fn ask(kind: &str, base: &str, extra: &str) -> Value {
        ask_about(kind, base, &format!("{base}{extra}"))
    }
    fn ask_about(kind: &str, base: &str, project: &str) -> Value {
        execute(
            &serde_json::to_vec(&json!({
                kind: true,
                "target": "diretta",
                "base": base,
                "files": {
                    "weird.toml": project,
                    "boards/diretta.toml": weird_board_config::DIRETTA,
                    "fabric/edges.v": EDGES,
                },
            }))
            .unwrap(),
        )
        .unwrap()
    }
    const ARDUINO: &str = include_str!("../../../../web/compiler/diretta/weird.toml");

    fn rust() -> String {
        ARDUINO
            .replace("\"arduino\"", "\"rust\"")
            .replace("boot = \"ag32-usb\"\n", "")
    }

    #[test]
    fn rust_projects_add_their_own_circuit() {
        assert_eq!(ask("validate", &rust(), CORE)["diagnostics"], json!([]));
        let plan = ask("circuit", &rust(), CORE);
        assert!(
            plan["board"]
                .as_str()
                .unwrap()
                .contains("pub edges: weird_hal::chip::fabric::Registers<2>")
        );
        assert_eq!(plan["circuit"]["request"]["usb_divider"], 5);
        assert_eq!(plan["circuit"]["packaged"], false);
        assert_eq!(ask("circuit", &rust(), "")["circuit"]["packaged"], true);
    }

    #[test]
    fn capture_settings_are_checked_without_a_build() {
        let capture = |signals: &str| {
            let extra = format!("{CORE}\n[env.prototype.fabric.capture]\nsignals = [{signals}]\n");
            ask("validate", &rust(), &extra)
        };
        let report = capture("\"edges.pulse\", \"edges.bus_wdata[7:0]\"");
        assert_eq!(report["diagnostics"], json!([]));
        assert_eq!(report["capture"]["hz"], 20_000_000);
        assert_eq!(report["capture"]["samples"], 512);
        assert_eq!(
            report["capture"]["signals"][1],
            json!({"name": "edges.bus_wdata[7:0]", "width": 8})
        );
        for (signals, expected) in [
            ("\"edges.none\"", "no signal none"),
            ("\"none.pulse\"", "no core"),
            ("\"edges.bus_wdata[31:0]\"", "up to 18 bits"),
            ("", "at least one"),
        ] {
            let report = capture(signals);
            assert_eq!(report["capture"], Value::Null);
            let first = &report["diagnostics"][0];
            assert!(
                first["message"].as_str().unwrap().contains(expected),
                "{first}"
            );
            assert_eq!(first["line"], 28, "{first}");
        }
        assert_eq!(ask("validate", &rust(), "")["capture"], Value::Null);
        // Controls are on their own line.
        for (controls, expected) in [
            ("\"edges.none\"", "no signal none"),
            ("\"edges.clk\"", "comes from the processor"),
        ] {
            let report = capture(&format!("\"edges.pulse\"]\ncontrols = [{controls}"));
            let first = &report["diagnostics"][0];
            assert!(
                first["message"].as_str().unwrap().contains(expected),
                "{first}"
            );
            assert_eq!(first["line"], 29, "{first}");
        }
        let report = capture("\"edges.pulse\"]\ncontrols = [\"edges.pulse\"");
        assert_eq!(report["diagnostics"], json!([]));
        assert_eq!(
            report["capture"]["controls"],
            json!([{"name": "edges.pulse", "width": 1}])
        );
    }

    #[test]
    fn circuits_change_the_clock_and_connect_peripherals() {
        let peripherals = "\n[env.prototype.fabric]\nclock_mhz = 60\n\n[env.prototype.fabric.cores.bus]\ncore = \"spi0\"\npins = { sck = \"IO1\", cs = \"IO5\", mosi = \"IO7\", miso = \"IO8\" }\n\n[env.prototype.fabric.cores.console]\ncore = \"uart1\"\npins = { tx = \"IO26\", rx = \"IO9\" }\n";
        assert_eq!(
            ask("validate", &rust(), peripherals)["diagnostics"],
            json!([])
        );
        let plan = ask("circuit", &rust(), peripherals);
        let board = plan["board"].as_str().unwrap();
        assert!(board.contains("weird_hal::chip::uart::Uart1::new(clock_hz, 115200)"));
        assert!(board.contains("FABRIC_CLOCK_HZ: u32 = 60000000;"));

        // Sketches and Python have no board.rs. Their runtime reads a table.
        assert_eq!(
            ask("validate", ARDUINO, peripherals)["diagnostics"],
            json!([])
        );
        let plan = ask("circuit", ARDUINO, peripherals);
        assert_eq!(plan["board"], Value::Null);
        assert_eq!(plan["clock_hz"], 60_000_000);
        let assembly = plan["assembly"].as_str().unwrap();
        for part in [
            ".word 60000000,1,60000000,1,weird_circuit_bytes,connections,2",
            // The UART's pins are IO26 and IO9, and the lights' first is IO18.
            "\n.word 327938,0,4278845210,4294967295,4294967295,4294967295\n",
            "\n.word 0,1610612736,4294967058,4294967295,4294967295,4294967295\n",
            "\ncall weird_start_spi0\n",
        ] {
            assert!(assembly.contains(part), "{assembly}");
        }
        assert!(!assembly.contains("weird_start_uart1"));
        // Another circuit can come first in the order of their registers.
        let plan = ask("circuit", ARDUINO, CORE);
        assert!(plan["assembly"].as_str().unwrap().contains(",1610612992,"));
        // Only the drivers that the circuit needs are part of a Python program.
        let links = ask("circuit", ARDUINO, peripherals)["links"].to_string();
        assert!(links.contains("weird_machine_uart=weird_uart_type"));
        assert!(links.contains("weird_machine_can=weird_machine_missing"));
    }

    #[test]
    fn a_circuit_can_take_its_clock_from_a_pin() {
        let clocked = |base: &str| {
            let base = base.replace(
                "[env.prototype.fabric.cores.lights]\ncore = \"gpio\"\npins = { p0 = \"IO18\" }\n",
                "",
            );
            format!(
                "{base}\n[env.prototype.fabric]\nexternal_clock = {{ pin = \"U0_RX\", max_hz = 500000 }}\n\n[env.prototype.fabric.cores.tick]\nsource = \"fabric/edges.v\"\nmodule = \"tick\"\noutputs = {{ out = \"IO18\" }}\n"
            )
        };
        let ask = |project: String| {
            execute(
                &serde_json::to_vec(&json!({
                    "validate": true,
                    "target": "diretta",
                    "base": rust(),
                    "files": {
                        "weird.toml": project,
                        "boards/diretta.toml": weird_board_config::DIRETTA,
                        "fabric/edges.v": "module tick(input wire clk, output reg out = 0);\nalways @(posedge clk) out <= ~out;\nendmodule\n",
                    },
                }))
                .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(ask(clocked(&rust()))["diagnostics"], json!([]));
        let flash = rust().replace(
            "[env.prototype]\n",
            "[env.prototype]\nboot = \"ag32-usb\"\n",
        );
        assert_eq!(ask(clocked(&flash))["diagnostics"], json!([]));
    }

    #[test]
    fn mistakes_in_the_circuit_are_shown_at_their_setting() {
        let first = |base: &str, project: &str| {
            ask_about("validate", base, project)["diagnostics"][0].clone()
        };
        let clock = "\n[env.prototype.fabric]\nclock_mhz = 7\n";
        let none = CORE.replace("fabric/edges.v", "fabric/none.v");
        for (base, project, expected) in [
            (&rust(), rust() + clock, "at least 20 MHz"),
            (&rust(), rust() + &none, "no such project file"),
            (
                &ARDUINO.into(),
                ARDUINO.replace("IO18", "IO2"),
                "is not a fabric pin",
            ),
        ] {
            let found = first(base, &project);
            let message = found["message"].as_str().unwrap_or_default();
            assert!(message.contains(expected), "{found}");
        }
        assert_eq!(first(&rust(), &(rust() + clock))["line"], 22);
    }
}
