//! The project's timing rules: whether a circuit has their registers, and an
//! assertion for each that says the circuit waits as long as the rule claims.
use super::report::{Location, signal};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::{self, Display, Formatter},
};
use toml_edit::{
    Array, ArrayOfTables, Document, DocumentMut, InlineTable, Item, Table, TableLike, value,
};
use weird_board_config::fabric::{Fabric, TimingRule, timing_rules};

pub const MANIFEST: &str = "weird.toml";
/// The checks' own wires. `late` ones are 1 where the register that they are
/// named after takes a value too soon, and `new` ones where it just changed.
const OWN: &str = "weird_rule_";

/// A rule of the project, as the report shows it.
#[derive(Serialize, Debug, PartialEq)]
pub struct Rule {
    pub from: Option<String>,
    pub to: String,
    /// `None` if the path is not timed.
    pub clocks: Option<u32>,
    /// Why it does nothing.
    pub problem: Option<String>,
}

/// The rules, and which of them name no register of the synthesized circuit.
pub fn rules(fabric: &Fabric, mapped: &Value) -> Vec<Rule> {
    let top = &mapped["modules"]["top"];
    let names = registers(top);
    let driven: BTreeSet<u64> = entries(&top["cells"])
        .flat_map(|(_, cell)| {
            let outputs = entries(&cell["connections"])
                .filter(|(port, _)| cell["port_directions"][*port] == "output");
            outputs.flat_map(|(_, bits)| numbers(bits))
        })
        .collect();
    let problem = |name: &String| {
        // Before it is synthesized, nothing is known about them.
        if mapped.is_null() {
            return None;
        }
        let bits = bits_named(&top["netnames"], &format!("core_{name}"));
        // Yosys leaves the name of a bit that it stores inverted without a driver.
        let inverted = bits.iter().find(|(bit, _)| !driven.contains(bit));
        let inverted = inverted.filter(|_| {
            let mut nets = entries(&top["netnames"]);
            nets.any(|(name, _)| name.contains(":flip_bits$"))
        });
        if let Some((_, bit)) = inverted {
            let bit = bit.strip_prefix("core_").unwrap_or(bit);
            return Some(format!(
                "The rule misses {bit}, which starts or resets to 1. The FPGA stores such a \
                 bit inverted, under another name"
            ));
        }
        if names.values().any(|name_of| under(name_of, name)) {
            return None;
        }
        Some(match bits.keys().find_map(|bit| names.get(bit)) {
            Some(other) => {
                let other = other.split('[').next().unwrap_or(other);
                format!("The circuit stores {name} as {other}. Use that name")
            }
            None => format!("The circuit has no register called {name}"),
        })
    };
    timing_rules(fabric)
        .into_iter()
        .map(|TimingRule { from, to, clocks }| Rule {
            problem: from.as_ref().and_then(problem).or_else(|| problem(&to)),
            from,
            to,
            clocks,
        })
        .collect()
}

/// The name that the engine knows each stored bit by: the one with the fewest
/// levels. See `prefer_netlabel` in `weird-agrv2k`.
fn registers(top: &Value) -> BTreeMap<u64, String> {
    let mut stored = BTreeSet::new();
    for (_, cell) in entries(&top["cells"]) {
        if cell["type"]
            .as_str()
            .is_some_and(|kind| kind.contains("DFF"))
        {
            stored.extend(numbers(&cell["connections"]["Q"]));
        }
    }
    let mut names: BTreeMap<u64, String> = BTreeMap::new();
    for (name, net) in entries(&top["netnames"]) {
        let Some(name) = signal(name).filter(|_| net["hide_name"] != 1) else {
            continue;
        };
        for (bit, name) in bit_names(&name, net) {
            let rank = |name: &str| (name.matches('.').count(), name.to_owned());
            if stored.contains(&bit) && names.get(&bit).is_none_or(|old| rank(&name) < rank(old)) {
                names.insert(bit, name);
            }
        }
    }
    names
}

/// Whether `name` is `prefix` or inside it, as the engine compares them.
fn under(name: &str, prefix: &str) -> bool {
    prefix.is_empty()
        || name
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}

fn bit_names(name: &str, net: &Value) -> Vec<(u64, String)> {
    let bits = net["bits"].as_array().map_or(&[][..], Vec::as_slice);
    let low = net["offset"].as_u64().unwrap_or(0) as usize;
    let bit_name = |i: usize| match bits.len() {
        1 => name.to_owned(),
        size if net["upto"] == 1 => format!("{name}[{}]", low + size - 1 - i),
        _ => format!("{name}[{}]", low + i),
    };
    bits.iter()
        .enumerate()
        .filter_map(|(i, bit)| Some((bit.as_u64()?, bit_name(i))))
        .collect()
}

