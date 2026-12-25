//! Where the circuit sits on the FPGA, and how much time each signal has to spare.
use super::report::{Location, Module, Pin, signal, source};
use serde::Serialize;
use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
};
use weird_board_config::fabric::Bundle;

#[derive(Serialize, Debug, Default)]
pub struct Chip {
    pub cells: Vec<Cell>,
    pub wires: Vec<Wire>,
    /// Signals of the project's modules with the least time first.
    pub signals: Vec<Signal>,
}

#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Logic,
    Memory,
    Pin,
    Processor,
    /// What puts a pin's clock on the clock wires.
    Clock,
}

/// One used place: a slice, memory block, pin or processor connection.
#[derive(Serialize, Debug)]
pub struct Cell {
    pub x: i64,
    pub y: i64,
    /// Which one of its tile.
    pub z: i64,
    pub kind: Kind,
    /// The signal that it stores or makes, such as `part.count[3]`.
    pub signal: Option<String>,
    /// Without a signal of its own, the one that it helps to make.
    pub helps: Option<String>,
    pub register: bool,
    pub at: Option<Location>,
    /// The time to spare on the slowest path through it, in nanoseconds.
    pub slack: Option<f64>,
}

#[derive(Serialize, Debug)]
pub struct Wire {
    pub signal: Option<String>,
    /// An index in the cells.
    pub from: usize,
    pub to: Vec<Branch>,
    /// Its steps between tiles, as x and y of both ends.
    pub route: Vec<[i64; 4]>,
}

#[derive(Serialize, Debug)]
pub struct Branch {
    pub cell: usize,
    pub ns: f64,
    pub slack: Option<f64>,
    /// Its own steps, as indices in the wire's route.
    pub route: Vec<u64>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Signal {
    /// Its module's name in the Verilog.
    pub module: String,
    pub name: String,
    /// One of its places in the circuit, such as `part.count`.
    pub signal: String,
    pub at: Option<Location>,
    pub slack: f64,
}

fn least(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        _ => a.or(b),
    }
}

/// The names of each bit, such as `part.count[3]`, with their signal's.
type Names = HashMap<u64, Vec<(String, String)>>;

/// Every name in the synthesized netlist with its bit, and back.
fn names(mapped: &Value) -> (HashMap<String, u64>, Names) {
    let mut bits = HashMap::new();
    let mut names = Names::new();
    let nets = mapped["modules"]["top"]["netnames"].as_object();
    for (name, net) in nets.into_iter().flatten() {
        let own = net["bits"].as_array().map_or(&[][..], Vec::as_slice);
        let offset = net["offset"].as_u64().unwrap_or(0) as usize;
        for (index, bit) in own.iter().enumerate() {
            let Some(bit) = bit.as_u64() else { continue };
            let index = if net["upto"] == 1 {
                own.len() - 1 - index
            } else {
                index
            } + offset;
            let full = if own.len() > 1 || offset > 0 {
                format!("{name}[{index}]")
            } else {
                name.clone()
            };
            bits.insert(full.clone(), bit);
            if net["hide_name"] != 1 {
                names.entry(bit).or_default().push((full, name.clone()));
            }
        }
    }
    (bits, names)
}

/// The module that a flattened signal belongs to, and its name there.
fn owner<'a>(modules: &'a [Module], name: &str) -> Option<(&'a Module, String)> {
    let find = |id: &str| modules.iter().find(|module| module.id == id);
    let mut module = find("top")?;
    let mut rest = name;
    'inside: loop {
        for (dot, _) in rest.match_indices('.') {
            let inside = module.cells.iter().find(|cell| cell.name == rest[..dot]);
            if let Some(inside) = inside.and_then(|cell| find(&cell.kind)) {
                module = inside;
                rest = &rest[dot + 1..];
                continue 'inside;
            }
        }
        return Some((module, rest.to_owned()));
    }
}

