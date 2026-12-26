//! Run a PIOC program in the simulator. Comments that start with `sim:` say
//! what the host and the pins do meanwhile.
use super::{
    steps::{About, Action, Part, Returned, Step, Var, Wire, steps},
    timing::Timing,
};
use anyhow::{Context, Result, anyhow, ensure};
use std::{
    cell::Cell,
    fmt::Write,
    path::{Path, PathBuf},
};
use weird_pioc::{
    asm::{self, Assembly, SymbolKind},
    devices::{Device, Dht22, Esc, Hx711, Leds, OneWire, Receiver, Thermometer},
    sfr,
    sim::{External, Fault, STACK_DEPTH, Sim},
};
use weird_pioc_compiler::{Direction, Found, HostCommand, QUEUE_COUNTS, Source, Ty, programs};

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
    /// What talks on the pins, for the decoders.
    pub wires: Vec<OnPin>,
    /// Steps that found something else, and faults, as `path:line: error: text`.
    pub errors: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct OnPin {
    /// `IO0` or `IO1`.
    pub pin: String,
    #[serde(flatten)]
    pub wire: Wire,
}

/// Which program of a file to run.
#[derive(Clone, Copy)]
pub enum Pick<'a> {
    Name(&'a str),
    /// The one at a line, or else the first.
    Line(usize),
    Only,
}

pub(super) struct Program {
    pub name: String,
    pub path: String,
    pub lines: (usize, usize),
    text: String,
    pub code: Vec<u16>,
    /// The function or label of each word, and its line in the file.
    places: Vec<Option<(String, usize)>>,
    pub vars: Vec<Var>,
    pub commands: Vec<HostCommand>,
    pub clock_hz: u32,
    rust: bool,
    pub timing: Timing,
    /// The lines of other programs in the file.
    others: Vec<(usize, usize)>,
}

type Read<'a> = &'a mut dyn FnMut(&Path) -> Result<String>;

pub fn simulate(source: &Path, pick: Pick, read: Read) -> Result<Simulation> {
    let text = read(source)?;
    let program = if is_rust(source) {
        find(source, text, pick, read)?
    } else {
        let name = stem(source);
        ensure!(
            !matches!(pick, Pick::Name(other) if other != name),
            "{} has only the program {name}",
            source.display()
        );
        whole(source, text, read)?
    };
    let steps = steps(
        &program.path,
        &program.text,
        program.lines,
        &program.others,
        &About {
            vars: &program.vars,
            commands: &program.commands,
            code: program.code.len(),
            clock_hz: program.clock_hz,
            turned: Cell::new(0),
        },
    )?;
    Ok(Runner::new(&program, steps).run())
}

fn is_rust(source: &Path) -> bool {
    source.extension().is_some_and(|e| e == "rs")
}

/// Every program of a source file.
pub(super) fn all(source: &Path, text: String, read: Read) -> Result<Vec<Program>> {
    if !is_rust(source) {
        return Ok(vec![whole(source, text, read)?]);
    }
    let found = programs(&source.display().to_string(), &stem(source), &text);
    let found = found.map_err(|e| anyhow!("{e}"))?;
    let each = found
        .into_iter()
        .map(|found| program(source, text.clone(), found, Vec::new(), read));
    each.collect()
}

/// A file of nothing but assembly.
fn whole(source: &Path, text: String, read: Read) -> Result<Program> {
    let lines = (1, text.lines().count());
    assembled(source, stem(source), text.clone(), text, None, lines, read)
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
    let chosen = found.remove(at);
    let others = found.iter().map(|f| f.lines).collect();
    program(source, text, chosen, others, read)
}