fn bits_named(nets: &Value, prefix: &str) -> BTreeMap<u64, String> {
    entries(nets)
        .filter(|(_, net)| net["hide_name"] != 1)
        .flat_map(|(name, net)| bit_names(name, net))
        .filter(|(_, name)| under(name, prefix))
        .collect()
}

fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

fn numbers(bits: &Value) -> impl Iterator<Item = u64> {
    let bits = bits.as_array().into_iter().flatten();
    bits.filter_map(Value::as_u64)
}

/// A rule that a proof can check.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Claim {
    pub(super) at: Place,
    /// Names the assertion in Yosys.
    pub(super) src: String,
    /// In the names of the module. Empty for all of its registers.
    from: Option<String>,
    to: String,
    pub(super) rule: Checked,
}

/// The rule that a proof checks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Checked {
    pub from: Option<String>,
    pub to: String,
    pub clocks: u32,
}

impl Display for Checked {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "{} clocks", self.clocks)?;
        if let Some(from) = &self.from {
            write!(f, " from {from}")?;
        }
        write!(f, " to {}", self.to)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Place {
    path: String,
    line: usize,
}

impl From<&Place> for Location {
    fn from(place: &Place) -> Self {
        Location {
            path: place.path.clone(),
            line: place.line,
            column: 1,
        }
    }
}

impl Claim {
    /// Why it fails, from the registers that take a value too soon and those
    /// that changed.
    pub(super) fn too_soon(&self, late: &[String], new: &[String]) -> String {
        let list = |names: &[String]| match names {
            [] => "a register".to_owned(),
            [one] => one.clone(),
            [one, two] => format!("{one} and {two}"),
            [one, two, three] => format!("{one}, {two} and {three}"),
            [one, two, rest @ ..] => format!("{one}, {two} and {} others", rest.len()),
        };
        let (clocks, who) = (self.rule.clocks, list(late));
        match late {
            [_, _, ..] => format!("{who} use {} before {clocks} clocks are over", list(new)),
            _ => format!("{who} uses {} before {clocks} clocks are over", list(new)),
        }
    }
}

/// The rules about one core of the project, and what its module needs.
pub(super) struct Core {
    pub(super) source: String,
    pub(super) module: String,
    pub(super) params: BTreeMap<String, u32>,
    pub(super) claims: Vec<Claim>,
}

/// The rules that say how many clocks a path of a project's own core may take.
/// A path that is not timed has nothing to prove, and the library's cores are
/// tested with theirs.
pub(super) fn claims(fabric: &Fabric, manifest: &str) -> Vec<Core> {
    let split = |name: &str| -> (String, String) {
        let (core, rest) = name.split_once('.').unwrap_or((name, ""));
        (core.to_owned(), rest.to_owned())
    };
    let mut cores: BTreeMap<String, Core> = BTreeMap::new();
    for (n, rule) in timing_rules(fabric).into_iter().enumerate() {
        let (name, to) = split(&rule.to);
        let from = rule.from.as_deref().map(split);
        let Some(clocks) = rule.clocks.filter(|&clocks| clocks > 1) else {
            continue;
        };
        // Nothing in one module shows what another one does.
        if from.as_ref().is_some_and(|(core, _)| *core != name) {
            continue;
        }
        let Some(core) = fabric.cores.get(&name) else {
            continue;
        };
        let (Some(source), Some(module)) = (&core.source, &core.module) else {
            continue;
        };
        let line = line(manifest, rule.from.as_deref(), &rule.to);
        let claim = Claim {
            at: Place {
                path: MANIFEST.to_owned(),
                line,
            },
            src: format!("{MANIFEST}:{line}.{0}-{line}.{0}", n + 1),
            from: from.map(|(_, from)| from),
            to,
            rule: Checked {
                from: rule.from,
                to: rule.to,
                clocks,
            },
        };
        let known = cores.entry(name).or_insert_with(|| Core {
            source: source.to_string_lossy().into_owned(),
            module: module.clone(),
            params: core.params.clone(),
            claims: Vec::new(),
        });
        known.claims.push(claim);
    }
    cores.into_values().collect()
}

/// A rule as `weird.toml` has it.
#[derive(Serialize, Debug, PartialEq)]
pub struct Listed {
    pub from: Option<String>,
    pub to: String,
    pub clocks: Option<u32>,
    pub line: usize,
}

pub fn listed(fabric: &Fabric, manifest: &str) -> Vec<Listed> {
    timing_rules(fabric)
        .into_iter()
        .map(|TimingRule { from, to, clocks }| Listed {
            line: line(manifest, from.as_deref(), &to),
            from,
            to,
            clocks,
        })
        .collect()
}

