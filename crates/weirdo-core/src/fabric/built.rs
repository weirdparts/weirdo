//! Run a testbench on what the FPGA tools make of the circuit, and compare that
//! with the simulation of the Verilog.
//!
//! The testbench runs twice. In between, each module that it tests goes through
//! the synthesis of the build, and the resulting netlist takes its place.
//!
//! [`Builder`] only plans, as [`super::prove::Prover`] does.
use super::{
    compare::{LOG, WAVES},
    explain,
    prove::{Output, Run, SECONDS},
    report, request,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt::Write,
};
use weird_board_config::fabric::{Bundle, Fabric, Sources, circuit, design, is_bench, is_source};

/// The compiled testbench, in the [`Output`] of the first simulation.
pub const DESIGN: &str = "design.vvp";
/// The waves of the first simulation, in the output of the second.
pub const BEFORE: &str = "verilog.vcd";
/// What a [`Synthesis`] leaves.
pub const MAPPED: &str = "mapped.json";
/// Verilog for the chip's parts in a netlist.
const PARTS: &str = include_str!("built_parts.v");
const RAM: &str = include_str!("built_ram.v");
/// The name that the source of a replaced module gets.
const SOURCE: &str = "weirdo_source_";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Same,
    Differs,
    /// An output of the built circuit has no clear value.
    Unknown,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Signal {
    /// As in the waves.
    pub name: String,
    pub built: String,
    pub simulation: String,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Comparison {
    pub outcome: Outcome,
    /// The outputs that differ first.
    pub signals: Vec<Signal>,
    /// When, in the time units of the waves.
    pub time: u64,
    /// The result in words.
    pub text: String,
    /// The waves of the Verilog with the outputs of the built circuit, unless
    /// they are the same.
    pub waves: Option<String>,
    /// The Verilog of the built circuit, by module.
    pub netlists: BTreeMap<String, String>,
}

/// Run the engine's synthesis script on one module.
#[derive(Serialize, Debug, PartialEq)]
pub struct Synthesis {
    pub title: String,
    /// The module in Yosys' own format.
    pub source: String,
    pub settings: BTreeMap<String, String>,
}

/// What to run next, or the result.
#[derive(Serialize, Debug, Default)]
pub struct Step {
    pub run: Option<Run>,
    pub synthesis: Option<Synthesis>,
    /// Simulate the testbench with these files in place of the project's.
    pub simulate: Option<BTreeMap<String, String>>,
    pub result: Option<Comparison>,
}

/// A module that the testbench tests.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Part {
    module: String,
    /// The module's name in `code`.
    top: String,
    file: String,
    /// Its parameters as Verilog numbers.
    params: BTreeMap<String, String>,
    /// Where the testbench has it.
    paths: Vec<String>,
    code: Bundle,
    outputs: Vec<String>,
    netlist: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
enum Stage {
    Start,
    Verilog,
    Elaborate(usize),
    Synthesize(usize),
    Write(usize),
    Built,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Builder {
    files: BTreeMap<String, String>,
    settings: BTreeMap<String, String>,
    /// The modules of the project's circuit.
    circuit: BTreeSet<String>,
    /// The file that the simulation starts with.
    main: String,
    parts: Vec<Part>,
    stage: Stage,
}

impl Builder {
    /// `files` are the project's Verilog, and what it includes and reads.
    pub fn new(files: BTreeMap<String, String>, fabric: Option<&Fabric>) -> Result<Self> {
        let design = fabric.and_then(|fabric| Some((fabric, design(fabric).ok()?)));
        let settings = design.as_ref().map_or(Value::Null, |(f, d)| request(f, d));
        let mut settings: BTreeMap<String, String> = report::synthesis(&settings)
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        settings.remove("AGRV2K_CORE_INSTANCES");
        settings.insert("AGRV2K_INTERNAL_PORTS".into(), "1".into());
        let mut circuit = BTreeSet::new();
        for (_, text) in design.iter().flat_map(|(_, design)| design.files()) {
            circuit.extend(
                Sources::modules(text)
                    .into_iter()
                    .map(|(_, name)| name.to_owned()),
            );
        }
        Ok(Builder {
            files,
            settings,
            circuit,
            main: String::new(),
            parts: Vec::new(),
            stage: Stage::Start,
        })
    }

    /// Take what the last run left and plan the next.
    pub fn step(&mut self, mut output: Output) -> Result<Step> {
        let mut take = |name: &str| -> Result<String> {
            let text = output.files.remove(name);
            text.with_context(|| format!("the tools wrote no {name}"))
        };
        match self.stage {
            Stage::Start => {
                self.stage = Stage::Verilog;
                Ok(Step {
                    simulate: Some(BTreeMap::new()),
                    ..Step::default()
                })
            }
            Stage::Verilog => {
                let Ok(design) = take(DESIGN) else {
                    bail!("{}", problem(&take(LOG)?, "the testbench does not run"))
                };
                self.find(&design)?;
                self.elaborate(0)
            }
            Stage::Elaborate(n) | Stage::Synthesize(n) | Stage::Write(n)
                if output.timeout || output.error.is_some() =>
            {
                let Part { module, code, .. } = &self.parts[n];
                match output.error {
                    None => bail!("{module} is too big to check"),
                    Some(log) => match explain(code, &log) {
                        Some(error) => bail!("{error}"),
                        None => bail!("{module}: {}", log.trim()),
                    },
                }
            }
            Stage::Elaborate(n) => {
                self.stage = Stage::Synthesize(n);
                let module = &self.parts[n].module;
                let mut settings = self.settings.clone();
                settings.insert("AGRV2K_YOSYS_TOP".into(), module.clone());
                Ok(Step {
                    synthesis: Some(Synthesis {
                        title: format!("Synthesizing {module}"),
                        source: take("part.il")?,
                        settings,
                    }),
                    ..Step::default()
                })
            }
            Stage::Synthesize(n) => {
                self.stage = Stage::Write(n);
                let mapped = take(MAPPED)?;
                let part = &mut self.parts[n];
                let design: Value = serde_json::from_str(&mapped)?;
                let ports = design["modules"][&part.module]["ports"].as_object();
                part.outputs = ports
                    .into_iter()
                    .flatten()
                    .filter(|(_, port)| port["direction"] != "input")
                    .map(|(name, _)| name.clone())
                    .collect();
                ensure!(!part.outputs.is_empty(), "{} has no output", part.module);
                Ok(run(
                    &format!("Writing {}", part.module),
                    "read_json mapped.json; techmap -map parts.v; opt_clean; zinit -all; \
                     chtype -set WEIRDO_RAM t:ALTA_BRAM9K; write_verilog -noattr built.v"
                        .into(),
                    BTreeMap::from([
                        (MAPPED.to_owned(), mapped),
                        ("parts.v".to_owned(), PARTS.to_owned()),
                    ]),
                    "built.v",
                ))
            }
            Stage::Write(n) => {
                self.parts[n].netlist = take("built.v")?;
                if n + 1 < self.parts.len() {
                    return self.elaborate(n + 1);
                }
                self.stage = Stage::Built;
                Ok(Step {
                    simulate: Some(self.replaced()?),
                    ..Step::default()
                })
            }
            Stage::Built => {
                let Ok(after) = take(WAVES) else {
                    let why = "the testbench does not run on the built circuit";
                    bail!("{}", problem(&take(LOG)?, why))
                };
                let mut result = compare(&take(BEFORE)?, &after, &self.parts)?;
                for part in &self.parts {
                    let text = part.netlist.clone();
                    result.netlists.insert(part.module.clone(), text);
                }
                Ok(Step {
                    result: Some(result),
                    ..Step::default()
                })
            }
        }
    }

    /// The modules that the testbench tests, from the compiled testbench.
    fn find(&mut self, design: &str) -> Result<()> {
        let all = instances(design);
        let main = all.iter().find(|i| i.is_module && i.parent.is_none());
        self.main = main.map_or_else(String::new, |i| i.file.clone());
        let simulated = self.simulated()?;
        let around = |instance: &Instance| {
            std::iter::successors(instance.parent, |&at| all[at].parent).collect::<Vec<_>>()
        };
        let mut tested: Vec<&Instance> = all
            .iter()
            .filter(|i| i.is_module && !is_bench(&i.file) && self.files.contains_key(&i.file))
            .filter(|i| around(i).iter().all(|&at| is_bench(&all[at].file)))
            .collect();
        ensure!(
            !tested.is_empty(),
            "the testbench uses no module of the circuit"
        );
        // The others can be models of what is around the FPGA.
        let own = |i: &&Instance| self.circuit.contains(&i.module);
        if tested.iter().any(own) {
            tested.retain(own);
        }
        for instance in tested {
            let Instance { module, file, .. } = instance;
            let mut path = instance.name.clone();
            for at in around(instance) {
                path = format!("{}.{path}", all[at].name);
            }
            if let Some(part) = self.parts.iter_mut().find(|part| part.module == *module) {
                ensure!(
                    part.params == instance.params,
                    "the testbench uses {module} with two sets of parameters. Weirdo can only build one of them at a time"
                );
                part.paths.push(path);
                continue;
            }
            for name in &instance.reals {
                let text = format!(".{name}");
                let mut benches = self.files.iter().filter(|(path, _)| is_bench(path));
                ensure!(
                    !benches.any(|(_, bench)| bench.contains(&text)),
                    "{module} has the parameter {name}, which is not a whole number"
                );
            }
            let read = |path: &str| self.files.get(path).cloned();
            let mut sources = Sources::new(self.sources(), &read);
            let (code, top) = circuit(&mut sources, file, module, &simulated)?;
            self.parts.push(Part {
                code,
                top,
                module: module.clone(),
                file: file.clone(),
                params: instance.params.clone(),
                paths: vec![path],
                outputs: Vec::new(),
                netlist: String::new(),
            });
        }
        Ok(())
    }

    fn elaborate(&mut self, n: usize) -> Result<Step> {
        self.stage = Stage::Elaborate(n);
        let Part {
            module,
            top,
            code,
            params,
            ..
        } = &self.parts[n];
        let mut script = String::from("read_verilog -lib prims.v; ");
        let mut files = BTreeMap::new();
        for (name, text) in code.files() {
            let system = if name.ends_with(".sv") { "-sv " } else { "" };
            write!(script, "read_verilog {system}{name}; ")?;
            files.insert(name.to_owned(), text.to_owned());
        }
        write!(script, "hierarchy -check -top {top}")?;
        for (name, value) in params {
            write!(script, " -chparam {name} {value}")?;
        }
        write!(script, "; rename -top {module}; write_rtlil part.il")?;
        Ok(run(&format!("Reading {module}"), script, files, "part.il"))
    }

    fn sources(&self) -> BTreeMap<String, String> {
        let sources = self.files.iter().filter(|(path, _)| is_source(path));
        sources
            .map(|(path, text)| (path.clone(), text.clone()))
            .collect()
    }

    /// The files as the simulation has them, where VHDL is Verilog.
    fn simulated(&self) -> Result<Sources<'static>> {
        let mut sources = Sources::new(self.files.clone(), &|_| None);
        sources.order(&self.main)?;
        Ok(sources)
    }

    /// The files with a netlist in place of each module.
    fn replaced(&self) -> Result<BTreeMap<String, String>> {
        let simulated = self.simulated()?.into_files();
        // VHDL can't be translated again without the modules.
        let mut files: BTreeMap<String, String> = simulated
            .iter()
            .filter(|(path, text)| self.files.get(*path) != Some(text))
            .map(|(path, text)| (path.clone(), text.clone()))
            .collect();
        for (n, part) in self.parts.iter().enumerate() {
            let Part { module, file, .. } = part;
            // An architecture can be in another file than its entity.
            let mut paths = files.iter().filter(|(_, text)| {
                let modules = Sources::modules(text);
                modules.iter().any(|(_, name)| name == module)
            });
            let file = &paths.next().map_or(file, |(path, _)| path).clone();
            let text = files.entry(file.clone()).or_insert_with(|| {
                let text = self.files.get(file).cloned();
                text.unwrap_or_default()
            });
            let (at, _) = Sources::modules(text)
                .into_iter()
                .find(|(_, name)| name == module)
                .with_context(|| format!("{file} has no module {module}"))?;
            text.insert_str(at, SOURCE);
            let mut netlist = part.netlist.clone();
            // The testbench can still set them.
            let header = netlist.find(");\n").map_or(0, |at| at + 3);
            for (name, value) in part.params.iter().rev() {
                netlist.insert_str(header, &format!("  parameter {name} = {value};\n"));
            }
            if netlist.contains("WEIRDO_RAM") {
                netlist += RAM;
                netlist = netlist.replace("WEIRDO_RAM", &format!("WEIRDO_RAM_{n}"));
            }
            write!(text, "\n{netlist}")?;
        }
        Ok(files)
    }
}

fn run(title: &str, script: String, files: BTreeMap<String, String>, read: &str) -> Step {
    Step {
        run: Some(Run {
            title: title.to_owned(),
            script,
            files,
            read: vec![read.to_owned()],
            seconds: SECONDS,
        }),
        ..Step::default()
    }
}

/// What a simulation that did not work said.
fn problem(log: &str, otherwise: &str) -> String {
    let error = log.lines().find(|line| line.contains(": error: "));
    match error.or(log.lines().next_back()) {
        Some(line) => format!("{otherwise}. {line}"),
        None => otherwise.to_owned(),
    }
}

/// A scope of the compiled testbench.
#[derive(Debug, Default)]
struct Instance {
    is_module: bool,
    name: String,
    module: String,
    /// Where the module is.
    file: String,
    parent: Option<usize>,
    params: BTreeMap<String, String>,
    reals: Vec<String>,
}

/// Read the scopes that Icarus Verilog compiled, such as:
///
/// ```text
/// S_0x1 .scope module, "dut" "mix" 3 7, 4 1 0, S_0x0;
/// P_0x2 .param/l "WIDTH" 0 4 1, +C4<00000000000000000000000000000110>;
/// ```
fn instances(design: &str) -> Vec<Instance> {
    let mut out: Vec<Instance> = Vec::new();
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut numbers: Vec<usize> = Vec::new();
    for line in design.lines() {
        let Some((id, rest)) = line.split_once(' ') else {
            continue;
        };
        let mut quoted = rest.split('"');
        let (kind, name) = (
            quoted.next().unwrap_or_default().trim(),
            quoted.next().unwrap_or_default(),
        );
        if let Some(kind) = kind.strip_prefix(".scope ")
            && !name.is_empty()
        {
            let module = quoted.nth(1).unwrap_or_default();
            let places = quoted.next().unwrap_or_default().trim_end_matches(';');
            let places: Vec<&str> = places.split(',').map(str::trim).collect();
            // The top has no place of its own.
            let place = match places[..] {
                [_, place, ..] => place,
                [place] => place,
                [] => "",
            };
            let file = place.split(' ').next().and_then(|n| n.parse().ok());
            numbers.push(file.unwrap_or(0));
            ids.insert(id, out.len());
            out.push(Instance {
                is_module: kind == "module,",
                name: name.to_owned(),
                module: module.to_owned(),
                parent: places.last().and_then(|id| ids.get(id).copied()),
                ..Instance::default()
            });
        } else if let (Some(kind), Some(scope)) = (kind.strip_prefix(".param/"), out.last_mut()) {
            let rest = line
                .rsplit_once(&format!("\"{name}\" "))
                .map_or("", |r| r.1);
            // Those with a 1 are local.
            let Some(value) = rest.strip_prefix("0 ").and_then(|r| r.split_once(", ")) else {
                continue;
            };
            let value = value.1.trim_end_matches(';');
            if kind == "real" {
                scope.reals.push(name.to_owned());
            } else if let Some(value) = number(value) {
                scope.params.insert(name.to_owned(), value);
            }
        }
    }
    // The table of the files ends the text.
    let files: Vec<&str> = design
        .rsplit_once(":file_names")
        .map_or("", |(_, rest)| rest)
        .lines()
        .skip(1)
        .map(|line| line.trim().trim_end_matches(';').trim_matches('"'))
        .collect();
    for (scope, number) in out.iter_mut().zip(numbers) {
        scope.file = files.get(number).copied().unwrap_or_default().to_owned();
    }
    out
}

/// A parameter's value as Yosys takes it.
fn number(value: &str) -> Option<String> {
    if let Some(text) = value.strip_prefix('"') {
        let text = text.strip_suffix('"')?;
        let bits: String = text.bytes().map(|b| format!("{b:08b}")).collect();
        let bits = if bits.is_empty() { "00000000" } else { &bits };
        return Some(format!("{}'b{bits}", bits.len()));
    }
    let signed = value.starts_with('+');
    let bits = value.split_once("C4<")?.1.strip_suffix('>')?;
    let mut bits = bits;
    if signed && bits.len() > 32 {
        // A sum has a bit more than its parts.
        let (high, low) = bits.split_at(bits.len() - 32);
        let sign = &low[..1];
        if high.chars().all(|bit| sign.starts_with(bit)) {
            bits = low;
        }
    }
    let sign = if signed { "s" } else { "" };
    Some(format!("{}'{sign}b{bits}", bits.len()))
}

/// The changes of the signals in a VCD file, one moment at a time.
struct Reader<'a> {
    lines: std::str::Lines<'a>,
    /// When the next changes are.
    next: Option<u64>,
}

