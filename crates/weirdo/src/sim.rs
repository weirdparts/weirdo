//! `weirdo sim`: run testbenches with the Icarus Verilog of the IDE.
//! `app/src/simulation/icarus.ts` runs the same tools in the browser.
mod python;
mod wasi;

use anyhow::{Context, Result, bail, ensure};
use python::Python;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::Path,
};
use wasi::{End, Files};
use wasmi::{Engine, Module};
use weird_board_config::fabric::{
    Assertions, Sources, assertions, is_bench, is_python, is_source, is_vhdl, plain,
};
use weirdo_core::fabric::cover::{self, Coverage, MARK};

const PACK: &[u8] = include_bytes!("../../../toolchains/icarus/icarus.pack");
/// The chip's own parts, such as LUTs, for circuits that name them.
const LIBRARY: &str = include_str!("../../weird-agrv2k/data/synth/prims.v");
const TASKS: [&str; 4] = ["system", "v2005_math", "va_math", "v2009"];
const COCOTB: &str = ".icarus/cocotb.vpi";
/// Bytes that a simulation may write.
const ROOM: usize = 1 << 30;
/// Where a simulation's files go in the project.
pub const OUTPUT: &str = "target/weirdo/sim";

/// What to keep of a simulation.
#[derive(Clone, Copy, Default)]
pub struct Keep {
    pub waves: bool,
    /// What the testbench compiles to, as `design.vvp`.
    pub design: bool,
}

pub struct Simulator {
    engine: Engine,
    tools: BTreeMap<String, Module>,
}

/// The files of a pack of `path size` lines, a blank line, then the bytes.
fn unpack(pack: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(pack).read_to_end(&mut bytes)?;
    let head = bytes
        .windows(2)
        .position(|pair| pair == b"\n\n")
        .context("the simulator is damaged")?;
    let mut at = head + 2;
    std::str::from_utf8(&bytes[..head])?
        .lines()
        .map(|line| {
            let (name, size) = line.split_once(' ').context("the simulator is damaged")?;
            let from = at;
            at += size.parse::<usize>()?;
            Ok((name.to_owned(), bytes[from..at].to_vec()))
        })
        .collect()
}

impl Simulator {
    pub fn load() -> Result<Self> {
        let mut config = wasmi::Config::default();
        config
            .set_max_recursion_depth(100_000)
            .set_max_stack_height(16_000_000);
        let engine = Engine::new(&config);
        let mut tools = BTreeMap::new();
        for (name, bytes) in unpack(PACK)? {
            let name = name.trim_end_matches(".wasm").to_owned();
            tools.insert(name, Module::new(&engine, &bytes)?);
        }
        Ok(Simulator { engine, tools })
    }