/// The line of a rule in `weird.toml`, or its first if there is none.
fn line(manifest: &str, from: Option<&str>, to: &str) -> usize {
    let find = || {
        let doc = Document::parse(manifest).ok()?;
        let environments = doc.get("env")?.as_table_like()?;
        let mut timings = environments
            .iter()
            .filter_map(|(_, env)| env.get("fabric")?.get("timing"));
        let span = timings.find_map(|timing| match from {
            Some(from) => {
                let paths = timing.get("paths")?;
                let is = |rule: &dyn TableLike| ends(rule) == (Some(from), Some(to));
                match paths.as_array_of_tables() {
                    Some(paths) => paths.iter().find(|rule| is(*rule))?.span(),
                    None => {
                        let paths = paths.as_array()?;
                        paths
                            .iter()
                            .find(|rule| rule.as_inline_table().is_some_and(|rule| is(rule)))?
                            .span()
                    }
                }
            }
            None => {
                let clocks = timing.get("multicycle").and_then(Item::as_table_like);
                let key = clocks.and_then(|clocks| clocks.get_key_value(to));
                let key = key.and_then(|(key, _)| key.span());
                key.or_else(|| {
                    let names = timing.get("false_paths")?.as_array()?;
                    names.iter().find(|name| name.as_str() == Some(to))?.span()
                })
            }
        })?;
        Some(manifest[..span.start].matches('\n').count() + 1)
    };
    find().unwrap_or(1)
}

fn ends(rule: &dyn TableLike) -> (Option<&str>, Option<&str>) {
    let end = |key: &str| rule.get(key).and_then(Item::as_str);
    (end("from"), end("to"))
}

/// A change of one rule in `weird.toml`.
#[derive(Deserialize, Debug)]
pub struct Edit {
    pub environment: String,
    pub from: Option<String>,
    pub to: String,
    /// `None` to not time the path.
    pub clocks: Option<u32>,
    #[serde(default)]
    pub remove: bool,
}

/// `weird.toml` with a rule added, changed or removed.
pub fn edit(manifest: &str, edit: &Edit) -> Result<String> {
    let mut doc: DocumentMut = manifest.parse()?;
    let fabric = doc
        .get_mut("env")
        .and_then(|env| env.get_mut(&edit.environment))
        .and_then(|env| env.get_mut("fabric"))
        .and_then(Item::as_table_like_mut)
        .context("this project has no circuit")?;
    let implicit = || {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    };
    let timing = fabric
        .entry("timing")
        .or_insert_with(implicit)
        .as_table_like_mut()
        .context("timing is not a table")?;
    match &edit.from {
        Some(from) => {
            let set = |rule: &mut dyn TableLike| {
                rule.remove("multicycle");
                rule.remove("false_path");
                match edit.clocks {
                    Some(clocks) => rule.insert("multicycle", value(i64::from(clocks))),
                    None => rule.insert("false_path", value(true)),
                };
            };
            let is = |rule: &dyn TableLike| ends(rule) == (Some(from), Some(&edit.to));
            let mut fresh = Table::new();
            fresh.insert("from", value(from));
            fresh.insert("to", value(&edit.to));
            set(&mut fresh);
            let paths = timing
                .entry("paths")
                .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
            if let Some(paths) = paths.as_array_of_tables_mut() {
                let found = paths.iter().position(|rule| is(rule));
                match found {
                    Some(at) if edit.remove => drop(paths.remove(at)),
                    Some(at) => set(paths.get_mut(at).context("no such rule")?),
                    None if edit.remove => (),
                    None => paths.push(fresh),
                }
            } else {
                let paths = paths.as_array_mut().context("paths is not a list")?;
                let found = paths
                    .iter()
                    .position(|rule| rule.as_inline_table().is_some_and(|rule| is(rule)));
                match found {
                    Some(at) if edit.remove => drop(paths.remove(at)),
                    Some(at) => {
                        let rule = paths
                            .get_mut(at)
                            .and_then(toml_edit::Value::as_inline_table_mut);
                        set(rule.context("no such rule")?);
                    }
                    None if edit.remove => (),
                    None => paths.push(fresh.into_inline_table()),
                }
            }
        }
        None => {
            if let Some(names) = timing.get_mut("false_paths").and_then(Item::as_array_mut) {
                names.retain(|name| name.as_str() != Some(&edit.to));
            }
            let clocks = edit.clocks.filter(|_| !edit.remove);
            if let Some(clocks) = clocks {
                let list = timing
                    .entry("multicycle")
                    .or_insert_with(|| value(InlineTable::new()));
                let list = list.as_table_like_mut().context("not a table")?;
                list.insert(&edit.to, value(i64::from(clocks)));
            } else if let Some(list) = timing
                .get_mut("multicycle")
                .and_then(Item::as_table_like_mut)
            {
                list.remove(&edit.to);
            }
            if edit.clocks.is_none() && !edit.remove {
                let names = timing
                    .entry("false_paths")
                    .or_insert_with(|| value(Array::new()));
                names.as_array_mut().context("not a list")?.push(&edit.to);
            }
        }
    }
    for key in ["paths", "multicycle", "false_paths"] {
        let empty = timing.get(key).is_some_and(|item| {
            item.as_array().is_some_and(Array::is_empty)
                || item
                    .as_array_of_tables()
                    .is_some_and(ArrayOfTables::is_empty)
                || item.as_table_like().is_some_and(TableLike::is_empty)
        });
        if empty {
            timing.remove(key);
        }
    }
    if timing.is_empty() {
        fabric.remove("timing");
    }
    Ok(doc.to_string())
}

