//! Run a PIOC program in the simulator. Comments that start with `sim:` say
//! what the host and the pins do meanwhile.
use super::steps::{Action, Step, Var, steps};
use anyhow::{Context, Result, anyhow, ensure};
use std::{
    fmt::Write,
    path::{Path, PathBuf},
};
use weird_pioc::{
    asm::{self, Assembly, SymbolKind},
    sfr,
    sim::{Fault, STACK_DEPTH, Sim},
};
use weird_pioc_compiler::{Found, Source, programs};

/// Waves beyond this take too long to read.
const FULL: usize = 32 << 20;
/// The shortest run, unless the program stops.
const SHORTEST: f64 = 1e-3;
const LONGEST: f64 = 1.0;
/// How long the host takes until its first step.
const HOST: f64 = 5e-6;
/// How long the host waits for the program.
const PATIENCE: f64 = 0.1;

/// What a program did.
#[derive(Debug, serde::Serialize)]
pub struct Simulation {
    pub program: String,
    /// The file that has the program.
    pub path: String,
    /// Its first and last line.
    pub lines: (usize, usize),
    /// As a VCD file.
    pub waves: String,
    /// What to tell about it.
    pub report: Vec<String>,
    /// Steps that found something else, and faults, as `path:line: error: text`.
    pub errors: Vec<String>,
}

/// Which program of a file to run.
#[derive(Clone, Copy)]
pub enum Pick<'a> {
    Name(&'a str),
    /// The one at a line, or else the first.
    Line(usize),
    Only,
}

struct Program {
    name: String,
    path: String,
    lines: (usize, usize),
    text: String,
    code: Vec<u16>,
    /// The function or label of each word, and its line in the file.
    places: Vec<Option<(String, usize)>>,
    vars: Vec<Var>,
    clock_hz: u32,
    rust: bool,
    /// The lines of other programs in the file.
    others: Vec<(usize, usize)>,
}

type Read<'a> = &'a mut dyn FnMut(&Path) -> Result<String>;

pub fn simulate(source: &Path, pick: Pick, read: Read) -> Result<Simulation> {
    let text = read(source)?;
    let program = if source.extension().is_some_and(|e| e == "rs") {
        find(source, text, pick, read)?
    } else {
        let name = stem(source);
        ensure!(
            !matches!(pick, Pick::Name(other) if other != name),
            "{} has only the program {name}",
            source.display()
        );
        let lines = (1, text.lines().count());
        assembled(source, name, text.clone(), text, None, lines, read)?
    };
    let steps = steps(
        &program.path,
        &program.text,
        program.lines,
        &program.others,
        &program.vars,
        program.code.len(),
        program.clock_hz,
    )?;
    Ok(Runner::new(&program, steps).run())
}

fn stem(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str());
    stem.unwrap_or("program").to_owned()
}

fn find(source: &Path, text: String, pick: Pick, read: Read) -> Result<Program> {
    let path = source.display().to_string();
    let mut found = programs(&path, &stem(source), &text).map_err(|e| anyhow!("{e}"))?;
    ensure!(
        !found.is_empty(),
        "{path} has no PIOC program. Write one with #[pioc::program] or pioc!"
    );
    let names = |found: &[Found]| {
        let names: Vec<_> = found.iter().map(|f| f.name.as_str()).collect();
        names.join(", ")
    };
    let at = match pick {
        Pick::Only => {
            ensure!(
                found.len() == 1,
                "Choose a program with --program: {}",
                names(&found)
            );
            0
        }
        Pick::Name(name) => found
            .iter()
            .position(|f| f.name == name)
            .with_context(|| format!("no program {name} in {path}: {}", names(&found)))?,
        Pick::Line(line) => found
            .iter()
            .position(|f| (f.lines.0..=f.lines.1).contains(&line))
            .unwrap_or(0),
    };
    let Found {
        name,
        lines,
        source: program,
    } = found.remove(at);
    let others = found.iter().map(|f| f.lines).collect();
    match program {
        Source::Rust(c) => Ok(Program {
            name,
            path,
            lines,
            text,
            code: c.assembly.code,
            places: c.places,
            vars: c
                .vars
                .iter()
                .map(|v| Var {
                    name: v.name.clone(),
                    address: sfr::DATA_REG0 + v.index,
                    bytes: v.ty.bytes(),
                    list: matches!(v.ty, weird_pioc_compiler::Ty::Array(_)),
                })
                .collect(),
            clock_hz: c.clock_hz,
            rust: true,
            others,
        }),
        Source::Assembly {
            text: own,
            lines: rows,
        } => Ok(Program {
            others,
            ..assembled(source, name, own, text, Some(rows), lines, read)?
        }),
        Source::File(file) => {
            // It is relative to the crate, which is somewhere above the source.
            let (path, own) = source
                .ancestors()
                .skip(1)
                .find_map(|root| {
                    let path = root.join(&file);
                    Some((path.clone(), read(&path).ok()?))
                })
                .with_context(|| format!("{path}: no file {file}"))?;
            let lines = (1, own.lines().count());
            assembled(&path, name, own.clone(), own, None, lines, read)
        }
    }
}

