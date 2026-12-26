//! `#include "blink.pioc.h"` in a sketch is the PIOC program `blink.rs` or
//! `blink.asm` beside it.
use super::simulate::{assemble, registers};
use anyhow::{Context, Result, anyhow};
use std::{collections::BTreeMap, fmt::Write, path::Path};
use weird_pioc::asm::SymbolKind;
use weird_pioc_compiler::{Direction, HostCommand, Ty};

const SUFFIX: &str = ".pioc.h";
/// Macros of `Arduino.h`, which would replace a constant's name.
const MACROS: &[&str] = &[
    "HIGH", "LOW", "INPUT", "OUTPUT", "CHANGE", "RISING", "FALLING", "DEC", "HEX", "OCT", "BIN",
    "PI", "F", "F_CPU", "B0", "B1",
];

/// The programs that `text` includes.
fn includes(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter_map(|line| {
        let line = line.trim_start().strip_prefix('#')?.trim_start();
        let line = line.strip_prefix("include")?.trim_start();
        let name = line.strip_prefix('"')?.split('"').next()?;
        name.strip_suffix(SUFFIX)
    })
}

/// The headers of the programs that a project's sources include, with their
/// paths. `files` has the project's sources.
pub fn headers(files: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    for (path, text) in files {
        if !matches!(
            Path::new(path).extension().and_then(|e| e.to_str()),
            Some("cpp" | "h" | "hpp" | "ino" | "c" | "cc" | "cxx")
        ) {
            continue;
        }
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        for name in includes(text) {
            let stem = format!("{folder}/{name}");
            let header = stem.clone() + SUFFIX;
            if found.contains_key(&header) || files.contains_key(&header) {
                continue;
            }
            // Without its program, the compiler says which file is missing.
            let source = [".rs", ".asm"].map(|end| stem.clone() + end);
            if let Some(source) = source.iter().find(|path| files.contains_key(*path)) {
                found.insert(header, header_of(source, files)?);
            }
        }
    }
    Ok(found)
}

/// A type in C++.
fn plain(ty: Ty) -> &'static str {
    match ty {
        Ty::Bool => "bool",
        Ty::U8 => "uint8_t",
        Ty::U16 => "uint16_t",
        Ty::Unit => "void",
        _ => "uint32_t",
    }
}

/// The function that calls a command.
fn function(command: &HostCommand) -> String {
    let mut arguments = Vec::new();
    let mut bytes = Vec::new();
    for (name, ty) in &command.arguments {
        let name = if MACROS.contains(&name.as_str()) {
            format!("{name}_")
        } else {
            name.clone()
        };
        match ty {
            Ty::Array(n) => {
                arguments.push(format!("const uint8_t (&{name})[{n}]"));
                bytes.extend((0..*n).map(|i| format!("{name}[{i}]")));
            }
            ty => {
                arguments.push(format!("{} {name}", plain(*ty)));
                bytes.push(format!("uint8_t({name})"));
                if *ty == Ty::U16 {
                    bytes.push(format!("uint8_t({name} >> 8)"));
                }
            }
        }
    }
    let HostCommand {
        name,
        number,
        index,
        returns,
        ..
    } = command;
    format!(
        "constexpr weird::Command<{}> {name}({}) {{ return {{{number}, {index}, {}, {{{}}}}}; }}\n",
        plain(*returns),
        arguments.join(", "),
        bytes.len(),
        bytes.join(", ")
    )
}