/// Adds cells and wires to a module that Yosys wrote as JSON.
struct Netlist<'a> {
    module: &'a mut Value,
    next: u64,
    cells: usize,
}

type Bits = Vec<Value>;

impl<'a> Netlist<'a> {
    fn new(module: &'a mut Value) -> Self {
        let nets = entries(&module["netnames"]).flat_map(|(_, net)| numbers(&net["bits"]));
        let ports = entries(&module["cells"])
            .flat_map(|(_, cell)| entries(&cell["connections"]))
            .flat_map(|(_, bits)| numbers(bits));
        let next = nets.chain(ports).max().unwrap_or(1) + 1;
        Netlist {
            module,
            next,
            cells: 0,
        }
    }

    fn wires(&mut self, width: usize) -> Bits {
        let first = self.next;
        self.next += width as u64;
        (first..self.next).map(Value::from).collect()
    }

    fn name(&mut self, name: &str, bits: &Bits, attributes: Value) {
        self.module["netnames"][name] =
            json!({"hide_name": 0, "bits": bits, "attributes": attributes});
    }

    fn cell(
        &mut self,
        kind: &str,
        parameters: Value,
        inputs: &[(&str, &Bits)],
        output: &str,
        out: &Bits,
        attributes: Value,
    ) {
        let mut directions = json!({});
        let mut connections = json!({});
        for (port, bits) in inputs {
            directions[port] = json!("input");
            connections[port] = json!(bits);
        }
        if !output.is_empty() {
            directions[output] = json!("output");
            connections[output] = json!(out);
        }
        self.cells += 1;
        self.module["cells"][format!("{OWN}{}", self.cells)] = json!({
            "hide_name": 0,
            "type": kind,
            "parameters": parameters,
            "attributes": attributes,
            "port_directions": directions,
            "connections": connections,
        });
    }

    /// Two values into one, bit by bit or as a whole.
    fn join(&mut self, kind: &str, a: &Bits, b: &Bits, width: usize) -> Bits {
        let out = self.wires(width);
        let parameters = json!({"A_SIGNED": 0, "B_SIGNED": 0, "A_WIDTH": a.len(),
            "B_WIDTH": b.len(), "Y_WIDTH": width});
        let inputs = [("A", a), ("B", b)];
        self.cell(kind, parameters, &inputs, "Y", &out, json!({}));
        out
    }

    /// Whether any bit is 1.
    fn any(&mut self, a: &Bits) -> Bits {
        let out = self.wires(1);
        let parameters = json!({"A_SIGNED": 0, "A_WIDTH": a.len(), "Y_WIDTH": 1});
        self.cell("$reduce_or", parameters, &[("A", a)], "Y", &out, json!({}));
        out
    }

    fn not(&mut self, a: &Bits) -> Bits {
        let out = self.wires(a.len());
        let parameters = json!({"A_SIGNED": 0, "A_WIDTH": a.len(), "Y_WIDTH": a.len()});
        self.cell("$not", parameters, &[("A", a)], "Y", &out, json!({}));
        out
    }

    /// The marks behind an AND or an OR, which a steady input can hold back.
    fn gate(&mut self, or: bool, [a, b]: [&Bits; 2], [a_marks, b_marks]: [&Bits; 2]) -> Bits {
        let width = a.len();
        let (a, b) = if or {
            (self.not(a), self.not(b))
        } else {
            (a.clone(), b.clone())
        };
        let open = self.join("$or", &b, b_marks, width);
        let first = self.join("$and", a_marks, &open, width);
        let second = self.join("$and", b_marks, &a, width);
        self.join("$or", &first, &second, width)
    }

    /// What `data` was one clock ago, and 0 before the first.
    fn past(&mut self, clock: &Bits, rising: &Value, data: &Bits) -> Bits {
        let out = self.wires(data.len());
        let name = format!("{OWN}past_{}", self.cells);
        self.name(&name, &out, json!({"init": "0".repeat(data.len())}));
        let parameters = json!({"CLK_POLARITY": rising, "WIDTH": data.len()});
        let inputs = [("CLK", clock), ("D", data)];
        self.cell("$dff", parameters, &inputs, "Q", &out, json!({}));
        out
    }
}

