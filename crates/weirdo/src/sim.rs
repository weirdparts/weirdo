//! `weirdo sim`: run testbenches with the Icarus Verilog of the IDE.
//! `app/src/simulation/icarus.ts` runs the same tools in the browser.
mod wasi;

use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::Path,
};
use wasi::{End, Files};
use wasmi::{Engine, Module};
use weird_board_config::fabric::{Assertions, Sources, assertions, is_bench, is_verilog, plain};

const PACK: &[u8] = include_bytes!("../../../toolchains/icarus/icarus.pack");
/// The chip's own parts, such as LUTs, for circuits that name them.
const LIBRARY: &str = include_str!("../../weird-agrv2k/data/synth/prims.v");
const TASKS: [&str; 4] = ["system", "v2005_math", "va_math", "v2009"];
/// Bytes that a simulation may write.
const ROOM: usize = 1 << 30;
/// Where a simulation's files go in the project.
const OUTPUT: &str = "target/weirdo/sim";

pub struct Simulator {
    engine: Engine,
    tools: BTreeMap<String, Module>,
}

impl Simulator {
    pub fn load() -> Result<Self> {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(PACK).read_to_end(&mut bytes)?;
        let head = bytes
            .windows(2)
            .position(|pair| pair == b"\n\n")
            .context("the simulator is damaged")?;
        let mut config = wasmi::Config::default();
        config
            .set_max_recursion_depth(100_000)
            .set_max_stack_height(16_000_000);
        let engine = Engine::new(&config);
        let mut tools = BTreeMap::new();
        let mut at = head + 2;
        for line in std::str::from_utf8(&bytes[..head])?.lines() {
            let (name, size) = line.split_once(' ').context("the simulator is damaged")?;
            let end = at + size.parse::<usize>()?;
            let name = name.trim_end_matches(".wasm").to_owned();
            tools.insert(name, Module::new(&engine, &bytes[at..end])?);
            at = end;
        }
        Ok(Simulator { engine, tools })
    }

    fn run(&self, args: &[&str], files: &mut Files, print: &mut dyn FnMut(&str)) -> Result<End> {
        let mut rest = Vec::new();
        let end = wasi::run(
            &self.engine,
            &self.tools[args[0]],
            args,
            files,
            ROOM,
            &mut |bytes| {
                rest.extend_from_slice(bytes);
                while let Some(end) = rest.iter().position(|&b| b == b'\n') {
                    print(&String::from_utf8_lossy(&rest[..end]));
                    rest.drain(..=end);
                }
            },
        )
        .with_context(|| format!("{} stopped", args[0]))?;
        if !rest.is_empty() {
            print(&String::from_utf8_lossy(&rest));
        }
        Ok(end)
    }
}