impl<'a> Reader<'a> {
    fn new(body: &'a str) -> Self {
        let mut reader = Reader {
            lines: body.lines(),
            next: None,
        };
        reader.changes(&mut |_, _| ());
        reader
    }

    /// Pass each change until the next moment.
    fn changes(&mut self, change: &mut dyn FnMut(&'a str, &'a str)) {
        self.next = None;
        for line in self.lines.by_ref() {
            if let Some(time) = line.strip_prefix('#') {
                self.next = time.trim().parse().ok();
                return;
            }
            let (value, id) = match line.strip_prefix(['b', 'B']) {
                Some(rest) => rest.split_once(' ').unwrap_or_default(),
                None if line.starts_with(['0', '1', 'x', 'z']) => line.split_at(1),
                None => continue,
            };
            change(id.trim(), value);
        }
    }
}

/// The signals of a VCD file by path, as `(id, width, name with its range)`.
fn signals(header: &str) -> HashMap<String, (&str, usize, String)> {
    let mut scopes: Vec<&str> = Vec::new();
    let mut out = HashMap::new();
    for line in header.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["$scope", _, name, ..] => scopes.push(name),
            ["$upscope", ..] => drop(scopes.pop()),
            ["$var", _, width, id, name, ref range @ .., "$end"] => {
                let width = width.parse().unwrap_or(1);
                let full = [&[name], range].concat().join(" ");
                out.insert(scopes.join(".") + "." + name, (id, width, full));
            }
            _ => (),
        }
    }
    out
}

