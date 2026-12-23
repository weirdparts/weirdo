//! The part of router1 (common/route/router1.cc) that router2 ends with:
//! queue set-up, which validates every arc and drops unused wires, and
//! `Context::checkRoutedDesign`.

use super::{FxMap, FxSet};
use crate::ctx::{NetIdx, Strength};
use crate::device::WireId;
use crate::rng::DeterministicRng;
use crate::route_arch::RouteArch;
use crate::timing::{TimingCfg, TimingResult, timing_analysis};
use anyhow::{Result, bail};
use std::time::Instant;

/// router1 after router2: check every arc is routed (router1 would route the
/// rest; this port reports them instead), unbind wires no arc uses, verify
/// the route trees, then log the final timing report.
pub fn router1_check<A: RouteArch + ?Sized>(
    arch: &mut A,
    tcfg: &TimingCfg,
    rng: &mut DeterministicRng,
) -> Result<TimingResult> {
    let start = Instant::now();
    arch.log("\n");
    arch.log_info("Routing..\n");
    arch.log_info("Setting up routing queue.\n");
    let ctx = arch.ctx();
    let mut names: Vec<_> = ctx.nets.keys().copied().collect();
    rng.sorted_shuffle(&mut names);
    let mut src_to_net: FxMap<WireId, NetIdx> = FxMap::default();
    let mut dst_to_arc: FxMap<WireId, (NetIdx, usize)> = FxMap::default();
    let mut unrouted = Vec::new();
    let mut used: FxSet<WireId> = FxSet::default();
    for name in names {
        let ctx = arch.ctx();
        let n = ctx.net_by_name(name).unwrap();
        let ni = ctx.net(n);
        if ni.driver.is_none() && ni.constant_value.is_none() {
            continue;
        }
        let src = arch.net_source_wire(n);
        if src.is_none() && ni.constant_value.is_none() {
            let d = ni.driver.unwrap();
            bail!(
                "No wire found for port {} on source cell {}.",
                ctx.s(d.port),
                ctx.cell_name(d.cell)
            );
        }
        if let Some(&other) = src_to_net.get(&src) {
            bail!(
                "Found two nets with same source wire {}: {} vs {}",
                ctx.wire_name(src),
                ctx.net_name(n),
                ctx.net_name(other)
            );
        }
        if let Some(&(other, idx)) = dst_to_arc.get(&src) {
            bail!(
                "Wire {} is used as source and sink in different nets: {} vs {} ({})",
                ctx.wire_name(src),
                ctx.net_name(n),
                ctx.net_name(other),
                idx
            );
        }
        used.clear();
        for (slot, &usr) in ni.users.iter() {
            let sinks = arch.net_sink_wires(usr);
            for &dst in &sinks {
                if dst.is_none() {
                    bail!(
                        "No wire found for port {} on destination cell {}.",
                        ctx.s(usr.port),
                        ctx.cell_name(usr.cell)
                    );
                }
                if let Some(&(other, idx)) = dst_to_arc.get(&dst) {
                    if other == n {
                        continue;
                    }
                    bail!(
                        "Found two arcs with same sink wire {}: {} ({}) vs {} ({})",
                        ctx.wire_name(dst),
                        ctx.net_name(n),
                        slot,
                        ctx.net_name(other),
                        idx
                    );
                }
                if let Some(&other) = src_to_net.get(&dst) {
                    bail!(
                        "Wire {} is used as source and sink in different nets: {} vs {} ({})",
                        ctx.wire_name(dst),
                        ctx.net_name(other),
                        ctx.net_name(n),
                        slot
                    );
                }
                dst_to_arc.insert(dst, (n, slot));
                if !ni.wires.contains_key(&dst) {
                    unrouted.push((n, slot));
                    continue;
                }
                let mut cursor = dst;
                used.insert(cursor);
                while src != cursor
                    && (ni.constant_value.is_none()
                        || arch.wire_constant_value(cursor) != ni.constant_value)
                {
                    let Some(pm) = ni.wires.get(&cursor) else {
                        unrouted.push((n, slot));
                        break;
                    };
                    assert!(pm.pip.is_some(), "routed wire without a driving pip");
                    cursor = ctx.dev.pip(pm.pip).src;
                    used.insert(cursor);
                }
            }
            if sinks.is_empty() {
                arch.log_warning(&format!(
                    "No wires found for port {} on destination cell {}.\n",
                    ctx.s(usr.port),
                    ctx.cell_name(usr.cell)
                ));
            }
        }
        src_to_net.insert(src, n);
        let unbind: Vec<WireId> = ni
            .wires
            .iter()
            .filter(|(w, pm)| pm.strength < Strength::Locked && !used.contains(w))
            .map(|(w, _)| *w)
            .collect();
        for w in unbind {
            arch.unbind_wire(w)?;
        }
    }
    arch.log_info(&format!("Routing {} arcs.\n", unrouted.len()));
    if let Some(&(n, slot)) = unrouted.first() {
        bail!(
            "router1 found {} unrouted arcs after router2, the first arc {} of net {}",
            unrouted.len(),
            slot,
            arch.ctx().net_name(n)
        );
    }
    let secs = start.elapsed().as_secs_f32();
    arch.log_info(
        "           |   (re-)routed arcs  |   delta    | remaining|       time spent     |\n",
    );
    arch.log_info(
        "   IterCnt |  w/ripup   wo/ripup |  w/r  wo/r |      arcs| batch(sec) total(sec)|\n",
    );
    arch.log_info(&format!(
        "{:10} | {:8} {:10} | {:4} {:5} | {:9}| {:10.2} {:10.2}|\n",
        0, 0, 0, 0, 0, 0, secs, secs
    ));
    arch.ctx().log.event(crate::log::Event::Routed);
    arch.log_info("Routing complete.\n");
    arch.log_info(&format!("Router1 time {secs:.2}s\n"));
    if let Err(e) = check_routed_design(&*arch) {
        bail!("routed design check failed: {e}");
    }
    timing_analysis(&*arch, tcfg, true, true, true, true)
}

