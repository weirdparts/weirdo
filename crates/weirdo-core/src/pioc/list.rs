//! The programs of a project, for the IDE to load on a board that runs.
use super::{simulate::all, timing::Clocks};
use anyhow::Context;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use weird_pioc_compiler::HostCommand;

#[derive(Debug, Default, Serialize)]
pub struct Programs {
    programs: Vec<Program>,
    /// Files whose programs do not compile, and why.
    broken: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
struct Program {
    name: String,
    path: String,
    /// Its first and last line.
    lines: (usize, usize),
    code: Vec<u16>,
    shared: Vec<Shared>,
    queues: Vec<Shared>,
    commands: Vec<Command>,
    #[serde(rename = "clockHz")]
    clock_hz: u32,
    #[serde(flatten)]
    clocks: Clocks,
}

/// A variable in the shared registers.
#[derive(Debug, Serialize)]
struct Shared {
    name: String,
    /// Its type in Rust.
    kind: String,
    index: u8,
    bytes: u8,
    /// What it starts with, if the program sets that.
    start: Vec<u8>,
    /// Whether the program may change it. Otherwise only the host does.
    written: bool,
}

/// A function that the sketch calls.
#[derive(Debug, Serialize)]
struct Command {
    name: String,
    number: u8,
    /// The register of its first argument. The others and a `u16` result
    /// follow it.
    index: u8,
    arguments: Vec<Argument>,
    returns: String,
}

#[derive(Debug, Serialize)]
struct Argument {
    name: String,
    kind: String,
    bytes: u8,
}

/// Compile every program in `files`.
pub fn list(files: &BTreeMap<String, String>) -> Programs {
    let mut done = Programs::default();
    let parts: BTreeSet<String> = files.values().flat_map(|text| included(text)).collect();
    for (path, text) in files {
        let name = path.rsplit('/').next().unwrap_or(path);
        if parts.contains(&name.to_ascii_lowercase()) {
            continue;
        }
        if !path.ends_with(".rs") && !path.to_ascii_lowercase().ends_with(".asm") {
            continue;
        }
        let mut read = |path: &Path| {
            let file = files.get(&*path.to_string_lossy()).cloned();
            file.context("No such file")
        };
        match all(Path::new(path), text.clone(), &mut read) {
            Ok(found) => done.programs.extend(found.into_iter().map(|p| {
                let (queues, vars): (Vec<_>, Vec<_>) =
                    p.vars.into_iter().partition(|v| v.queue.is_some());
                Program {
                    shared: vars.into_iter().map(shared).collect(),
                    queues: queues.into_iter().map(shared).collect(),
                    commands: p.commands.into_iter().map(command).collect(),
                    name: p.name,
                    path: p.path,
                    lines: p.lines,
                    clock_hz: p.clock_hz,
                    clocks: p.timing.clocks(&p.code),
                    code: p.code,
                }
            })),
            Err(error) => {
                done.broken.insert(path.clone(), error.to_string());
            }
        }
    }
    done
}

/// The files that assembly includes, which are parts of a program.
fn included(text: &str) -> impl Iterator<Item = String> {
    text.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let first = words.next()?;
        let name = words.next()?.trim_matches(['"', '<', '>']);
        let name = name.rsplit(['/', '\\']).next()?;
        first
            .eq_ignore_ascii_case("INCLUDE")
            .then(|| name.to_ascii_lowercase())
    })
}

fn command(command: HostCommand) -> Command {
    Command {
        name: command.name,
        number: command.number,
        index: command.index,
        arguments: command
            .arguments
            .into_iter()
            .map(|(name, ty)| Argument {
                name,
                kind: ty.name(),
                bytes: ty.bytes(),
            })
            .collect(),
        returns: command.returns.name(),
    }
}