fn stores(cell: &Value) -> bool {
    matches!(cell["type"].as_str(), Some("$dff" | "$dffe"))
}

fn bits(cell: &Value, port: &str) -> Bits {
    let bits = cell["connections"][port].as_array();
    bits.cloned().unwrap_or_default()
}

/// Add an assertion for each claim to the module, or say why there is none.
///
/// A path may take `n` clocks if the register at its end takes nothing from it
/// for `n - 1` clocks after its start changed. This marks the bits that changed
/// so recently, and follows the marks through the logic: a multiplexer only
/// passes on those of its chosen input. No mark may get to a register that
/// takes a value.
pub(super) fn check(design: &mut Value, module: &str, claims: &[Claim]) -> Result<Vec<String>> {
    let module = design["modules"]
        .get_mut(module)
        .context("Yosys left out the module")?;
    let written = module.clone();
    let mut netlist = Netlist::new(module);
    let mut problems = Vec::new();
    for (n, claim) in claims.iter().enumerate() {
        problems.push(
            assert(&mut netlist, &written, claim, n)
                .err()
                .unwrap_or_default(),
        );
    }
    Ok(problems)
}

fn assert(
    netlist: &mut Netlist,
    written: &Value,
    claim: &Claim,
    n: usize,
) -> std::result::Result<(), String> {
    let registers: Vec<&Value> = entries(&written["cells"])
        .map(|(_, cell)| cell)
        .filter(|cell| stores(cell))
        .collect();
    let stored: BTreeSet<u64> = registers
        .iter()
        .flat_map(|cell| numbers(&cell["connections"]["Q"]))
        .collect();
    let find = |name: &str| -> std::result::Result<BTreeSet<u64>, String> {
        let bits = match name {
            "" => stored.clone(),
            name => {
                let bits = bits_named(&written["netnames"], name);
                bits.into_keys()
                    .filter(|bit| stored.contains(bit))
                    .collect()
            }
        };
        if bits.is_empty() {
            return Err(format!("there is no register called {name}"));
        }
        Ok(bits)
    };
    let to = find(&claim.to)?;
    let from = find(claim.from.as_deref().unwrap_or_default())?;
    let ends: Vec<&&Value> = registers
        .iter()
        .filter(|cell| numbers(&cell["connections"]["Q"]).any(|bit| to.contains(&bit)))
        .collect();
    let clock = &bits(ends[0], "CLK");
    let rising = &ends[0]["parameters"]["CLK_POLARITY"];

    // Which bits of the start changed in the last clocks.
    let from: Bits = from.into_iter().map(Value::from).collect();
    let width = from.len();
    let started = netlist.past(clock, rising, &vec![json!("1")]);
    let past = netlist.past(clock, rising, &from);
    let differs = netlist.join("$xor", &from, &past, width);
    let started: Bits = vec![started[0].clone(); width];
    let changed = netlist.join("$and", &differs, &started, width);
    let mut recent = changed.clone();
    let mut before = changed;
    for _ in 2..claim.rule.clocks {
        before = netlist.past(clock, rising, &before);
        recent = netlist.join("$or", &recent, &before, width);
    }
    let numbers_of = |bits: &Bits| bits.iter().filter_map(Value::as_u64).collect::<Vec<_>>();
    let mut marks = Marks {
        cells: entries(&written["cells"])
            .filter(|(_, cell)| {
                let kind = cell["type"].as_str().unwrap_or_default();
                !stores(cell) && !["$assert", "$assume", "$cover"].contains(&kind)
            })
            .map(|(_, cell)| cell)
            .collect(),
        drivers: BTreeMap::new(),
        of: numbers_of(&from).into_iter().zip(recent.clone()).collect(),
        done: BTreeSet::new(),
        read: BTreeSet::new(),
    };
    for (at, cell) in marks.cells.iter().enumerate() {
        for (port, bits) in entries(&cell["connections"]) {
            if cell["port_directions"][port] == "output" {
                marks.drivers.extend(numbers(bits).map(|bit| (bit, at)));
            }
        }
    }

    // A net's shortest name.
    let mut names: BTreeMap<u64, &String> = BTreeMap::new();
    let rank = |name: &str| {
        // `led` can be only where `on` goes.
        let port = !written["ports"][name].is_null();
        (port, name.matches('.').count(), name.to_owned())
    };
    for (name, net) in entries(&written["netnames"]).filter(|(_, net)| net["hide_name"] != 1) {
        for bit in numbers(&net["bits"]) {
            if names.get(&bit).is_none_or(|old| rank(name) < rank(old)) {
                names.insert(bit, name);
            }
        }
    }
    let mut late: Bits = Vec::new();
    for cell in ends {
        let (data, stored) = (bits(cell, "D"), bits(cell, "Q"));
        let own: Vec<usize> = (0..stored.len())
            .filter(|&i| stored[i].as_u64().is_some_and(|bit| to.contains(&bit)))
            .collect();
        let data: Bits = own.iter().map(|&i| data[i].clone()).collect();
        let data = marks.bits(netlist, &data);
        let mut wrong = netlist.any(&data);
        let enable = bits(cell, "EN");
        if !enable.is_empty() {
            let low = cell["parameters"]["EN_POLARITY"]
                .as_str()
                .is_some_and(|polarity| !polarity.ends_with('1'));
            let on = if low {
                netlist.not(&enable)
            } else {
                enable.clone()
            };
            let taken = netlist.join("$and", &wrong, &on, 1);
            let enable = marks.bits(netlist, &enable);
            wrong = netlist.join("$or", &taken, &enable, 1);
        }
        let first = stored[own[0]].as_u64().unwrap_or_default();
        if let Some(name) = names.get(&first) {
            netlist.name(&format!("{OWN}late_{n}.{name}"), &wrong, json!({}));
        }
        late.extend(wrong);
    }
    let mut new: BTreeMap<&String, Bits> = BTreeMap::new();
    for (bit, recent) in numbers_of(&from).into_iter().zip(recent) {
        if marks.read.contains(&bit)
            && let Some(name) = names.get(&bit)
        {
            new.entry(name).or_default().push(recent);
        }
    }
    for (name, recent) in new {
        let any = netlist.any(&recent);
        // Nothing uses it, but a trace should have it.
        let keep = json!({"keep": 1});
        netlist.name(&format!("{OWN}new_{n}.{name}"), &any, keep);
    }
    let none = netlist.wires(1);
    let parameters = json!({"A_SIGNED": 0, "A_WIDTH": late.len(), "Y_WIDTH": 1});
    let inputs = [("A", &late)];
    netlist.cell("$logic_not", parameters, &inputs, "Y", &none, json!({}));
    let inputs = [("A", &none), ("EN", &vec![json!("1")])];
    let attributes = json!({"src": claim.src});
    netlist.cell("$assert", json!({}), &inputs, "", &Vec::new(), attributes);
    Ok(())
}