    fn run(
        &self,
        args: &[&str],
        files: &mut Files,
        print: &mut dyn FnMut(&str),
        python: Option<&mut Python>,
    ) -> Result<End> {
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
            python,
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

/// The Verilog and VHDL of the files, as text.
pub fn verilog(files: &Files) -> BTreeMap<String, String> {
    files
        .iter()
        .filter(|(path, _)| is_source(path))
        .map(|(path, text)| (path.clone(), String::from_utf8_lossy(text).into_owned()))
        .collect()
}

/// `edges` for `fabric/edges.v` and for its testbenches.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.split('.').next().unwrap_or(name);
    name.trim_end_matches("_tb")
}

/// The testbenches to run: all, or the one that is or belongs to `file`.
pub fn choose(files: &Files, file: Option<&str>) -> Result<Vec<String>> {
    let benches = || files.keys().filter(|path| is_bench(path));
    let Some(file) = file else {
        ensure!(
            benches().next().is_some(),
            "this project has no testbench. Add one, such as fabric/blinker_tb.v"
        );
        return Ok(benches().cloned().collect());
    };
    let path = plain(file);
    // `fabric/edges_tb.v`, `fabric/edges.v` or just `edges`.
    let found: Vec<&String> = benches()
        .filter(|bench| {
            if path.contains('/') {
                **bench == path
                    || path
                        .rsplit_once('.')
                        .is_some_and(|(name, kind)| **bench == format!("{name}_tb.{kind}"))
                    || is_source(&path)
                        && (is_python(bench) || is_vhdl(bench) || is_vhdl(&path))
                        && stem(bench) == stem(&path)
            } else {
                stem(bench) == stem(&path)
            }
        })
        .collect();
    match found[..] {
        [bench] => Ok(vec![bench.clone()]),
        [] if files.contains_key(&path) && is_source(&path) => {
            let (name, kind) = path.rsplit_once('.').unwrap_or_default();
            bail!("{path} has no testbench. Add one as {name}_tb.{kind}")
        }
        [] => bail!(
            "no testbench {path}. Testbenches are in fabric/ or src/ and end in _tb.v, _tb.sv, _tb.vhd or _tb.py"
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
    coverage: Option<&mut Coverage>,
) -> Result<bool> {
    // The reader may have closed the pipe.
    let mut print = |line: &str| drop(writeln!(std::io::stdout(), "{line}"));
    let keep = Keep {
        waves,
        ..Keep::default()
    };
    let (passed, files) = run_bench(tools, root, project, bench, keep, coverage, &mut print)?;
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
    keep: Keep,
    coverage: Option<&mut Coverage>,
    output: &mut dyn FnMut(&str),
) -> Result<(bool, Files)> {
    let read = |path: &str| fs::read_to_string(root.join(path)).ok();
    let verilog = verilog(project);
    let mut sources = Sources::new(verilog, &read);
    let main = &sources.tested(bench)?;
    let order = match sources.order(main) {
        Ok(order) => order,
        // Mistakes in VHDL, which have their places.
        Err(error) if format!("{error}").contains(": error: ") => {
            format!("{error}").lines().for_each(output);
            return Ok((false, Files::new()));
        }
        Err(error) => return Err(error),
    };
    sources.warnings.iter().for_each(|line| output(line));
    let top = sources.top(main).with_context(|| match is_vhdl(main) {
        true => format!("add an entity to {main}"),
        false => format!("add a module to {main}"),
    })?;
    let mut texts = sources.into_files();
    for path in &order {
        let text = texts.get_mut(path).context("missing file")?;
        for (line, problem) in assertions(path, text, Assertions::Simulate) {
            output(&format!("{path}:{}: warning: {problem}", line + 1));
        }
    }
    let job = Job {
        tools,
        root,
        project,
        bench,
        top: &top,
        order: &order,
    };
    let measured = coverage.is_some();
    if let Some(coverage) = coverage {
        let mut marked = texts.clone();
        // The library's blocks have tests of their own.
        marked.retain(|path, _| project.contains_key(path));
        coverage.mark(&mut marked);
        let marked = texts.clone().into_iter().chain(marked).collect();
        let mut marks = Vec::new();
        if let Some((passed, mut files)) = job.run(
            &marked,
            Keep {
                waves: true,
                ..keep
            },
            Some(&mut marks),
            output,
        )? {
            for dump in files.values().filter(|bytes| bytes.starts_with(b"$date")) {
                coverage.add(marks.iter().map(String::as_str), &cover::values(dump));
            }
            if !keep.waves {
                files.remove(&job.dump());
            }
            return Ok((passed, files));
        }
    }
    let (passed, files) = job.run(&texts, keep, None, output)?.unwrap_or_default();
    if measured && passed {
        output(&format!("Weirdo can't measure the coverage of {bench}"));
    }
    Ok((passed, files))
}

/// A testbench and what it needs.
struct Job<'a> {
    tools: &'a Simulator,
    root: &'a Path,
    project: &'a Files,
    bench: &'a str,
    top: &'a str,
    order: &'a [String],
}

impl Job<'_> {
    /// The file that gets the waves.
    fn dump(&self) -> String {
        let name = self.bench.rsplit('/').next().unwrap_or(self.bench);
        format!("{}.vcd", name.split('.').next().unwrap_or(name))
    }

    /// Compile and run it. Returns nothing if Verilog with marks for coverage
    /// doesn't compile.
    fn run(
        &self,
        texts: &BTreeMap<String, String>,
        keep: Keep,
        mut marks: Option<&mut Vec<String>>,
        output: &mut dyn FnMut(&str),
    ) -> Result<Option<(bool, Files)>> {
        let Job {
            tools,
            root,
            project,
            bench,
            top,
            order,
        } = *self;
        let python = is_python(bench);
        let mut files = project.clone();
        for (path, text) in texts {
            files.insert(path.clone(), text.clone().into_bytes());
        }
        let before = files.clone();

        let library = library(order.iter().map(|path| texts[path].as_str()));
        // One file's settings must not reach the next.
        let mut list: Vec<&str> = Vec::new();
        for path in order {
            if is_plain(path) {
                list.extend([".icarus/plain.v", path, ".icarus/end.v"]);
            } else {
                list.extend([path.as_str(), ".icarus/next.v"]);
            }
        }
        if !library.is_empty() {
            list.push(".icarus/library.v");
        }
        let record = keep.waves && !order.iter().any(|path| texts[path].contains("$dumpvars"));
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
        if python {
            files.insert(COCOTB.into(), Vec::new());
        }
        // Python can wait for parts of a nanosecond.
        let precision = if python { "1ps" } else { "1ns" };
        config += &format!("timescale:1ns/{precision}\nwarnings:dfilps\nroot:{top}\n");
        if record {
            config += "root:weirdo_waves\n";
        }
        config += "functor:cprop\nfunctor:nodangle\nflag:DLL=vvp.tgt\nflag:VVP_EXECUTABLE=vvp\n\
        iwidth:32\nwidthcap:65536\nout:/.icarus/design.vvp\n";
        let dump = self.dump();
        for (path, text) in [
            ("library.v", library),
            ("plain.v", "`begin_keywords \"1364-2005\"\n".to_owned()),
            ("end.v", "`end_keywords\n`default_nettype wire\n".to_owned()),
            ("next.v", "`default_nettype wire\n".to_owned()),
            (
                "waves.v",
                format!(
                    "`begin_keywords \"1364-2005\"\nmodule weirdo_waves;\n  initial begin $dumpfile(\"{dump}\"); $dumpvars(0, {top}); end\nendmodule\n`end_keywords\n"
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
        let running = std::cell::Cell::new(false);
        // What the compiler says about code with marks may have to be said again.
        let mut held: Option<Vec<String>> = marks.is_some().then(Vec::new);
        // A mark can come after text without a line end.
        let mut start = String::new();
        let mut print =
            |line: &str, marks: &mut Option<&mut Vec<String>>, held: &mut Option<Vec<String>>| {
                if let (Some(marks), Some((text, mark))) = (marks, line.split_once(MARK)) {
                    start += text;
                    marks.push(mark.to_owned());
                    return;
                }
                let line = &(std::mem::take(&mut start) + line);
                let hidden = line.is_empty()
                    || line == "I give up."
                    || line.starts_with("VCD info: ")
                    || line.starts_with(".icarus/")
                    || line.starts_with("VCD warning: .icarus")
                    || line.contains("System task ($error) cannot be synthesized")
                    || line.contains("constant selects in always_")
                    || python && line.ends_with(" has no drivers.");
                if hidden {
                    return;
                }
                let line = message(line, &before);
                // About the Verilog that the VHDL became.
                let own = place(&line).is_some_and(|(at, rest)| {
                    let path = at.split(':').next().unwrap_or_default();
                    is_vhdl(path) && !rest.starts_with("error: ")
                });
                if own && !running.get() {
                    return;
                }
                failed |= place(&line).is_some_and(|(_, rest)| rest.starts_with("error: "));
                match held {
                    Some(held) => held.push(line),
                    None => output(&line),
                }
            };
        let mut ended = true;
        for args in [
            &[
                "ivlpp",
                "-L",
                "-F/.icarus/defines",
                "-f/.icarus/sources",
                "-o/.icarus/design.i",
            ][..],
            &["ivl", "-C/.icarus/config", "--", "/.icarus/design.i"],
            if python {
                &["vvp", "-n", "-m/.icarus/cocotb.vpi", "/.icarus/design.vvp"]
            } else {
                &["vvp", "-n", "/.icarus/design.vvp"]
            },
        ] {
            let mut host = None;
            running.set(args[0] == "vvp");
            if args[0] == "vvp" {
                if python {
                    host = Some(Python::start(root, bench, top)?);
                }
                for line in held.take().into_iter().flatten() {
                    print(line.as_str(), &mut None, &mut None);
                }
            }
            let mut print = |line: &str| print(line, &mut marks, &mut held);
            match tools.run(args, &mut files, &mut print, host.as_mut())? {
                End::Exit(0) => (),
                End::Exit(_) if held.is_some() => return Ok(None),
                End::Exit(_) => {
                    ended = false;
                    break;
                }
                End::Full => {
                    eprintln!("Stopped {bench}: it wrote more than 1 GB");
                    ended = false;
                    break;
                }
            }
        }
        print("", &mut None, &mut None);
        let design = files.remove(".icarus/design.vvp");
        files
            .retain(|path, bytes| !path.starts_with(".icarus/") && before.get(path) != Some(bytes));
        if let Some(design) = design.filter(|_| keep.design) {
            files.insert("design.vvp".into(), design);
        }
        Ok(Some((ended && !failed, files)))
    }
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

/// Say what the testbenches don't test, and write it for other tools.
fn report(root: &Path, coverage: &Coverage) -> Result<()> {
    let report = coverage.report();
    drop(writeln!(std::io::stdout(), "{}", report.text()));
    let path = root.join(OUTPUT).join("coverage.info");
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, report.lcov())?;
    eprintln!("Wrote {OUTPUT}/coverage.info");
    Ok(())
}

pub fn run(file: Option<&str>, waves: bool, coverage: bool) -> Result<()> {
    let (root, _) = weird_board_config::discover(&std::env::current_dir()?)?;
    let project = project_files(&root);
    let benches = choose(&project, file)?;
    let tools = Simulator::load()?;
    let mut failed = Vec::new();
    let mut covered = coverage.then(Coverage::default);
    for bench in &benches {
        eprintln!("Simulating {bench}");
        if !simulate(&tools, &root, &project, bench, waves, covered.as_mut())? {
            failed.push(bench.as_str());
        }
    }
    if let Some(covered) = &covered {
        report(&root, covered)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_adds_up_testbenches_and_changes_nothing_else() {
        let circuit = "module gate(input clk, input [1:0] mode, output reg [1:0] q = 0);\n\
             always @(posedge clk)\n\
             if (mode == 0) q <= 1;\n\
             else if (mode == 1) q <= 2;\n\
             else q <= 3;\n\
             endmodule\n";
        let bench = |name: &str, mode: u32| {
            format!(
                "module {name};\nreg clk = 0; wire [1:0] q;\ngate dut (clk, 2'd{mode}, q);\n\
                 initial begin #1 $write(\"q \"); clk = 1; #1 $display(\"is %0d\", q); $finish; end\n\
                 endmodule\n"
            )
        };
        let project = Files::from([
            ("fabric/gate.v".to_owned(), circuit.into()),
            ("fabric/a_tb.v".to_owned(), bench("a_tb", 0).into_bytes()),
            ("fabric/b_tb.v".to_owned(), bench("b_tb", 1).into_bytes()),
        ]);
        let tools = Simulator::load().unwrap();
        let mut coverage = Coverage::default();
        for (path, said) in [("fabric/a_tb.v", "q is 1"), ("fabric/b_tb.v", "q is 2")] {
            let mut with = Vec::new();
            let mut print = |line: &str| with.push(line.to_owned());
            let root = Path::new("/nowhere");
            let cover = Some(&mut coverage);
            let run = run_bench(
                &tools,
                root,
                &project,
                path,
                Keep::default(),
                cover,
                &mut print,
            )
            .unwrap();
            assert_eq!(run, (true, Files::new()));
            let mut without = Vec::new();
            let mut print = |line: &str| without.push(line.to_owned());
            run_bench(
                &tools,
                root,
                &project,
                path,
                Keep::default(),
                None,
                &mut print,
            )
            .unwrap();
            assert_eq!(with, without);
            assert_eq!(with[0], said);
        }
        assert_eq!(
            coverage.report().text(),
            "fabric/gate.v:5: if (mode == 1) was never false\n\
             fabric/gate.v:1: mode[1] never changed\n\
             Covered: lines 66% (2 of 3), branches 80% (4 of 5), signal bits 80% (4 of 5)"
        );
    }

    #[test]
    fn coverage_of_vhdl_is_in_its_own_words() {
        let gate = "library ieee; use ieee.std_logic_1164.all;
entity gate is port (clk : in std_logic; mode : in natural range 0 to 3; q : out std_logic); end;
architecture rtl of gate is begin
  process (clk) begin
    if rising_edge(clk) then
      case mode is
        when 0 => q <= '0';
        when 1 | 2 => q <= '1';
        when others => null;
      end case;
    end if;
  end process;
end;
";
        let bench = r#"library ieee; use ieee.std_logic_1164.all;
entity gate_tb is end;
architecture sim of gate_tb is signal clk, q : std_logic := '0'; begin
  dut : entity work.gate port map (clk, 1, q);
  process begin
    wait for 1 ns; clk <= '1'; wait for 1 ns;
    assert q = '1' report "q is " & std_logic'image(q) severity error;
    assert q = '0' report "q is " & std_logic'image(q) severity error;
    wait;
  end process;
end;
"#;
        let project = Files::from([
            ("fabric/gate.vhd".to_owned(), gate.into()),
            ("fabric/gate_tb.vhd".to_owned(), bench.into()),
        ]);
        let tools = Simulator::load().unwrap();
        let mut coverage = Coverage::default();
        let mut said = Vec::new();
        let mut print = |line: &str| said.push(line.to_owned());
        let (passed, _) = run_bench(
            &tools,
            Path::new("/nowhere"),
            &project,
            "fabric/gate_tb.vhd",
            Keep::default(),
            Some(&mut coverage),
            &mut print,
        )
        .unwrap();
        assert!(!passed);
        assert_eq!(said[0], "fabric/gate_tb.vhd:8: error: q is '1'");
        assert_eq!(
            coverage.report().text(),
            "fabric/gate.vhd:7: this choice never came up\n\
             fabric/gate.vhd:9: this choice never came up\n\
             fabric/gate.vhd:2: mode never changed\n\
             fabric/gate.vhd:2: q was always 1\n\
             Covered: lines 66% (2 of 3), branches 50% (2 of 4), signal bits 25% (1 of 4)"
        );
    }

    /// Testbenches with what GHDL 6.1 printed for them.
    #[test]
    fn vhdl_does_what_it_does_in_ghdl() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../weird-vhdl/tests/ghdl");
        let read = |name: &str| fs::read(folder.join(name)).unwrap();
        let tools = Simulator::load().unwrap();
        for name in [
            "arith", "conf", "edge", "fifo_tb", "files", "flow", "gener", "nest", "recs", "texts",
            "texts2", "uart_tb", "waits",
        ] {
            let bench = format!("{name}.vhd");
            let project = ["mem.hex", "data.txt", &bench]
                .map(|name| (name.to_owned(), read(name)))
                .into();
            let mut said = String::new();
            let mut print = |line: &str| said += &format!("{line}\n");
            let keep = Keep::default();
            run_bench(&tools, &folder, &project, &bench, keep, None, &mut print).unwrap();
            let expected = String::from_utf8(read(&format!("{name}.txt"))).unwrap();
            assert_eq!(said, expected, "{name}");
        }
    }
}