/// Every file in the folders where a project keeps Verilog.
pub fn project_files(root: &Path) -> Files {
    fn walk(root: &Path, folder: &str, files: &mut Files) {
        for entry in fs::read_dir(root.join(folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let path = format!("{folder}/{name}");
            if name.starts_with('.') {
                continue;
            }
            if entry.path().is_dir() {
                walk(root, &path, files);
            } else if let Ok(bytes) = fs::read(entry.path()) {
                files.insert(path, bytes);
            }
        }
    }
    let mut files = Files::new();
    for folder in ["fabric", "src"] {
        walk(root, folder, &mut files);
    }
    files
}

/// The Verilog of the files, as text.
pub fn verilog(files: &Files) -> BTreeMap<String, String> {
    files
        .iter()
        .filter(|(path, _)| is_verilog(path))
        .map(|(path, text)| (path.clone(), String::from_utf8_lossy(text).into_owned()))
        .collect()
}

/// The testbenches to run: all, or the one that is or belongs to `file`.
fn choose(files: &Files, file: Option<&str>) -> Result<Vec<String>> {
    let benches = || {
        files
            .keys()
            .filter(|path| is_verilog(path) && is_bench(path))
    };
    let Some(file) = file else {
        ensure!(
            benches().next().is_some(),
            "this project has no testbench. Add one, such as fabric/blinker_tb.v"
        );
        return Ok(benches().cloned().collect());
    };
    let path = plain(file);
    // `fabric/edges_tb.v`, `fabric/edges.v` or just `edges`.
    let stem = |path: &str| {
        let name = path.rsplit('/').next().unwrap_or(path);
        let name = name.trim_end_matches(".sv").trim_end_matches(".v");
        name.trim_end_matches("_tb").to_owned()
    };
    let found: Vec<&String> = benches()
        .filter(|bench| {
            if path.contains('/') {
                **bench == path
                    || path
                        .rsplit_once('.')
                        .is_some_and(|(name, kind)| **bench == format!("{name}_tb.{kind}"))
            } else {
                stem(bench) == stem(&path)
            }
        })
        .collect();
    match found[..] {
        [bench] => Ok(vec![bench.clone()]),
        [] if files.contains_key(&path) && is_verilog(&path) => {
            let (name, kind) = path.rsplit_once('.').unwrap_or_default();
            bail!("{path} has no testbench. Add one as {name}_tb.{kind}")
        }
        [] => bail!(
            "no testbench {path}. Testbenches are in fabric/ or src/ and end in _tb.v or _tb.sv"
        ),
        _ => bail!(
            "{path} could be {} or {}. Give its path",
            found[0],
            found[1]
        ),
    }
}

/// The build reads these as Verilog-2005, where words such as "bit" are free to use.
fn is_plain(path: &str) -> bool {
    path.ends_with(".v") && !is_bench(path)
}

/// `path:line: rest`, for a message that names a place.
fn place(line: &str) -> Option<(&str, &str)> {
    let (path, rest) = line.split_once(':')?;
    let digits = rest.find(|c: char| !c.is_ascii_digit())?;
    (digits > 0 && !path.contains(' ') && rest[digits..].starts_with(": "))
        .then(|| (&line[..path.len() + 1 + digits], &rest[digits + 2..]))
}

/// Icarus' message with its place first and a severity after it.
fn message(line: &str, files: &Files) -> String {
    for (start, severity) in [
        ("FATAL: ", "error"),
        ("ERROR: ", "error"),
        ("WARNING: ", "warning"),
    ] {
        if let Some((at, rest)) = line.strip_prefix(start).and_then(place) {
            let rest = match rest.trim() {
                "" => "this assertion failed",
                rest => rest,
            };
            return format!("{at}: {severity}: {rest}");
        }
    }
    let Some((at, "syntax error")) = place(line) else {
        return line.to_owned();
    };
    let (path, number) = at.split_once(':').unwrap_or_default();
    let text = files
        .get(path)
        .map(|text| String::from_utf8_lossy(text))
        .unwrap_or_default();
    let code = number
        .parse::<usize>()
        .ok()
        .and_then(|number| text.lines().nth(number.wrapping_sub(1)))
        .unwrap_or_default();
    let system = code
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| {
            matches!(
                word,
                "logic"
                    | "bit"
                    | "byte"
                    | "int"
                    | "always_ff"
                    | "always_comb"
                    | "always_latch"
                    | "typedef"
                    | "enum"
                    | "struct"
                    | "package"
                    | "import"
                    | "interface"
                    | "unique"
                    | "priority"
            )
        });
    let hint = if is_plain(path) && system {
        ". SystemVerilog needs a .sv file"
    } else {
        ""
    };
    format!("{at}: error: syntax error{hint}")
}

/// Run one testbench and write its files. Returns whether it passed.
fn simulate(
    tools: &Simulator,
    root: &Path,
    project: &Files,
    bench: &str,
    waves: bool,
) -> Result<bool> {
    // The reader may have closed the pipe.
    let mut print = |line: &str| drop(writeln!(std::io::stdout(), "{line}"));
    let (passed, files) = run_bench(tools, root, project, bench, waves, &mut print)?;
    let output = root.join(OUTPUT);
    for (path, bytes) in &files {
        let path = output.join(path);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
        eprintln!(
            "Wrote {}",
            path.strip_prefix(root).unwrap_or(&path).display()
        );
    }
    Ok(passed)
}