/// Which bits of the logic can still change, from where a path starts.
struct Marks<'a> {
    cells: Vec<&'a Value>,
    drivers: BTreeMap<u64, usize>,
    /// The bit that marks each one. Others never change late.
    of: BTreeMap<u64, Value>,
    done: BTreeSet<usize>,
    /// The bits that the logic reads.
    read: BTreeSet<u64>,
}

fn quiet(marks: &Bits) -> bool {
    marks.iter().all(|mark| mark == "0")
}

impl Marks<'_> {
    fn bits(&mut self, netlist: &mut Netlist, bits: &Bits) -> Bits {
        // Inputs before what they drive, without a recursion that a long
        // carry chain could make too deep.
        let mut open: Vec<(usize, bool)> = self.driving(bits);
        while let Some((at, inputs_done)) = open.pop() {
            if inputs_done {
                self.pass(netlist, at);
            } else if self.done.insert(at) {
                open.push((at, true));
                let cell = self.cells[at];
                let inputs: Bits = entries(&cell["connections"])
                    .filter(|(port, _)| cell["port_directions"][*port] != "output")
                    .flat_map(|(_, bits)| bits.as_array().cloned().unwrap_or_default())
                    .collect();
                open.extend(self.driving(&inputs));
            }
        }
        bits.iter().map(|bit| self.mark(bit)).collect()
    }

    fn driving(&mut self, bits: &Bits) -> Vec<(usize, bool)> {
        self.read.extend(bits.iter().filter_map(Value::as_u64));
        bits.iter()
            .filter_map(Value::as_u64)
            .filter(|bit| !self.of.contains_key(bit))
            .filter_map(|bit| Some((*self.drivers.get(&bit)?, false)))
            .collect()
    }

    fn mark(&self, bit: &Value) -> Value {
        let mark = bit.as_u64().and_then(|n| self.of.get(&n));
        mark.cloned().unwrap_or_else(|| json!("0"))
    }

    /// Mark the outputs of a cell whose inputs are marked.
    fn pass(&mut self, netlist: &mut Netlist, at: usize) {
        let cell = self.cells[at];
        let width = bits(cell, "Y").len();
        // An input and its marks, as wide as the output.
        let wide = |port: &str| -> (Bits, Bits) {
            let mut value = bits(cell, port);
            let mut marks: Bits = value.iter().map(|bit| self.mark(bit)).collect();
            let signed = cell["parameters"][format!("{port}_SIGNED")]
                .as_str()
                .is_some_and(|signed| signed.ends_with('1'));
            let fill = |list: &Bits| match list.last() {
                Some(last) if signed => last.clone(),
                _ => json!("0"),
            };
            let (more, more_marks) = (fill(&value), fill(&marks));
            value.resize(width, more);
            marks.resize(width, more_marks);
            (value, marks)
        };
        let kind = cell["type"].as_str().unwrap_or_default();
        let outputs = match kind {
            "$not" | "$pos" | "$buf" => wide("A").1,
            "$xor" | "$xnor" => {
                let ((_, a), (_, b)) = (wide("A"), wide("B"));
                netlist.join("$or", &a, &b, width)
            }
            "$and" | "$or" => {
                let ((a, a_marks), (b, b_marks)) = (wide("A"), wide("B"));
                if quiet(&a_marks) && quiet(&b_marks) {
                    return;
                }
                netlist.gate(kind == "$or", [&a, &b], [&a_marks, &b_marks])
            }
            "$logic_and" | "$logic_or" => {
                let mut one = |port: &str| {
                    let value = bits(cell, port);
                    let marks: Bits = value.iter().map(|bit| self.mark(bit)).collect();
                    let quiet = quiet(&marks);
                    (netlist.any(&value), netlist.any(&marks), quiet)
                };
                let ((a, a_marks, a_quiet), (b, b_marks, b_quiet)) = (one("A"), one("B"));
                if a_quiet && b_quiet {
                    return;
                }
                let mut out = netlist.gate(kind == "$logic_or", [&a, &b], [&a_marks, &b_marks]);
                out.resize(width, json!("0"));
                out
            }
            "$mux" => {
                let ((a, a_marks), (b, b_marks)) = (wide("A"), wide("B"));
                let select = bits(cell, "S");
                let mark = self.mark(&select[0]);
                if quiet(&a_marks) && quiet(&b_marks) && mark == "0" {
                    return;
                }
                let chosen = netlist.wires(width);
                let inputs = [("A", &a_marks), ("B", &b_marks), ("S", &select)];
                netlist.cell(
                    "$mux",
                    json!({"WIDTH": width}),
                    &inputs,
                    "Y",
                    &chosen,
                    json!({}),
                );
                if mark == "0" {
                    chosen
                } else {
                    // Both inputs have to agree while the choice changes.
                    let differ = netlist.join("$xor", &a, &b, width);
                    let either = netlist.join("$or", &a_marks, &b_marks, width);
                    let differ = netlist.join("$or", &differ, &either, width);
                    let changing = netlist.join("$and", &differ, &vec![mark; width], width);
                    netlist.join("$or", &chosen, &changing, width)
                }
            }
            // Any input can change all of a sum.
            _ => {
                let inputs: Bits = entries(&cell["connections"])
                    .filter(|(port, _)| cell["port_directions"][*port] != "output")
                    .flat_map(|(_, bits)| bits.as_array().into_iter().flatten())
                    .map(|bit| self.mark(bit))
                    .filter(|mark| mark != "0")
                    .collect();
                if inputs.is_empty() {
                    return;
                }
                let any = netlist.any(&inputs);
                for (port, bits) in entries(&cell["connections"]) {
                    if cell["port_directions"][port] == "output" {
                        self.of
                            .extend(numbers(bits).map(|bit| (bit, any[0].clone())));
                    }
                }
                return;
            }
        };
        self.of
            .extend(numbers(&cell["connections"]["Y"]).zip(outputs));
    }
}

