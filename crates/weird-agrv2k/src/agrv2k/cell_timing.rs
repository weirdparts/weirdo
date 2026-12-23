//! `agrv2k.cc` lines 290-490: the conservative slice cell timing model and the
//! processor lane timing ports.

use super::csv::{Scan, atof};
use super::requirements::{RegisterDomain, cell_on_core_clock, register_domain};
use crate::collections::Dict;
use crate::ctx::Ctx;
use crate::delay::TimingBudget;
use crate::device::PortType;
use crate::generic_cells::int_or_default;
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};

// Provenance: decoded vendor library
//   AG32-Docs/tools/archdec/rodinia_p1000lp0_alta_lib.ar.txt
//   SHA256 8974d47eb279091a60b2ab2ed9b532c3577b806a6a7bcbbb135bdabb4945e815
// Each number is the maximum of the four VALUE: WORST entries for the alta_slice
// arc. Setup is maximised across every ClkMux/BypassEn configuration. Vendor
// data-input hold is negative everywhere; zero is a conservative clamp. Cell
// delays only.

/// A/B/C/D -> LutOut.
pub const SLICE_LUT_TO_F_NS: [f64; 4] = [0.608, 0.565, 0.474, 0.149];
/// A/B/C/D -> rising Clk.
pub const SLICE_SETUP_NS: [f64; 4] = [1.040, 0.998, 0.904, 0.582];
/// Clamp of the negative vendor data hold.
pub const SLICE_HOLD_NS: f64 = 0.000;
#[allow(missing_docs)]
pub const SLICE_CLK_TO_Q_NS: f64 = 0.312;
#[allow(missing_docs)]
pub const SLICE_CIN_TO_F_NS: f64 = 0.631;
/// A/B/Cin -> Cout.
pub const SLICE_CARRY_TO_COUT_NS: [f64; 3] = [0.635, 0.551, 0.153];
#[allow(missing_docs)]
pub const SLICE_CIN_SETUP_NS: f64 = 1.063;

/// `I[0]`..`I[3]`.
pub const LUT_INPUTS: [Id; 4] = [ids::I0, ids::I1, ids::I2, ids::I3];

/// Pad buffer delays from the vendor library (`alta_rio`, worst case): pad to
/// fabric with no input delay chain, and fabric to pad.
const PAD_IN_NS: f64 = 0.704;
const PAD_OUT_NS: f64 = 2.986;

/// `name=value` pairs of a comma-separated setting.
fn pairs(spec: Option<&str>) -> Vec<(String, f64)> {
    spec.unwrap_or_default()
        .split(',')
        .filter_map(|item| {
            let (k, v) = item.split_once('=')?;
            Some((k.trim().to_string(), v.trim().parse().ok()?))
        })
        .collect()
}

