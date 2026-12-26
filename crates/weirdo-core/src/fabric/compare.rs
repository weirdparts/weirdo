//! Compare a recording from the board with a simulation of the project's Verilog.
//!
//! The recording starts in the middle of a run, so the values of the registers
//! that it doesn't have are unknown. The SAT solver of Yosys looks for values
//! that explain the first samples, and a simulation goes on from there. Where
//! they part, the solver looks for others. When there are none, no start and no
//! input lets the Verilog do what the board did.
//!
//! [`Comparer`] only plans, as [`super::prove::Prover`] does.
use super::{
    explain,
    prove::{Output, Run, SECONDS, find_clock},
    report::module_name,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};
use weird_board_config::fabric::{Bundle, CAPTURE_SAMPLES, Fabric, TAP, design, recorder};

/// The testbench, which is not a file of the project.
pub const BENCH: &str = "fabric/weirdo_board_tb.sv";
/// What a simulation printed and recorded, in its [`Output`].
pub const LOG: &str = "simulation.txt";
pub const WAVES: &str = "waves.vcd";
const TOP: &str = "weirdo_board_tb";
/// Samples to explain at first.
const FIRST: usize = 16;

/// What the board did, one sample for each clock.
#[derive(Deserialize)]
pub struct Recording {
    samples: Vec<u32>,
    /// The signals in the samples, from the lowest bit. All if missing.
    signals: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Same,
    /// The Verilog can't do what the board did.
    Differs,
    /// The Verilog can, but the simulator reads it in another way.
    Simulation,
    /// The same as far as there was time to check.
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Difference {
    pub name: String,
    pub board: u32,
    /// Missing if the simulation has no clear value.
    pub simulation: Option<u32>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Comparison {
    pub outcome: Outcome,
    /// How many samples are the same.
    pub same: usize,
    /// The signals that differ in the sample after them.
    pub signals: Vec<Difference>,
    /// Inputs that the recording doesn't have.
    pub unknown: Vec<String>,
    /// The result in words.
    pub text: String,
    /// The simulated cores beside what the board did, as a VCD file.
    pub waves: String,
}

/// What to run next, or the result.
#[derive(Serialize, Debug, Default)]
pub struct Step {
    pub run: Option<Run>,
    /// A testbench to simulate as [`BENCH`].
    pub bench: Option<String>,
    pub result: Option<Comparison>,
}

/// A recorded signal of one of the project's own modules.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Tap {
    /// As in `weird.toml`.
    name: String,
    width: u32,
    /// Its number, as in the name of its port.
    number: usize,
    /// Its lowest bit in a sample.
    shift: u32,
}

impl Tap {
    /// `core.part.signal` without its bits.
    fn path(&self) -> &str {
        self.name.split('[').next().unwrap_or_default()
    }
    fn log(&self) -> String {
        format!("log{}.txt", self.number)
    }
    fn of(&self, sample: u32) -> u32 {
        (sample >> self.shift) & ((1 << self.width) - 1)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Core {
    name: String,
    module: String,
    params: BTreeMap<String, u32>,
    /// The name of the clock's port.
    clock: String,
    /// Without the clock.
    inputs: Vec<(String, usize)>,
}

/// Values that explain the samples up to some point.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Start {
    /// Of the registers, before the first sample.
    registers: Vec<(String, String)>,
    /// Of all inputs together, for each sample.
    inputs: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
enum Stage {
    Start,
    Read,
    Model,
    Solve(usize),
    Simulate,
    Blame,
    Last,
    Check,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Comparer {
    code: Bundle,
    hz: u32,
    samples: Vec<u32>,
    taps: Vec<Tap>,
    cores: Vec<Core>,
    /// Nets with registers in them, and the inputs that matter.
    registers: Vec<String>,
    wanted: BTreeSet<String>,
    stage: Stage,
    start: Start,
    /// The most samples that the solver found values for.
    explained: usize,
    /// The most that a simulation is good for, and the fewest that none is.
    good: usize,
    bad: Option<usize>,
    differences: Vec<Difference>,
    #[serde(skip)]
    waves: String,
}

impl Comparer {
    pub fn new(fabric: &Fabric, recording: Recording) -> Result<Self> {
        // The project's Verilog without the ports that set signals.
        let mut fabric = fabric.clone();
        if let Some(capture) = &mut fabric.capture {
            capture.controls.clear();
            ensure!(
                !capture.signals.is_empty(),
                "the project records no signals"
            );
        }
        let fabric = &fabric;
        let design = design(fabric)?;
        let Recording { samples, signals } = recording;
        let recorder = recorder(fabric)?.context("the project records no signals")?;
        ensure!(
            !samples.is_empty() && samples.len() <= CAPTURE_SAMPLES as usize,
            "the recording has {} samples",
            samples.len()
        );
        let mut taps = Vec::new();
        let mut shift = 0;
        for (number, signal) in recorder.signals.into_iter().enumerate() {
            if signals.as_ref().is_some_and(|s| !s.contains(&signal.name)) {
                continue;
            }
            let core = signal.name.split('.').next().unwrap_or_default();
            if fabric.cores[core].source.is_some() {
                taps.push(Tap {
                    name: signal.name,
                    width: signal.width,
                    number,
                    shift,
                });
            }
            shift += signal.width;
        }
        let names: BTreeSet<&str> = taps
            .iter()
            .filter_map(|tap| tap.name.split('.').next())
            .collect();
        ensure!(
            !names.is_empty(),
            "only signals of your own cores can be compared. Add one to the capture"
        );
        let cores = names
            .iter()
            .map(|name| {
                let core = &fabric.cores[*name];
                Ok(Core {
                    name: (*name).to_owned(),
                    module: core.module.clone().context("a core without a module")?,
                    params: core
                        .params
                        .iter()
                        .map(|(name, value)| (name.to_uppercase(), *value))
                        .collect(),
                    clock: "clk".into(),
                    inputs: Vec::new(),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Comparer {
            code: design.code,
            hz: recorder.hz,
            samples,
            taps,
            cores,
            registers: Vec::new(),
            wanted: BTreeSet::new(),
            stage: Stage::Start,
            start: Start::default(),
            explained: 0,
            good: 0,
            bad: None,
            differences: Vec::new(),
            waves: String::new(),
        })
    }

    /// Take what the last run left and plan the next.
    pub fn step(&mut self, mut output: Output) -> Result<Step> {
        if let Some(vcd) = output.files.remove(WAVES) {
            self.waves = cores_only(&vcd);
        }
        let stopped = output.timeout || output.error.is_some();
        let file = |name: &str| -> Result<&str> {
            let text = output.files.get(name).map(String::as_str);
            text.with_context(|| format!("Yosys wrote no {name}"))
        };
        match self.stage {
            Stage::Start => Ok(self.read()),
            Stage::Read | Stage::Model if stopped => {
                let Some(log) = output.error else {
                    bail!("the circuit is too big to compare")
                };
                match explain(&self.code, &log) {
                    Some(error) => bail!("{error}"),
                    None => bail!("{}", log.trim()),
                }
            }
            Stage::Read => {
                self.find_inputs(&serde_json::from_str(file("ports.json")?)?)?;
                self.stage = Stage::Model;
                Ok(run(
                    "Reading",
                    "read_rtlil read.il; memory_map; opt_clean; write_json registers.json; \
                     setattr -unset init top/w:*; async2sync; opt_clean; write_rtlil model.il; write_json model.json",
                    None,
                    &["registers.json", "model.json"],
                ))
            }
            Stage::Model => {
                let registers = serde_json::from_str(file("registers.json")?)?;
                let clock = find_clock(&registers, "top");
                ensure!(
                    !clock.many
                        && !clock.falling
                        && (clock.names.is_empty() || clock.names.contains("clk")),
                    "only circuits whose registers all change with a rising `clk` can be compared"
                );
                self.find_registers(&registers, &serde_json::from_str(file("model.json")?)?);
                Ok(self.solve(FIRST))
            }
            // It gets no faster with more samples.
            Stage::Solve(_) if stopped => {
                ensure!(self.good > 0, "the circuit is too big to compare");
                Ok(self.done(Outcome::Unknown))
            }
            Stage::Solve(samples) => {
                if file("log.txt")?.contains("no model found") {
                    self.bad = Some(samples);
                    return Ok(self.search());
                }
                self.good = samples;
                self.explained = samples;
                self.start = self.values(file("trace.vcd")?);
                Ok(self.simulate(Stage::Simulate))
            }
            Stage::Simulate => {
                let (at, differences) = self.printed(file(LOG)?)?;
                if differences.is_empty() {
                    self.good = self.samples.len();
                    return Ok(self.done(Outcome::Same));
                }
                if at < self.good {
                    self.good = at;
                    self.differences = differences;
                    return Ok(self.done(Outcome::Simulation));
                }
                self.good = at;
                Ok(self.search())
            }
            Stage::Blame => {
                if !stopped {
                    self.start = self.values(file("trace.vcd")?);
                }
                Ok(self.simulate(Stage::Last))
            }
            Stage::Last => {
                let (at, differences) = self.printed(file(LOG)?)?;
                self.differences = differences;
                if at != self.good {
                    self.good = match self.differences.is_empty() {
                        true => self.samples.len(),
                        false => at,
                    };
                    return Ok(self.done(Outcome::Simulation));
                }
                if self.differences.len() == 1 {
                    return Ok(self.done(Outcome::Differs));
                }
                Ok(self.check())
            }
            Stage::Check => {
                let impossible = |difference: &&Difference| {
                    let tap = self.taps.iter().find(|tap| tap.name == difference.name);
                    let log = tap.and_then(|tap| output.files.get(&tap.log()));
                    log.is_some_and(|log| log.contains("no model found"))
                };
                let found: Vec<_> = self.differences.iter().filter(impossible).collect();
                // Together they can be impossible, though each alone is not.
                if !found.is_empty() {
                    self.differences = found.into_iter().cloned().collect();
                }
                Ok(self.done(Outcome::Differs))
            }
        }
    }

    /// The project's cores without anything around them.
    fn read(&mut self) -> Step {
        let mut script = String::from("read_verilog -lib prims.v; ");
        for (name, _) in self.code.files() {
            let system = if name.ends_with(".sv") { "-sv " } else { "" };
            write!(script, "read_verilog {system}{name}; ").unwrap();
        }
        script += "hierarchy -check -top top; delete top/c:*";
        for core in &self.cores {
            write!(script, " top/c:core_{} %d", core.name).unwrap();
        }
        script += "; delete -output top/o:*; expose";
        for tap in &self.taps {
            write!(script, " top/w:{TAP}{}", tap.number).unwrap();
        }
        script += "; hierarchy -purge_lib -top top; proc; write_json ports.json; \
                   delete */t:$assert */t:$assume */t:$cover */t:$check */t:$print; \
                   flatten; opt_clean; write_rtlil read.il";
        self.stage = Stage::Read;
        let mut step = run("Reading", &script, None, &["ports.json"]);
        for (name, text) in self.code.files() {
            let files = &mut step.run.as_mut().unwrap().files;
            files.insert(name.to_owned(), text.to_owned());
        }
        step
    }

    fn find_inputs(&mut self, design: &Value) -> Result<()> {
        let modules = &design["modules"];
        for core in &mut self.cores {
            let cell = &modules["top"]["cells"][format!("core_{}", core.name)];
            let id = cell["type"].as_str().unwrap_or_default();
            let ports = modules[id]["ports"]
                .as_object()
                .context("a core without ports")?;
            if let Some(clock) = ports.keys().find(|name| is_clock(name)) {
                core.clock.clone_from(clock);
            }
            core.module = module_name(id, &modules[id]).to_owned();
            core.inputs = ports
                .iter()
                .filter(|(name, port)| port["direction"] == "input" && !is_clock(name))
                .map(|(name, port)| (name.clone(), port["bits"].as_array().map_or(1, Vec::len)))
                .collect();
        }
        Ok(())
    }

    /// `design` still has its asynchronous resets, which `model` has logic for.
    fn find_registers(&mut self, design: &Value, model: &Value) {
        let top = &design["modules"]["top"];
        let cells = top["cells"].as_object().into_iter().flatten();
        let stored: BTreeSet<u64> = cells
            .filter(|(_, cell)| {
                let kind = cell["type"].as_str().unwrap_or_default();
                kind.contains("ff") || kind.contains("dlatch")
            })
            .flat_map(|(_, cell)| cell["connections"]["Q"].as_array().into_iter().flatten())
            .filter_map(Value::as_u64)
            .collect();
        let nets = top["netnames"].as_object().into_iter().flatten();
        let inputs: BTreeSet<String> = self
            .cores
            .iter()
            .flat_map(|core| core.inputs.iter().map(|(port, _)| input(core, port)))
            .collect();
        for (name, net) in nets {
            if model["modules"]["top"]["netnames"][name].is_null() {
                continue;
            }
            if inputs.contains(name) {
                self.wanted.insert(name.clone());
            } else if let Some(name) = name.strip_prefix("core_").filter(|name| reachable(name)) {
                let mut bits = net["bits"].as_array().into_iter().flatten();
                if bits.any(|bit| bit.as_u64().is_some_and(|bit| stored.contains(&bit))) {
                    self.registers.push(name.to_owned());
                }
            }
        }
    }

    /// A `sat` command that holds the signals to the first samples.
    fn sat(&self, samples: usize, last: &dyn Fn(&Tap) -> bool, log: &str) -> String {
        let mut text = format!("tee -q -o {log} sat -seq {samples}");
        for (n, sample) in self.samples[..samples].iter().enumerate() {
            let taps = || {
                let all = self.taps.iter().rev();
                all.filter(|tap| n + 1 < samples || last(tap))
            };
            if taps().next().is_none() {
                continue;
            }
            let names: Vec<String> = taps().map(|tap| format!("\\{TAP}{}", tap.number)).collect();
            let width: u32 = taps().map(|tap| tap.width).sum();
            write!(text, " -set-at {} {} {width}'b", n + 1, names.join(",")).unwrap();
            for tap in taps() {
                write!(text, "{:0w$b}", tap.of(*sample), w = tap.width as usize).unwrap();
            }
        }
        text
    }

    fn show(&self) -> String {
        let mut text = String::new();
        let registers = self.registers.iter().map(|name| format!("core_{name}"));
        for name in registers.chain(self.wanted.iter().cloned()) {
            write!(text, " -show \\{name}").unwrap();
        }
        // A trace without signals is an error.
        for tap in &self.taps {
            write!(text, " -show \\{TAP}{}", tap.number).unwrap();
        }
        text + " -dump_vcd trace.vcd top\n"
    }

    fn solve(&mut self, samples: usize) -> Step {
        let samples = samples.min(self.samples.len());
        self.stage = Stage::Solve(samples);
        let script = self.sat(samples, &|_| true, "log.txt") + &self.show();
        run(
            &format!("Finding the start of {samples} samples"),
            "",
            Some(script),
            &["log.txt", "trace.vcd"],
        )
    }

    /// Try more samples than are known to be good.
    fn search(&mut self) -> Step {
        let good = self.good;
        match self.bad {
            Some(bad) if bad - good == 1 => self.blame(bad),
            Some(bad) => self.solve((good + bad) / 2),
            // The simulation went on for long, so its start is most likely the
            // right one and this sample is the first bad one.
            None if good >= 2 * self.explained => self.solve(good + 1),
            None => self.solve(2 * self.explained),
        }
    }

    fn is_input(&self, tap: &Tap) -> bool {
        self.cores.iter().any(|core| {
            let port = tap.path().strip_prefix(core.name.as_str());
            let port = port.and_then(|port| port.strip_prefix('.'));
            core.inputs.iter().any(|(name, _)| port == Some(name))
        })
    }

    /// Look for what the Verilog does at sample `bad` instead.
    fn blame(&mut self, bad: usize) -> Step {
        self.stage = Stage::Blame;
        let script = self.sat(bad, &|tap| self.is_input(tap), "log.txt") + &self.show();
        run("Finding what differs", "", Some(script), &["trace.vcd"])
    }

    /// Several signals differ. Look for those that can't have the board's value.
    fn check(&mut self) -> Step {
        self.stage = Stage::Check;
        let mut script = String::new();
        let mut read = Vec::new();
        for tap in &self.taps {
            if self.differences.iter().any(|other| other.name == tap.name) {
                let last = |other: &Tap| other.number == tap.number || self.is_input(other);
                script += &(self.sat(self.good + 1, &last, &tap.log()) + " top\n");
                read.push(tap.log());
            }
        }
        let read: Vec<&str> = read.iter().map(String::as_str).collect();
        run("Finding what differs", "", Some(script), &read)
    }

    /// The registers and inputs in a trace of Yosys.
    fn values(&self, vcd: &str) -> Start {
        let mut ids: BTreeMap<&str, &str> = BTreeMap::new();
        let mut steps: Vec<BTreeMap<&str, &str>> = vec![BTreeMap::new()];
        for line in vcd.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            if let ["$var", _, _, id, name, ..] = words[..] {
                ids.insert(id, name.trim_start_matches('\\'));
            } else if let Some(time) = line.strip_prefix('#') {
                let step = time.parse().unwrap_or(1).max(1);
                steps.resize(step, BTreeMap::new());
            } else {
                let (value, id) = match line.strip_prefix('b') {
                    Some(rest) => rest.split_once(' ').unwrap_or_default(),
                    None if line.is_ascii() && line.len() > 1 => line.split_at(1),
                    None => continue,
                };
                if let (Some(name), Some(step)) = (ids.get(id), steps.last_mut()) {
                    step.insert(name, value);
                }
            }
        }
        let registers = self.registers.iter().filter_map(|name| {
            let value = steps[0].get(format!("core_{name}").as_str())?;
            Some((name.clone(), value.to_string()))
        });
        let inputs = steps.iter().map(|step| {
            let mut row = String::new();
            for core in &self.cores {
                for (port, width) in &core.inputs {
                    match step.get(input(core, port).as_str()) {
                        Some(value) if value.len() == *width => row += value,
                        _ => row.extend(std::iter::repeat_n('0', *width)),
                    }
                }
            }
            row
        });
        let inputs = inputs.collect();
        Start {
            registers: registers.collect(),
            inputs,
        }
    }

    fn simulate(&mut self, stage: Stage) -> Step {
        self.stage = stage;
        Step {
            bench: Some(self.bench()),
            ..Step::default()
        }
    }

    /// Runs the cores from [`Start`] beside the recording.
    fn bench(&self) -> String {
        let mut out = format!("`timescale 1ps/1ps\nmodule {TOP};\n  reg weirdo_clk = 0;\n");
        let mut row = Vec::new();
        for core in &self.cores {
            let mut ports = vec![format!(".{}(weirdo_clk)", core.clock)];
            for (port, width) in &core.inputs {
                let name = format!("weirdo_{}_{port}", core.name);
                writeln!(out, "  reg [{}:0] {name};", width - 1).unwrap();
                ports.push(format!(".{port}({name})"));
                row.push(name);
            }
            let params: Vec<String> = core
                .params
                .iter()
                .map(|(name, value)| format!(".{name}({value})"))
                .collect();
            let params = match params.is_empty() {
                true => String::new(),
                false => format!(" #({})", params.join(", ")),
            };
            let (module, name) = (&core.module, &core.name);
            writeln!(out, "  {module}{params} {name} ({});", ports.join(", ")).unwrap();
        }
        let mut scope = String::from("board");
        while self.cores.iter().any(|core| core.name == scope) {
            scope.push('_');
        }
        writeln!(out, "  if (1) begin : {scope}").unwrap();
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for tap in &self.taps {
            let mut signal = match (&self.cores[..], tap.path().split_once('.')) {
                ([_], Some((_, signal))) => signal,
                _ => tap.path(),
            }
            .replace('.', "_");
            let count = seen.entry(signal.clone()).or_default();
            *count += 1;
            if *count > 1 {
                write!(signal, "_{count}").unwrap();
            }
            let range = tap.name.find('[').map(|at| &tap.name[at..]);
            let range = match range {
                Some(range) if range.contains(':') => format!("{range} "),
                _ => String::new(),
            };
            writeln!(out, "    reg {range}{signal};").unwrap();
            row.push(format!("{scope}.{signal}"));
        }
        let count = self.samples.len();
        let width: usize = self.cores.iter().flat_map(|c| &c.inputs).map(|i| i.1).sum();
        let bits: u32 = self.taps.iter().map(|tap| tap.width).sum();
        let row = row.join(", ");
        writeln!(
            out,
            "  end\n  initial begin : weirdo\n    reg [{}:0] samples [0:{}];\n    integer n;\n    reg found;\n    found = 0;",
            width + bits as usize - 1,
            count - 1
        )
        .unwrap();
        for (n, sample) in self.samples.iter().enumerate() {
            let inputs = self.start.inputs.get(n).or(self.start.inputs.last());
            let inputs = inputs.map_or("", String::as_str);
            write!(
                out,
                "    samples[{n}] = {}'b{inputs}",
                width + bits as usize
            )
            .unwrap();
            for tap in &self.taps {
                write!(out, "{:0w$b}", tap.of(*sample), w = tap.width as usize).unwrap();
            }
            out += ";\n";
        }
        writeln!(out, "    {{{row}}} = samples[0];\n    #0;").unwrap();
        for (name, value) in &self.start.registers {
            let value = format!("{}'b{value}", value.len());
            match name.ends_with(']') {
                true => writeln!(out, "    {name} = {value};"),
                false => writeln!(out, "    $deposit({name}, {value});"),
            }
            .unwrap();
        }
        writeln!(
            out,
            "    for (n = 0; n < {count}; n = n + 1) begin
      if (n > 0) begin
        weirdo_clk = 1;
        {{{row}}} <= samples[n];
      end
      #((64'd1000000000000 * (2 * n + 1) / {hz} / 2) - $time) weirdo_clk = 0;
      #((64'd1000000000000 * (n + 1) + {half}) / {hz} - $time);
      if (!found) begin",
            hz = self.hz,
            half = self.hz / 2
        )
        .unwrap();
        for tap in &self.taps {
            let (name, last) = (&tap.name, tap.shift);
            let board = format!("samples[n][{} +: {}]", self.place(tap, bits), tap.width);
            writeln!(
                out,
                "        if (|({name} ^ {board}) === 1'b1) begin
          $display(\"weirdo: %0d {last} %b\", n, {name});
          found = 1;
        end"
            )
            .unwrap();
        }
        out + "      end\n    end\n    $finish(0);\n  end\nendmodule\n"
    }

    /// The lowest bit of a signal in a row of the testbench.
    fn place(&self, tap: &Tap, bits: u32) -> u32 {
        let before = self.taps.iter().take_while(|t| t.number <= tap.number);
        bits - before.map(|t| t.width).sum::<u32>()
    }

    /// The first sample that the simulation has other values for.
    fn printed(&self, log: &str) -> Result<(usize, Vec<Difference>)> {
        if let Some(line) = log.lines().find(|line| line.contains(": error: ")) {
            bail!("{line}");
        }
        let mut at = 0;
        let mut found = Vec::new();
        for line in log.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            let ["weirdo:", sample, shift, value] = words[..] else {
                continue;
            };
            at = sample.parse()?;
            let shift: u32 = shift.parse()?;
            let tap = self.taps.iter().find(|tap| tap.shift == shift);
            let tap = tap.context("the simulation named no signal")?;
            found.push(Difference {
                name: tap.name.clone(),
                board: tap.of(self.samples[at]),
                simulation: u32::from_str_radix(value, 2).ok(),
            });
        }
        Ok((at, found))
    }

    /// Inputs that matter and are not recorded.
    fn unknown(&self) -> Vec<String> {
        let recorded: BTreeSet<&str> = self.taps.iter().map(Tap::path).collect();
        self.cores
            .iter()
            .flat_map(|core| core.inputs.iter().map(move |(port, _)| (core, port)))
            .filter(|(core, port)| self.wanted.contains(&input(core, port)))
            .map(|(core, port)| format!("{}.{port}", core.name))
            .filter(|name| !recorded.contains(name.as_str()))
            .collect()
    }

    fn done(&mut self, outcome: Outcome) -> Step {
        let same = self.good;
        let signals = std::mem::take(&mut self.differences);
        let clocks = match same {
            1 => "1 clock".to_owned(),
            _ => format!("{same} clocks"),
        };
        let values: Vec<String> = signals
            .iter()
            .map(|signal| {
                let Difference { name, board, .. } = signal;
                match signal.simulation {
                    Some(value) => {
                        format!("{name} is {board} on the board and {value} in the simulation")
                    }
                    None => format!("{name} can't be {board} as it is on the board"),
                }
            })
            .collect();
        let values = values.join(", ");
        let text = match outcome {
            Outcome::Same => format!("Same as the simulation for all {clocks}"),
            Outcome::Differs => format!("Differs after {clocks}: {values}"),
            Outcome::Simulation if values.is_empty() => {
                "Your code simulates differently than it builds".to_owned()
            }
            Outcome::Simulation => {
                format!("Your code simulates differently than it builds. After {clocks}, {values}")
            }
            Outcome::Unknown => {
                format!("Same as the simulation for {clocks}. More would take too long to check")
            }
        };
        Step {
            result: Some(Comparison {
                outcome,
                same,
                signals,
                unknown: self.unknown(),
                text,
                waves: std::mem::take(&mut self.waves),
            }),
            ..Step::default()
        }
    }
}

/// The waves without the testbench around the cores.
fn cores_only(vcd: &str) -> String {
    let (header, body) = vcd.split_once("$enddefinitions $end").unwrap_or((vcd, ""));
    let mut out = String::new();
    let mut scopes: Vec<&str> = Vec::new();
    let mut kept = BTreeSet::new();
    let mut dropped = BTreeSet::new();
    for line in header.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let mut own = scopes.len() == 1 || scopes.get(1) == Some(&"weirdo");
        match words[..] {
            ["$scope", _, name, ..] => {
                own = scopes.is_empty() || own && scopes.len() > 1 || name == "weirdo";
                scopes.push(name);
            }
            ["$upscope", ..] => {
                scopes.pop();
            }
            ["$var", _, _, id, ..] if own => drop(dropped.insert(id)),
            ["$var", _, _, id, ..] => drop(kept.insert(id)),
            _ => own = false,
        }
        if !own {
            out += line;
            out.push('\n');
        }
    }
    out += "$enddefinitions $end\n";
    for line in body.lines().skip(1) {
        let id = match line.split_once(' ') {
            Some((_, id)) => id,
            None => line.get(1..).unwrap_or_default(),
        };
        if kept.contains(id) || !dropped.contains(id) {
            out += line;
            out.push('\n');
        }
    }
    out
}

/// The net of a core's input once everything is in one module.
fn input(core: &Core, port: &str) -> String {
    format!("core_{}.{port}", core.name)
}

/// VHDL can write it with capitals.
fn is_clock(port: &str) -> bool {
    port.eq_ignore_ascii_case("clk")
}

/// Whether a testbench can name it: `core.part.signal`, `core.memory[3]`.
fn reachable(name: &str) -> bool {
    name.contains('.')
        && !name.contains(TAP)
        && name.split('.').all(|part| {
            let (word, index) = part.split_at(part.find('[').unwrap_or(part.len()));
            let digits = index.trim_matches(['[', ']']);
            word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && digits.chars().all(|c| c.is_ascii_digit())
                && index.is_empty() == digits.is_empty()
        })
}

fn run(title: &str, script: &str, file: Option<String>, read: &[&str]) -> Step {
    // A long script goes in a file, because an argument can't hold it.
    let script = match file {
        Some(_) => "read_rtlil model.il; script solve.ys",
        None => script,
    };
    Step {
        run: Some(Run {
            title: title.to_owned(),
            script: script.to_owned(),
            files: file.into_iter().map(|t| ("solve.ys".into(), t)).collect(),
            read: read.iter().map(|name| name.to_string()).collect(),
            seconds: SECONDS,
        }),
        ..Step::default()
    }
}
