//! What a circuit uses and how fast it is, in terms of the project's files.
use super::rules::{self, Rule};
use super::{chip::Chip, crossing::Warning, *};
use serde::Serialize;
use std::{collections::BTreeMap, fmt::Write};
use weird_board_config::fabric::{added, clock_hz};

/// Logic tiles of 16 slices each; a slice is a LUT with a register.
const SLICES: usize = 132 * 16;

/// Yosys commands that write a design's modules to `schematic.json`.
pub(super) const NETLIST: &str =
    "proc; opt_clean; memory -nomap; opt_clean; write_json schematic.json";

/// Yosys commands that turn the design's files, beside the engine's `prims.v`,
/// into `schematic.json`: the circuit as written, before any optimization.
pub fn schematic(design: &Design) -> String {
    let mut script = String::from("read_verilog -lib prims.v; ");
    for (file, _) in design.files() {
        let system = if file.ends_with(".sv") { "-sv " } else { "" };
        write!(script, "read_verilog {system}{file}; ").unwrap();
    }
    script + "hierarchy -check -top top; " + NETLIST
}

/// The `AGRV2K_` settings that the engine synthesizes this design with.
pub fn synthesis(request: &Value) -> BTreeMap<&'static str, String> {
    let mut env = BTreeMap::from([
        ("AGRV2K_YOSYS_LUT_K", "4".into()),
        ("AGRV2K_YOSYS_TOP", "top".into()),
    ]);
    if request["hard_carry"] != false {
        env.insert("AGRV2K_HW_CARRY", "1".into());
    }
    if request["dense"] == true {
        for key in ["AGRV2K_ABC9", "AGRV2K_ABC9_AREA", "AGRV2K_CARRY_SEGMENTS"] {
            env.insert(key, "1".into());
        }
    }
    let cores: Vec<_> = request["core_instances"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !cores.is_empty() {
        env.insert("AGRV2K_CORE_INSTANCES", cores.join(","));
    }
    env
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Location {
    pub path: String,
    pub line: usize,
    pub column: usize,
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub pins: Vec<Pin>,
    pub space: Vec<Space>,
    /// Empty until the circuit is built.
    pub clocks: Vec<Clock>,
    pub path: Option<Path>,
    /// Why the circuit did not build, if that is because of its speed.
    #[serde(skip)]
    pub too_slow: Option<String>,
    /// What `[fabric.timing]` allows.
    pub rules: Vec<Rule>,
    /// Signals that a register can catch while they change.
    pub warnings: Vec<Warning>,
    /// What to look at in the VHDL.
    #[serde(skip)]
    pub notes: Vec<String>,
    pub modules: Vec<Module>,
    /// Where it sits on the FPGA, once it is built.
    pub chip: Option<Chip>,
    /// The circuit comes ready to use, so a build does not measure it.
    pub packaged: bool,
}

#[derive(Serialize, Debug)]
pub struct Pin {
    pub pin: String,
    pub direction: String,
    /// The core and its port, such as `edges.pulse`.
    pub signal: String,
    pub at: Option<Location>,
    /// Its port on the generated top module.
    #[serde(skip)]
    pub(super) port: String,
}

#[derive(Serialize, Debug)]
pub struct Space {
    pub name: &'static str,
    pub used: usize,
    pub total: usize,
}

#[derive(Serialize, Debug)]
pub struct Clock {
    pub name: String,
    pub mhz: f64,
    pub target: f64,
}

/// The slowest way from one register to the next.
#[derive(Serialize, Debug, Default)]
pub struct Path {
    pub ns: f64,
    pub logic: f64,
    pub routing: f64,
    pub steps: Vec<Step>,
    /// The register at the start.
    pub from: Option<String>,
    /// The register at the end.
    pub to: Option<String>,
    pub to_at: Option<Location>,
    #[serde(skip)]
    source: String,
    #[serde(skip)]
    sink: String,
    #[serde(skip)]
    clock: String,
}

impl Path {
    /// The engine counts the time beyond one processor clock, which a slower
    /// clock or a multicycle path has, as a negative setup time. This puts the
    /// register's own setup time back, from the speed that the clock can reach.
    fn count_setup(&mut self, clocks: &[Clock]) {
        let Some(clock) = clocks.iter().find(|clock| clock.name == self.clock) else {
            return;
        };
        let Some(setup) = self.steps.last_mut().filter(|step| step.ns < -1.0) else {
            return;
        };
        let before = self.ns - setup.ns;
        let period = 1000.0 / clock.mhz;
        let own = (before / period).ceil() * period - before;
        // Another path can be the one that limits the clock.
        let own = if own < 3.0 { own } else { 0.0 };
        self.logic += own - setup.ns;
        self.ns = before + own;
        setup.ns = own;
    }
}

/// A clock's name in the project's terms.
fn clock_name(name: &str) -> String {
    if name.ends_with("(processor lanes)") {
        "processor bus".to_owned()
    } else {
        name.rsplit('.').next().unwrap_or(name).to_owned()
    }
}

/// Neighbouring parts of the path that come from one line.
#[derive(Serialize, Debug)]
pub struct Step {
    pub signal: Option<String>,
    pub at: Option<Location>,
    /// How many LUTs or carry stages it passes.
    pub levels: usize,
    pub ns: f64,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Module {
    pub id: String,
    pub name: String,
    pub at: Option<Location>,
    pub ports: Vec<Port>,
    pub cells: Vec<Cell>,
    pub nets: Vec<Net>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Port {
    pub name: String,
    pub direction: Value,
    pub bits: Value,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Cell {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub at: Option<Location>,
    pub ports: Vec<Port>,
    /// How it reads its inputs, such as whether `A_SIGNED`.
    pub parameters: BTreeMap<String, bool>,
    /// What an asynchronous reset sets a register to, highest bit first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset: Option<String>,
}

/// A signal with a name in the Verilog.
#[derive(Serialize, Debug, PartialEq)]
pub struct Net {
    pub name: String,
    pub bits: Value,
    /// Its bits in Verilog, such as `[7:0]`. Empty when it has one.
    pub range: String,
    pub at: Option<Location>,
    /// What it starts with, highest bit first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub init: Option<String>,
}

/// `file:line.column-line.column` as a place in the project.
fn locate(design: &Bundle, source: &str) -> Option<Location> {
    let (file, place) = source.rsplit_once(':')?;
    let (line, column) = place.split('-').next()?.split_once('.')?;
    let file = file.rsplit(['/', '\\']).next()?;
    if !design.files().iter().any(|(name, _)| *name == file) {
        return None;
    }
    let (path, line) = design.locate(file, line.parse().ok()?)?;
    Some(Location {
        path: path.to_owned(),
        line,
        column: column.parse().ok()?,
    })
}

pub(super) fn source(design: &Bundle, attributes: &Value) -> Option<Location> {
    attributes["src"]
        .as_str()?
        .split('|')
        .find_map(|at| locate(design, at))
}

/// A flattened name as `core.signal`. Names that Yosys made up have none.
pub(super) fn signal(name: &str) -> Option<String> {
    (!name.contains('$')).then(|| name.strip_prefix("core_").unwrap_or(name).to_owned())
}

/// `$paramod\part\WIDTH=s32'...` is `part`. VHDL says what the entity was.
pub(super) fn module_name<'a>(id: &'a str, module: &'a Value) -> &'a str {
    if let Some(entity) = module["attributes"]["entity"].as_str() {
        return entity;
    }
    match id.strip_prefix("$paramod") {
        Some(rest) => rest.split('\\').nth(1).unwrap_or(id),
        None => id,
    }
}

fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

/// The bits that a signal was declared with.
fn range(net: &Value) -> String {
    let width = net["bits"].as_array().map_or(0, Vec::len) as i64;
    let low = net["offset"].as_i64().unwrap_or(0);
    let high = low + width - 1;
    match (width, net["upto"] == 1) {
        (..=1, _) if low == 0 => String::new(),
        (_, false) => format!("[{high}:{low}]"),
        (_, true) => format!("[{low}:{high}]"),
    }
}

pub(super) fn modules(design: &Bundle, netlist: &Value) -> Vec<Module> {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    entries(&netlist["modules"])
        .filter(|(_, module)| module["attributes"]["blackbox"].is_null())
        .map(|(id, module)| Module {
            id: id.clone(),
            name: module_name(id, module).to_owned(),
            at: source(design, &module["attributes"]),
            ports: entries(&module["ports"])
                .filter(|(name, _)| !added(name))
                .map(|(name, port)| Port {
                    name: name.clone(),
                    direction: port["direction"].clone(),
                    bits: port["bits"].clone(),
                })
                .collect(),
            cells: entries(&module["cells"])
                .filter(|(_, cell)| cell["type"] != "$scopeinfo")
                .map(|(name, cell)| Cell {
                    name: name.clone(),
                    kind: cell["type"].as_str().unwrap_or_default().to_owned(),
                    at: source(design, &cell["attributes"]),
                    ports: entries(&cell["connections"])
                        .filter(|(name, _)| !added(name))
                        .map(|(name, bits)| Port {
                            name: name.clone(),
                            direction: cell["port_directions"][name].clone(),
                            bits: bits.clone(),
                        })
                        .collect(),
                    parameters: entries(&cell["parameters"])
                        .filter(|(name, _)| {
                            name.ends_with("_SIGNED") || name.ends_with("_POLARITY")
                        })
                        .map(|(name, value)| {
                            let on = value.as_str().is_some_and(|bits| bits.ends_with('1'));
                            (name.clone(), on)
                        })
                        .collect(),
                    reset: text(&cell["parameters"]["ARST_VALUE"]),
                })
                .collect(),
            nets: entries(&module["netnames"])
                .filter(|(name, net)| net["hide_name"] != 1 && !added(name))
                .map(|(name, net)| Net {
                    name: name.clone(),
                    bits: net["bits"].clone(),
                    range: range(net),
                    at: source(design, &net["attributes"]),
                    init: text(&net["attributes"]["init"]),
                })
                .collect(),
        })
        .collect()
}

fn pins(fabric: &Fabric, design: &Design, netlist: &Value) -> Vec<Pin> {
    let modules = &netlist["modules"];
    let top = &modules["top"];
    let mut pins = Vec::new();
    for (core, settings) in &fabric.cores {
        let module = top["cells"][format!("core_{core}")]["type"]
            .as_str()
            .map(|name| &modules[name]["netnames"]);
        for (port, pin) in settings
            .pins
            .iter()
            .chain(&settings.inputs)
            .chain(&settings.outputs)
            .chain(&settings.inouts)
        {
            let own = format!("{core}_{port}");
            let direction = &top["ports"][&own]["direction"];
            pins.push(Pin {
                port: own,
                pin: pin.clone(),
                direction: direction.as_str().unwrap_or("inout").to_owned(),
                signal: format!("{core}.{port}"),
                at: module.and_then(|nets| {
                    [port.clone(), format!("{port}_out")]
                        .iter()
                        .find_map(|name| source(design, &nets[name]["attributes"]))
                }),
            });
        }
    }
    if let Some(clock) = &fabric.external_clock {
        for (pin, signal, port) in [
            (Some(&clock.pin), "external clock", "pin_clock"),
            (clock.enable.as_ref(), "clock enable", "pin_clock_enable"),
            (clock.second.as_ref(), "second clock", "pin_clock2"),
        ] {
            pins.extend(pin.map(|pin| Pin {
                pin: pin.clone(),
                direction: "input".to_owned(),
                signal: signal.to_owned(),
                at: None,
                port: port.to_owned(),
            }));
        }
    }
    pins
}

/// Slices, registers and memories in the synthesized netlist. Placement adds a
/// few slices to reach pins.
fn space(fabric: &Fabric, mapped: &Value) -> Vec<Space> {
    let count = |kinds: &[&str]| {
        entries(&mapped["modules"]["top"]["cells"])
            .filter(|(_, cell)| kinds.iter().any(|kind| cell["type"] == *kind))
            .count()
    };
    vec![
        Space {
            name: "LUTs",
            used: count(&["LUT", "AG32_FA", "GENERIC_SLICE", "AGRV2K_DUAL_LUT_CONST"]),
            total: SLICES,
        },
        Space {
            name: "Registers",
            used: count(&["DFF"]),
            total: SLICES,
        },
        Space {
            name: "Memory blocks",
            used: count(&["ALTA_BRAM9K"]),
            // The chip has four, and this many are known to work together.
            total: match (&fabric.external_clock, clock_hz(fabric)) {
                (Some(_), _) => 4,
                (None, 10_000_000) => 2,
                _ => 1,
            },
        },
    ]
}

/// The clocks and the slowest path in an engine's build log. It reports them
/// more than once; the last ones are for the routed circuit.
fn timing(design: &Design, mapped: &Value, log: &str) -> (Vec<Clock>, Option<Path>) {
    let mut clocks: Vec<Clock> = Vec::new();
    let mut paths: Vec<Path> = Vec::new();
    let mut path: Option<Path> = None;
    for line in log.lines() {
        // A clock that is too slow comes as a warning.
        let line = ["[timing] Info: ", "[timing] Warning: "]
            .iter()
            .find_map(|start| line.strip_prefix(start));
        let Some(line) = line else { continue };
        if let Some(rest) = line.strip_prefix("Max frequency for clock '")
            && let Some((name, rest)) = rest.split_once("': ")
        {
            let mut numbers = rest
                .split([' ', ')'])
                .filter_map(|word| word.parse::<f64>().ok());
            if let (Some(mhz), Some(target)) = (numbers.next(), numbers.next()) {
                let name = clock_name(name);
                clocks.retain(|clock| clock.name != name);
                clocks.push(Clock { name, mhz, target });
            }
            continue;
        }
        if line.starts_with("Critical path report") {
            // Paths to or from a pin or the processor have no clock at one end.
            path = line
                .split_once("for clock '")
                .and_then(|(_, rest)| rest.split_once("' ("))
                .map(|(name, _)| Path {
                    clock: clock_name(name),
                    ..Path::default()
                });
            continue;
        }
        let Some(current) = &mut path else { continue };
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            [
                kind @ ("clk-to-q" | "logic" | "routing" | "setup"),
                own,
                total,
                what,
                name,
                ..,
            ] => {
                current.ns = total.parse().unwrap_or(current.ns);
                let own = own.parse().unwrap_or(0.0);
                if kind == "clk-to-q" {
                    current.source = name.to_owned();
                }
                let signal = (what == "Net").then(|| signal(name)).flatten();
                current.steps.push(Step {
                    signal,
                    at: None,
                    levels: (kind == "logic").into(),
                    ns: own,
                });
            }
            [logic, "ns", "logic,", routing, "ns", "routing"] => {
                current.logic = logic.parse().unwrap_or(0.0);
                current.routing = routing.parse().unwrap_or(0.0);
                paths.extend(path.take());
            }
            ["Sink", name] => current.sink = name.to_owned(),
            _ => {
                if let Some(step) = current.steps.last_mut()
                    && step.at.is_none()
                {
                    step.at = locate(design, line.trim());
                }
            }
        }
    }
    for path in &mut paths {
        path.count_setup(&clocks);
    }
    let path = paths
        .into_iter()
        .rev()
        .reduce(|a, b| if b.ns > a.ns { b } else { a });
    let path = path.map(|mut path| {
        // A net's place in the log can be a port that it passes through.
        for step in &mut path.steps {
            if let Some(at) = step
                .signal
                .as_ref()
                .and_then(|s| declared(design, mapped, s))
            {
                step.at = Some(at);
            }
        }
        let end = register(design, mapped, &path.sink);
        path.from = register(design, mapped, &path.source).map(|(name, _)| name);
        let mut path = merge(path);
        if let Some((name, at)) = end {
            path.to = Some(name);
            path.to_at = at;
        }
        path
    });
    (clocks, path)
}

/// Why a circuit misses its timing, from the log of a [`super::measurement`].
pub fn too_slow(design: &Design, mapped: &Value, log: &str) -> Option<String> {
    let (clocks, path) = timing(design, mapped, log);
    let clock = clocks
        .iter()
        .filter(|clock| clock.mhz < clock.target)
        .min_by(|a, b| (a.mhz / a.target).total_cmp(&(b.mhz / b.target)))?;
    let path = path?;
    let first = path.steps.first()?;
    let place = match first.at.as_ref().or(path.to_at.as_ref()) {
        Some(at) => format!("{}:{}: ", at.path, at.line),
        None => String::new(),
    };
    let ends = match (&path.from, &path.to) {
        (Some(from), Some(to)) => format!(", from {from} to {to},"),
        (Some(from), None) => format!(", from {from},"),
        (None, Some(to)) => format!(", to {to},"),
        _ => String::new(),
    };
    Some(format!(
        "{place}error: the circuit reaches {:.1} MHz, and has to run at {} MHz. Its slowest \
         path{ends} takes {:.1} ns. Put a register in the middle of it, lower the clock, or \
         give it more clocks with a timing rule",
        clock.mhz, clock.target, path.ns
    ))
}

/// Where the project declares a signal of the path.
fn declared(design: &Design, mapped: &Value, signal: &str) -> Option<Location> {
    let nets = &mapped["modules"]["top"]["netnames"];
    let word = signal.rsplit_once('[').map_or(signal, |(word, _)| word);
    [signal, word]
        .iter()
        .find_map(|name| source(design, &nets[format!("core_{name}")]["attributes"]))
}

/// The signal that a placed cell stores, or whose register it feeds, by the
/// name that the engine uses.
fn register(design: &Design, mapped: &Value, sink: &str) -> Option<(String, Option<Location>)> {
    let top = &mapped["modules"]["top"];
    let name = sink.rsplit_once('.')?.0;
    let name = ["_LC", "_CARRY", "_DFF"]
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(name);
    let cell = &top["cells"][name];
    let stored = |data: &Value| {
        entries(&top["cells"])
            .find(|(_, cell)| cell["type"] == "DFF" && cell["connections"]["D"][0] == *data)
            .map(|(_, cell)| &cell["connections"]["Q"][0])
    };
    let bit = if cell["type"] == "DFF" {
        &cell["connections"]["Q"][0]
    } else {
        entries(&cell["port_directions"])
            .filter(|(_, direction)| *direction == "output")
            .find_map(|(port, _)| stored(&cell["connections"][port][0]))?
    };
    entries(&top["netnames"])
        .filter(|(_, net)| net["hide_name"] != 1)
        .filter_map(|(name, net)| {
            let bits = net["bits"].as_array()?;
            let index = bits.iter().position(|other| other == bit)?;
            let name = signal(name)?;
            let name = if bits.len() > 1 {
                format!("{name}[{index}]")
            } else {
                name
            };
            Some((name, source(design, &net["attributes"])))
        })
        .min_by_key(|(name, _)| name.matches('.').count())
}

/// Join the steps that one line makes. Logic has no place of its own: it
/// belongs to the net that it drives.
fn merge(mut path: Path) -> Path {
    let line = |step: &Step| step.at.as_ref().map(|at| (at.path.clone(), at.line));
    let mut steps: Vec<Step> = Vec::new();
    let mut waiting: Option<Step> = None;
    for mut step in path.steps.drain(..) {
        if let Some(before) = waiting.take() {
            step.ns += before.ns;
            step.levels += before.levels;
        }
        if step.at.is_none() && step.signal.is_none() {
            waiting = Some(step);
            continue;
        }
        match steps.last_mut() {
            Some(last) if line(last) == line(&step) => {
                last.ns += step.ns;
                last.levels += step.levels;
                last.signal = last.signal.take().or(step.signal);
            }
            _ => steps.push(step),
        }
    }
    match (waiting, steps.last_mut()) {
        (Some(end), Some(last)) => {
            last.ns += end.ns;
            last.levels += end.levels;
        }
        (Some(end), None) => steps.push(end),
        _ => (),
    }
    path.steps = steps;
    path
}

/// `mapped` is the engine's synthesized netlist, `netlist` the result of
/// [`schematic`], and `log` the engine's build log or empty before a build.
/// `layout` has its cells and wires on the FPGA, or is null.
pub fn report(
    fabric: &Fabric,
    design: &Design,
    mapped: &Value,
    netlist: &Value,
    log: &str,
    layout: &Value,
) -> Report {
    let netlist = &as_written(netlist.clone());
    let (clocks, path) = timing(design, mapped, log);
    let pins = pins(fabric, design, netlist);
    let modules = modules(design, netlist);
    Report {
        chip: chip::chip(design, mapped, &modules, &pins, layout),
        pins,
        space: space(fabric, mapped),
        clocks,
        path,
        too_slow: too_slow(design, mapped, log),
        rules: rules::rules(fabric, mapped),
        warnings: crossing::warnings(fabric, design, netlist),
        notes: design.warnings.clone(),
        modules,
        packaged: false,
    }
}

impl Report {
    /// Timing rules that don't do what they say.
    pub fn rule_problems(&self) -> impl Iterator<Item = String> {
        let problems = self.rules.iter().filter_map(|rule| rule.problem.as_ref());
        problems.map(|problem| format!("weird.toml: warning: {problem}"))
    }

    /// The report for a terminal, without the netlist.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let place = |at: &Option<Location>| {
            at.as_ref()
                .map_or(String::new(), |at| format!("{}:{}", at.path, at.line))
        };
        let row = |out: &mut String, cells: [&str; 3], last: &str| {
            let [a, b, c] = cells;
            out.push_str(format!("  {a:<14} {b:<8} {c:<24} {last}").trim_end());
            out.push('\n');
        };
        out.push_str("Pins\n");
        for pin in &self.pins {
            row(
                &mut out,
                [&pin.pin, &pin.direction, &pin.signal],
                &place(&pin.at),
            );
        }
        out.push_str("\nSpace\n");
        for space in &self.space {
            let percent = (100 * space.used + space.total / 2) / space.total;
            let percent = percent.max(usize::from(space.used > 0));
            let _ = writeln!(
                out,
                "  {:<14} {} of {} ({percent}%)",
                space.name, space.used, space.total
            );
        }
        out.push_str("\nSpeed\n");
        if self.packaged {
            out.push_str("  The starter's circuit comes ready to use. Change it to measure it.\n");
        } else if self.clocks.is_empty() {
            out.push_str("  Run `weirdo build` to measure it.\n");
        }
        for clock in &self.clocks {
            let _ = writeln!(
                out,
                "  {:<14} up to {:.1} MHz, runs at {} MHz",
                clock.name, clock.mhz, clock.target
            );
        }
        if let Some(path) = &self.path {
            let _ = writeln!(
                out,
                "\nSlowest path: {:.1} ns ({:.1} ns logic, {:.1} ns routing)",
                path.ns, path.logic, path.routing
            );
            for step in &path.steps {
                let ns = format!("{:.1} ns", step.ns);
                let levels = match step.levels {
                    0 => String::new(),
                    1 => "1 LUT".into(),
                    levels => format!("{levels} LUTs"),
                };
                row(
                    &mut out,
                    [&ns, &levels, step.signal.as_deref().unwrap_or("")],
                    &place(&step.at),
                );
            }
            if let Some(to) = &path.to {
                row(&mut out, ["to register", "", to], &place(&path.to_at));
            }
        }
        if !self.rules.is_empty() {
            out.push_str("\nTiming rules\n");
            for rule in &self.rules {
                let clocks = rule.clocks.map_or("not timed".to_owned(), |n| match n {
                    1 => "1 clock".to_owned(),
                    n => format!("{n} clocks"),
                });
                let path = match &rule.from {
                    Some(from) => format!("{from} to {}", rule.to),
                    None => format!("to {}", rule.to),
                };
                let _ = match &rule.problem {
                    Some(problem) => writeln!(out, "  {clocks:<14} {path}: {problem}"),
                    None => writeln!(out, "  {clocks:<14} {path}"),
                };
            }
        }
        if !self.warnings.is_empty() {
            out.push_str("\nCheck these signals\n");
            for warning in &self.warnings {
                let _ = writeln!(out, "  {warning}");
            }
        }
        if !self.notes.is_empty() {
            out.push_str("\nCheck this code\n");
            for note in &self.notes {
                let _ = writeln!(out, "  {note}");
            }
        }
        if let Some(chip) = &self.chip
            && !chip.signals.is_empty()
        {
            out.push_str("\nLeast time to spare\n");
            for signal in chip.signals.iter().take(5) {
                let ns = format!("{:.1} ns", signal.slack);
                row(&mut out, [&ns, "", &signal.signal], &place(&signal.at));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weird_board_config::fabric::design;

    const PART: &str = "module part (input wire clk, output wire out);
  reg [1:0] count = 0;
  always @(posedge clk) count <= count + 1;
  assign out = count[1];
endmodule
";

    #[test]
    fn a_built_circuit_is_described_in_the_projects_terms() {
        let mut fabric: Fabric = toml::from_str(
            "[cores.part]\nsource='fabric/part.v'\nmodule='part'\noutputs={out='IO7'}\n",
        )
        .unwrap();
        fabric
            .read_sources(&|_| Ok(PART.into()), &BTreeMap::new())
            .unwrap();
        let design = design(&fabric).unwrap();
        let start = design
            .verilog
            .lines()
            .position(|line| line.starts_with("module part "))
            .unwrap();
        let at = |line: usize| format!("/my work/top.v:{}.13-{0}.18", start + line);
        let mapped = json!({"modules": {"top": {
            "cells": {
                "sum": {"type": "AG32_FA", "attributes": {},
                    "port_directions": {"SUM": "output"}, "connections": {"SUM": [7]}},
                "$dff": {"type": "DFF", "attributes": {}, "port_directions": {},
                    "connections": {"D": [7], "Q": [3]}},
            },
            "netnames": {
                "core_part.count": {"hide_name": 0, "bits": [2, 3], "attributes": {"src": at(2)}},
            },
        }}});
        let netlist = json!({"modules": {
            "top": {
                "attributes": {},
                "ports": {"part_out": {"direction": "output", "bits": [2]}},
                "cells": {"core_part": {"type": "$paramod\\part\\W=s32'1", "attributes": {}}},
            },
            "$paramod\\part\\W=s32'1": {
                "attributes": {"src": at(1)},
                "netnames": {
                    "out": {"hide_name": 0, "bits": [4], "attributes": {"src": at(1)}},
                    "$1": {"hide_name": 1, "bits": [5], "attributes": {}},
                },
            },
            "DFF": {"attributes": {"blackbox": "1"}},
        }});
        let log = format!(
            "[timing] Info: Max frequency for clock 'core_part.clk': 90.00 MHz (PASS at 20.00 MHz)
[timing] Info: Max frequency for clock 'core_part.clk': 178.19 MHz (PASS at 20.00 MHz)
[timing] Info: Critical path report for clock 'core_part.clk' (posedge -> posedge):
[timing] Info:       type curr  total name
[timing] Info:   clk-to-q  0.31  0.31 Source $dff_DFF.Q
[timing] Info:    routing  0.25  0.56 Net core_part.count[0] (20,12) -> (20,12)
[timing] Info:                          Sink low_CARRY.I[1]
[timing] Info:                          Defined in:
[timing] Info:                               {}
[timing] Info:      logic  0.55  1.11 Source low_CARRY.COUT
[timing] Info:    routing  0.05  1.16 Net $auto$carry[1] (20,12) -> (20,12)
[timing] Info:                          Sink sum_CARRY.CIN
[timing] Info:                          Defined in:
[timing] Info:                               {}
[timing] Info:      setup  0.40  1.56 Source sum_CARRY.CIN
[timing] Info: 1.26 ns logic, 0.30 ns routing
[timing] Info: Critical path report for cross-domain path '<async>' -> 'posedge core_part.clk':
[timing] Info:    routing  9.00  9.00 Net core_part.count[0] (20,12) -> (20,12)
[timing] Info: 0.00 ns logic, 9.00 ns routing
",
            at(1),
            at(3)
        );
        let report = report(&fabric, &design, &mapped, &netlist, &log, &Value::Null);
        assert_eq!(report.clocks.len(), 1);
        assert_eq!(report.modules.len(), 2);
        let part = report.modules.iter().find(|m| m.name == "part").unwrap();
        assert_eq!(part.nets.len(), 1);
        assert_eq!(part.at.as_ref().unwrap().path, "fabric/part.v");
        assert_eq!(
            report.text(),
            "Pins
  IO7            output   part.out                 fabric/part.v:1

Space
  LUTs           1 of 2112 (1%)
  Registers      1 of 2112 (1%)
  Memory blocks  0 of 2 (0%)

Speed
  clk            up to 178.2 MHz, runs at 20 MHz

Slowest path: 1.6 ns (1.3 ns logic, 0.3 ns routing)
  0.6 ns                  part.count[0]            fabric/part.v:2
  1.0 ns         1 LUT                             fabric/part.v:3
  to register             part.count[1]            fabric/part.v:2
"
        );
        assert!(
            super::report(&fabric, &design, &mapped, &netlist, "", &Value::Null)
                .text()
                .contains("Run `weirdo build` to measure it.")
        );
        assert_eq!(report.too_slow, None);
        let (now, slow) = (
            "Info: Max frequency for clock 'core_part.clk': 178.19 MHz (PASS",
            "Warning: Max frequency for clock 'core_part.clk': 15.00 MHz (FAIL",
        );
        let slow = super::too_slow(&design, &mapped, &log.replace(now, slow)).unwrap();
        assert!(
            slow.starts_with(
                "fabric/part.v:2: error: the circuit reaches 15.0 MHz, and has to run at 20 MHz. \
                 Its slowest path, from part.count[1] to part.count[1], takes 1.6 ns."
            ),
            "{slow}"
        );

        let layout = json!({
            "cells": [
                ["$dff", "GENERIC_SLICE", 20, 12, 3],
                ["sum", "GENERIC_SLICE", 20, 12, 4],
                ["$iopadmap$top.part_out", "GENERIC_IOB", 20, 13, 1],
            ],
            "nets": [
                {"name": "core_part.count[1]", "from": [0, "Q"],
                    "to": [[1, 0.25, 48.5], [2, 1.0, null]], "route": [[20, 12, 20, 13]]},
                {"name": "sum_F", "from": [1, "F"], "to": [[0, 0.1, 48.4]], "route": []},
            ],
        });
        let report = super::report(&fabric, &design, &mapped, &netlist, &log, &layout);
        let chip = report.chip.as_ref().unwrap();
        let [register, sum, pin] = &chip.cells[..] else {
            panic!("{:?}", chip.cells)
        };
        assert_eq!(register.signal.as_deref(), Some("part.count[1]"));
        assert_eq!((register.register, register.slack), (true, Some(48.4)));
        assert_eq!(register.at.as_ref().unwrap().line, 2);
        assert_eq!(sum.signal, None);
        assert_eq!(sum.helps.as_deref(), Some("part.count[1]"));
        assert_eq!(pin.signal.as_deref(), Some("IO7 part.out"));
        assert_eq!(chip.wires[0].route, [[20, 12, 20, 13]]);
        // What is left when the next value arrives, not when this one leaves.
        assert_eq!(chip.signals.len(), 1);
        assert_eq!(chip.signals[0].name, "count");
        assert_eq!(chip.signals[0].slack, 48.4);
        assert!(report.text().contains("Least time to spare"));
    }

    #[test]
    fn a_slower_clock_does_not_make_the_slowest_path_negative() {
        let mut path = Path {
            ns: -1943.25,
            logic: -1944.75,
            routing: 1.5,
            steps: [5.69, -1948.94]
                .map(|ns| Step {
                    signal: None,
                    at: None,
                    levels: 0,
                    ns,
                })
                .into(),
            clock: clock_name("core_part.clk"),
            ..Path::default()
        };
        let clock = |mhz| Clock {
            name: "clk".to_owned(),
            mhz,
            target: 0.5,
        };
        path.count_setup(&[clock(148.148)]);
        assert!((path.ns - 6.75).abs() < 0.001, "{path:?}");
        assert!((path.logic - 5.25).abs() < 0.001, "{path:?}");
        // The time of a path within one clock stays.
        path.count_setup(&[clock(100.0)]);
        assert!((path.ns - 6.75).abs() < 0.001, "{path:?}");
    }

    #[test]
    fn system_verilog_is_read_as_such_for_the_schematic() {
        let mut fabric: Fabric =
            toml::from_str("[cores.part]\nsource='fabric/part.sv'\nmodule='part'\n").unwrap();
        fabric
            .read_sources(&|_| Ok(PART.into()), &BTreeMap::new())
            .unwrap();
        let script = schematic(&design(&fabric).unwrap());
        assert!(script.contains("read_verilog top.v; read_verilog -sv top.sv; "));
    }
}