/// `layout` is what the engine's `weird_agrv2k::layout` describes.
pub fn chip(
    design: &Bundle,
    mapped: &Value,
    modules: &[Module],
    pins: &[Pin],
    layout: &Value,
) -> Option<Chip> {
    let nets = layout["nets"].as_array()?;
    let mut cells: Vec<Cell> = layout["cells"]
        .as_array()?
        .iter()
        .map(|cell| {
            let kind = match cell[1].as_str().unwrap_or_default() {
                kind if kind.starts_with("AG32_PIN_CLKBUF") => Kind::Clock,
                "ALTA_BRAM9K" => Kind::Memory,
                "GENERIC_IOB" | "IB" | "OB" | "IOB" => Kind::Pin,
                "GENERIC_SLICE" | "AGRV2K_DUAL_LUT_CONST" => Kind::Logic,
                _ => Kind::Processor,
            };
            let name = cell[0].as_str().unwrap_or_default();
            let port = name.rsplit('.').next().unwrap_or_default();
            let port = port.strip_suffix("[0]").unwrap_or(port);
            let pin = pins
                .iter()
                .find(|pin| kind == Kind::Pin && port == pin.port);
            Cell {
                x: cell[2].as_i64().unwrap_or(0),
                y: cell[3].as_i64().unwrap_or(0),
                z: cell[4].as_i64().unwrap_or(0),
                kind,
                signal: pin
                    .map(|pin| format!("{} {}", pin.pin, pin.signal))
                    .or_else(|| (port == "clk" && kind == Kind::Pin).then(|| "clock".into())),
                helps: None,
                register: false,
                at: pin.and_then(|pin| pin.at.clone()),
                slack: None,
            }
        })
        .collect();

    let (bits, names) = names(mapped);
    let nets_at = &mapped["modules"]["top"]["netnames"];
    let mut wires = Vec::new();
    // The least time of each cell's inputs.
    let mut arrives = vec![None; cells.len()];
    let mut makes = Vec::new();
    for net in nets {
        let from = net["from"][0].as_u64()? as usize;
        let to: Vec<Branch> = net["to"]
            .as_array()?
            .iter()
            .filter_map(|branch| {
                Some(Branch {
                    cell: branch[0].as_u64()? as usize,
                    ns: branch[1].as_f64()?,
                    slack: branch[2].as_f64(),
                    route: branch[3]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64)
                        .collect(),
                })
            })
            .collect();
        let slack = to.iter().map(|branch| branch.slack).fold(None, least);
        for branch in &to {
            let arrives = arrives.get_mut(branch.cell)?;
            *arrives = least(*arrives, branch.slack);
        }
        let mut known = bits
            .get(net["name"].as_str().unwrap_or_default())
            .and_then(|bit| names.get(bit))
            .map_or(&[][..], Vec::as_slice)
            .to_vec();
        // The deepest name is from the module that makes the signal.
        known.sort_by_key(|(name, _)| (Reverse(name.matches('.').count()), name.len()));
        let named = known.iter().find_map(|(name, word)| {
            Some((signal(name)?, source(design, &nets_at[word]["attributes"])))
        });
        let cell = cells.get_mut(from)?;
        cell.slack = least(cell.slack, slack);
        let stores = cell.kind == Kind::Logic && net["from"][1] == "Q";
        cell.register |= stores;
        if let Some((name, at)) = &named
            && cell.kind != Kind::Pin
            && (cell.signal.is_none() || stores)
        {
            cell.signal = Some(name.clone());
            cell.at = at.clone();
        }
        let steps = net["route"].as_array().into_iter().flatten();
        wires.push(Wire {
            signal: named.map(|(name, _)| name),
            from,
            to,
            route: steps
                .filter_map(|step| {
                    let at = |i: usize| step[i].as_i64();
                    Some([at(0)?, at(1)?, at(2)?, at(3)?])
                })
                .collect(),
        });
        makes.push((from, stores, slack, known));
    }
    for (cell, arrives) in cells.iter_mut().zip(&arrives) {
        cell.slack = least(cell.slack, *arrives);
    }
    help(&mut cells, &wires);

    let mut signals: BTreeMap<(String, String), Signal> = BTreeMap::new();
    for (from, stores, slack, known) in makes {
        // A register's time is what is left when its next value arrives.
        let Some(slack) = (if stores { arrives[from] } else { slack }) else {
            continue;
        };
        for (_, word) in known {
            let Some((module, name)) = owner(modules, &word) else {
                continue;
            };
            let Some(signal) = signal(&word).filter(|_| module.at.is_some()) else {
                continue;
            };
            let own = signals
                .entry((module.name.clone(), name.clone()))
                .or_insert_with(|| Signal {
                    module: module.name.clone(),
                    name,
                    signal,
                    at: source(design, &nets_at[&word]["attributes"]),
                    slack,
                });
            own.slack = own.slack.min(slack);
        }
    }
    let mut signals: Vec<_> = signals.into_values().collect();
    signals.sort_by(|a, b| a.slack.total_cmp(&b.slack));
    Some(Chip {
        cells,
        wires,
        signals,
    })
}

/// Give each cell without a signal the one at the end of its slowest path.
fn help(cells: &mut [Cell], wires: &[Wire]) {
    let mut next: HashMap<usize, (f64, usize)> = HashMap::new();
    for wire in wires {
        for branch in &wire.to {
            let slack = branch.slack.unwrap_or(f64::INFINITY);
            let own = next.entry(wire.from).or_insert((slack, branch.cell));
            if slack < own.0 {
                *own = (slack, branch.cell);
            }
        }
    }
    for index in 0..cells.len() {
        if cells[index].signal.is_some() {
            continue;
        }
        let mut at = index;
        for _ in 0..cells.len() {
            let Some(&(_, to)) = next.get(&at) else { break };
            if cells[to].signal.is_some() {
                cells[index].helps = cells[to].signal.clone();
                break;
            }
            at = to;
        }
    }
}
