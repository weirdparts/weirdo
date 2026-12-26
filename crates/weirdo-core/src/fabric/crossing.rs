//! Signals that a register can catch while they change: from another clock, or
//! from a pin. It reads the circuit as written, before any optimization.
use super::report::{Location, module_name, source};
use serde::Serialize;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt,
};
use weird_board_config::fabric::{Design, Fabric};

#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Warning {
    pub at: Location,
    /// The signal that crosses, as the module that reads it calls it.
    pub name: String,
    /// The module and the clock that read it.
    pub module: String,
    pub clock: String,
    pub message: String,
    /// The ready-made block that fixes it.
    pub block: &'static str,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Location { path, line, column } = &self.at;
        write!(f, "{path}:{line}:{column}: warning: {}.", self.message)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bit {
    Net(usize),
    Const,
}

/// A name of a net in one instance.
struct Name {
    /// Its instance, such as `part.half`. Empty in the generated top module.
    inside: String,
    name: String,
    /// The user knows that it crosses.
    known: bool,
}

struct Cell<'a> {
    kind: &'a str,
    inside: usize,
    source: &'a Value,
    ports: BTreeMap<&'a str, Vec<Bit>>,
}

impl Cell<'_> {
    fn port(&self, name: &str) -> &[Bit] {
        self.ports.get(name).map_or(&[], Vec::as_slice)
    }
    fn parameter(&self, name: &str) -> &str {
        self.source["parameters"][name].as_str().unwrap_or_default()
    }
}

/// The whole circuit without its modules.
#[derive(Default)]
struct Flat<'a> {
    /// Nets that are one, across the ports of modules.
    same: Vec<usize>,
    constant: HashSet<usize>,
    names: HashMap<usize, Vec<Name>>,
    cells: Vec<Cell<'a>>,
    /// The instances with their module's name, if it is from the project.
    instances: Vec<(String, Option<String>)>,
}

impl<'a> Flat<'a> {
    fn new(design: &Design, netlist: &'a Value) -> Self {
        let mut flat = Self::default();
        flat.add(design, &netlist["modules"], "top", String::new());
        for net in 0..flat.same.len() {
            let root = flat.root(net);
            if root != net {
                let names = flat.names.remove(&net).unwrap_or_default();
                flat.names.entry(root).or_default().extend(names);
                if flat.constant.contains(&net) {
                    flat.constant.insert(root);
                }
            }
        }
        let roots: Vec<usize> = (0..flat.same.len()).map(|net| flat.root(net)).collect();
        for cell in &mut flat.cells {
            for bit in cell.ports.values_mut().flatten() {
                if let Bit::Net(net) = bit {
                    *bit = if flat.constant.contains(&roots[*net]) {
                        Bit::Const
                    } else {
                        Bit::Net(roots[*net])
                    };
                }
            }
        }
        flat.same = roots;
        flat
    }

    fn root(&self, mut net: usize) -> usize {
        while self.same[net] != net {
            net = self.same[net];
        }
        net
    }