/// `Context::checkRoutedDesign`: every net's wires form a tree from its
/// source to exactly its sinks, without loops, stubs or dangling wires.
pub fn check_routed_design<A: RouteArch + ?Sized>(arch: &A) -> Result<()> {
    let ctx = arch.ctx();
    for &n in ctx.nets.values() {
        let ni = ctx.net(n);
        if ni.users.is_empty() {
            if !ni.wires.is_empty() {
                bail!("net {} has no sinks but is routed", ctx.net_name(n));
            }
            continue;
        }
        let mut children: FxMap<WireId, Vec<WireId>> = FxMap::default();
        for (&w, pm) in ni.wires.iter() {
            if pm.pip.is_some() {
                let p = ctx.dev.pip(pm.pip);
                assert_eq!(p.dst, w);
                children.entry(p.src).or_default().push(w);
            }
        }
        let src = arch.net_source_wire(n);
        let mut unrouted = false;
        if ni.constant_value.is_none() {
            if src.is_none() {
                continue;
            }
            if !ni.wires.contains_key(&src) {
                unrouted = true;
            }
        }
        let mut dests: FxSet<WireId> = FxSet::default();
        for (_, &usr) in ni.users.iter() {
            for dst in arch.net_sink_wires(usr) {
                dests.insert(dst);
                if !ni.wires.contains_key(&dst) {
                    unrouted = true;
                }
            }
        }
        let mut order: FxMap<WireId, i32> = FxMap::default();
        let (mut found_loop, mut found_stub) = (false, false);
        let mut roots = Vec::new();
        if ni.constant_value.is_none() {
            roots.push(src);
        } else {
            for (&w, pm) in ni.wires.iter() {
                if pm.pip.is_none() && arch.wire_constant_value(w) == ni.constant_value {
                    roots.push(w);
                }
            }
        }
        for root in roots {
            let mut stack = vec![(root, 1)];
            while let Some((w, num)) = stack.pop() {
                let e = order.entry(w).or_insert(0);
                if *e != 0 {
                    found_loop = true;
                    continue;
                }
                *e = num;
                match children.get(&w) {
                    Some(c) => stack.extend(c.iter().map(|&c| (c, num + 1))),
                    None if dests.contains(&w) => {}
                    None => found_stub = true,
                }
            }
        }
        let dangling = children
            .keys()
            .any(|w| order.get(w).copied().unwrap_or(0) == 0);
        if unrouted || found_loop || found_stub || dangling {
            bail!(
                "net {}: unrouted={unrouted} loop={found_loop} stub={found_stub} dangling={dangling}",
                ctx.net_name(n)
            );
        }
    }
    Ok(())
}