fn header_of(source: &str, files: &BTreeMap<String, String>) -> Result<String> {
    let path = Path::new(source);
    let text = &files[source];
    let mut out = format!(
        "// From {source}. Weirdo writes this for each build.\n#pragma once\n#include <weird/Pioc.h>\n#ifndef WEIRD_PIOC\n#error \"{source} needs the PIOC. Add [pioc] to the board file.\"\n#endif\n"
    );
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let name: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let digit = name.starts_with(|c: char| c.is_ascii_digit());
    writeln!(out, "namespace {}{name} {{", if digit { "_" } else { "" })?;
    let mut constants = Vec::new();
    let mut shared = Vec::new();
    let mut commands = String::new();
    let code = if source.ends_with(".rs") {
        let c = weird_pioc_compiler::compile_source(source, text).map_err(|e| {
            // As in the C++ compiler's messages.
            let lines = e.lines().map(|line| {
                let place = line.strip_prefix(source).map(|rest| rest.splitn(4, ':'));
                match place.map(Iterator::collect::<Vec<_>>).as_deref() {
                    Some(["", row, column, what]) => {
                        format!("{source}:{row}:{column}: error:{what}")
                    }
                    _ => line.to_owned(),
                }
            });
            anyhow!("{}", lines.collect::<Vec<_>>().join("\n"))
        })?;
        for (name, ty, value) in c.values {
            constants.push((name, plain(ty), value));
        }
        for var in c.vars {
            let handle = match (var.queue, var.ty) {
                (Some(queue), _) => match queue.direction {
                    Direction::ToPioc => format!("ToPioc<{}>", queue.size),
                    Direction::ToHost => format!("ToHost<{}>", queue.size),
                },
                (None, Ty::Array(n)) => format!("Shared<uint8_t[{n}]>"),
                (None, ty) => format!("Shared<{}>", plain(ty)),
            };
            shared.push((var.name, handle, var.index));
        }
        for command in &c.commands {
            commands += &function(command);
        }
        c.assembly.code
    } else {
        let mut read = |path: &Path| {
            let path = path.to_string_lossy();
            files.get(&*path).cloned().context("No such file")
        };
        let assembly = assemble(path, text, &mut read).map_err(|e| {
            let lines = e.diagnostics.iter().map(|d| {
                let file = e.files.get(d.file).map_or(source, String::as_str);
                format!("{file}:{}: error: {}", d.line, d.message)
            });
            anyhow!("{}", lines.collect::<Vec<_>>().join("\n"))
        })?;
        let registers = registers(text, &assembly);
        for symbol in assembly.symbols {
            if registers.iter().any(|var| var.name == symbol.name) {
                continue;
            }
            let name = match symbol.kind {
                SymbolKind::Label => format!("label_{}", symbol.name),
                SymbolKind::Constant => symbol.name,
            };
            constants.push((name, "uint16_t", symbol.value.into()));
        }
        for var in registers {
            let index = var.address - weird_pioc::sfr::DATA_REG0;
            shared.push((var.name, "Shared<uint8_t>".into(), index));
        }
        assembly.code
    };
    for (name, kind, value) in constants {
        if !MACROS.contains(&name.as_str()) {
            writeln!(out, "constexpr {kind} {name} = {value};")?;
        }
    }
    for (name, handle, index) in shared {
        writeln!(out, "constexpr weird::{handle} {name}{{{index}}};")?;
    }
    out += &commands;
    writeln!(out, "constexpr uint16_t code[{}] = {{", code.len())?;
    for words in code.chunks(8) {
        let words: Vec<_> = words.iter().map(|w| format!("0x{w:04x}")).collect();
        writeln!(out, "    {},", words.join(", "))?;
    }
    writeln!(out, "}};\n}}")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter()
            .map(|(path, text)| (path.to_string(), text.to_string()))
            .collect()
    }

    #[test]
    fn a_sketch_includes_its_programs() {
        let mut project = files(&[
            (
                "src/main.cpp",
                "#include \"blink.pioc.h\"\n # include \"parts/tone.pioc.h\"\n#include \"gone.pioc.h\"\n",
            ),
            (
                "src/blink.rs",
                "pub const HIGH: u8 = 1; const FAST: u16 = 300; static mut HALF_US: u16 = 5; static mut ON: bool = true; static mut BUF: [u8; 3] = [0; 3];\nfn main() { IO0.set_output(); loop { IO0.toggle(); delay_us(HALF_US); } }",
            ),
            (
                "src/parts/tone.asm",
                "INCLUDE names.inc\nCOUNT EQU SFR_DATA_REG3\nloop: INC COUNT, F\n JMP loop\n",
            ),
            ("src/parts/names.inc", "SPEED EQU 7\n"),
            ("src/unused.asm", "nonsense here\n"),
        ]);
        let found = headers(&project).unwrap();
        assert_eq!(found.len(), 2);
        let blink = &found["src/blink.pioc.h"];
        for line in [
            "namespace blink {",
            "constexpr uint16_t FAST = 300;",
            "constexpr weird::Shared<uint16_t> HALF_US{0};",
            "constexpr weird::Shared<bool> ON{2};",
            "constexpr weird::Shared<uint8_t[3]> BUF{3};",
        ] {
            assert!(blink.contains(line), "{blink}");
        }
        assert!(!blink.contains("HIGH"), "{blink}");
        project.insert(
            "src/blink.rs".into(),
            "static IN: Queue<4> = Queue::new(); static OUT: Queue<8> = Queue::new();\n#[command] fn go(a: u16, on: bool, all: [u8; 2]) {}\n#[command] fn count() -> u16 { 3 }\nfn main() { loop { host::poll(); if let Some(x) = IN.pop() { OUT.push(x); } } }".into(),
        );
        let queues = headers(&project).unwrap()["src/blink.pioc.h"].clone();
        for line in [
            "constexpr weird::ToPioc<4> IN{0};",
            "constexpr weird::ToHost<8> OUT{6};",
            "constexpr weird::Command<void> go(uint16_t a, bool on, const uint8_t (&all)[2]) { return {1, 27, 5, {uint8_t(a), uint8_t(a >> 8), uint8_t(on), all[0], all[1]}}; }",
            "constexpr weird::Command<uint16_t> count() { return {2, 30, 0, {}}; }",
        ] {
            assert!(queues.contains(line), "{queues}");
        }
        let tone = &found["src/parts/tone.pioc.h"];
        for line in [
            "constexpr uint16_t SPEED = 7;",
            "constexpr weird::Shared<uint8_t> COUNT{3};",
            "constexpr uint16_t label_loop = 1;",
        ] {
            assert!(tone.contains(line), "{tone}");
        }

        project.insert("src/parts/tone.asm".into(), "loop: BOGUS\n".into());
        let error = headers(&project).unwrap_err().to_string();
        assert!(
            error.starts_with("src/parts/tone.asm:1: error: "),
            "{error}"
        );
        project.insert("src/blink.rs".into(), "fn main() { nope(); }".into());
        let error = headers(&project).unwrap_err().to_string();
        assert!(error.starts_with("src/blink.rs:1:13: error: "), "{error}");
        // A header that the project has already stays.
        project.insert("src/blink.pioc.h".into(), String::new());
        project.insert("src/parts/tone.pioc.h".into(), String::new());
        assert!(headers(&project).unwrap().is_empty());
    }
}