/// Run one testbench. Returns whether it passed, and the files it wrote.
pub fn run_bench(
    tools: &Simulator,
    root: &Path,
    project: &Files,
    bench: &str,
    waves: bool,
    output: &mut dyn FnMut(&str),
) -> Result<(bool, Files)> {
    let read = |path: &str| fs::read_to_string(root.join(path)).ok();
    let verilog = verilog(project);
    let mut sources = Sources::new(verilog, &read);
    let top = sources
        .top(bench)
        .with_context(|| format!("add a module to {bench}"))?;
    let order = sources.order(bench);
    let mut texts = sources.into_files();
    for path in &order {
        let text = texts.get_mut(path).context("missing file")?;
        for (line, problem) in assertions(path, text, Assertions::Simulate) {
            output(&format!("{path}:{}: warning: {problem}", line + 1));
        }
    }
    let mut files = project.clone();
    for (path, text) in &texts {
        files.insert(path.clone(), text.clone().into_bytes());
    }
    let before = files.clone();

    let library = library(order.iter().map(|path| texts[path].as_str()));
    // One file's settings must not reach the next.
    let mut list: Vec<&str> = Vec::new();
    for path in &order {
        if is_plain(path) {
            list.extend([".icarus/plain.v", path, ".icarus/end.v"]);
        } else {
            list.extend([path.as_str(), ".icarus/next.v"]);
        }
    }
    if !library.is_empty() {
        list.push(".icarus/library.v");
    }
    let record = waves && !order.iter().any(|path| texts[path].contains("$dumpvars"));
    if record {
        list.push(".icarus/waves.v");
    }
    let mut config = String::from("basedir:/.icarus\n");
    for name in TASKS {
        config += &format!("module:/.icarus/{name}.vpi\n");
        files.insert(format!(".icarus/{name}.vpi"), Vec::new());
    }
    for option in [
        "2012",
        "no-specify",
        "no-interconnect",
        "supported-assertions",
        "xtypes",
        "icarus-misc",
    ] {
        config += &format!("generation:{option}\n");
    }
    config += &format!("timescale:1ns/1ns\nwarnings:dfilps\nroot:{top}\n");
    if record {
        config += "root:weirdo_waves\n";
    }
    config += "functor:cprop\nfunctor:nodangle\nflag:DLL=vvp.tgt\nflag:VVP_EXECUTABLE=vvp\n\
        iwidth:32\nwidthcap:65536\nout:/.icarus/design.vvp\n";
    let name = bench.rsplit('/').next().unwrap_or(bench);
    let name = name.split('.').next().unwrap_or(name);
    for (path, text) in [
        ("library.v", library),
        ("plain.v", "`begin_keywords \"1364-2005\"\n".to_owned()),
        ("end.v", "`end_keywords\n`default_nettype wire\n".to_owned()),
        ("next.v", "`default_nettype wire\n".to_owned()),
        (
            "waves.v",
            format!(
                "`begin_keywords \"1364-2005\"\nmodule weirdo_waves;\n  initial begin $dumpfile(\"{name}.vcd\"); $dumpvars(0, {top}); end\nendmodule\n`end_keywords\n"
            ),
        ),
        ("sources", list.join("\n") + "\n"),
        (
            "defines",
            "D:__ICARUS__=1\nI:fabric\nrelative include:true\n".to_owned(),
        ),
        ("config", config),
    ] {
        files.insert(format!(".icarus/{path}"), text.into_bytes());
    }

    let mut failed = false;
    let mut print = |line: &str| {
        let hidden = line.is_empty()
            || line == "I give up."
            || line.starts_with("VCD info: ")
            || line.starts_with(".icarus/")
            || line.starts_with("VCD warning: .icarus")
            || line.contains("System task ($error) cannot be synthesized")
            || line.contains("constant selects in always_");
        if hidden {
            return;
        }
        let line = message(line, &before);
        failed |= place(&line).is_some_and(|(_, rest)| rest.starts_with("error: "));
        output(&line);
    };
    for args in [
        &[
            "ivlpp",
            "-L",
            "-F/.icarus/defines",
            "-f/.icarus/sources",
            "-o/.icarus/design.i",
        ][..],
        &["ivl", "-C/.icarus/config", "--", "/.icarus/design.i"],
        &["vvp", "-n", "/.icarus/design.vvp"],
    ] {
        match tools.run(args, &mut files, &mut print)? {
            End::Exit(0) => (),
            End::Exit(_) => {
                failed = true;
                break;
            }
            End::Full => {
                eprintln!("Stopped {bench}: it wrote more than 1 GB");
                failed = true;
                break;
            }
        }
    }
    files.retain(|path, bytes| !path.starts_with(".icarus/") && before.get(path) != Some(bytes));
    Ok((!failed, files))
}

/// The modules of the chip's library that the code uses.
fn library<'a>(code: impl Iterator<Item = &'a str>) -> String {
    fn names(text: &str) -> impl Iterator<Item = &str> {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|word| word.starts_with(|c: char| c.is_ascii_uppercase()))
    }
    let mut modules = BTreeMap::new();
    let mut rest = LIBRARY;
    while let Some(at) = rest.find("\nmodule ") {
        let text = &rest[at + 1..];
        let end = text.find("\nendmodule").map_or(text.len(), |end| end + 10);
        if let Some(name) = names(&text["module ".len()..end]).next() {
            modules.insert(name, &text[..end]);
        }
        rest = &text[end..];
    }
    let mut wanted: Vec<&str> = code.flat_map(names).collect();
    let mut out = String::new();
    while let Some(name) = wanted.pop() {
        if let Some(text) = modules.remove(name) {
            out += text;
            out.push('\n');
            wanted.extend(names(text));
        }
    }
    out
}

pub fn run(file: Option<&str>, waves: bool) -> Result<()> {
    let (root, _) = weird_board_config::discover(&std::env::current_dir()?)?;
    let project = project_files(&root);
    let benches = choose(&project, file)?;
    let tools = Simulator::load()?;
    let mut failed = Vec::new();
    for bench in &benches {
        eprintln!("Simulating {bench}");
        if !simulate(&tools, &root, &project, bench, waves)? {
            failed.push(bench.as_str());
        }
    }
    match (failed.as_slice(), benches.len()) {
        ([], 1) => eprintln!("Passed"),
        ([], count) => eprintln!("{count} testbenches passed"),
        (_, 1) => bail!("{} failed", benches[0]),
        (failed, count) => bail!(
            "{} of {count} testbenches failed: {}",
            failed.len(),
            failed.join(", ")
        ),
    }
    Ok(())
}