    /// Add a module's nets and cells, and return its ports.
    fn add(
        &mut self,
        design: &Design,
        modules: &'a Value,
        id: &str,
        inside: String,
    ) -> BTreeMap<&'a str, Vec<Bit>> {
        let module = &modules[id];
        let mut nets: HashMap<u64, usize> = HashMap::new();
        let own = source(design, &module["attributes"]).map(|_| module_name(id, module).to_owned());
        let instance = self.instances.len();
        self.instances.push((inside.clone(), own));
        let mut bits = |flat: &mut Self, bits: &Value| -> Vec<Bit> {
            let bits = bits.as_array().into_iter().flatten();
            bits.map(|bit| match bit.as_u64() {
                None => Bit::Const,
                Some(bit) => Bit::Net(*nets.entry(bit).or_insert_with(|| {
                    flat.same.push(flat.same.len());
                    flat.same.len() - 1
                })),
            })
            .collect()
        };
        for (name, net) in module["netnames"].as_object().into_iter().flatten() {
            if net["hide_name"] == 1 {
                continue;
            }
            let all = bits(self, &net["bits"]);
            for bit in &all {
                if let Bit::Net(net_id) = bit {
                    self.names.entry(*net_id).or_default().push(Name {
                        inside: inside.clone(),
                        name: name.clone(),
                        known: !net["attributes"]["async_reg"].is_null()
                            || !net["attributes"]["ASYNC_REG"].is_null(),
                    });
                }
            }
        }
        for (name, cell) in module["cells"].as_object().into_iter().flatten() {
            let kind = cell["type"].as_str().unwrap_or_default();
            let ports: BTreeMap<&str, Vec<Bit>> = cell["connections"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(port, value)| (port.as_str(), bits(self, value)))
                .collect();
            let known = &modules[kind];
            if known.is_null() || !known["attributes"]["blackbox"].is_null() {
                self.cells.push(Cell {
                    kind,
                    inside: instance,
                    source: cell,
                    ports,
                });
                continue;
            }
            let name = name.strip_prefix("core_").unwrap_or(name);
            let path = if inside.is_empty() {
                name.to_owned()
            } else {
                format!("{inside}.{name}")
            };
            let inner = self.add(design, modules, kind, path);
            for (port, outer) in &ports {
                for (a, b) in outer.iter().zip(inner.get(port).into_iter().flatten()) {
                    match (a, b) {
                        (Bit::Net(a), Bit::Net(b)) => {
                            let (a, b) = (self.root(*a), self.root(*b));
                            self.same[b] = a;
                        }
                        (Bit::Net(net), Bit::Const) | (Bit::Const, Bit::Net(net)) => {
                            self.constant.insert(*net);
                        }
                        _ => {}
                    }
                }
            }
        }
        let ports = module["ports"].as_object().into_iter().flatten();
        ports
            .map(|(name, port)| (name.as_str(), bits(self, &port["bits"])))
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum Origin {
    /// A bit of a register: its cell, and the net that it drives.
    Register(usize, usize),
    Pin(usize),
}

/// How a signal gets to a register.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
struct Way {
    /// Through a gate, which can glitch.
    logic: bool,
    /// Only while a signal of the register's own clock lets it.
    held: bool,
}

/// One bit of a register, or a memory's input.
struct Sink {
    cell: usize,
    clock: usize,
    data: usize,
    /// What it stores is on this net.
    out: Option<usize>,
}

struct Circuit<'a> {
    flat: Flat<'a>,
    /// The cell, port and bit that drive each net.
    drivers: HashMap<usize, (usize, &'static str, usize)>,
    loads: HashMap<usize, Vec<(usize, &'a str, usize)>>,
    clocks: HashMap<usize, usize>,
    /// Whether the project says when each pin changes.
    pins: HashMap<usize, bool>,
    sinks: Vec<Sink>,
    settled: RefCell<HashMap<(usize, usize), bool>>,
}

fn is_register(kind: &str) -> bool {
    kind.ends_with("ff") || kind.ends_with("ffe") || kind.ends_with("ffce") || kind == "$dffsr"
}

const OUTPUTS: [&str; 5] = ["Q", "Y", "RD_DATA", "O", "CO"];

impl<'a> Circuit<'a> {
    fn new(fabric: &Fabric, design: &Design, netlist: &'a Value) -> Self {
        let flat = Flat::new(design, netlist);
        let mut drivers = HashMap::new();
        let mut loads: HashMap<usize, Vec<(usize, &str, usize)>> = HashMap::new();
        for (index, cell) in flat.cells.iter().enumerate() {
            for (port, bits) in &cell.ports {
                let output = OUTPUTS.iter().find(|name| *name == port);
                let output = output.filter(|_| cell.kind.starts_with('$') || cell.kind == "LUT");
                for (at, bit) in bits.iter().enumerate() {
                    let Bit::Net(net) = bit else { continue };
                    match output {
                        Some(output) => {
                            drivers.insert(*net, (index, *output, at));
                        }
                        None => loads.entry(*net).or_default().push((index, port, at)),
                    }
                }
            }
        }
        let mut circuit = Self {
            flat,
            drivers,
            loads,
            clocks: HashMap::new(),
            pins: HashMap::new(),
            sinks: Vec::new(),
            settled: RefCell::default(),
        };
        circuit.find_pins(fabric, design, netlist);
        // The generated top puts a LUT behind each input pin.
        for cell in circuit.flat.cells.iter().filter(|cell| cell.kind == "LUT") {
            let mut inputs = cell.port("I").iter().filter(|bit| **bit != Bit::Const);
            if let (Some(Bit::Net(pin)), None) = (inputs.next(), inputs.next())
                && let Some(timed) = circuit.pins.get(pin).copied()
                && let Some(Bit::Net(buffered)) = cell.port("Q").first()
            {
                circuit.pins.insert(*buffered, timed);
            }
        }
        for index in 0..circuit.flat.cells.len() {
            circuit.find_sinks(index);
        }
        circuit
    }

    /// The nets of input pins, and whether the project says when they change.
    fn find_pins(&mut self, fabric: &Fabric, design: &Design, netlist: &Value) {
        let mut timed = BTreeSet::new();
        for (core, settings) in &fabric.cores {
            let inputs = settings.pins.iter().chain(&settings.inputs);
            for (port, pin) in inputs.chain(&settings.inouts) {
                if design.input_delay_ns.contains_key(pin) {
                    timed.insert(format!("{core}_{port}"));
                }
            }
        }
        let ports = netlist["modules"]["top"]["ports"].as_object();
        let inputs: BTreeSet<&String> = ports
            .into_iter()
            .flatten()
            // The circuit's own clock can come from a pin too.
            .filter(|(name, port)| *name != "clk" && port["direction"] != "output")
            .map(|(name, _)| name)
            .collect();
        for (net, names) in &self.flat.names {
            for name in names {
                if name.inside.is_empty() && inputs.contains(&name.name) {
                    self.pins.insert(*net, timed.contains(&name.name));
                }
            }
        }
    }

    /// The net that a clock comes from, through any inverters.
    fn clock(&self, bit: Bit) -> Option<usize> {
        let Bit::Net(mut net) = bit else { return None };
        for _ in 0..8 {
            let Some(&(cell, _, at)) = self.drivers.get(&net) else {
                break;
            };
            let cell = &self.flat.cells[cell];
            if !["$not", "$logic_not", "$pos", "$buf"].contains(&cell.kind) {
                break;
            }
            let Some(Bit::Net(before)) = cell.port("A").get(at) else {
                break;
            };
            net = *before;
        }
        Some(net)
    }

    fn find_sinks(&mut self, index: usize) {
        let cell = &self.flat.cells[index];
        let mut found = Vec::new();
        if is_register(cell.kind) {
            let Some(clock) = cell.port("CLK").first().and_then(|bit| self.clock(*bit)) else {
                return;
            };
            self.clocks.insert(index, clock);
            let own = cell.port("D").iter().zip(cell.port("Q"));
            for (data, out) in own {
                let out = match out {
                    Bit::Net(net) => Some(*net),
                    Bit::Const => None,
                };
                let shared = ["EN", "SRST"].iter().flat_map(|port| cell.port(port));
                for data in [data].into_iter().chain(shared) {
                    if let Bit::Net(data) = data {
                        found.push(Sink {
                            cell: index,
                            clock,
                            data: *data,
                            out,
                        });
                    }
                }
            }
        } else if cell.kind == "$mem_v2" {
            let Some(clock) = cell.port("WR_CLK").first().and_then(|bit| self.clock(*bit)) else {
                return;
            };
            for port in ["WR_ADDR", "WR_DATA", "WR_EN"] {
                let mut bits: Vec<Bit> = cell.port(port).to_vec();
                bits.dedup();
                for bit in bits {
                    if let Bit::Net(data) = bit {
                        found.push(Sink {
                            cell: index,
                            clock,
                            data,
                            out: None,
                        });
                    }
                }
            }
        }
        self.sinks.extend(found);
    }

    /// The registers and pins that a net's value comes from, as a register on
    /// `clock` with its output on `out` sees them.
    fn origins(&self, net: usize, clock: usize, out: Option<usize>) -> Vec<(Origin, Way)> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut next = vec![(net, Way::default())];
        while let Some((net, way)) = next.pop() {
            if !seen.insert((net, way)) {
                continue;
            }
            if self.pins.contains_key(&net) {
                found.push((Origin::Pin(net), way));
                continue;
            }
            let Some(&(index, port, at)) = self.drivers.get(&net) else {
                continue;
            };
            let cell = &self.flat.cells[index];
            if is_register(cell.kind) {
                found.push((Origin::Register(index, net), way));
                continue;
            }
            let mut go = |bit: Option<&Bit>, way: Way| {
                if let Some(Bit::Net(net)) = bit {
                    next.push((*net, way));
                }
            };
            let logic = Way { logic: true, ..way };
            match cell.kind {
                "$mux" | "$pmux" | "$bwmux" => {
                    let width = cell.port("Y").len();
                    let select = cell.port("S");
                    let choices: Vec<&Bit> = [cell.port("A"), cell.port("B")]
                        .iter()
                        .flat_map(|port| port.iter().skip(at).step_by(width.max(1)))
                        .collect();
                    // The other choice of a reset or an enable is no logic.
                    let still = |bit: &&Bit| match **bit {
                        Bit::Const => true,
                        Bit::Net(net) => Some(net) == out,
                    };
                    let resting = choices.iter().filter(|bit| still(bit)).count();
                    let one = resting + 1 >= choices.len();
                    let holds = choices
                        .iter()
                        .any(|bit| matches!(bit, Bit::Net(_)) && still(bit));
                    let clean = select.iter().all(|bit| match bit {
                        Bit::Const => true,
                        Bit::Net(select) => self.settled(*select, clock),
                    });
                    let through = Way {
                        logic: way.logic || !one,
                        held: way.held || (clean && (holds || !one)),
                    };
                    for bit in choices {
                        go(Some(bit), through);
                    }
                    for bit in select {
                        go(Some(bit), logic);
                    }
                }
                "$pos" | "$buf" | "$tribuf" => {
                    go(cell.port("A").get(at), way);
                    for bit in cell.port("EN") {
                        go(Some(bit), logic);
                    }
                }
                "$not" => go(cell.port("A").get(at), way),
                "$and" | "$or" | "$xor" | "$xnor" => {
                    go(cell.port("A").get(at), logic);
                    go(cell.port("B").get(at), logic);
                }
                "$mem_v2" => {
                    // What it holds was written long before.
                    let width = cell.source["parameters"]["WIDTH"].as_str();
                    let width =
                        width.map_or(1, |bits| usize::from_str_radix(bits, 2).unwrap_or(1).max(1));
                    let ports = (cell.port(port).len() / width).max(1);
                    let own = at / width;
                    let size = cell.port("RD_ADDR").len() / ports;
                    let clocked = cell.parameter("RD_CLK_ENABLE");
                    let clocked = clocked.as_bytes();
                    if clocked.len() > own && clocked[clocked.len() - 1 - own] == b'1' {
                        continue;
                    }
                    for bit in cell.port("RD_ADDR").iter().skip(own * size).take(size) {
                        go(Some(bit), logic);
                    }
                }
                kind if kind.starts_with('$') || kind == "LUT" => {
                    for (port, bits) in &cell.ports {
                        if !OUTPUTS.contains(port) {
                            bits.iter().for_each(|bit| go(Some(bit), logic));
                        }
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// Whether a net only comes from registers on a clock.
    fn settled(&self, net: usize, clock: usize) -> bool {
        if let Some(&known) = self.settled.borrow().get(&(net, clock)) {
            return known;
        }
        let mut seen = HashSet::from([net]);
        let mut next = vec![net];
        let mut good = true;
        while let Some(net) = next.pop() {
            if self.pins.contains_key(&net) {
                good = false;
                break;
            }
            let Some((index, ..)) = self.drivers.get(&net) else {
                continue;
            };
            let cell = &self.flat.cells[*index];
            if let Some(from) = self.clocks.get(index) {
                if *from != clock {
                    good = false;
                    break;
                }
                continue;
            }
            for (port, bits) in &cell.ports {
                if OUTPUTS.contains(port) {
                    continue;
                }
                for bit in bits {
                    if let Bit::Net(net) = bit
                        && seen.insert(*net)
                    {
                        next.push(*net);
                    }
                }
            }
        }
        self.settled.borrow_mut().insert((net, clock), good);
        good
    }

    /// Whether only registers on the same clock store what is on this net, so
    /// it has a whole clock to settle.
    fn settles(&self, net: usize, clock: usize, depth: usize) -> bool {
        let loads = self.loads.get(&net).map_or(&[][..], Vec::as_slice);
        !loads.is_empty()
            && loads.iter().all(|(index, port, at)| {
                let cell = &self.flat.cells[*index];
                if is_register(cell.kind) {
                    return *port == "D" && self.clocks.get(index) == Some(&clock);
                }
                // Its reset or enable can be in between.
                let Some(Bit::Net(out)) = cell.port("Y").get(*at) else {
                    return false;
                };
                let other = match *port {
                    "A" => cell.port("B"),
                    "B" => cell.port("A"),
                    _ => return false,
                };
                depth < 4
                    && cell.kind == "$mux"
                    && (other.get(*at) == Some(&Bit::Const) || self.keeps(*out, other.get(*at)))
                    && self.settles(*out, clock, depth + 1)
            })
    }

    /// Whether a multiplexer's other choice is what the register after it holds.
    fn keeps(&self, out: usize, other: Option<&Bit>) -> bool {
        let loads = self.loads.get(&out).into_iter().flatten();
        loads.into_iter().any(|(index, port, at)| {
            *port == "D" && self.flat.cells[*index].port("Q").get(*at) == other
        })
    }

    /// Whether a register counts so that only one bit changes at a time.
    fn gray(&self, index: usize) -> bool {
        let data = self.flat.cells[index].port("D");
        let Some(xor) = data.iter().find_map(|bit| {
            let Bit::Net(net) = bit else { return None };
            let mut net = *net;
            for _ in 0..4 {
                let &(index, _, at) = self.drivers.get(&net)?;
                let cell = &self.flat.cells[index];
                match cell.kind {
                    "$xor" => return Some(cell),
                    "$mux" => {
                        let inputs = [cell.port("A").get(at), cell.port("B").get(at)];
                        net = inputs.iter().find_map(|bit| match bit {
                            Some(Bit::Net(net)) if self.drivers.contains_key(net) => Some(*net),
                            _ => None,
                        })?;
                    }
                    _ => return None,
                }
            }
            None
        }) else {
            return false;
        };
        let shifted = |a: &[Bit], b: &[Bit]| {
            a.len() > 1 && (0..a.len() - 1).all(|i| self.unshift(a[i]) == b.get(i + 1).copied())
        };
        let (a, b) = (xor.port("A"), xor.port("B"));
        shifted(a, b) || shifted(b, a)
    }

    /// The bit before a shift by a constant.
    fn unshift(&self, bit: Bit) -> Option<Bit> {
        let Bit::Net(net) = bit else { return Some(bit) };
        let Some(&(index, _, at)) = self.drivers.get(&net) else {
            return Some(bit);
        };
        let cell = &self.flat.cells[index];
        if cell.kind != "$shr" && cell.kind != "$sshr" {
            return Some(bit);
        }
        let amount = cell.source["connections"]["B"].as_array()?;
        let mut by = 0;
        for (i, bit) in amount.iter().enumerate() {
            match bit.as_str()? {
                "1" => by += 1usize.checked_shl(i as u32)?,
                _ => continue,
            }
        }
        cell.port("A").get(at + by).copied()
    }

    /// What `instance` calls a net, or else the module that is the nearest.
    fn name(&self, net: usize, instance: usize) -> Option<&Name> {
        let (inside, _) = &self.flat.instances[instance];
        let names = self.flat.names.get(&net)?;
        let own = names.iter().filter(|name| name.inside == *inside);
        own.min_by_key(|name| name.name.len()).or_else(|| {
            let known = names.iter().filter(|name| !name.inside.is_empty());
            known.min_by_key(|name| (name.inside.len(), name.name.len()))
        })
    }

    fn known(&self, net: Option<usize>) -> bool {
        let names = net.and_then(|net| self.flat.names.get(&net));
        names.is_some_and(|names| names.iter().any(|name| name.known))
    }

    fn clock_name(&self, net: usize, instance: usize) -> String {
        let name = self.name(net, instance).map(|name| name.name.clone());
        name.unwrap_or_else(|| "another clock".into())
    }
}

/// What one signal does on its way to one clock.
#[derive(Default)]
struct Crossing {
    /// The registers that read each of its bits.
    bits: BTreeMap<usize, BTreeSet<usize>>,
    logic: bool,
    first: Option<(usize, Location)>,
}

/// Where the project's Verilog first reads `name` from this place on.
fn reads(design: &Design, cell: &Value, name: &str) -> Option<Location> {
    let start = source(design, &cell["attributes"])?;
    let place = cell["attributes"]["src"].as_str()?.split('|').next()?;
    let (file, lines) = place.rsplit_once(':')?;
    let file = file.rsplit(['/', '\\']).next()?;
    let (from, to) = lines.split_once('-')?;
    let line = |text: &str| text.split('.').next()?.parse::<usize>().ok();
    let (from, to) = (line(from)?, line(to)?);
    let files = design.files();
    let (_, text) = files.iter().find(|(name, _)| *name == file)?;
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    for (index, code) in text.lines().enumerate().take(to).skip(from - 1) {
        let code = code.split("//").next().unwrap_or_default();
        for (at, _) in code.match_indices(name) {
            let before = code[..at].chars().next_back();
            let after = code[at + name.len()..].chars().next();
            if before.is_some_and(|c| word(c) || c == '.') || after.is_some_and(word) {
                continue;
            }
            let (path, line) = design.locate(file, index + 1)?;
            return Some(Location {
                path: path.to_owned(),
                line,
                column: at + 1,
            });
        }
    }
    Some(start)
}

/// Every signal that can reach a register while it changes, in the project's own modules.
pub fn warnings(fabric: &Fabric, design: &Design, netlist: &Value) -> Vec<Warning> {
    let circuit = Circuit::new(fabric, design, netlist);
    let cells = &circuit.flat.cells;
    // By where the signal comes from, the clock that reads it and the instance.
    let mut crossings: BTreeMap<(Origin, usize, usize), Crossing> = BTreeMap::new();
    for (index, sink) in circuit.sinks.iter().enumerate() {
        let cell = &cells[sink.cell];
        let own = circuit.flat.instances[cell.inside].1.is_some();
        if !own || circuit.known(sink.out) {
            continue;
        }
        for (origin, way) in circuit.origins(sink.data, sink.clock, sink.out) {
            let (key, net, wide) = match origin {
                Origin::Register(from, net) => {
                    if circuit.clocks.get(&from) == Some(&sink.clock) {
                        continue;
                    }
                    // All bits of one register are together.
                    let first = cells[from].port("Q").iter().find_map(|bit| match bit {
                        Bit::Net(net) => Some(*net),
                        Bit::Const => None,
                    });
                    let wide = cells[from].port("Q").len() > 1;
                    (Origin::Register(from, first.unwrap_or(net)), net, wide)
                }
                Origin::Pin(net) => {
                    // Data that comes with its own clock is on time.
                    if circuit.pins[&net]
                        || circuit.pins.contains_key(&sink.clock)
                        || design.pin_clock_hz.is_some()
                    {
                        continue;
                    }
                    (origin, net, true)
                }
            };
            if way.held && wide {
                continue;
            }
            let crossing = crossings.entry((key, sink.clock, cell.inside)).or_default();
            crossing.bits.entry(net).or_default().insert(index);
            crossing.logic |= way.logic;
            if crossing.first.is_none()
                && let Some(name) = circuit.name(net, cell.inside)
                && let Some(at) = reads(design, cell.source, &name.name)
            {
                crossing.first = Some((net, at));
            }
        }
    }
    let mut warnings = Vec::new();
    for ((origin, clock, instance), crossing) in crossings {
        let Some((net, at)) = crossing.first else {
            continue;
        };
        let Some(name) = circuit.name(net, instance) else {
            continue;
        };
        let to = circuit.clock_name(clock, instance);
        let sinks = || crossing.bits.values().flatten();
        // Several inputs of one register bit still are one reader.
        let readers = |bits: &BTreeSet<usize>| {
            let sinks = bits.iter().map(|sink| &circuit.sinks[*sink]);
            let mut all: Vec<_> = sinks.map(|sink| (sink.cell, sink.out)).collect();
            all.sort_unstable();
            all.dedup();
            all.len()
        };
        let most = crossing.bits.values().map(readers).max().unwrap_or(0);
        let (message, block) = match origin {
            Origin::Pin(_) => {
                if most < 2 {
                    continue;
                }
                (
                    format!(
                        "`{}` comes from a pin and can change at any time. {most} register bits \
                         read it and may not agree. Pass it through a `sync` block first",
                        name.name
                    ),
                    "sync",
                )
            }
            Origin::Register(from, _) => {
                let from_clock = circuit.clocks.get(&from).map(|net| {
                    let own = circuit.clock_name(*net, instance);
                    if own == to {
                        circuit.clock_name(*net, cells[from].inside)
                    } else {
                        own
                    }
                });
                let from_clock = from_clock.unwrap_or_else(|| "another clock".into());
                let settled = sinks().all(|sink| {
                    let Sink { out, clock, .. } = circuit.sinks[*sink];
                    out.is_some_and(|out| circuit.settles(out, clock, 0))
                });
                let start = format!("`{}` changes with `{from_clock}`", name.name);
                if most > 1 {
                    (
                        format!(
                            "{start}, but {most} register bits read it with `{to}` and may not \
                             agree. Pass it through a `sync` block first"
                        ),
                        "sync",
                    )
                } else if crossing.logic {
                    (
                        format!(
                            "{start}, and goes through logic to a register on `{to}`, which can \
                             catch a glitch. Pass it through a `sync` block first"
                        ),
                        "sync",
                    )
                } else if crossing.bits.len() > 1 && !circuit.gray(from) {
                    (
                        format!(
                            "{start}, so its bits can reach `{to}` at different clocks. Pass it \
                             through a `handshake` or `async_fifo` block"
                        ),
                        "handshake",
                    )
                } else if !settled {
                    (
                        format!(
                            "{start}, but only one register on `{to}` reads it before it is used. \
                             Pass it through a `sync` block first"
                        ),
                        "sync",
                    )
                } else {
                    continue;
                }
            }
        };
        let module = circuit.flat.instances[instance].1.clone();
        let warning = Warning {
            at,
            name: name.name.clone(),
            module: module.unwrap_or_default(),
            clock: to,
            message,
            block,
        };
        // Every instance of a module has the same.
        if !warnings.iter().any(|other: &Warning| {
            (&other.at, &other.name, &other.module) == (&warning.at, &warning.name, &warning.module)
        }) {
            warnings.push(warning);
        }
    }
    warnings.sort_by(|a, b| (&a.at.path, a.at.line).cmp(&(&b.at.path, b.at.line)));
    warnings
}