/// All bits of a value. Those that are left out are like its first one.
fn wide(value: &str, width: usize) -> String {
    let first = value.chars().next();
    let fill = first.filter(|c| matches!(c, 'x' | 'z')).unwrap_or('0');
    let more = width.saturating_sub(value.len());
    std::iter::repeat_n(fill, more)
        .chain(value.chars())
        .collect()
}

fn verilog(bits: &str) -> String {
    match (bits.len(), u128::from_str_radix(bits, 2)) {
        (1, _) => bits.to_owned(),
        (width, Ok(value)) if width <= 128 => format!("{width}'h{value:x}"),
        (width, _) => format!("{width}'b{bits}"),
    }
}

/// A moment of the waves in words.
fn moment(time: u64, header: &str) -> String {
    let scale = header.split_once("$timescale").map_or("1ns", |(_, r)| r);
    let scale = scale.split("$end").next().unwrap_or_default();
    let scale: String = scale.split_whitespace().collect();
    let digits = scale.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let picoseconds = match &scale[digits.len()..] {
        "s" => 1e12,
        "ms" => 1e9,
        "us" => 1e6,
        "ps" => 1.0,
        "fs" => 1e-3,
        _ => 1e3,
    };
    let time = time as f64 * digits.parse().unwrap_or(1.0) * picoseconds;
    let (size, unit) = match time {
        t if t >= 1e9 => (1e9, "ms"),
        t if t >= 1e6 => (1e6, "µs"),
        t if t >= 1e3 || t == 0.0 => (1e3, "ns"),
        _ => (1.0, "ps"),
    };
    let text = format!("{:.3}", time / size);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text} {unit}")
}