/// Whether a trace should leave out a signal, because it is a check's own.
pub(super) fn own(name: &str) -> bool {
    name.starts_with(OWN)
}

/// The registers that take a value too soon at the end of a trace of one rule,
/// or with `new`, those that changed.
pub(super) fn at_end(vcd: &str, kind: &str, rule: usize) -> Vec<String> {
    let start = format!("\\{OWN}{kind}_{rule}.");
    let mut names = BTreeMap::new();
    let mut on = BTreeSet::new();
    for line in vcd.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let ["$var", _, _, id, name, "$end"] = words[..] {
            if let Some(register) = name.strip_prefix(&start) {
                names.insert(id.to_owned(), register.to_owned());
            }
            continue;
        }
        let (value, id) = match words[..] {
            [value, id] => (value.trim_start_matches('b'), id),
            [both] if both.is_char_boundary(1) => both.split_at(1),
            _ => continue,
        };
        if names.contains_key(id) {
            match value {
                "1" => on.insert(id.to_owned()),
                _ => on.remove(id),
            };
        }
    }
    on.iter().map(|id| names[id].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: &str = "# My project
[env.a.fabric]
clock_mhz = 100

[env.a.fabric.cores.math]
source = \"fabric/math.v\"
module = \"math\"
";

    fn fabric(manifest: &str) -> Fabric {
        let manifest: toml::Value = toml::from_str(manifest).unwrap();
        manifest["env"]["a"]["fabric"].clone().try_into().unwrap()
    }

    fn change(manifest: &str, from: Option<&str>, to: &str, clocks: Option<u32>) -> String {
        let change = Edit {
            environment: "a".into(),
            from: from.map(str::to_owned),
            to: to.into(),
            clocks,
            remove: false,
        };
        edit(manifest, &change).unwrap()
    }

    fn remove(manifest: &str, from: Option<&str>, to: &str) -> String {
        let change = Edit {
            environment: "a".into(),
            from: from.map(str::to_owned),
            to: to.into(),
            clocks: None,
            remove: true,
        };
        edit(manifest, &change).unwrap()
    }

    fn list(manifest: &str) -> Vec<(Option<String>, String, Option<u32>, usize)> {
        listed(&fabric(manifest), manifest)
            .into_iter()
            .map(|rule| (rule.from, rule.to, rule.clocks, rule.line))
            .collect()
    }

    #[test]
    fn a_rule_goes_into_the_manifest_and_out_again() {
        let (from, to) = (Some("math.a"), "math.b");
        let rule = |clocks, line| [(from.map(str::to_owned), to.to_owned(), clocks, line)];
        let added = change(PROJECT, from, to, Some(2));
        assert!(added.starts_with(PROJECT), "{added}");
        assert_eq!(list(&added), rule(Some(2), 9), "{added}");
        let untimed = change(&added, from, to, None);
        assert_eq!(list(&untimed), rule(None, 9), "{untimed}");
        assert_eq!(remove(&untimed, from, to), PROJECT);

        // For everything that ends there.
        let to_all = change(PROJECT, None, to, Some(4));
        assert_eq!(list(&to_all)[0].2, Some(4), "{to_all}");
        let untimed = change(&to_all, None, to, None);
        assert_eq!(list(&untimed).len(), 1, "{untimed}");
        assert_eq!(list(&untimed)[0].2, None);
        assert_eq!(list(&change(&untimed, None, to, Some(3)))[0].2, Some(3));
        assert_eq!(remove(&untimed, None, to), PROJECT);
        assert_eq!(remove(PROJECT, None, to), PROJECT);
    }

    #[test]
    fn a_rule_keeps_to_the_way_the_manifest_is_written() {
        let inline = format!(
            "{PROJECT}
[env.a.fabric.timing]
input_delay_ns = {{ IO7 = 1.0 }}
paths = [
  {{ from = \"math.a\", to = \"math.b\", multicycle = 2 }}, # slow
]
"
        );
        assert_eq!(list(&inline)[0].3, 12);
        let two = change(&inline, Some("math.a"), "math.c", Some(5));
        assert_eq!(list(&two).len(), 2, "{two}");
        assert!(two.contains("paths = [") && two.contains("input_delay_ns"));
        let changed = change(&inline, Some("math.a"), "math.b", Some(3));
        assert_eq!(list(&changed)[0].2, Some(3), "{changed}");
        let none = remove(&inline, Some("math.a"), "math.b");
        assert!(list(&none).is_empty() && none.contains("input_delay_ns"));
        let other = Edit {
            environment: "b".into(),
            from: None,
            to: "math".into(),
            clocks: None,
            remove: false,
        };
        assert!(edit(PROJECT, &other).is_err());
    }

    #[test]
    fn a_rule_that_does_nothing_says_why() {
        let store = |bit: u64| {
            json!({"type": "DFF", "port_directions": {"Q": "output"},
                "connections": {"D": [9], "Q": [bit]}})
        };
        let net = |bits: &[u64]| json!({"hide_name": 0, "bits": bits, "attributes": {}});
        let mapped = json!({"modules": {"top": {
            "cells": {"0": store(2), "1": store(3), "2": store(4)},
            "netnames": {
                "core_math.a": net(&[2, 3]),
                "core_math.inner.copy": net(&[2, 3]),
                "core_math.b": net(&[4, 5]),
                "core_math.wire": net(&[9]),
                "$auto$ff.cc:266:flip_bits$1": {"hide_name": 1, "bits": [6]},
            },
        }}});
        let problem = |to: &str, mapped: &Value| {
            let manifest = change(PROJECT, None, to, Some(2));
            rules(&fabric(&manifest), mapped)[0].problem.clone()
        };
        assert_eq!(problem("math.a", &mapped), None);
        assert_eq!(problem("math.a[1]", &mapped), None);
        assert_eq!(problem("math", &json!(null)), None);
        let text = |to| problem(to, &mapped).unwrap();
        assert_eq!(text("math.c"), "The circuit has no register called math.c");
        assert_eq!(
            text("math.inner.copy"),
            "The circuit stores math.inner.copy as math.a. Use that name"
        );
        assert!(text("math.b").starts_with("The rule misses math.b[1], which starts"));
    }
}