/// Assemble `source`, whose lines are the `rows` of the file `text`.
fn assembled(
    path: &Path,
    name: String,
    source: String,
    text: String,
    rows: Option<Vec<usize>>,
    lines: (usize, usize),
    read: Read,
) -> Result<Program> {
    let shown = path.display().to_string();
    let row = |line: usize| match &rows {
        Some(rows) => rows.get(line - 1).copied().unwrap_or(lines.1),
        None => line,
    };
    let assembly = assemble(path, &source, read).map_err(|e| {
        let all = e.diagnostics.iter().map(|d| {
            let file = if d.file == 0 {
                &shown
            } else {
                &e.files[d.file]
            };
            let line = if d.file == 0 { row(d.line) } else { d.line };
            format!("{file}:{line}: error: {}", d.message)
        });
        anyhow!("{}", all.collect::<Vec<_>>().join("\n"))
    })?;
    let mut label = String::from("start");
    let places = (0..assembly.code.len())
        .map(|word| {
            if let Some(s) = assembly
                .symbols
                .iter()
                .rfind(|s| s.kind == SymbolKind::Label && usize::from(s.value) == word)
            {
                label.clone_from(&s.name);
            }
            let at = assembly.locations[word].filter(|at| at.file == 0)?;
            Some((label.clone(), row(at.line)))
        })
        .collect();
    Ok(Program {
        name,
        path: shown,
        lines,
        text,
        places,
        vars: registers(&source, &assembly),
        code: assembly.code,
        clock_hz: 48_000_000,
        rust: false,
        others: Vec::new(),
    })
}

pub(super) fn assemble(path: &Path, source: &str, read: Read) -> Result<Assembly, asm::Error> {
    let mut dirs: Vec<PathBuf> = vec![path.parent().unwrap_or(path).to_owned()];
    asm::assemble_with(&path.display().to_string(), source, &mut |name, from| {
        let path = dirs[from].join(name.replace('\\', "/"));
        let text =
            read(&path).map_err(|e| format!("cannot open INCLUDE {}: {e}", path.display()))?;
        dirs.push(path.parent().unwrap_or(&path).to_owned());
        Ok((path.display().to_string(), text))
    })
}

/// The data registers that a program has names for, with `NAME EQU SFR_DATA_REG3`.
fn registers(source: &str, assembly: &Assembly) -> Vec<Var> {
    let mut vars: Vec<Var> = Vec::new();
    for line in source.lines() {
        let mut words = line.split(';').next().unwrap_or("").split_whitespace();
        let (Some(name), Some(equ), Some(value)) = (words.next(), words.next(), words.next())
        else {
            continue;
        };
        if !equ.eq_ignore_ascii_case("EQU")
            || !value.to_ascii_uppercase().starts_with("SFR_DATA_REG")
        {
            continue;
        }
        if let Some(address @ sfr::DATA_REG0..=0x3f) =
            assembly.symbol(name).and_then(|v| u8::try_from(v).ok())
        {
            vars.push(Var {
                name: name.into(),
                address,
                bytes: 1,
                list: false,
            });
        }
    }
    vars
}

/// A signal of the waves.
struct Lane {
    scope: &'static str,
    name: String,
    kind: &'static str,
    width: u8,
    last: Option<u64>,
    /// None for those that an instruction changes when it starts.
    read: Option<fn(&Sim, u8) -> u64>,
    /// What to read.
    of: u8,
}

/// Not a value that a signal can have.
const OPEN: u64 = u64::MAX;

fn pin(sim: &Sim, pin: u8) -> u64 {
    if sim.floating(usize::from(pin)) {
        return OPEN;
    }
    u64::from(sim.level(usize::from(pin)))
}
fn byte(sim: &Sim, address: u8) -> u64 {
    u64::from(sim.peek(address))
}
fn word(sim: &Sim, address: u8) -> u64 {
    byte(sim, address) | byte(sim, address + 1) << 8
}