/// An output of a module in both simulations.
struct Pair<'a> {
    name: String,
    /// As a line of a VCD file.
    full: String,
    width: usize,
    ids: [&'a str; 2],
    values: [String; 2],
}

/// Find where the outputs of the modules part.
fn compare(before: &str, after: &str, parts: &[Part]) -> Result<Comparison> {
    const END: &str = "$enddefinitions $end";
    let split = |vcd: &'_ str| vcd.find(END).map(|at| (at, at + END.len()));
    let (head, body) = split(before).context("the simulation has no waves")?;
    let (after_head, after_body) = split(after).context("the simulation has no waves")?;
    let headers = [&before[..head], &after[..after_head]];
    let all = headers.map(signals);
    let many = parts.iter().map(|part| part.paths.len()).sum::<usize>() > 1;
    let mut pairs = Vec::new();
    for part in parts {
        for path in &part.paths {
            for output in &part.outputs {
                let name = format!("{path}.{output}");
                let (Some((a, width, full)), Some((b, ..))) =
                    (all[0].get(&name), all[1].get(&name))
                else {
                    continue;
                };
                let instance = path.split_once('.').map_or("", |(_, rest)| rest);
                let prefix = if many {
                    format!("{instance}.")
                } else {
                    String::new()
                };
                pairs.push(Pair {
                    name: format!("{prefix}{output}"),
                    full: format!("{prefix}{full}"),
                    width: *width,
                    ids: [a, b],
                    values: ["x".repeat(*width), "x".repeat(*width)],
                });
            }
        }
    }
    ensure!(
        !pairs.is_empty(),
        "the waves have none of the circuit's outputs. Take $dumpvars out of the testbench to record everything"
    );
    let mut wanted: [HashMap<&str, Vec<usize>>; 2] = Default::default();
    for (n, pair) in pairs.iter().enumerate() {
        for (map, id) in wanted.iter_mut().zip(pair.ids) {
            map.entry(id).or_default().push(n);
        }
    }

    let mut readers = [
        Reader::new(&before[body..]),
        Reader::new(&after[after_body..]),
    ];
    let mut built: Vec<(u64, String)> = Vec::new();
    let mut found: [Option<(u64, Vec<Signal>)>; 2] = [None, None];
    let mut last = 0;
    // One can end sooner, when the testbench waits for the circuit.
    while let [Some(a), Some(b)] = [readers[0].next, readers[1].next] {
        let time = a.min(b);
        last = time;
        for (side, reader) in readers.iter_mut().enumerate() {
            if reader.next != Some(time) {
                continue;
            }
            reader.changes(&mut |id, value| {
                for &n in wanted[side].get(id).into_iter().flatten() {
                    let pair = &mut pairs[n];
                    pair.values[side] = wide(value, pair.width);
                    if side == 1 {
                        let line = match pair.width {
                            1 => format!("{value}weirdo{n}"),
                            _ => format!("b{value} weirdo{n}"),
                        };
                        built.push((time, line));
                    }
                }
            });
        }
        for (kind, found) in found.iter_mut().enumerate() {
            if found.is_some() {
                continue;
            }
            let signals: Vec<Signal> = pairs
                .iter()
                .filter(|pair| {
                    let [a, b] = &pair.values;
                    let clear = |bit: char| matches!(bit, '0' | '1');
                    let mut bits = a.chars().zip(b.chars());
                    // What the Verilog leaves open can be anything.
                    bits.any(|(a, b)| clear(a) && a != b && clear(b) == (kind == 0))
                })
                .map(|pair| Signal {
                    name: pair.name.clone(),
                    built: verilog(&pair.values[1]),
                    simulation: verilog(&pair.values[0]),
                })
                .collect();
            if !signals.is_empty() {
                *found = Some((time, signals));
            }
        }
    }

    let [differs, unknown] = found;
    let (outcome, time, signals) = match (differs, unknown) {
        (Some((time, signals)), _) => (Outcome::Differs, time, signals),
        (None, Some((time, signals))) => (Outcome::Unknown, time, signals),
        (None, None) => (Outcome::Same, last, Vec::new()),
    };
    let at = moment(time, headers[0]);
    let text = match outcome {
        Outcome::Same => format!("The built circuit does the same for all {at}"),
        Outcome::Differs => {
            let values = signals.iter().map(|signal| {
                let Signal { name, built, .. } = signal;
                format!(
                    "{name} is {built}, and {} in the simulation",
                    signal.simulation
                )
            });
            let values = values.collect::<Vec<_>>().join(". ");
            format!("The built circuit differs at {at}: {values}")
        }
        Outcome::Unknown => {
            let names: Vec<&str> = signals.iter().map(|s| s.name.as_str()).collect();
            format!(
                "No clear value of {} in the built circuit at {at}. Set every input of the circuit from the start of the testbench",
                names.join(", ")
            )
        }
    };
    let waves = (outcome != Outcome::Same).then(|| {
        let mut out = format!("{}$scope module built $end\n", headers[0]);
        for (n, pair) in pairs.iter().enumerate() {
            let _ = writeln!(out, "$var wire {} weirdo{n} {} $end", pair.width, pair.full);
        }
        let _ = writeln!(out, "$upscope $end\n{END}");
        let mut changes = built.into_iter().peekable();
        let mut now = 0;
        for line in before[body..].lines().filter(|line| !line.is_empty()) {
            if let Some(time) = line.strip_prefix('#').and_then(|t| t.trim().parse().ok()) {
                while let Some((at, change)) = changes.next_if(|(at, _)| *at < time) {
                    if at != now {
                        let _ = writeln!(out, "#{at}");
                        now = at;
                    }
                    out += &change;
                    out.push('\n');
                }
                now = time;
            }
            out += line;
            out.push('\n');
        }
        for (at, change) in changes {
            if at != now {
                let _ = writeln!(out, "#{at}");
                now = at;
            }
            out += &change;
            out.push('\n');
        }
        out
    });
    Ok(Comparison {
        outcome,
        signals,
        time,
        text,
        waves,
        netlists: BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compiled_testbench_names_its_modules_and_parameters() {
        let design = r#":vpi_module "/.icarus/system.vpi";
S_0x10 .scope module, "mix_tb" "mix_tb" 2 3;
 .timescale -9 -9;
P_0x11 .param/l "SIZE" 1 2 4, +C4<00000000000000000000000000000110>;
S_0x20 .scope module, "dut" "mix" 2 9, 3 1 0, S_0x10;
 .timescale -9 -9;
P_0x21 .param/l "WIDTH" 0 3 2, +C4<00000000000000000000000000000110>;
P_0x22 .param/str "MODE" 0 3 3, "ab";
P_0x23 .param/real "GAIN" 0 3 4, Cr<m4000000000000000gfc1>; value=1.00000
S_0x30 .scope begin, "loop" "loop" 3 12, 3 12 0, S_0x20;
:file_names 4;
    "N/A";
    "<interactive>";
    "fabric/mix_tb.v";
    "fabric/mix.v";
"#;
        let found = instances(design);
        let all: Vec<_> = found
            .iter()
            .map(|i| (i.is_module, &*i.name, &*i.module, &*i.file, i.parent))
            .collect();
        assert_eq!(
            all,
            [
                (true, "mix_tb", "mix_tb", "fabric/mix_tb.v", None),
                (true, "dut", "mix", "fabric/mix.v", Some(0)),
                (false, "loop", "loop", "fabric/mix.v", Some(1)),
            ]
        );
        assert!(found[0].params.is_empty());
        assert_eq!(
            found[1].params["WIDTH"],
            "32'sb00000000000000000000000000000110"
        );
        assert_eq!(found[1].params["MODE"], "16'b0110000101100010");
        assert_eq!(found[1].reals, ["GAIN"]);
    }

    #[test]
    fn a_sum_in_a_parameter_keeps_its_value() {
        let bits = |high: &str, low: &str| format!("+C4<{high}{low}>");
        let low = "0".repeat(29) + "101";
        assert_eq!(number(&bits("0", &low)), Some(format!("32'sb{low}")));
        assert_eq!(number(&bits("1", &low)), Some(format!("33'sb1{low}")));
        assert_eq!(number("C4<01>"), Some("2'b01".into()));
        assert_eq!(number("\"\""), Some("8'b00000000".into()));
    }

    fn waves(body: &str) -> String {
        format!(
            "$timescale\n\t1ns\n$end\n$scope module part_tb $end\n$scope module dut $end\n\
             $var reg 4 ! q [3:0] $end\n$var wire 1 # ok $end\n$upscope $end\n$upscope $end\n\
             $enddefinitions $end\n{body}"
        )
    }

    fn part() -> Part {
        Part {
            module: "part".into(),
            top: "part".into(),
            file: "fabric/part.v".into(),
            params: BTreeMap::new(),
            paths: vec!["part_tb.dut".into()],
            code: Bundle::default(),
            outputs: vec!["q".into(), "ok".into()],
            netlist: String::new(),
        }
    }

    #[test]
    fn outputs_are_compared_when_all_changes_of_a_moment_are_in() {
        let before = waves("#0\n$dumpvars\nbx !\nx#\n$end\n#5\nb101 !\n1#\n#9\nb110 !\n#20\n");
        // The order inside a moment, and what the Verilog leaves open, don't count.
        let same = waves("#0\n$dumpvars\nb0 !\n0#\n$end\n#5\n1#\nb1 !\nb101 !\n#9\nb110 !\n#20\n");
        let result = compare(&before, &same, &[part()]).unwrap();
        assert_eq!(result.outcome, Outcome::Same);
        assert_eq!(result.text, "The built circuit does the same for all 20 ns");
        assert_eq!(result.waves, None);

        let late = waves("#0\n$dumpvars\nb0 !\n0#\n$end\n#5\n1#\nb101 !\n#10\nb110 !\n#20\n");
        let result = compare(&before, &late, &[part()]).unwrap();
        assert_eq!((result.outcome, result.time), (Outcome::Differs, 9));
        assert_eq!(
            result.text,
            "The built circuit differs at 9 ns: q is 4'h5, and 4'h6 in the simulation"
        );
        let waves = result.waves.unwrap();
        assert!(waves.contains("$scope module built $end\n$var wire 4 weirdo0 q [3:0] $end\n"));
        // Its changes stay in order between those of the simulation.
        assert!(waves.ends_with("#9\nb110 !\n#10\nb110 weirdo0\n#20\n"));
    }

    #[test]
    fn an_output_without_a_value_is_not_a_difference() {
        let before = waves("#0\nb0 !\n1#\n#20\n");
        let after = waves("#0\nb0x0 !\n1#\n#20\n");
        let result = compare(&before, &after, &[part()]).unwrap();
        assert_eq!(result.outcome, Outcome::Unknown);
        assert!(
            result
                .text
                .starts_with("No clear value of q in the built circuit at 0 ns")
        );
    }

    #[test]
    fn times_are_short() {
        let at = |time, scale| moment(time, &format!("$timescale\n\t{scale}\n$end\n"));
        assert_eq!(at(1500, "1ns"), "1.5 µs");
        assert_eq!(at(35, "100ps"), "3.5 ns");
        assert_eq!(at(2_000_000, "1 ns"), "2 ms");
        assert_eq!(at(12, "1ps"), "12 ps");
    }
}