/// Whether `name` is `prefix` or a signal inside it (`prefix.x`, `prefix[3]`).
fn under(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.') || rest.starts_with('['))
}

/// Timing exceptions on a register, by the name of its output: `None` for no
/// timing (`AGRV2K_TIMING_FALSE`), else the capture-cycle count.
fn exception(ctx: &Ctx, q: &str) -> Option<f64> {
    let false_paths = ctx.env.get("AGRV2K_TIMING_FALSE").unwrap_or_default();
    if false_paths
        .split(',')
        .any(|p| !p.trim().is_empty() && under(q, p.trim()))
    {
        return None;
    }
    let cycles = pairs(ctx.env.get("AGRV2K_TIMING_MULTICYCLE"))
        .into_iter()
        .filter(|(p, _)| under(q, p))
        .map(|(_, n)| n)
        .fold(1.0, f64::max);
    Some(cycles)
}

fn capture_budget(
    ctx: &mut Ctx,
    cell: Id,
    port: Id,
    physical: f64,
    extra: f64,
    cycles: f64,
    mhz: f64,
) {
    let budget = TimingBudget {
        setup_extra: ctx.delay_from_ns(extra),
        setup_physical: Some(ctx.delay_from_ns(physical)),
        cycles: cycles as f32,
        clock_mhz: mhz as f32,
    };
    ctx.cell_timing
        .get_mut(&cell)
        .expect("timed cell")
        .clocking_info
        .get_mut(&port)
        .expect("timed input")
        .last_mut()
        .expect("capture arc")
        .budget = budget;
}

fn launch_clock(ctx: &mut Ctx, cell: Id, port: Id, mhz: f64) {
    ctx.cell_timing
        .get_mut(&cell)
        .expect("timed cell")
        .clocking_info
        .get_mut(&port)
        .expect("timed output")
        .last_mut()
        .expect("launch arc")
        .budget
        .clock_mhz = mhz as f32;
}

/// `add_slice_timing`: register the slice timing model on every `GENERIC_SLICE`.
pub fn add_slice_timing(ctx: &mut Ctx) {
    let target_mhz = ctx.setting_f64("target_freq").unwrap_or(0.0) / 1e6;
    let (mut relaxed, mut untimed) = (0i64, 0i64);
    let fast_mhz = ctx.env.get("AGRV2K_FAST_MHZ").map_or(0.0, atof);
    let (mut slices, mut registered, mut carries) = (0i64, 0i64, 0i64);
    for c in ctx.cell_list() {
        if ctx.cell(c).ty != ids::GENERIC_SLICE {
            continue;
        }
        slices += 1;
        let name = ctx.cell(c).name;
        let lut_scale = ctx.timing_cal().lut;
        // The four generic inputs map directly to alta_slice A/B/C/D.
        for (i, input) in LUT_INPUTS.into_iter().enumerate() {
            let d = ctx.delay_from_ns(SLICE_LUT_TO_F_NS[i] * lut_scale);
            ctx.add_cell_timing_delay(name, input, ids::F, d);
        }
        let is_carry = ctx.cell(c).ports.contains_key(&ids::COUT);
        if is_carry {
            carries += 1;
            // In carry mode I[0]/I[1]/CIN are A/B/Cin; I[2] is bypassed and I[3]
            // selects the sum half, so neither is a physical dependency of Cout.
            let d = SLICE_CARRY_TO_COUT_NS.map(|ns| ctx.delay_from_ns(ns));
            ctx.add_cell_timing_delay(name, ids::I0, ids::COUT, d[0]);
            ctx.add_cell_timing_delay(name, ids::I1, ids::COUT, d[1]);
            ctx.add_cell_timing_delay(name, ids::CIN, ids::COUT, d[2]);
            let d = ctx.delay_from_ns(SLICE_CIN_TO_F_NS);
            ctx.add_cell_timing_delay(name, ids::CIN, ids::F, d);
        }
        if int_or_default(&ctx.cell(c).params, ids::FF_USED, 0) == 0 {
            continue;
        }
        registered += 1;
        // With the cores on global line 1 the design is timed at their rate, so
        // a system-clock register takes the period difference as extra setup.
        let (extra, mhz) = if cell_on_core_clock(ctx, c) || fast_mhz <= 0.0 {
            (0.0, target_mhz)
        } else {
            (ctx.system_clock_setup_ns(), fast_mhz)
        };
        // All three classes can share a logical net after lowering.
        // System registers retain the 10 MHz budget even on that net.
        let pin_rate = if register_domain(ctx, c) == RegisterDomain::System {
            None
        } else if cell_on_core_clock(ctx, c) {
            ctx.env.get(crate::clockbram::enable_entry::RATE_OPTION)
        } else if ctx
            .get_port(c, ids::CLK)
            .and_then(|net| ctx.net(net).driver)
            .is_some_and(|driver| {
                ctx.s(ctx.cell(driver.cell).ty) == crate::clockbram::pin_entry::CELL
            })
        {
            ctx.env.get("AGRV2K_PIN_CLOCK_HZ")
        } else {
            None
        };
        let (mut extra, mhz) = if let Some(rate) = pin_rate {
            let pin_mhz = atof(rate) / 1e6;
            (1000.0 / target_mhz - 1000.0 / pin_mhz, pin_mhz)
        } else {
            (extra, mhz)
        };
        ctx.add_cell_timing_clock(name, ids::CLK);
        let q = ctx
            .port_net(c, ids::Q)
            .map(|n| ctx.s(ctx.net(n).name).to_string())
            .unwrap_or_default();
        let period = if mhz > 0.0 { 1000.0 / mhz } else { 0.0 };
        let cycles = match exception(ctx, &q) {
            None => {
                untimed += 1;
                let clk_to_q = ctx.delay_from_ns(SLICE_CLK_TO_Q_NS);
                ctx.add_cell_timing_clock_to_out(name, ids::Q, ids::CLK, clk_to_q);
                launch_clock(ctx, name, ids::Q, mhz);
                continue;
            }
            Some(cycles) => {
                relaxed += i64::from(cycles > 1.0);
                extra -= (cycles - 1.0) * period;
                cycles
            }
        };
        let hold = ctx.delay_from_ns(SLICE_HOLD_NS);
        for (i, input) in LUT_INPUTS.into_iter().enumerate() {
            let setup = ctx.delay_from_ns(SLICE_SETUP_NS[i] + extra);
            ctx.add_cell_timing_setup_hold(name, input, ids::CLK, setup, hold);
            capture_budget(ctx, name, input, SLICE_SETUP_NS[i], extra, cycles, mhz);
        }
        if is_carry {
            let setup = ctx.delay_from_ns(SLICE_CIN_SETUP_NS + extra);
            ctx.add_cell_timing_setup_hold(name, ids::CIN, ids::CLK, setup, hold);
            capture_budget(ctx, name, ids::CIN, SLICE_CIN_SETUP_NS, extra, cycles, mhz);
        }
        let clk_to_q = ctx.delay_from_ns(SLICE_CLK_TO_Q_NS);
        ctx.add_cell_timing_clock_to_out(name, ids::Q, ids::CLK, clk_to_q);
        launch_clock(ctx, name, ids::Q, mhz);
    }
    ctx.log.info(format!(
        "agrv2k: registered conservative cell timing for {slices} slices ({registered} FF, {carries} carry)"
    ));
    if relaxed + untimed > 0 {
        ctx.log.info(format!(
            "agrv2k: timing exceptions: {relaxed} multicycle and {untimed} untimed register(s)"
        ));
    }
}

/// `add_lane_timing`: with `AGRV2K_LANE_NS` set and the system clock at 150 MHz
/// or more, give each processor lane cell (other than `agrv2k_lane_held`
/// ones) a `TCLK` port timed against the system clock. `postRoute` removes the
/// ports; `check_lane_paths` stays the judgement.
pub fn add_lane_timing(ctx: &mut Ctx) -> Result<()> {
    let Some(spec) = ctx.env.get("AGRV2K_LANE_NS").filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let parsed = (|| {
        let mut s = Scan::new(spec);
        s.lit("IN=")?;
        let lane_in = s.float()?;
        s.lit(",OUT=")?;
        let lane_out = s.float()?;
        s.lit(",MASTER_IN=")?;
        let master_in = s.float()?;
        s.lit(",MASTER_OUT=")?;
        let master_out = s.float()?;
        Some((lane_in, lane_out, master_in, master_out))
    })();
    let Some((lane_in, lane_out, master_in, master_out)) = parsed else {
        bail!("AGRV2K_LANE_NS must be IN=<ns>,OUT=<ns>,MASTER_IN=<ns>,MASTER_OUT=<ns>");
    };
    // Below 150 MHz a lane path has room to spare, but nextpnr ranks
    // criticality against the worst path, so a long zero-wait read through
    // the lanes would still steer placement and routing.
    let mut mhz = ctx.env.get("AGRV2K_FAST_MHZ").map_or(0.0, atof);
    if mhz <= 0.0 {
        mhz = f64::from(ctx.setting_f64("target_freq")? as f32) / 1e6;
    }
    if mhz < 150.0 {
        return Ok(());
    }
    let mut clock_users: Dict<Id, i32> = Dict::new();
    for c in ctx.cell_list() {
        let cell = ctx.cell(c);
        if let Some(net) = cell.port_net(ids::CLK)
            && cell.ty == ids::GENERIC_SLICE
            && !cell_on_core_clock(ctx, c)
        {
            *clock_users.entry_or_default(ctx.net(net).name) += 1;
        }
    }
    let mut system_clock = Id::NONE;
    let mut most = 0;
    for (&name, &count) in clock_users.iter() {
        if count > most {
            most = count;
            system_clock = name;
        }
    }
    if system_clock == Id::NONE {
        return Ok(());
    }
    let extra = ctx.system_clock_setup_ns();
    let mut lanes = 0i64;
    for c in ctx.cell_list() {
        let cell = ctx.cell(c);
        let ty = ctx.s(cell.ty);
        let master = ty.starts_with("MCU_SLAVE_AHB_");
        if !(ty == "MCU_DIN" || ty == "MCU_DOUT" || ty.starts_with("MCU_AHB_") || master)
            || cell.attrs.contains_key(&ids::AGRV2K_LANE_HELD)
        {
            continue;
        }
        // A lane driven straight from a register on the cores' clock is held
        // behind the bus handshake, as check_lane_paths treats it.
        let mut timed: Vec<(Id, PortType)> = Vec::new();
        for (&port, info) in cell.ports.iter() {
            let Some(net) = info.net else { continue };
            if info.dir != PortType::In && info.dir != PortType::Out {
                continue;
            }
            if info.dir == PortType::In
                && let Some(drv) = ctx.net(net).driver
                && cell_on_core_clock(ctx, drv.cell)
                && int_or_default(&ctx.cell(drv.cell).params, ids::FF_USED, 0) != 0
                && drv.port == ids::Q
            {
                continue;
            }
            timed.push((port, info.dir));
        }
        if timed.is_empty() {
            continue;
        }
        let name = cell.name;
        let clock_name = ctx.s(system_clock).to_string();
        ctx.add_input(c, ids::TCLK);
        ctx.cell_mut(c)
            .attrs
            .insert(ids::TIMING_CLOCK_NET, Property::string(clock_name));
        ctx.add_cell_timing_clock(name, ids::TCLK);
        for (port, dir) in timed {
            if dir == PortType::Out {
                let d = ctx.delay_from_ns(if master { master_in } else { lane_in });
                ctx.add_cell_timing_clock_to_out(name, port, ids::TCLK, d);
                launch_clock(ctx, name, port, mhz);
            } else {
                let setup = ctx.delay_from_ns((if master { master_out } else { lane_out }) + extra);
                let hold = ctx.delay_from_ns(0.0);
                ctx.add_cell_timing_setup_hold(name, port, ids::TCLK, setup, hold);
                capture_budget(
                    ctx,
                    name,
                    port,
                    if master { master_out } else { lane_out },
                    extra,
                    1.0,
                    mhz,
                );
            }
        }
        lanes += 1;
    }
    ctx.log.info(format!(
        "agrv2k: timed {lanes} processor lane cell(s) against clock '{}'",
        ctx.s(system_clock)
    ));
    Ok(())
}

/// `add_io_timing`: `AGRV2K_INPUT_DELAY_NS` and `AGRV2K_OUTPUT_DELAY_NS`
/// (`port=ns,...`, by top-level port) give pads a `TCLK` port timed against
/// the design's clock: an input arrives the delay after the clock edge, an
/// output must reach the pin the delay before the next edge. `postRoute`
/// removes the ports like the lanes'.
pub fn add_io_timing(ctx: &mut Ctx) -> Result<()> {
    let inputs = pairs(ctx.env.get("AGRV2K_INPUT_DELAY_NS"));
    let outputs = pairs(ctx.env.get("AGRV2K_OUTPUT_DELAY_NS"));
    if inputs.is_empty() && outputs.is_empty() {
        return Ok(());
    }
    let mut clock_users: Dict<Id, i32> = Dict::new();
    for c in ctx.cell_list() {
        let cell = ctx.cell(c);
        if cell.ty == ids::GENERIC_SLICE
            && let Some(net) = cell.port_net(ids::CLK)
        {
            *clock_users.entry_or_default(ctx.net(net).name) += 1;
        }
    }
    let Some(clock) = clock_users
        .iter()
        .max_by_key(|(_, n)| **n)
        .map(|(name, _)| ctx.s(*name).to_string())
    else {
        bail!("agrv2k: pin delays need a clocked register in the design");
    };
    for (port, ns, input) in inputs
        .iter()
        .map(|(p, n)| (p, n, true))
        .chain(outputs.iter().map(|(p, n)| (p, n, false)))
    {
        let pad = ctx.cell_list().into_iter().find(|&c| {
            let name = ctx.s(ctx.cell(c).name);
            ctx.cell(c).ty == ids::GENERIC_IOB
                && (name == port || name.strip_prefix("$iopadmap$top.") == Some(port))
        });
        let Some(pad) = pad else {
            let pads: Vec<String> = ctx
                .cell_list()
                .into_iter()
                .filter(|&c| ctx.cell(c).ty == ids::GENERIC_IOB)
                .map(|c| ctx.s(ctx.cell(c).name).to_string())
                .collect();
            bail!(
                "agrv2k: no pad for port '{port}' to give a pin delay (pads: {})",
                pads.join(", ")
            );
        };
        let data = if input { ids::O } else { ids::I };
        if ctx.port_net(pad, data).is_none() {
            bail!(
                "agrv2k: port '{port}' is not an {} pad",
                if input { "input" } else { "output" }
            );
        }
        let name = ctx.cell(pad).name;
        if !ctx.cell(pad).ports.contains_key(&ids::TCLK) {
            ctx.add_input(pad, ids::TCLK);
            ctx.cell_mut(pad)
                .attrs
                .insert(ids::TIMING_CLOCK_NET, Property::string(clock.clone()));
            ctx.add_cell_timing_clock(name, ids::TCLK);
        }
        if input {
            let d = ctx.delay_from_ns(ns + PAD_IN_NS);
            ctx.add_cell_timing_clock_to_out(name, data, ids::TCLK, d);
        } else {
            let setup = ctx.delay_from_ns(ns + PAD_OUT_NS);
            ctx.add_cell_timing_setup_hold(name, data, ids::TCLK, setup, ctx.delay_from_ns(0.0));
        }
    }
    ctx.log.info(format!(
        "agrv2k: timed {} input and {} output pin(s) against clock '{clock}'",
        inputs.len(),
        outputs.len()
    ));
    Ok(())
}

/// `remove_lane_timing_ports`: drop what `add_lane_timing` added.
pub fn remove_lane_timing_ports(ctx: &mut Ctx) {
    for c in ctx.cell_list() {
        let cell = ctx.cell_mut(c);
        if cell.attrs.remove(&ids::TIMING_CLOCK_NET).is_none() {
            continue;
        }
        if cell.ports.get(&ids::TCLK).is_some_and(|p| p.net.is_none()) {
            cell.ports.remove(&ids::TCLK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{device::Device, env::Env, id::Interner};

    #[test]
    fn both_external_register_classes_use_their_own_period() {
        for second in [None, Some("7500000")] {
            let mut ctx = Ctx::new(Interner::default(), Device::default());
            let target = ctx.id("target_freq");
            ctx.settings.insert(target, Property::int(10_000_000, 64));
            let mut vars = vec![("AGRV2K_PIN_CLOCK_HZ".into(), "2000000".into())];
            if let Some(rate) = second {
                vars.push((
                    crate::clockbram::enable_entry::RATE_OPTION.into(),
                    rate.into(),
                ));
            }
            ctx.env = Env::from_vars(vars);
            let ty = ctx.id(crate::clockbram::pin_entry::CELL);
            let name = ctx.id("buffer");
            let buffer = ctx.create_cell(name, ty);
            let clk = ctx.create_net(name);
            ctx.add_output(buffer, ids::CLK);
            ctx.connect_port(buffer, ids::CLK, clk);
            let primary = ctx.id("primary");
            let alternate = ctx.id("alternate");
            let system = ctx.id("system");
            for name in [primary, alternate, system] {
                let cell = ctx.create_cell(name, ids::GENERIC_SLICE);
                ctx.cell_mut(cell)
                    .params
                    .insert(ids::FF_USED, Property::int(1, 1));
                if name == system {
                    ctx.cell_mut(cell)
                        .attrs
                        .insert(ids::AGRV2K_CLOCK_DOMAIN, Property::string("system"));
                }
                if name == alternate {
                    ctx.cell_mut(cell)
                        .attrs
                        .insert(ids::AGRV2K_CLOCK_DOMAIN, Property::string("core"));
                }
                ctx.add_input(cell, ids::CLK);
                ctx.connect_port(cell, ids::CLK, clk);
                ctx.add_output(cell, ids::Q);
                let net = ctx.create_net(name);
                ctx.connect_port(cell, ids::Q, net);
            }
            add_slice_timing(&mut ctx);
            for (name, mhz) in [
                (primary, 2.0),
                (system, 10.0),
                (alternate, if second.is_some() { 7.5 } else { 10.0 }),
            ] {
                let arcs = &ctx.cell_timing.get(&name).unwrap().clocking_info;
                assert_eq!(arcs.get(&ids::Q).unwrap()[0].budget.clock_mhz, mhz);
                let capture = arcs.get(&ids::I0).unwrap()[0].budget;
                assert_eq!(capture.clock_mhz, mhz);
                assert!((capture.setup_extra - (100.0 - 1000.0 / mhz)).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn slice_budgets_separate_physical_setup_cycles_and_clock_rates() {
        for core_mhz in [100u32, 200] {
            let system_mhz = core_mhz / 2;
            let mut ctx = Ctx::new(Interner::default(), Device::default());
            let target = ctx.id("target_freq");
            ctx.settings
                .insert(target, Property::int(i64::from(core_mhz) * 1_000_000, 64));
            ctx.env = Env::from_vars([
                ("AGRV2K_FAST_MHZ".into(), system_mhz.to_string()),
                ("AGRV2K_TIMING_MHZ".into(), core_mhz.to_string()),
                ("AGRV2K_TIMING_FALSE".into(), "core_untimed".into()),
                (
                    "AGRV2K_TIMING_MULTICYCLE".into(),
                    "core_fast=2,core_system=3".into(),
                ),
            ]);
            let mut names = Vec::new();
            for (name, core) in [
                ("core_fast.state", true),
                ("core_system.state", false),
                ("core_untimed.state", false),
            ] {
                let name = ctx.id(name);
                let cell = ctx.create_cell(name, ids::GENERIC_SLICE);
                ctx.cell_mut(cell)
                    .params
                    .insert(ids::FF_USED, Property::int(1, 1));
                if core {
                    ctx.cell_mut(cell)
                        .attrs
                        .insert(ids::AGRV2K_CLOCK_DOMAIN, Property::string("core"));
                }
                ctx.add_output(cell, ids::Q);
                let net = ctx.create_net(name);
                ctx.connect_port(cell, ids::Q, net);
                names.push(name);
            }
            add_slice_timing(&mut ctx);
            for (name, mhz) in [
                (names[0], core_mhz as f32),
                (names[1], system_mhz as f32),
                (names[2], system_mhz as f32),
            ] {
                assert_eq!(
                    ctx.cell_timing
                        .get(&name)
                        .unwrap()
                        .clocking_info
                        .get(&ids::Q)
                        .unwrap()[0]
                        .budget
                        .clock_mhz,
                    mhz
                );
            }
            for (name, cycles, mhz) in [
                (names[0], 2.0, core_mhz as f32),
                (names[1], 3.0, system_mhz as f32),
            ] {
                let info = ctx
                    .cell_timing
                    .get(&name)
                    .unwrap()
                    .clocking_info
                    .get(&ids::I0)
                    .unwrap()[0];
                let expected_extra = 1000.0 / core_mhz as f32 - cycles * 1000.0 / mhz;
                assert_eq!(info.budget.cycles, cycles);
                assert_eq!(info.budget.clock_mhz, mhz);
                assert!((info.budget.setup_extra - expected_extra).abs() < 0.00001);
                assert!(
                    (info.setup.max_delay - info.budget.setup_extra - SLICE_SETUP_NS[0] as f32)
                        .abs()
                        < 0.00001
                );
            }
        }
    }
}