/// The pulses on a pin.
#[derive(Default)]
struct Pulses {
    level: Option<u64>,
    /// When it last went from one level to the other.
    since: Option<u64>,
    changes: usize,
    /// The shortest and longest time low and high, from edge to edge.
    spans: [Option<(u64, u64)>; 2],
}

impl Pulses {
    fn see(&mut self, level: u64, now: u64) {
        let Some(before) = self.level.replace(level) else {
            return;
        };
        if before == level {
            return;
        }
        if before == OPEN || level == OPEN {
            self.since = None;
            return;
        }
        if let Some(since) = self.since.replace(now)
            && let Some(span) = self.spans.get_mut(before as usize)
        {
            let took = now - since;
            let (min, max) = span.unwrap_or((took, took));
            *span = Some((min.min(took), max.max(took)));
        }
        self.changes += 1;
    }
    fn tell(&self, hz: u32) -> String {
        let time = |clocks| duration(clocks as f64 / f64::from(hz));
        let span = |(min, max)| {
            if min == max {
                time(min)
            } else {
                format!("{} to {}", time(min), time(max))
            }
        };
        match (self.changes, self.level) {
            (0, Some(0)) => "stays low".into(),
            (0, Some(1)) => "stays high".into(),
            (0, _) => "is open".into(),
            (n, _) => {
                let mut out = format!("changes {n} time{}", if n == 1 { "" } else { "s" });
                for (level, name) in [(1, "high"), (0, "low")] {
                    if let Some(own) = self.spans[level] {
                        let _ = write!(out, ", {name} for {}", span(own));
                    }
                }
                if let [Some((l, m)), Some((h, n))] = self.spans
                    && l == m
                    && h == n
                {
                    let _ = write!(out, ", {}", frequency(f64::from(hz) / (l + h) as f64));
                }
                out
            }
        }
    }
}

struct Runner<'a> {
    program: &'a Program,
    steps: std::vec::IntoIter<Step>,
    step: Option<Step>,
    sim: Sim,
    lanes: Vec<Lane>,
    body: String,
    errors: Vec<String>,
    /// When a step that waits for time or for the program is over.
    until: Option<u64>,
    /// The last time in the waves.
    written: Option<u64>,
    function: Option<&'a str>,
    pins: [Pulses; 2],
}

impl<'a> Runner<'a> {
    fn new(program: &'a Program, steps: Vec<Step>) -> Self {
        let mut sim = Sim::with_program(&program.code);
        let mut rest = Vec::new();
        for step in steps {
            let Action::Load(bytes) = &step.action else {
                rest.push(step);
                continue;
            };
            let words: Vec<u16> = bytes
                .chunks(2)
                .map(|pair| u16::from(pair[0]) | u16::from(*pair.get(1).unwrap_or(&0)) << 8)
                .collect();
            // The steps have checked that there is room.
            let _ = sim.load(program.code.len(), &words);
        }
        sim.host_write(
            sfr::SYS_CFG,
            1 << sfr::sys::MST_CLK_GATE | 1 << sfr::sys::MST_IO_EN0 | 1 << sfr::sys::MST_IO_EN1,
        );
        let lane = |scope, name: &str, kind, width, read: fn(&Sim, u8) -> u64, of| Lane {
            scope,
            name: name.into(),
            kind,
            width,
            last: None,
            read: Some(read),
            of,
        };
        let place = |name: &str, kind, width| Lane {
            scope: "",
            name: name.into(),
            kind,
            width,
            last: None,
            read: None,
            of: 0,
        };
        let mut lanes = vec![
            lane("", "IO0", "wire", 1, pin, 0),
            lane("", "IO1", "wire", 1, pin, 1),
            place("line", "integer", 16),
            place("function", "string", 1),
        ];
        if !program.rust {
            lanes.push(lane("", "A", "reg", 8, |sim, _| sim.a().into(), 0));
        }
        for var in &program.vars {
            match (var.list, var.bytes) {
                (false, 2) => lanes.push(lane("shared", &var.name, "reg", 16, word, var.address)),
                (false, _) => lanes.push(lane("shared", &var.name, "reg", 8, byte, var.address)),
                (true, n) => lanes.extend((0..n).map(|i| {
                    let name = format!("{}[{i}]", var.name);
                    lane("shared", &name, "reg", 8, byte, var.address + i)
                })),
            }
        }
        lanes.extend([
            lane("host", "command", "reg", 8, byte, sfr::CTRL_WR),
            lane("host", "reply", "reg", 8, byte, sfr::CTRL_RD),
            lane("host", "interrupt", "wire", 1, |sim, _| sim.irq().into(), 0),
        ]);
        let mut steps = rest.into_iter();
        Self {
            program,
            step: steps.next(),
            steps,
            sim,
            lanes,
            body: String::new(),
            errors: Vec::new(),
            until: None,
            written: None,
            function: None,
            pins: Default::default(),
        }
    }

