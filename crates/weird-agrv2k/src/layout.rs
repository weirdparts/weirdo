//! Where a routed design sits on the chip and how much time each of its
//! connections has to spare, as JSON for tools that draw it.
//!
//! ```json
//! {"cells": [["name", "TYPE", x, y, z]],
//!  "nets": [{"name": "...", "from": [0, "Q"], "to": [[1, 1.25, 38.5, [0]]],
//!            "route": [[x1, y1, x2, y2]]}]}
//! ```
//! `from` is the cell that drives the net, an index in `cells`, and its port.
//! `to` has each cell that the net reaches, the connection's delay and the
//! time to spare on its slowest path in nanoseconds, or null when no clock
//! times it, and its own steps, as indices in `route`. `route` has the net's
//! steps between tiles.

use crate::agrv2k::{
    Arch, LUT_INPUTS, add_io_timing, add_lane_timing, add_slice_timing, lut_pin_swap_bias_ns,
    lut_pin_swap_move_ns,
};
use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef};
use crate::delay::DelayQuad;
use crate::device::{PipId, WireId};
use crate::env::Env;
use crate::id::ids;
use crate::json::{ImportOptions, read_json};
use crate::pnr::{PnrOptions, assign_arch_info, setup_context, timing_cfg};
use crate::route_arch::RouteArch;
use crate::timing::{CellPortKey, TimingAnalyser, TimingCfg};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

fn ns(value: f32) -> Value {
    json!((f64::from(value) * 1000.0).round() / 1000.0)
}

/// Where a wire is. The device data puts the processor's inputs in a corner,
/// so take the place of the wire before.
fn place(ctx: &Ctx, net: NetIdx, wire: WireId) -> (i32, i32) {
    let mut at = ctx.dev.wire(wire);
    if ctx.s(at.ty).ends_with("Pseudo")
        && let Some(step) = ctx.net(net).wires.get(&wire)
        && step.pip.is_some()
    {
        at = ctx.dev.wire(ctx.dev.pip(step.pip).src);
    }
    (at.x, at.y)
}

/// Whether a cell's port is a clock, which reaches every tile by itself.
fn is_clock(port: &str) -> bool {
    matches!(port, "CLK" | "Clk0" | "Clk1")
}

/// The step that a pip makes, unless it stays in its tile.
fn step(ctx: &Ctx, net: NetIdx, pip: PipId) -> Option<[i32; 4]> {
    let pip = ctx.dev.pip(pip);
    let (a, b) = (place(ctx, net, pip.src), place(ctx, net, pip.dst));
    (a != b).then_some([a.0, a.1, b.0, b.1])
}

/// The layout of a routed design, without its clocks. Call it while the timing ports are there.
pub fn describe(arch: &Arch, cfg: &TimingCfg) -> Result<Value> {
    let ctx = &arch.ctx;
    let mut timing = TimingAnalyser::new(cfg.clone());
    timing.setup(arch, false, false)?;
    let mut cells = Vec::new();
    let mut index: HashMap<CellIdx, usize> = HashMap::new();
    for cell in ctx.cell_list() {
        let info = ctx.cell(cell);
        if info.bel.is_none() {
            continue;
        }
        let at = ctx.bel_location(info.bel);
        // The processor's bels share one place, and the one of the clock input
        // is made up. Their wires show where each is, but for the global
        // clock, which has no place.
        let ty = ctx.s(info.ty);
        let wire = info
            .ports
            .iter()
            .filter(|_| ty.starts_with("MCU_") || ty == "GENERIC_IOB")
            .find_map(|(name, port)| {
                let pin = *info.bel_pins.get(name)?.first()?;
                let wire = ctx.dev.bel_pin_wire(info.bel, pin);
                if wire.is_none() || ctx.s(ctx.dev.wire(wire).ty).starts_with("GCLK") {
                    return None;
                }
                Some(place(ctx, port.net?, wire))
            });
        let (x, y) = wire.unwrap_or((at.x, at.y));
        index.insert(cell, cells.len());
        cells.push(json!([ctx.s(info.name), ctx.s(info.ty), x, y, at.z]));
    }
    let mut nets = Vec::new();
    for net in ctx.net_list() {
        let info = ctx.net(net);
        let Some((from, port)) = info
            .driver
            .and_then(|driver| Some((index.get(&driver.cell)?, driver.port)))
        else {
            continue;
        };
        let route: BTreeSet<[i32; 4]> = info
            .wires
            .iter()
            .filter(|(_, wire)| wire.pip.is_some())
            .filter_map(|(_, wire)| step(ctx, net, wire.pip))
            .collect();
        let route: Vec<_> = route.into_iter().collect();
        // The steps to where a connection ends, or to each of its ends in turn.
        // It can go between the same tiles twice, on other tracks.
        let way = |user: PortRef| {
            let mut steps = Vec::new();
            for mut wire in arch.net_sink_wires(user).into_iter().rev() {
                while let Some(before) = info.wires.get(&wire).filter(|w| w.pip.is_some()) {
                    let own = step(ctx, net, before.pip).and_then(|s| route.binary_search(&s).ok());
                    steps.extend(own);
                    wire = ctx.dev.pip(before.pip).src;
                }
            }
            steps.reverse();
            steps
        };
        let to: Vec<Value> = info
            .users
            .iter()
            .filter(|(_, user)| !is_clock(ctx.s(user.port)))
            .filter_map(|(_, user)| {
                let cell = index.get(&user.cell)?;
                let key = CellPortKey {
                    cell: user.cell,
                    port: user.port,
                };
                let port = timing.port_idx(key)?;
                let slack = timing.setup_slack_at(port);
                let slack = if slack < f32::MAX / 2.0 {
                    ns(slack)
                } else {
                    Value::Null
                };
                Some(json!([
                    cell,
                    ns(arch.net_route_delay(net, *user)),
                    slack,
                    way(*user)
                ]))
            })
            .collect();
        if to.is_empty() {
            continue;
        }
        nets.push(json!({"name": ctx.net_name(net), "from": [from, ctx.s(port)], "to": to, "route": route}));
    }
    Ok(json!({"cells": cells, "nets": nets}))
}