fn program(
    source: &Path,
    text: String,
    found: Found,
    others: Vec<(usize, usize)>,
    read: Read,
) -> Result<Program> {
    let path = source.display().to_string();
    let Found {
        name,
        lines,
        source: program,
    } = found;
    match program {
        Source::Rust(c) => Ok(Program {
            name,
            path,
            lines,
            text,
            timing: Timing::rust(&c),
            code: c.assembly.code,
            places: c.places,
            vars: c
                .vars
                .iter()
                .map(|v| Var {
                    name: v.name.clone(),
                    address: sfr::DATA_REG0 + v.index,
                    bytes: v.ty.bytes(),
                    list: matches!(v.ty, Ty::Array(_)),
                    kind: v.ty.name(),
                    start: v.init.clone(),
                    written: v.written,
                    queue: v.queue.map(|q| (q.size, q.direction == Direction::ToHost)),
                })
                .collect(),
            commands: c.commands,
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
        commands: Vec::new(),
        timing: Timing::assembly(&assembly, &row),
        clock_hz: assembly.limits.clock_hz,
        code: assembly.code,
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
pub(super) fn registers(source: &str, assembly: &Assembly) -> Vec<Var> {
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
                kind: "u8".into(),
                start: Vec::new(),
                written: true,
                queue: None,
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

/// Whether the program hasn't read the last command yet.
fn unread(sim: &Sim) -> bool {
    sim.peek(sfr::SYS_CFG) >> sfr::sys::DATA_MW_SR & 1 == 1
}
/// Whether the host hasn't read the last reply yet.
fn replied(sim: &Sim) -> bool {
    sim.peek(sfr::SYS_CFG) >> sfr::sys::DATA_SW_MR & 1 == 1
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

/// A device on a pin, from a step in a line.
struct Attached {
    line: usize,
    pin: usize,
    part: Connected,
}

enum Connected {
    /// With the number of frames that steps have compared.
    Leds(Leds, usize),
    Bus(OneWire),
    /// With the number of bytes that steps have compared.
    Receiver(u32, Receiver, usize),
    Dht22(Dht22),
    Hx711(Hx711),
    /// With the number of frames that steps have seen.
    Esc(Esc, usize),
}

impl Attached {
    fn device(&self) -> &dyn Device {
        match &self.part {
            Connected::Leds(leds, _) => leds,
            Connected::Bus(bus) => bus,
            Connected::Receiver(_, receiver, _) => receiver,
            Connected::Dht22(own) => own,
            Connected::Hx711(own) => own,
            Connected::Esc(own, _) => own,
        }
    }
    fn clock(&mut self, sim: &mut Sim) {
        match &mut self.part {
            Connected::Leds(leds, _) => leds.clock(sim),
            Connected::Bus(bus) => bus.clock(sim),
            Connected::Receiver(_, receiver, _) => receiver.clock(sim),
            Connected::Dht22(own) => own.clock(sim),
            Connected::Hx711(own) => own.clock(sim),
            Connected::Esc(own, _) => own.clock(sim),
        }
    }
    /// What the waves can decode.
    fn wire(&self) -> Option<Wire> {
        match self.part {
            Connected::Leds(..) => Some(Wire::Leds),
            Connected::Bus(_) => Some(Wire::Bus),
            Connected::Receiver(baud, ..) => Some(Wire::Uart { baud }),
            _ => None,
        }
    }
    /// What it saw.
    fn tell(&self) -> String {
        let pin = self.pin;
        let times = |n: usize| match n {
            0 => "never".into(),
            1 => "once".into(),
            n => format!("{n} times"),
        };
        match &self.part {
            Connected::Leds(leds, _) => match leds.frames() {
                [] => format!("The LEDs on IO{pin} got no colors"),
                [.., last] => format!(
                    "The LEDs on IO{pin} changed {} and show {}",
                    times(leds.frames().len()),
                    colors(last)
                ),
            },
            Connected::Bus(bus) => format!(
                "IO{pin} was reset {}, and the DS18B20 measured {}",
                times(bus.resets),
                times(bus.devices.iter().map(|d| d.measured).max().unwrap_or(0))
            ),
            Connected::Receiver(_, receiver, _) => {
                format!("IO{pin} sent {}", quoted(&receiver.bytes))
            }
            Connected::Dht22(own) => {
                format!("The DHT22 on IO{pin} answered {}", times(own.answers))
            }
            Connected::Hx711(own) => {
                format!("The program read the HX711 on IO{pin} {}", times(own.reads))
            }
            Connected::Esc(own, _) => match own.throttles.last() {
                None => format!("The motor on IO{pin} got no throttle"),
                Some(last) => format!(
                    "The motor on IO{pin} got {} frames, the last one with throttle {last}",
                    own.throttles.len()
                ),
            },
        }
    }
}

/// The first colors, and how many more there are.
fn colors(all: &[[u8; 3]]) -> String {
    let shown: Vec<_> = all
        .iter()
        .take(8)
        .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
        .collect();
    let more = match all.len() {
        0..=8 => String::new(),
        n => format!(" and {} more", n - 8),
    };
    shown.join(" ") + &more
}

fn quoted(bytes: &[u8]) -> String {
    match bytes {
        [] => "nothing".into(),
        bytes => format!("\"{}\"", bytes.escape_ascii()),
    }
}

/// Everything that the waves show, except for the lines. Most clocks change
/// nothing of it, and to compare it is faster than to look at every signal.
#[derive(PartialEq)]
struct Seen {
    registers: [u8; sfr::DATA_REGS],
    mailbox: [u8; 3],
    a: u8,
    pins: [u64; 2],
}

impl Seen {
    fn of(sim: &Sim) -> Self {
        Self {
            registers: *sim.data_registers(),
            mailbox: [sfr::CTRL_WR, sfr::CTRL_RD, sfr::SYS_CFG].map(|r| sim.peek(r)),
            a: sim.a(),
            pins: [pin(sim, 0), pin(sim, 1)],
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
    /// The lane that shows when a step sets a variable.
    set: Option<usize>,
    /// The interrupt is still from a reply that a step read.
    replied: bool,
    /// What a step took from a queue so far.
    popped: Vec<u8>,
    seen: Option<Seen>,
    /// When the waves last changed.
    quiet: u64,
    /// What the program was like some time after that.
    then: Option<(u64, Box<Sim>)>,
    attached: Vec<Attached>,
    /// What steps send on the pins.
    plays: Vec<(usize, Wire)>,
    pins: [Pulses; 2],
}

impl<'a> Runner<'a> {
    fn new(program: &'a Program, steps: Vec<Step>) -> Self {
        let mut sim = Sim::with_program(&program.code);
        let mut rest = Vec::new();
        let mut attached: Vec<Attached> = Vec::new();
        let mut plays: Vec<(usize, Wire)> = Vec::new();
        for step in steps {
            let line = step.line;
            let bytes = match &step.action {
                Action::Load(bytes) => bytes,
                Action::Attach(pin, part) => {
                    let pin = *pin;
                    let part = match part {
                        Part::Leds(leds) => Connected::Leds(leds.clone(), 0),
                        Part::Receiver(baud, own) => Connected::Receiver(*baud, own.clone(), 0),
                        Part::Dht22(own) => Connected::Dht22(own.clone()),
                        Part::Hx711(own) => Connected::Hx711(own.clone()),
                        Part::Esc(own) => Connected::Esc(own.clone(), 0),
                        Part::Thermometer(celsius) => {
                            let bus = attached.iter_mut().find_map(|a| match &mut a.part {
                                Connected::Bus(bus) if a.pin == pin => Some(bus),
                                _ => None,
                            });
                            if let Some(bus) = bus {
                                let serial = bus.devices.len() as u8 + 1;
                                bus.devices.push(Thermometer::new(serial, *celsius));
                                continue;
                            }
                            let mut bus = OneWire::new(pin, program.clock_hz);
                            bus.devices.push(Thermometer::new(1, *celsius));
                            Connected::Bus(bus)
                        }
                    };
                    attached.push(Attached { line, pin, part });
                    continue;
                }
                Action::Plays(pin, wire) => {
                    if !plays.contains(&(*pin, *wire)) {
                        plays.push((*pin, *wire));
                        // Nothing sent yet: these lines rest high.
                        sim.set_external(*pin, External::High);
                    }
                    continue;
                }
                _ => {
                    rest.push(step);
                    continue;
                }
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
        let place = |scope, name: &str, kind, width| Lane {
            scope,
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
            place("", "line", "integer", 16),
            place("", "function", "string", 1),
        ];
        if !program.rust {
            lanes.push(lane("", "A", "reg", 8, |sim, _| sim.a().into(), 0));
        }
        for var in &program.vars {
            match (var.list, var.bytes) {
                (false, 2) => lanes.push(lane("shared", &var.name, "reg", 16, word, var.address)),
                (false, _) => lanes.push(lane("shared", &var.name, "reg", 8, byte, var.address)),
                (true, n) => lanes.extend((0..n).map(|i| {
                    let name = match (var.queue, i) {
                        (None, i) => format!("{}[{i}]", var.name),
                        (_, 0) => format!("{}.in", var.name),
                        (_, 1) => format!("{}.out", var.name),
                        (_, i) => format!("{}[{}]", var.name, i - QUEUE_COUNTS),
                    };
                    lane("shared", &name, "reg", 8, byte, var.address + i)
                })),
            }
        }
        lanes.extend([
            lane("host", "command", "reg", 8, byte, sfr::CTRL_WR),
            lane("host", "waiting", "wire", 1, |sim, _| unread(sim).into(), 0),
            lane("host", "reply", "reg", 8, byte, sfr::CTRL_RD),
            lane("host", "interrupt", "wire", 1, |sim, _| sim.irq().into(), 0),
        ]);
        let sets = rest.iter().any(|s| matches!(s.action, Action::Set(..)));
        let set = sets.then_some(lanes.len());
        // The line of the last step that set a variable.
        lanes.extend(sets.then(|| place("host", "set", "integer", 16)));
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
            set,
            replied: false,
            popped: Vec::new(),
            seen: None,
            quiet: 0,
            then: None,
            attached,
            plays,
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
        let waits = matches!(&self.step, Some(step) if matches!(step.action, Action::Wait(_)));
        if waits && self.until.is_some_and(|until| now < until) {
            return;
        }
        self.replied &= self.sim.irq();
        while let Some(Step { line, action }) = &self.step {
            let (line, action) = (*line, action.clone());
            let patience = self.clocks(PATIENCE);
            let until = *self.until.get_or_insert(match action {
                Action::Wait(clocks) => now + clocks,
                _ => now + patience,
            });
            match action {
                Action::Wait(_) if now < until => return,
                Action::Wait(_) | Action::Load(_) | Action::Attach(..) | Action::Plays(..) => {}
                Action::Colors(pin, expected) => {
                    let leds = self.attached.iter_mut().find_map(|a| match &mut a.part {
                        Connected::Leds(leds, seen) if a.pin == pin => Some((leds, seen)),
                        _ => None,
                    });
                    let Some((leds, seen)) = leds else {
                        self.wrong(line, format!("IO{pin} has no LEDs. Write `IO{pin} leds 8`"));
                        self.until = None;
                        self.step = self.steps.next();
                        continue;
                    };
                    if let Some(frame) = leds.frames().get(*seen) {
                        *seen += 1;
                        let got = &frame[..expected.len().min(frame.len())];
                        if *got != expected {
                            let (got, expected) = (colors(got), colors(&expected));
                            self.wrong(line, format!("the LEDs show {got}, expected {expected}"));
                        }
                    } else if now < until {
                        return;
                    } else {
                        self.wrong(line, "the LEDs got no new colors".into());
                    }
                }
                Action::Text(pin, expected) => {
                    let receiver = self.attached.iter_mut().find_map(|a| match &mut a.part {
                        Connected::Receiver(_, own, seen) if a.pin == pin => Some((own, seen)),
                        _ => None,
                    });
                    let Some((receiver, seen)) = receiver else {
                        let text = format!("nothing reads IO{pin}. Write `IO{pin} uart 9600`");
                        self.wrong(line, text);
                        self.until = None;
                        self.step = self.steps.next();
                        continue;
                    };
                    let new = &receiver.bytes[*seen..];
                    if new.len() < expected.len() && now < until {
                        return;
                    }
                    let got = &new[..expected.len().min(new.len())];
                    *seen += got.len();
                    if *got != expected {
                        let text = format!(
                            "the text is {}, expected {}",
                            quoted(got),
                            quoted(&expected)
                        );
                        self.wrong(line, text);
                    }
                }
                Action::Throttle(pin, expected) => {
                    let motor = self.attached.iter_mut().find_map(|a| match &mut a.part {
                        Connected::Esc(own, seen) if a.pin == pin => Some((own, seen)),
                        _ => None,
                    });
                    let Some((motor, seen)) = motor else {
                        let text = format!("IO{pin} has no motor. Write `IO{pin} dshot600`");
                        self.wrong(line, text);
                        self.until = None;
                        self.step = self.steps.next();
                        continue;
                    };
                    // The program sends the last one again and again.
                    let new = &motor.throttles[*seen..];
                    if let Some(at) = new.iter().position(|t| *t == expected) {
                        *seen += at + 1;
                    } else if now < until {
                        return;
                    } else {
                        let got = match new.last() {
                            Some(last) => format!("the throttle is {last}"),
                            None => "there is no throttle".into(),
                        };
                        self.wrong(line, format!("{got}, expected {expected}"));
                    }
                }
                Action::Call(address, arguments, number) => {
                    if unread(&self.sim) {
                        if now < until {
                            return;
                        }
                        self.wrong(line, "the program didn't take the last command".into());
                        // Its reply can't come either.
                        self.steps.next();
                    } else {
                        for (at, byte) in (address..).zip(arguments) {
                            self.sim.host_write(at, byte);
                        }
                        self.sim.host_write(sfr::CTRL_WR, number);
                    }
                }
                Action::Returned(Returned {
                    command,
                    ty,
                    address,
                    expected,
                }) => {
                    if replied(&self.sim) && !unread(&self.sim) {
                        let byte = self.sim.host_read(sfr::CTRL_RD);
                        let got = match ty {
                            Ty::Bool => (byte != 0).to_string(),
                            Ty::U16 => word(&self.sim, address).to_string(),
                            _ => byte.to_string(),
                        };
                        if let Some(expected) = expected.filter(|e| *e != got) {
                            self.wrong(
                                line,
                                format!("{command} returned {got}, expected {expected}"),
                            );
                        }
                    } else if now < until {
                        return;
                    } else {
                        self.wrong(line, format!("{command} didn't return"));
                    }
                }
                Action::Push(var, byte) => {
                    let size = var.queue.map_or(1, |q| q.0);
                    let [put, taken] = [0, 1].map(|n| self.sim.peek(var.address + n));
                    if put.wrapping_sub(taken) < size {
                        let at = var.address + QUEUE_COUNTS + put % size;
                        self.sim.host_write(at, byte);
                        self.sim.host_write(var.address, put.wrapping_add(1));
                    } else if now < until {
                        return;
                    } else {
                        self.wrong(line, format!("{} stays full", var.name));
                    }
                }
                Action::Pop(var, expected) => {
                    let size = var.queue.map_or(1, |q| q.0);
                    let [put, taken] = [0, 1].map(|n| self.sim.peek(var.address + n));
                    if put != taken && self.popped.len() < expected.len() {
                        let at = var.address + QUEUE_COUNTS + taken % size;
                        self.popped.push(self.sim.peek(at));
                        self.sim.host_write(var.address + 1, taken.wrapping_add(1));
                        // The next one can take as long.
                        self.until = Some(now + patience);
                    }
                    if self.popped.len() < expected.len() && now < until {
                        return;
                    }
                    let got = std::mem::take(&mut self.popped);
                    if got != expected {
                        let show = |bytes: &[u8]| match bytes {
                            [] => "nothing".into(),
                            bytes
                                if bytes
                                    .iter()
                                    .all(|b| matches!(b, b' '..=b'~' | b'\n' | b'\r')) =>
                            {
                                quoted(bytes)
                            }
                            bytes => var.show(bytes),
                        };
                        let (got, expected) = (show(&got), show(&expected));
                        self.wrong(line, format!("{} has {got}, expected {expected}", var.name));
                    }
                }
                Action::Pin(pin, external) => self.sim.set_external(pin, external),
                Action::Set(address, bytes) => {
                    for (at, byte) in (address..).zip(bytes) {
                        self.sim.host_write(at, byte);
                    }
                    if let Some(lane) = self.set {
                        self.write(now, format_args!("b{line:b} {}", id(lane)));
                    }
                }
                Action::Send(command) => {
                    if !unread(&self.sim) {
                        // The waves show that the program has read the last one.
                        if self.lanes.iter().any(|lane| {
                            (lane.scope, lane.name.as_str(), lane.last)
                                == ("host", "waiting", Some(1))
                        }) {
                            return;
                        }
                        self.sim.host_write(sfr::CTRL_WR, command);
                    } else if now < until {
                        return;
                    } else {
                        self.wrong(line, "the program didn't take the last command".into());
                    }
                }
                Action::Reply(expected) => {
                    // The program needs a moment to see that the last reply was read.
                    let written = replied(&self.sim);
                    if self.sim.irq() && (written || !self.replied) {
                        self.replied = true;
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

    /// Skip most of a long wait in which the program only polls. Returns the
    /// clocks to skip.
    fn skip(&mut self, now: u64, longest: u64) -> u64 {
        /// The longest loop to notice.
        const LOOP: u64 = 4096;
        let waits = matches!(&self.step, Some(step) if matches!(step.action, Action::Wait(_)));
        let idle = waits && self.attached.iter().all(|a| a.device().idle(now));
        let Some(until) = self.until.filter(|_| idle && now > self.quiet + LOOP) else {
            self.then = None;
            return 0;
        };
        match &self.then {
            Some((when, then)) if now > *when && self.sim.repeats(then) => {
                let turn = now - when;
                let turns = until.min(longest).saturating_sub(now + 1) / turn;
                self.then = None;
                self.quiet = now + turns * turn;
                self.sim.skip(turns * turn);
                turns * turn
            }
            Some((when, _)) if now - when <= LOOP => 0,
            _ => {
                self.then = Some((now, Box::new(self.sim.clone())));
                0
            }
        }
    }

    /// Write the values that changed.
    fn record(&mut self, now: u64) {
        let seen = Seen::of(&self.sim);
        if self.seen.as_ref() == Some(&seen) {
            return;
        }
        self.seen = Some(seen);
        self.quiet = now;
        self.then = None;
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
            for attached in &mut self.attached {
                attached.clock(&mut self.sim);
            }
            self.record(now);
            now += self.skip(now, longest);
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
        report.extend(self.attached.iter().map(Attached::tell));
        let mut problems = Vec::new();
        for attached in &self.attached {
            for problem in attached.device().problems() {
                let at = duration(problem.at as f64 / f64::from(hz));
                let text = format!("on IO{} at {at}, {}", attached.pin, problem.text);
                problems.push((attached.line, text));
            }
        }
        for (line, text) in problems {
            self.wrong(line, text);
        }
        let attached = self.attached.iter();
        let attached = attached.filter_map(|a| Some((a.pin, a.wire()?)));
        let wires = attached.chain(self.plays.iter().copied());
        let wires = wires.map(|(pin, wire)| OnPin {
            pin: format!("IO{pin}"),
            wire,
        });
        let wires = wires.collect();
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
            wires,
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