    fn clocks(&self, seconds: f64) -> u64 {
        (seconds * f64::from(self.program.clock_hz)) as u64
    }

    fn wrong(&mut self, line: usize, text: String) {
        let path = &self.program.path;
        self.errors.push(format!("{path}:{line}: error: {text}"));
    }

    /// Do what the host does now.
    fn host(&mut self, now: u64) {
        while let Some(Step { line, action }) = &self.step {
            let (line, action) = (*line, action.clone());
            let patience = self.clocks(PATIENCE);
            let until = *self.until.get_or_insert(match action {
                Action::Wait(clocks) => now + clocks,
                _ => now + patience,
            });
            match action {
                Action::Wait(_) if now < until => return,
                Action::Wait(_) | Action::Load(_) => {}
                Action::Pin(pin, external) => self.sim.set_external(pin, external),
                Action::Set(address, bytes) => {
                    for (at, byte) in (address..).zip(bytes) {
                        self.sim.host_write(at, byte);
                    }
                }
                Action::Send(command) => {
                    let taken = self.sim.peek(sfr::SYS_CFG) >> sfr::sys::DATA_MW_SR & 1 == 0;
                    if taken {
                        self.sim.host_write(sfr::CTRL_WR, command);
                    } else if now < until {
                        return;
                    } else {
                        self.wrong(line, "the program didn't take the last command".into());
                    }
                }
                Action::Reply(expected) => {
                    if self.sim.irq() {
                        let got = self.sim.host_read(sfr::CTRL_RD);
                        if let Some(expected) = expected.filter(|e| *e != got) {
                            self.wrong(line, format!("the reply is {got}, expected {expected}"));
                        }
                    } else if now < until {
                        return;
                    } else {
                        self.wrong(line, "there is no reply".into());
                    }
                }
                Action::Check(var, expected) => {
                    let got: Vec<u8> = (var.address..)
                        .zip(&expected)
                        .map(|(at, _)| self.sim.peek(at))
                        .collect();
                    if got != expected {
                        let (got, expected) = (var.show(&got), var.show(&expected));
                        self.wrong(line, format!("{} is {got}, expected {expected}", var.name));
                    }
                }
            }
            self.until = None;
            self.step = self.steps.next();
        }
    }

    fn write(&mut self, now: u64, text: std::fmt::Arguments) {
        if self.written != Some(now) {
            let time = u128::from(now) * 1_000_000_000_000 / u128::from(self.program.clock_hz);
            let _ = writeln!(self.body, "#{time}");
            self.written = Some(now);
        }
        let _ = writeln!(self.body, "{text}");
    }

    /// Write the values that changed.
    fn record(&mut self, now: u64) {
        for at in 0..self.lanes.len() {
            let lane = &mut self.lanes[at];
            let Some(read) = lane.read else { continue };
            let value = read(&self.sim, lane.of);
            if at < 2 {
                self.pins[at].see(value, now);
            }
            if lane.last.replace(value) == Some(value) {
                continue;
            }
            let id = id(at);
            match (lane.width, value) {
                (1, OPEN) => self.write(now, format_args!("z{id}")),
                (1, _) => self.write(now, format_args!("{value}{id}")),
                _ => self.write(now, format_args!("b{value:b} {id}")),
            }
        }
    }

    /// Write the line and the function of an instruction that starts.
    fn place(&mut self, now: u64, pc: usize) {
        let program = self.program;
        let Some((function, line)) = program.places.get(pc).and_then(|p| p.as_ref()) else {
            return;
        };
        if self.lanes[LINE].last.replace(*line as u64) != Some(*line as u64) {
            self.write(now, format_args!("b{line:b} {}", id(LINE)));
        }
        if self.function != Some(function) {
            self.function = Some(function);
            self.write(now, format_args!("s{function} {}", id(FUNCTION)));
        }
    }