/// The routed netlist has each LUT input on the pin that the router chose.
/// Time them as the router did, with the pin before and what the move costs.
fn swap_inputs(ctx: &mut Ctx) -> Result<()> {
    let bias = lut_pin_swap_bias_ns(ctx)?;
    for cell in ctx.cell_list() {
        let info = ctx.cell(cell);
        let name = info.name;
        let Some(pins) = info.attrs.get(&ids::AGRV2K_LUT_PIN_PERM) else {
            continue;
        };
        let pins: Vec<usize> = pins
            .as_string()
            .chars()
            .filter_map(|pin| Some(pin.to_digit(4)? as usize))
            .collect();
        let costs: Vec<f32> = pins
            .iter()
            .enumerate()
            .map(|(input, &pin)| ctx.delay_from_ns(lut_pin_swap_move_ns(pin, input, bias)))
            .collect();
        let Some(own) = ctx.cell_timing.get_mut(&name) else {
            continue;
        };
        let before = own.clone();
        for ((input, &pin), &cost) in pins.iter().enumerate().zip(&costs) {
            let (input, pin) = (LUT_INPUTS[input], LUT_INPUTS[pin]);
            if let Some(delay) = before.comb_delays.get(&(input, ids::F)) {
                let most = delay.max_delay() + cost;
                own.comb_delays
                    .insert((pin, ids::F), DelayQuad::min_max(most, most));
            }
            if let Some(clocks) = before.clocking_info.get(&input) {
                let mut clocks = clocks.clone();
                for clock in &mut clocks {
                    clock.setup.min_delay += cost;
                    clock.setup.max_delay += cost;
                }
                own.clocking_info.insert(pin, clocks);
            }
        }
    }
    Ok(())
}

/// The layout of a routed netlist, given what `AG32_FABRIC_REPLAY_DIR` kept
/// about the attempt that routed it: its `<attempt>.meta.json`.
pub fn read(routed: &Path, meta: &Path) -> Result<Value> {
    let load = |path: &Path| {
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
    };
    let meta: Value = serde_json::from_str(&load(meta)?)?;
    let words: Vec<&str> = meta["command"]
        .as_array()
        .context("the attempt has no command")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let option = |name: &str| {
        let at = words.iter().position(|word| *word == name)?;
        words.get(at + 1).copied()
    };
    let chipdb = option("-o")
        .and_then(|value| value.strip_prefix("chipdb="))
        .context("the attempt names no device database")?;
    let options = PnrOptions {
        freq_mhz: option("--freq").and_then(|mhz| mhz.parse().ok()),
        ..PnrOptions::default()
    };
    let env = Env::from_vars(
        meta["environment"]
            .as_object()
            .context("the attempt has no environment")?
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_owned())),
    );
    let mut arch = Arch::new([("chipdb", chipdb)], env)?;
    arch.init()?;
    setup_context(&mut arch.ctx, &options)?;
    read_json(&mut arch.ctx, &load(routed)?, &ImportOptions::default())?;
    arch.bind_imported_routing()?;
    assign_arch_info(&mut arch.ctx);
    add_slice_timing(&mut arch.ctx);
    add_lane_timing(&mut arch.ctx)?;
    add_io_timing(&mut arch.ctx)?;
    swap_inputs(&mut arch.ctx)?;
    let cfg = timing_cfg(&arch.ctx, &options);
    describe(&arch, &cfg)
}