fn shared(var: super::steps::Var) -> Shared {
    Shared {
        index: var.address - weird_pioc::sfr::DATA_REG0,
        name: var.name,
        kind: match var.queue {
            Some((size, _)) => format!("Queue<{size}>"),
            None => var.kind,
        },
        bytes: var.bytes,
        start: var.start,
        written: var.written,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_what_can_run() {
        let files = [
            (
                "src/wave.rs",
                "static mut HALF_US: u16 = 258;\nstatic mut N: u8 = 1;\nstatic mut LIST: [u8; 2] = [7; 2];\nfn main() { loop { N += 1; LIST[1] = N; delay_us(HALF_US); } }",
            ),
            (
                "src/led.asm",
                "COUNT EQU SFR_DATA_REG5\nl: INC COUNT\n JMP l\n",
            ),
            ("src/part.asm", " JMP nowhere\n"),
            ("src/whole.asm", "nowhere: NOP\n INCLUDE part.asm\n"),
            ("src/main.rs", "fn other() {}\n"),
            ("src/broken.rs", "fn main() { x(); }\n"),
            (
                "src/lamp.rs",
                "static IN: Queue<4> = Queue::new();\nstatic mut ON: bool = false;\n#[command] fn show(level: u16, on: bool) -> u16 { ON = on; level }\n#[command] fn off() { ON = false; }\nfn main() { loop { host::poll(); if let Some(x) = IN.pop() { ON = x == 1; } } }",
            ),
        ];
        let files = files.map(|(path, text)| (path.to_owned(), text.to_owned()));
        let done = list(&files.into());
        let names: Vec<_> = done.programs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["lamp", "led", "wave", "whole"]);
        assert!(done.broken["src/broken.rs"].starts_with("src/broken.rs:1:"));
        assert_eq!(done.broken.len(), 1);
        let shared = &done.programs[2].shared;
        let about = |n: usize| (shared[n].index, &shared[n].start[..], shared[n].written);
        assert_eq!(about(0), (0, &[2, 1][..], false));
        assert_eq!(about(1), (2, &[1][..], true));
        assert_eq!(about(2), (3, &[7, 7][..], true));
        assert_eq!(shared[2].kind, "[u8; 2]");
        assert_eq!(done.programs[1].shared[0].index, 5);
        assert_eq!(done.programs[1].code.len(), 3);
        let lamp = serde_json::to_value(&done.programs[0]).unwrap();
        assert_eq!(lamp["shared"].as_array().unwrap().len(), 1);
        assert_eq!(lamp["queues"][0]["kind"], "Queue<4>");
        assert_eq!(
            lamp["commands"],
            serde_json::json!([
                {
                    "name": "show",
                    "number": 1,
                    "index": 27,
                    "arguments": [
                        { "name": "level", "kind": "u16", "bytes": 2 },
                        { "name": "on", "kind": "bool", "bytes": 1 },
                    ],
                    "returns": "u16",
                },
                { "name": "off", "number": 2, "index": 32, "arguments": [], "returns": "()" },
            ])
        );
    }

    #[test]
    fn times_lines_loops_and_rules() {
        let files = [
            (
                "src/pulse.rs",
                "timing! { IO0 high: 1 us; }\nfn main() {\n    IO0.set_output();\n    loop {\n        IO0.set_high();\n        delay_ns(980);\n        IO0.set_low();\n        delay_us(4);\n    }\n}\n",
            ),
            (
                "src/blink.asm",
                "; timing: clock: 24 MHz\n; timing: IO0 period: 5..6 clk\n BS SFR_PORT_DIR, SB_PORT_DIR0\n MOVL 1\nl: XOR SFR_PORT_IO, F\n JMP l\n",
            ),
        ];
        let files = files.map(|(path, text)| (path.to_owned(), text.to_owned()));
        let done = serde_json::to_value(list(&files.into())).unwrap();
        assert_eq!(done["broken"], serde_json::json!({}));
        let [blink, pulse] = &done["programs"].as_array().unwrap()[..] else {
            panic!("{done}");
        };
        assert_eq!(blink["clockHz"], 24_000_000);
        assert_eq!(blink["rules"]["2"], serde_json::json!([[6, 6]]));
        assert_eq!(blink["turns"]["6"], serde_json::json!([[3, 3]]));
        assert_eq!(pulse["clockHz"], 48_000_000);
        assert_eq!(pulse["rules"]["1"], serde_json::json!([[48, 48]]));
        assert_eq!(pulse["clocks"]["6"], serde_json::json!([[47, 47]]));
        assert_eq!(pulse["turns"]["4"], serde_json::json!([[243, 243]]));
        assert_eq!(pulse["words"][0]["text"], "BS SFR_PORT_DIR, SB_PORT_DIR0");
        assert_eq!(pulse["words"][0]["line"], 3);
        assert_eq!(pulse["stack"], 0);
    }
}