    fn run(mut self) -> Simulation {
        let (first, shortest) = (self.clocks(HOST), self.clocks(SHORTEST));
        let longest = self.clocks(LONGEST);
        let scripted = self.step.is_some();
        let mut stopped = None;
        let mut now = 0;
        let mut last = usize::MAX;
        loop {
            if now >= first {
                self.host(now);
            }
            if self.step.is_none() && now >= shortest {
                break;
            }
            if now >= longest {
                stopped = Some("The simulation stopped after 1 s.");
                break;
            }
            if self.body.len() > FULL {
                stopped = Some("The simulation stopped at 32 MB of waves.");
                break;
            }
            // The values are from before the instruction, as in a debugger.
            let (pc, before) = (usize::from(self.sim.pc()), self.sim.instructions());
            self.record(now);
            self.sim.clock();
            if self.sim.instructions() != before && pc != last {
                self.place(now, pc);
                last = pc;
            }
            now += 1;
            if let Some(fault) = self.sim.fault() {
                let place = self.program.places.get(pc).and_then(|p| p.as_ref());
                let line = place.map_or(self.program.lines.0, |(_, line)| *line);
                let text = match fault {
                    Fault::StackOverflow { .. } => {
                        format!("calls nest deeper than {STACK_DEPTH}")
                    }
                    Fault::StackUnderflow { .. } => "a return without a call".into(),
                    Fault::Undefined { word, .. } => format!("{word:#06x} is not an instruction"),
                };
                self.wrong(line, text);
                break;
            }
        }
        self.record(now);
        let hz = self.program.clock_hz;
        let time = u128::from(now) * 1_000_000_000_000 / u128::from(hz);
        let _ = writeln!(self.body, "#{time}");
        let mut report = vec![format!(
            "{} ran for {}",
            self.program.name,
            duration(now as f64 / f64::from(hz))
        )];
        for (i, pin) in self.pins.iter().enumerate() {
            report.push(format!("IO{i} {}", pin.tell(hz)));
        }
        report.extend(stopped.map(String::from));
        if !scripted && self.pins.iter().all(|pin| pin.changes == 0) && self.errors.is_empty() {
            let comment = if self.program.rust { "//" } else { ";" };
            report.push(format!(
                "Does the program wait for a command? Add a comment such as `{comment} sim: send 1`."
            ));
        }
        let waves = self.header() + &self.body;
        Simulation {
            program: self.program.name.clone(),
            path: self.program.path.clone(),
            lines: self.program.lines,
            waves,
            report,
            errors: self.errors,
        }
    }

    fn header(&self) -> String {
        let mut out = String::from("$timescale 1ps $end\n");
        let _ = writeln!(out, "$scope module {} $end", self.program.name);
        let mut scope = "";
        for (i, lane) in self.lanes.iter().enumerate() {
            if lane.scope != scope {
                if !scope.is_empty() {
                    out.push_str("$upscope $end\n");
                }
                let _ = writeln!(out, "$scope module {} $end", lane.scope);
                scope = lane.scope;
            }
            let (kind, width, name) = (lane.kind, lane.width, &lane.name);
            let id = id(i);
            let _ = writeln!(out, "$var {kind} {width} {id} {name} $end");
        }
        out + "$upscope $end\n$upscope $end\n$enddefinitions $end\n"
    }
}

/// Lanes that show where the program is.
const LINE: usize = 2;
const FUNCTION: usize = 3;

fn id(lane: usize) -> char {
    char::from(b'!' + lane as u8)
}

impl Var {
    fn show(&self, bytes: &[u8]) -> String {
        match bytes {
            [low, high] if !self.list => u16::from_le_bytes([*low, *high]).to_string(),
            _ => {
                let all: Vec<_> = bytes.iter().map(u8::to_string).collect();
                all.join(" ")
            }
        }
    }
}

fn duration(seconds: f64) -> String {
    let (value, unit) = match seconds {
        s if s >= 1.0 => (s, "s"),
        s if s >= 1e-3 => (s * 1e3, "ms"),
        s if s >= 1e-6 => (s * 1e6, "µs"),
        s => (s * 1e9, "ns"),
    };
    format!("{} {unit}", short(value))
}

fn frequency(hz: f64) -> String {
    let (value, unit) = match hz {
        f if f >= 1e6 => (f / 1e6, "MHz"),
        f if f >= 1e3 => (f / 1e3, "kHz"),
        f => (f, "Hz"),
    };
    format!("{} {unit}", short(value))
}

/// Four digits are enough to compare with a datasheet.
fn short(value: f64) -> String {
    let places = match value {
        v if v >= 1000.0 => 0,
        v if v >= 100.0 => 1,
        v if v >= 10.0 => 2,
        _ => 3,
    };
    let text = format!("{value:.places$}");
    if places == 0 {
        return text;
    }
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}
