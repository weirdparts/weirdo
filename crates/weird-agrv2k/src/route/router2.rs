//! nextpnr's router2 (common/route/router2.cc): a negotiated-congestion,
//! timing-driven, bidirectional A* router based on CRoute.
//!
//! Group resources (`getResourceKeyForPip`) are not ported: the generic arch
//! and the AGRV2K uarch have none.

use super::{FxMap, FxSet};
use crate::ctx::{NetIdx, PortRef, Strength};
use crate::delay::{BoundingBox, DelayPair, cmax};
use crate::device::{PipId, PortType, WireId};
use crate::id::Id;
use crate::rng::DeterministicRng;
use crate::route_arch::RouteArch;
use crate::timing::{CellPortKey, TimingAnalyser, TimingCfg};
use anyhow::{Result, bail};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::time::Instant;

/// router2 settings (`Router2Cfg` plus the timing settings it reads).
#[derive(Clone, Debug)]
pub struct Router2Cfg {
    /// `router2/bbMargin/x`.
    pub bb_margin_x: i32,
    /// `router2/bbMargin/y`.
    pub bb_margin_y: i32,
    /// `router2/ipinCostAdder`.
    pub ipin_cost_adder: f32,
    /// `router2/biasCostFactor`.
    pub bias_cost_factor: f32,
    /// `router2/initCurrCongWeight` (`NPR_INIT`).
    pub init_curr_cong_weight: f32,
    /// `router2/histCongWeight` (`NPR_HIST`).
    pub hist_cong_weight: f32,
    /// `router2/currCongWeightMult` (`NPR_MULT`).
    pub curr_cong_mult: f32,
    /// `router2/estimateWeight` (`NPR_EST`).
    pub estimate_weight: f32,
    /// Lower bound of the criticality weight (`NPR_CRITMIN`).
    pub crit_floor: f32,
    /// `timing_driven`.
    pub timing_driven: bool,
    /// `router/tmg_ripup`.
    pub tmg_ripup: bool,
    /// `router2/perfProfile`: log the slowest nets.
    pub perf_profile: bool,
    /// Route the partitions on threads. Off routes the same partitions one
    /// after another, with identical results.
    pub threads: bool,
    /// Once fewer than this many wires are overused, also rip up every arc
    /// through a tile holding an overused wire, so that legal nets blocking
    /// the losers move as well (`router2/neighbourRipup`; 0 disables).
    pub neighbour_ripup: u32,
    /// Rip up every arc of a net with at most `full_ripup_max_users` users
    /// when one of its wires has been overused in this many endgame
    /// iterations (`router2/fullRipupAfter`; 0 disables).
    pub full_ripup_after: u32,
    /// See `full_ripup_after`.
    pub full_ripup_max_users: usize,
    /// Endgame rip-ups leave arcs at or above this criticality in place.
    pub forced_ripup_max_crit: f32,
    /// Retry a single-wire stall on the same placement with critical neighbours movable.
    pub retry_single_wire: bool,
    /// Give up when total overuse has not improved for this many iterations.
    pub stall_iterations: Option<u32>,
    /// Give up after this many iterations.
    pub max_iterations: Option<u32>,
    /// Run router1's legality check and the final timing report afterwards.
    pub final_check: bool,
    /// Timing analysis settings.
    pub timing: TimingCfg,
}

impl Default for Router2Cfg {
    fn default() -> Self {
        Router2Cfg {
            bb_margin_x: 3,
            bb_margin_y: 3,
            ipin_cost_adder: 0.0,
            bias_cost_factor: 0.25,
            init_curr_cong_weight: 0.5,
            hist_cong_weight: 1.0,
            curr_cong_mult: 2.0,
            estimate_weight: 1.25,
            crit_floor: 0.05,
            timing_driven: true,
            tmg_ripup: false,
            perf_profile: false,
            threads: true,
            neighbour_ripup: 300,
            full_ripup_after: 8,
            full_ripup_max_users: 8,
            forced_ripup_max_crit: 0.8,
            retry_single_wire: false,
            stall_iterations: None,
            max_iterations: None,
            final_check: true,
            timing: TimingCfg::default(),
        }
    }
}

impl Router2Cfg {
    /// `router2/alt-weights`.
    pub fn alt_weights(mut self) -> Self {
        self.init_curr_cong_weight = 5.0;
        self.hist_cong_weight = 0.5;
        self.curr_cong_mult = 0.0;
        self.estimate_weight = 1.0;
        self
    }
}

/// What a router2 run did.
#[derive(Clone, Debug, Default)]
pub struct Router2Stats {
    /// Negotiation iterations.
    pub iterations: u32,
    /// Arcs that failed the final bind check, summed over attempts.
    pub arch_fail: u32,
    /// Wall time of router2 proper, in seconds.
    pub seconds: f32,
}

enum Negotiation {
    Routed(Router2Stats),
    RetrySingleWire(Router2Stats),
}

#[derive(Clone, Copy, Debug)]
struct PerArcData {
    sink_wire: WireId,
    bb: BoundingBox,
    routed: bool,
    pre_routed: bool,
}

#[derive(Debug)]
struct PerNetData {
    net: NetIdx,
    src_wire: WireId,
    /// Wire -> (uphill pip, number of arcs using it).
    wires: FxMap<WireId, (PipId, i32)>,
    /// By user slot.
    arcs: Vec<Vec<PerArcData>>,
    /// Users in slot order with their timing port.
    users: Vec<(usize, PortRef, u32)>,
    bb: BoundingBox,
    cx: i32,
    cy: i32,
    hpwl: i32,
    total_route_us: u64,
    max_crit: f32,
    fail_count: i32,
    has_driver: bool,
    constant_value: Id,
}

#[derive(Clone, Copy, Debug)]
struct PerWire {
    x: i32,
    y: i32,
    unavailable: bool,
    reserved_net: i32,
    reservation_blocked: bool,
}

#[derive(Clone, Copy, Debug)]
struct Visit {
    pip_fwd: PipId,
    pip_bwd: PipId,
    visited_fwd: bool,
    visited_bwd: bool,
    cost_fwd: f32,
    cost_bwd: f32,
}

const UNVISITED: Visit = Visit {
    pip_fwd: PipId::NONE,
    pip_bwd: PipId::NONE,
    visited_fwd: false,
    visited_bwd: false,
    cost_fwd: 0.0,
    cost_bwd: 0.0,
};

#[derive(Clone, Copy, Debug, Default)]
struct WireScore {
    delay: f32,
    cost: f32,
    togo_cost: f32,
}

#[derive(Clone, Copy, Debug)]
struct QueuedWire {
    wire: u32,
    score: WireScore,
    /// `(cost + togo_cost, randtag)` packed into one integer that orders
    /// like `total_cmp` followed by the tag.
    key: u64,
}

impl QueuedWire {
    fn new(wire: u32, score: WireScore, randtag: i32) -> Self {
        let b = (score.cost + score.togo_cost).to_bits();
        let total = if b & 0x8000_0000 != 0 {
            !b
        } else {
            b | 0x8000_0000
        };
        let key = (u64::from(total) << 32) | u64::from(randtag as u32 ^ 0x8000_0000);
        QueuedWire { wire, score, key }
    }
}

impl PartialEq for QueuedWire {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for QueuedWire {}
impl PartialOrd for QueuedWire {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for QueuedWire {
    /// Reversed, so the max-heap pops the lowest (total, randtag) first.
    fn cmp(&self, o: &Self) -> Ordering {
        o.key.cmp(&self.key)
    }
}

struct ThreadContext {
    route_nets: Vec<usize>,
    failed_nets: Vec<usize>,
    route_arcs: Vec<(usize, usize)>,
    fwd_queue: BinaryHeap<QueuedWire>,
    bwd_queue: BinaryHeap<QueuedWire>,
    processed_sinks: FxSet<WireId>,
    dirty_wires: Vec<u32>,
    bb: BoundingBox,
    rng: DeterministicRng,
    in_wire_by_loc: FxSet<WireId>,
    wire_by_loc: FxMap<(i32, i32), Vec<WireId>>,
    /// Per-wire search state, owned by this thread.
    visit: Vec<Visit>,
}

impl ThreadContext {
    fn new(visit: Vec<Visit>, bb: BoundingBox, seed: u64) -> Self {
        let mut rng = DeterministicRng::default();
        rng.seed(seed);
        ThreadContext {
            route_nets: Vec::new(),
            failed_nets: Vec::new(),
            route_arcs: Vec::new(),
            fwd_queue: BinaryHeap::new(),
            bwd_queue: BinaryHeap::new(),
            processed_sinks: FxSet::default(),
            dirty_wires: Vec::new(),
            bb,
            rng,
            in_wire_by_loc: FxSet::default(),
            wire_by_loc: FxMap::default(),
            visit,
        }
    }

    fn reset_wires(&mut self) {
        for &w in &self.dirty_wires {
            self.visit[w as usize] = UNVISITED;
        }
        self.dirty_wires.clear();
    }

    fn set_visited_fwd(&mut self, wire: u32, pip: PipId, cost: f32) {
        let v = &mut self.visit[wire as usize];
        if !v.visited_fwd && !v.visited_bwd {
            self.dirty_wires.push(wire);
        }
        v.pip_fwd = pip;
        v.visited_fwd = true;
        v.cost_fwd = cost;
    }

    fn set_visited_bwd(&mut self, wire: u32, pip: PipId, cost: f32) {
        let v = &mut self.visit[wire as usize];
        if !v.visited_fwd && !v.visited_bwd {
            self.dirty_wires.push(wire);
        }
        v.pip_bwd = pip;
        v.visited_bwd = true;
        v.cost_bwd = cost;
    }

    fn was_visited_fwd(&self, wire: u32, cost: f32) -> bool {
        let v = &self.visit[wire as usize];
        v.visited_fwd && v.cost_fwd <= cost
    }

    fn was_visited_bwd(&self, wire: u32, cost: f32) -> bool {
        let v = &self.visit[wire as usize];
        v.visited_bwd && v.cost_bwd <= cost
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArcResult {
    Success,
    RetryWithoutBb,
    Fatal,
}

fn bind_pip_internal(curr_cong: &[AtomicI32], nd: &mut PerNetData, wire: WireId, pip: PipId) {
    match nd.wires.get_mut(&wire) {
        None => {
            nd.wires.insert(wire, (pip, 1));
            curr_cong[wire.index()].fetch_add(1, Relaxed);
        }
        Some(e) => {
            assert_eq!(e.0, pip, "two uphill pips for one wire of a net");
            e.1 += 1;
        }
    }
}

fn unbind_pip_internal(curr_cong: &[AtomicI32], nd: &mut PerNetData, wire: WireId) {
    let e = nd
        .wires
        .get_mut(&wire)
        .expect("unbinding a wire the net does not use");
    e.1 -= 1;
    if e.1 == 0 {
        curr_cong[wire.index()].fetch_sub(1, Relaxed);
        nd.wires.remove(&wire);
    }
}

fn ripup_arc<A: RouteArch + ?Sized>(
    arch: &A,
    curr_cong: &[AtomicI32],
    nd: &mut PerNetData,
    slot: usize,
    phys: usize,
) {
    let ad = nd.arcs[slot][phys];
    if !ad.routed {
        return;
    }
    let src = nd.src_wire;
    let mut cursor = ad.sink_wire;
    // Release ordinary wires until reaching the actual constant source.
    while cursor != src
        && (nd.constant_value.is_none() || arch.wire_constant_value(cursor) != nd.constant_value)
    {
        let pip = nd.wires[&cursor].0;
        unbind_pip_internal(curr_cong, nd, cursor);
        cursor = arch.ctx().dev.pip(pip).src;
    }
    let ad = &mut nd.arcs[slot][phys];
    ad.routed = false;
    ad.pre_routed = false;
}

fn check_arc_routing<A: RouteArch + ?Sized>(
    arch: &A,
    curr_cong: &[AtomicI32],
    nd: &PerNetData,
    slot: usize,
    phys: usize,
) -> bool {
    let mut cursor = nd.arcs[slot][phys].sink_wire;
    while let Some(&(uh, _)) = nd.wires.get(&cursor) {
        if curr_cong[cursor.index()].load(Relaxed) != 1 {
            return false;
        }
        if uh.is_none() {
            break;
        }
        cursor = arch.ctx().dev.pip(uh).src;
    }
    cursor == nd.src_wire
        || (!nd.constant_value.is_none() && arch.wire_constant_value(cursor) == nd.constant_value)
}

/// Read-only (or internally synchronised) state shared by router threads.
struct Shared<'a, A: RouteArch + ?Sized> {
    arch: &'a A,
    cfg: &'a Router2Cfg,
    nets: &'a [Mutex<PerNetData>],
    wires: &'a [PerWire],
    hist_cong: &'a [f32],
    curr_cong: &'a [AtomicI32],
    pip_ok: &'a [bool],
    tmg: &'a TimingAnalyser,
    timing_driven: bool,
    timing_driven_ripup: bool,
    curr_cong_weight: f64,
    hot_tiles: &'a FxSet<(i32, i32)>,
    full_ripup: &'a FxSet<usize>,
}

impl<A: RouteArch + ?Sized> Shared<'_, A> {
    fn base_cost(&self, wire: WireId, pip: PipId) -> f32 {
        self.arch.pip_delay(pip).max_delay()
            + self.arch.wire_delay(wire).max_delay()
            + self.arch.delay_epsilon()
    }

    fn arc_crit(&self, tmg_port: u32) -> f32 {
        if !self.timing_driven || tmg_port == u32::MAX {
            return 0.0;
        }
        self.tmg.criticality_at(tmg_port)
    }

    fn arc_failed_slack(&self, tmg_port: u32) -> bool {
        self.timing_driven_ripup
            && tmg_port != u32::MAX
            && self.tmg.setup_slack_at(tmg_port) < 2.0 * self.arch.delay_epsilon()
    }

    fn score_wire_for_arc(
        &self,
        nd: &PerNetData,
        n_users: usize,
        wire: WireId,
        pip: PipId,
        base_cost: f32,
        crit_weight: f32,
    ) -> f32 {
        let w = wire.index();
        let mut overuse = self.curr_cong[w].load(Relaxed);
        // The fused multiply-adds below are those nextpnr's build contracts.
        let hist_cost = crit_weight.mul_add(self.hist_cong[w] - 1.0, 1.0f32);
        let mut source_uses = 0;
        if let Some(&(_, n)) = nd.wires.get(&wire) {
            overuse -= 1;
            source_uses = n;
        }
        let present_cost =
            (overuse as f64 * self.curr_cong_weight).mul_add(crit_weight as f64, 1.0f64) as f32;
        let pl = self.arch.ctx().dev.pip(pip).loc;
        let bias_cost = self.cfg.bias_cost_factor
            * (base_cost / n_users as f32)
            * (((pl.x - nd.cx).abs() + (pl.y - nd.cy).abs()) as f32 / nd.hpwl as f32);
        base_cost * hist_cost * present_cost / (source_uses as f32).mul_add(crit_weight, 1.0)
            + bias_cost
    }

    fn togo_cost(
        &self,
        nd: &PerNetData,
        wire: WireId,
        src_sink: WireId,
        bwd: bool,
        crit_weight: f32,
    ) -> f32 {
        let source_uses = nd.wires.get(&wire).map_or(0, |e| e.1);
        let est = if bwd {
            self.arch.estimate_delay(src_sink, wire)
        } else {
            self.arch.estimate_delay(wire, src_sink)
        };
        est / (source_uses as f32).mul_add(crit_weight, 1.0) + self.cfg.ipin_cost_adder
    }

    fn update_wire_by_loc(&self, t: &mut ThreadContext, nd: &PerNetData, slot: usize, phys: usize) {
        if !nd.constant_value.is_none() {
            return;
        }
        let dev = &self.arch.ctx().dev;
        let mut cursor = nd.arcs[slot][phys].sink_wire;
        if !nd.wires.contains_key(&cursor) {
            return;
        }
        while cursor != nd.src_wire {
            if t.in_wire_by_loc.insert(cursor) {
                for &dh in dev.pips_downhill(cursor) {
                    let l = dev.pip(dh).loc;
                    let v = t.wire_by_loc.entry((l.x, l.y)).or_default();
                    if v.last() != Some(&cursor) {
                        v.push(cursor);
                    }
                }
            }
            cursor = dev.pip(nd.wires[&cursor].0).src;
        }
    }

    /// Whether an arc's route passes through a tile holding an overused wire.
    fn arc_in_hot_tile(&self, nd: &PerNetData, slot: usize, phys: usize) -> bool {
        if self.hot_tiles.is_empty() {
            return false;
        }
        let dev = &self.arch.ctx().dev;
        let mut cursor = nd.arcs[slot][phys].sink_wire;
        while let Some(&(uh, _)) = nd.wires.get(&cursor) {
            let wd = &self.wires[cursor.index()];
            if wd.reserved_net == -1 && self.hot_tiles.contains(&(wd.x, wd.y)) {
                return true;
            }
            if uh.is_none() {
                break;
            }
            cursor = dev.pip(uh).src;
        }
        false
    }

    fn thread_test_wire(&self, t: &ThreadContext, w: usize) -> bool {
        let wd = &self.wires[w];
        t.bb.contains(wd.x, wd.y)
    }

    #[allow(clippy::too_many_arguments)]
    fn route_arc(
        &self,
        t: &mut ThreadContext,
        nd: &mut PerNetData,
        udata: usize,
        slot: usize,
        phys: usize,
        tmg_port: u32,
        is_bb: bool,
    ) -> Result<ArcResult> {
        let arch = self.arch;
        let dev = &arch.ctx().dev;
        let ad = nd.arcs[slot][phys];
        let const_mode = !nd.constant_value.is_none();
        let n_users = nd.users.len();
        let (src_wire, dst_wire) = (nd.src_wire, ad.sink_wire);
        if src_wire.is_none() && !const_mode {
            bail!(
                "No wire found for the source port of net '{}'.",
                arch.ctx().net_name(nd.net)
            );
        }
        if dst_wire.is_none() {
            bail!(
                "No wire found for a sink port of net '{}'.",
                arch.ctx().net_name(nd.net)
            );
        }
        let src_idx = src_wire.0;
        let dst_idx = dst_wire.0;
        let crit = self.arc_crit(tmg_port);
        let crit_weight = cmax(self.cfg.crit_floor, 1.0 - crit.powi(2));
        if t.processed_sinks.contains(&dst_wire) {
            return Ok(ArcResult::Success);
        }
        let mut mode = if n_users < 4 || nd.wires.is_empty() || crit > 0.95 {
            1
        } else {
            0
        };
        let mut midpoint: Option<u32> = None;
        let mut best_midpoint_cost = 0.0f32;
        let udata_i = udata as i32;
        while mode < 2 {
            t.fwd_queue.clear();
            t.bwd_queue.clear();
            t.reset_wires();
            let seed_fwd = |t: &mut ThreadContext, wire: WireId| {
                let score = WireScore {
                    delay: 0.0,
                    cost: 0.0,
                    togo_cost: self.togo_cost(nd, wire, dst_wire, false, crit_weight),
                };
                t.fwd_queue.push(QueuedWire::new(wire.0, score, 0));
                t.set_visited_fwd(wire.0, PipId::NONE, 0.0);
            };
            let dd = self.wires[dst_idx as usize];
            for dy in -self.cfg.bb_margin_y..=self.cfg.bb_margin_y {
                for dx in -self.cfg.bb_margin_x..=self.cfg.bb_margin_x {
                    let key = (dd.x + dx, dd.y + dy);
                    let n = t.wire_by_loc.get(&key).map_or(0, Vec::len);
                    // nextpnr's pool iterates newest first.
                    for k in (0..n).rev() {
                        let w = t.wire_by_loc[&key][k];
                        seed_fwd(t, w);
                    }
                }
            }
            if mode == 0 && t.fwd_queue.len() < 4 {
                mode += 1;
                continue;
            }
            if !const_mode {
                if mode == 1 {
                    seed_fwd(t, src_wire);
                } else {
                    t.set_visited_fwd(src_idx, PipId::NONE, 0.0);
                }
            }
            let score = WireScore {
                delay: 0.0,
                cost: 0.0,
                togo_cost: self.togo_cost(nd, dst_wire, src_wire, true, crit_weight),
            };
            t.bwd_queue.push(QueuedWire::new(dst_idx, score, 0));
            t.set_visited_bwd(dst_idx, PipId::NONE, 0.0);

            let mut toexplore: i64 =
                25000 * ((ad.bb.x1 - ad.bb.x0) + (ad.bb.y1 - ad.bb.y0)).max(1) as i64;
            let mut iter: i64 = 0;
            while (if mode == 0 {
                !t.fwd_queue.is_empty() && !t.bwd_queue.is_empty()
            } else {
                !t.fwd_queue.is_empty() || !t.bwd_queue.is_empty()
            }) && ((!is_bb && midpoint.is_none()) || iter < toexplore)
            {
                iter += 1;
                if !const_mode && let Some(curr) = t.fwd_queue.pop() {
                    if t.was_visited_bwd(curr.wire, f32::MAX) {
                        midpoint = Some(curr.wire);
                        break;
                    }
                    for &dh in dev.pips_downhill(WireId(curr.wire)) {
                        let pi = dev.pip(dh);
                        if is_bb && !nd.bb.contains(pi.loc.x, pi.loc.y) {
                            continue;
                        }
                        let next = pi.dst;
                        let ni = next.index();
                        let nwd = &self.wires[ni];
                        if nwd.unavailable
                            || (nwd.reserved_net != -1 && nwd.reserved_net != udata_i)
                        {
                            continue;
                        }
                        if nd.wires.get(&next).is_some_and(|e| e.0 != dh) {
                            continue;
                        }
                        if !self.thread_test_wire(t, ni) {
                            continue;
                        }
                        let base = self.base_cost(next, dh);
                        let delay = curr.score.delay + base;
                        // The visited test is cheaper than the arch's pip rules.
                        if t.was_visited_fwd(next.0, delay) {
                            continue;
                        }
                        if !self.pip_ok[dh.index()] || !arch.check_pip_avail_for_net(dh, nd.net) {
                            continue;
                        }
                        let next_score = WireScore {
                            delay,
                            cost: curr.score.cost
                                + self.score_wire_for_arc(nd, n_users, next, dh, base, crit_weight),
                            togo_cost: self.cfg.estimate_weight
                                * self.togo_cost(nd, next, dst_wire, false, crit_weight),
                        };
                        t.set_visited_fwd(next.0, dh, delay);
                        let randtag = t.rng.rng();
                        t.fwd_queue
                            .push(QueuedWire::new(next.0, next_score, randtag));
                    }
                }
                if let Some(curr) = t.bwd_queue.pop() {
                    let cw = WireId(curr.wire);
                    if const_mode && arch.wire_constant_value(cw) == nd.constant_value {
                        if midpoint.is_none() {
                            midpoint = Some(curr.wire);
                            best_midpoint_cost = curr.score.cost;
                            if self.curr_cong_weight >= 10.0 {
                                // Try harder to avoid endless iterations when constants conflict.
                                toexplore = iter + (curr.score.cost as i32).min(200) as i64;
                            } else {
                                break;
                            }
                        } else if curr.score.cost < best_midpoint_cost {
                            midpoint = Some(curr.wire);
                            best_midpoint_cost = curr.score.cost;
                        }
                    } else if t.was_visited_fwd(curr.wire, f32::MAX) {
                        midpoint = Some(curr.wire);
                        break;
                    }
                    let bound_pip = nd.wires.get(&cw).map_or(PipId::NONE, |e| e.0);
                    for &uh in dev.pips_uphill(cw) {
                        if bound_pip.is_some() && bound_pip != uh {
                            continue;
                        }
                        let pi = dev.pip(uh);
                        if is_bb && !nd.bb.contains(pi.loc.x, pi.loc.y) {
                            continue;
                        }
                        let next = pi.src;
                        let ni = next.index();
                        let nwd = &self.wires[ni];
                        if nwd.unavailable
                            || (nwd.reserved_net != -1 && nwd.reserved_net != udata_i)
                        {
                            continue;
                        }
                        if !self.thread_test_wire(t, ni) {
                            continue;
                        }
                        let base = self.base_cost(next, uh);
                        let delay = curr.score.delay + base;
                        // The visited test is cheaper than the arch's pip rules.
                        if t.was_visited_bwd(next.0, delay) {
                            continue;
                        }
                        if !self.pip_ok[uh.index()] || !arch.check_pip_avail_for_net(uh, nd.net) {
                            continue;
                        }
                        let next_score = WireScore {
                            delay,
                            cost: curr.score.cost
                                + self.score_wire_for_arc(nd, n_users, next, uh, base, crit_weight),
                            togo_cost: if const_mode {
                                0.0
                            } else {
                                self.cfg.estimate_weight
                                    * self.togo_cost(nd, next, src_wire, true, crit_weight)
                            },
                        };
                        t.set_visited_bwd(next.0, uh, delay);
                        let randtag = t.rng.rng();
                        t.bwd_queue
                            .push(QueuedWire::new(next.0, next_score, randtag));
                    }
                }
            }
            if midpoint.is_some() {
                break;
            }
            mode += 1;
        }
        let mut result = ArcResult::Success;
        if let Some(mid) = midpoint {
            if const_mode {
                bind_pip_internal(self.curr_cong, nd, WireId(mid), PipId::NONE);
            } else {
                let mut cursor_bwd = mid;
                while t.was_visited_fwd(cursor_bwd, f32::MAX) {
                    let pip = t.visit[cursor_bwd as usize].pip_fwd;
                    if pip.is_none() && cursor_bwd != src_idx {
                        break;
                    }
                    bind_pip_internal(self.curr_cong, nd, WireId(cursor_bwd), pip);
                    if pip.is_none() {
                        break;
                    }
                    cursor_bwd = dev.pip(pip).src.0;
                }
                while cursor_bwd != src_idx {
                    // Tack onto existing routing.
                    let Some(&(pip, _)) = nd.wires.get(&WireId(cursor_bwd)) else {
                        break;
                    };
                    bind_pip_internal(self.curr_cong, nd, WireId(cursor_bwd), pip);
                    if pip.is_none() {
                        break;
                    }
                    cursor_bwd = dev.pip(pip).src.0;
                }
                assert_eq!(cursor_bwd, src_idx, "route does not reach the source");
            }
            let mut cursor_fwd = mid;
            while t.was_visited_bwd(cursor_fwd, f32::MAX) {
                let pip = t.visit[cursor_fwd as usize].pip_bwd;
                if pip.is_none() {
                    break;
                }
                cursor_fwd = dev.pip(pip).dst.0;
                bind_pip_internal(self.curr_cong, nd, WireId(cursor_fwd), pip);
            }
            assert_eq!(cursor_fwd, dst_idx, "route does not reach the sink");
            nd.arcs[slot][phys].routed = true;
            self.update_wire_by_loc(t, nd, slot, phys);
            t.processed_sinks.insert(dst_wire);
        } else {
            result = ArcResult::RetryWithoutBb;
        }
        t.reset_wires();
        Ok(result)
    }

    /// Route the unrouted arcs of a net. `Ok(false)` marks a failure to retry
    /// single-threaded.
    fn route_net(&self, t: &mut ThreadContext, udata: usize, is_mt: bool) -> Result<bool> {
        let start = Instant::now();
        let mut guard = self.nets[udata].lock().unwrap();
        let nd = &mut *guard;
        if !nd.has_driver {
            return Ok(true);
        }
        let mut have_failures = false;
        t.processed_sinks.clear();
        t.route_arcs.clear();
        t.wire_by_loc.clear();
        t.in_wire_by_loc.clear();
        let failed_slack = nd.users.iter().any(|u| self.arc_failed_slack(u.2));
        let rip_all = self.full_ripup.contains(&udata);
        for k in 0..nd.users.len() {
            let slot = nd.users[k].0;
            for j in 0..nd.arcs[slot].len() {
                // Pre-routed arcs may hold wires that nothing can bind again.
                // Timing-critical arcs are left in place: forced back in, they detour.
                let forced = !nd.arcs[slot][j].pre_routed
                    && self.arc_crit(nd.users[k].2) < self.cfg.forced_ripup_max_crit
                    && (rip_all || self.arc_in_hot_tile(nd, slot, j));
                if !failed_slack
                    && !forced
                    && check_arc_routing(self.arch, self.curr_cong, nd, slot, j)
                {
                    self.update_wire_by_loc(t, nd, slot, j);
                    continue;
                }
                ripup_arc(self.arch, self.curr_cong, nd, slot, j);
                t.route_arcs.push((k, j));
            }
        }
        let mut arcs = std::mem::take(&mut t.route_arcs);
        arcs.sort_by(|a, b| {
            let (ca, cb) = (
                self.arc_crit(nd.users[a.0].2),
                self.arc_crit(nd.users[b.0].2),
            );
            cb.partial_cmp(&ca).unwrap_or(Ordering::Equal)
        });
        for &(k, j) in &arcs {
            let (slot, _, port) = nd.users[k];
            let res = match self.route_arc(t, nd, udata, slot, j, port, true) {
                Ok(r) => r,
                Err(_) if is_mt => ArcResult::Fatal,
                Err(e) => return Err(e),
            };
            match res {
                ArcResult::Fatal => {
                    t.route_arcs = arcs;
                    return Ok(false);
                }
                ArcResult::RetryWithoutBb if is_mt => have_failures = true,
                ArcResult::RetryWithoutBb => {
                    if self.route_arc(t, nd, udata, slot, j, port, false)? != ArcResult::Success {
                        let ctx = self.arch.ctx();
                        return Err(crate::pnr::FailureKind::Arc.error(format_args!(
                            "Failed to route arc {}.{} of net '{}', from {} to {}.",
                            slot,
                            j,
                            ctx.net_name(nd.net),
                            if nd.src_wire.is_some() {
                                ctx.wire_name(nd.src_wire)
                            } else {
                                ""
                            },
                            ctx.wire_name(nd.arcs[slot][j].sink_wire)
                        )));
                    }
                }
                ArcResult::Success => {}
            }
        }
        t.route_arcs = arcs;
        if self.cfg.perf_profile {
            nd.total_route_us += start.elapsed().as_micros() as u64;
        }
        Ok(!have_failures)
    }
}

struct Router2<'r, A: RouteArch + ?Sized> {
    arch: &'r mut A,
    cfg: &'r Router2Cfg,
    tmg: TimingAnalyser,
    nets: Vec<Mutex<PerNetData>>,
    nets_by_udata: Vec<NetIdx>,
    wires: Vec<PerWire>,
    hist_cong: Vec<f32>,
    curr_cong: Vec<AtomicI32>,
    pip_ok: Vec<bool>,
    visit_pool: Vec<Vec<Visit>>,
    timing_driven: bool,
    timing_driven_ripup: bool,
    curr_cong_weight: f64,
    hist_cong_weight: f64,
    total_wire_use: i32,
    overused_wires: i32,
    total_wire_overuse: i32,
    route_queue: Vec<usize>,
    failed_nets: BTreeSet<usize>,
    arch_fail: u32,
    mid_x: i32,
    mid_y: i32,
    stamp: Vec<u32>,
    epoch: u32,
    /// Tiles holding an overused wire, during the endgame.
    hot_tiles: FxSet<(i32, i32)>,
    /// Endgame iterations each wire has been overused in.
    overuse_count: Vec<u32>,
    /// Nets to rip up entirely in the next iteration.
    full_ripup: FxSet<usize>,
}

impl<'r, A: RouteArch + ?Sized> Router2<'r, A> {
    fn new(arch: &'r mut A, cfg: &'r Router2Cfg, tmg: TimingAnalyser) -> Self {
        Router2 {
            arch,
            cfg,
            tmg,
            nets: Vec::new(),
            nets_by_udata: Vec::new(),
            wires: Vec::new(),
            hist_cong: Vec::new(),
            curr_cong: Vec::new(),
            pip_ok: Vec::new(),
            visit_pool: Vec::new(),
            timing_driven: false,
            timing_driven_ripup: false,
            curr_cong_weight: 0.0,
            hist_cong_weight: 0.0,
            total_wire_use: 0,
            overused_wires: 0,
            total_wire_overuse: 0,
            route_queue: Vec::new(),
            failed_nets: BTreeSet::new(),
            arch_fail: 0,
            mid_x: 0,
            mid_y: 0,
            stamp: Vec::new(),
            epoch: 0,
            hot_tiles: FxSet::default(),
            overuse_count: Vec::new(),
            full_ripup: FxSet::default(),
        }
    }

    fn shared(&self) -> Shared<'_, A> {
        Shared {
            arch: &*self.arch,
            cfg: self.cfg,
            nets: &self.nets,
            wires: &self.wires,
            hist_cong: &self.hist_cong,
            curr_cong: &self.curr_cong,
            pip_ok: &self.pip_ok,
            tmg: &self.tmg,
            timing_driven: self.timing_driven,
            timing_driven_ripup: self.timing_driven_ripup,
            curr_cong_weight: self.curr_cong_weight,
            hot_tiles: &self.hot_tiles,
            full_ripup: &self.full_ripup,
        }
    }

    fn setup_nets(&mut self) -> Result<()> {
        let net_list = self.arch.ctx().net_list();
        let (grid_x, grid_y) = (self.arch.ctx().dev.grid_x, self.arch.ctx().dev.grid_y);
        for (i, &n) in net_list.iter().enumerate() {
            self.arch.ctx_mut().net_mut(n).udata = i as i32;
        }
        let arch = &*self.arch;
        let ctx = arch.ctx();
        for (i, &n) in net_list.iter().enumerate() {
            let ni = ctx.net(n);
            let mut nd = PerNetData {
                net: n,
                src_wire: WireId::NONE,
                wires: FxMap::default(),
                arcs: vec![Vec::new(); ni.users.capacity()],
                users: Vec::new(),
                bb: BoundingBox::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN),
                cx: 0,
                cy: 0,
                hpwl: 0,
                total_route_us: 0,
                max_crit: 0.0,
                fail_count: 0,
                has_driver: ni.driver.is_some(),
                constant_value: ni.constant_value,
            };
            let loc_of = |p: PortRef| -> Result<(i32, i32)> {
                let bel = ctx.cell(p.cell).bel;
                if bel.is_none() {
                    bail!("cell '{}' is not placed", ctx.cell_name(p.cell));
                }
                let l = ctx.bel_location(bel);
                Ok((l.x, l.y))
            };
            if let Some(d) = ni.driver {
                let (x, y) = loc_of(d)?;
                nd.cx += x;
                nd.cy += y;
            }
            for (slot, &usr) in ni.users.iter() {
                let mut src_wire = arch.net_source_wire(n);
                for dst_wire in arch.net_sink_wires(usr) {
                    nd.src_wire = src_wire;
                    if ni.driver.is_none() {
                        src_wire = dst_wire;
                    }
                    if ni.driver.is_none() && dst_wire.is_none() {
                        continue;
                    }
                    if src_wire.is_none() {
                        let d = ni.driver.unwrap();
                        bail!(
                            "No wire found for port {} on source cell {}.",
                            ctx.s(d.port),
                            ctx.cell_name(d.cell)
                        );
                    }
                    if dst_wire.is_none() {
                        bail!(
                            "No wire found for port {} on destination cell {}.",
                            ctx.s(usr.port),
                            ctx.cell_name(usr.cell)
                        );
                    }
                    let bb = arch.route_bounding_box(src_wire, dst_wire);
                    nd.arcs[slot].push(PerArcData {
                        sink_wire: dst_wire,
                        bb,
                        routed: false,
                        pre_routed: false,
                    });
                    nd.bb.x0 = nd.bb.x0.min(bb.x0);
                    nd.bb.x1 = nd.bb.x1.max(bb.x1);
                    nd.bb.y0 = nd.bb.y0.min(bb.y0);
                    nd.bb.y1 = nd.bb.y1.max(bb.y1);
                }
                let (x, y) = loc_of(usr)?;
                nd.cx += x;
                nd.cy += y;
                let tmg_port = self
                    .tmg
                    .port_idx(CellPortKey::from(usr))
                    .unwrap_or(u32::MAX);
                nd.users.push((slot, usr, tmg_port));
            }
            // A net with no routing arcs keeps the sentinel bounds; normalise them.
            if nd.bb.x0 > nd.bb.x1 {
                nd.bb = BoundingBox::default();
            }
            nd.hpwl = ((nd.bb.y1 - nd.bb.y0).abs() + (nd.bb.x1 - nd.bb.x0).abs()).max(1);
            nd.cx /= ni.users.len() as i32 + 1;
            nd.cy /= ni.users.len() as i32 + 1;
            nd.bb.x0 = (nd.bb.x0 - self.cfg.bb_margin_x).max(0);
            nd.bb.y0 = (nd.bb.y0 - self.cfg.bb_margin_y).max(0);
            nd.bb.x1 = (nd.bb.x1 + self.cfg.bb_margin_x).min(grid_x);
            nd.bb.y1 = (nd.bb.y1 + self.cfg.bb_margin_y).min(grid_y);
            debug_assert_eq!(i, self.nets.len());
            self.nets.push(Mutex::new(nd));
            self.nets_by_udata.push(n);
        }
        Ok(())
    }

    fn setup_wires(&mut self) {
        let arch = &*self.arch;
        let ctx = arch.ctx();
        let n = ctx.dev.wires.len();
        self.wires = Vec::with_capacity(n);
        self.curr_cong = (0..n).map(|_| AtomicI32::new(0)).collect();
        self.hist_cong = vec![1.0; n];
        for w in 0..n {
            let wire = WireId(w as u32);
            let mut pwd = PerWire {
                x: 0,
                y: 0,
                unavailable: false,
                reserved_net: -1,
                reservation_blocked: false,
            };
            if let Some(bound) = ctx.bound_wire_net(wire)
                && let Some(pm) = ctx.net(bound).wires.get(&wire)
            {
                let udata = ctx.net(bound).udata as usize;
                self.nets[udata]
                    .get_mut()
                    .unwrap()
                    .wires
                    .insert(wire, (pm.pip, 0));
                *self.curr_cong[w].get_mut() = 1;
                if pm.strength == Strength::Placer {
                    pwd.reserved_net = udata as i32;
                } else if pm.strength > Strength::Placer {
                    pwd.unavailable = true;
                }
            }
            let l = arch.route_bounding_box(wire, wire);
            pwd.x = (l.x0 + l.x1) / 2;
            pwd.y = (l.y0 + l.y1) / 2;
            self.wires.push(pwd);
        }
        self.pip_ok = (0..ctx.dev.pips.len())
            .map(|p| arch.pip_static_avail(PipId(p as u32)))
            .collect();
        for nm in &mut self.nets {
            let nd = nm.get_mut().unwrap();
            for k in 0..nd.users.len() {
                let slot = nd.users[k].0;
                for j in 0..nd.arcs[slot].len() {
                    if check_arc_routing(arch, &self.curr_cong, nd, slot, j) {
                        // record_prerouted_net
                        nd.arcs[slot][j].routed = true;
                        nd.arcs[slot][j].pre_routed = true;
                        let mut cursor = nd.arcs[slot][j].sink_wire;
                        while cursor != nd.src_wire {
                            let pip = nd.wires[&cursor].0;
                            bind_pip_internal(&self.curr_cong, nd, cursor, pip);
                            cursor = ctx.dev.pip(pip).src;
                        }
                    }
                }
            }
        }
    }

    fn pip_avail(&self, pip: PipId) -> bool {
        self.pip_ok[pip.index()] && self.arch.check_pip_avail(pip)
    }

    /// Whether a wire leads to no sink of `net`.
    fn is_wire_unusable(
        &self,
        wire: WireId,
        udata: i32,
        sinks: &FxSet<WireId>,
        depth: i32,
    ) -> bool {
        if depth > 7 {
            return false;
        }
        let rn = self.wires[wire.index()].reserved_net;
        if rn != -1 && rn != udata {
            return true;
        }
        if sinks.contains(&wire) {
            return false;
        }
        let dev = &self.arch.ctx().dev;
        for &p in dev.pips_downhill(wire) {
            if self.pip_avail(p) && !self.is_wire_unusable(dev.pip(p).dst, udata, sinks, depth + 1)
            {
                return false;
            }
        }
        true
    }

    /// Whether no source of `net` can drive a wire.
    fn is_wire_undriveable(&self, wire: WireId, net: NetIdx, udata: i32, depth: i32) -> bool {
        if depth > 7 {
            return false;
        }
        let wd = &self.wires[wire.index()];
        if wd.unavailable || (wd.reserved_net != -1 && wd.reserved_net != udata) {
            return true;
        }
        let ctx = self.arch.ctx();
        let drv_bel = ctx.net(net).driver.map(|d| ctx.cell(d.cell).bel);
        for bp in &ctx.dev.wire(wire).bel_pins {
            if drv_bel.is_none_or(|b| b == bp.bel)
                && ctx.dev.bel_pin_type(bp.bel, bp.pin) != Some(PortType::In)
            {
                return false;
            }
        }
        for &p in ctx.dev.pips_uphill(wire) {
            if self.pip_avail(p)
                && !self.is_wire_undriveable(ctx.dev.pip(p).src, net, udata, depth + 1)
            {
                return false;
            }
        }
        true
    }

    fn conflicting_reservation(&mut self, w: usize, udata: i32, what: &str) -> bool {
        let ctx = self.arch.ctx();
        let other = self.nets_by_udata[self.wires[w].reserved_net as usize];
        let net = self.nets_by_udata[udata as usize];
        self.arch.log_warning(&format!(
            "dropping conflicting reservation of {what} wire '{}' for nets '{}' and '{}'; leaving it unreserved for ordinary negotiated-congestion routing\n",
            ctx.wire_name(WireId(w as u32)),
            ctx.net_name(other),
            ctx.net_name(net)
        ));
        self.wires[w].reserved_net = -1;
        self.wires[w].reservation_blocked = true;
        true
    }

    fn reserve_driver_wires_for_arc(
        &mut self,
        net: NetIdx,
        udata: i32,
        sinks: &FxSet<WireId>,
    ) -> bool {
        let mut did_something = false;
        let src = self.arch.net_source_wire(net);
        if sinks.contains(&src) || sinks.is_empty() {
            return false;
        }
        let mut cursor = src;
        loop {
            let w = cursor.index();
            if self.wires[w].reservation_blocked {
                break;
            }
            let rn = self.wires[w].reserved_net;
            if rn != -1 && rn != udata {
                did_something |= self.conflicting_reservation(w, udata, "driver output path");
                break;
            }
            did_something |= rn != udata;
            self.wires[w].reserved_net = udata;
            let mut next = WireId::NONE;
            let mut done = false;
            let dev = &self.arch.ctx().dev;
            for &dh in dev.pips_downhill(cursor) {
                let wn = dev.pip(dh).dst;
                if self.is_wire_unusable(wn, udata, sinks, 0) {
                    continue;
                }
                if next.is_some() || sinks.contains(&wn) {
                    done = true;
                    break;
                }
                next = wn;
            }
            if done || next.is_none() {
                break;
            }
            cursor = next;
        }
        did_something
    }

    fn reserve_sink_wires_for_arc(&mut self, net: NetIdx, udata: i32, usr: PortRef) -> bool {
        let mut did_something = false;
        let src = self.arch.net_source_wire(net);
        for sink in self.arch.net_sink_wires(usr) {
            let mut cursor = sink;
            loop {
                let w = cursor.index();
                if self.wires[w].reservation_blocked {
                    break;
                }
                let rn = self.wires[w].reserved_net;
                if rn != -1 && rn != udata {
                    did_something |= self.conflicting_reservation(w, udata, "sink input path");
                    break;
                }
                did_something |= rn != udata;
                self.wires[w].reserved_net = udata;
                if cursor == src {
                    break;
                }
                let mut next = WireId::NONE;
                let mut done = false;
                let dev = &self.arch.ctx().dev;
                for &uh in dev.pips_uphill(cursor) {
                    let wn = dev.pip(uh).src;
                    if self.is_wire_undriveable(wn, net, udata, 0) {
                        continue;
                    }
                    if next.is_some() {
                        done = true;
                        break;
                    }
                    next = wn;
                }
                if done || next.is_none() {
                    break;
                }
                cursor = next;
            }
        }
        did_something
    }

    fn find_all_reserved_wires(&mut self) {
        let ctx = self.arch.ctx();
        let skip: Vec<Option<Id>> = vec![
            ctx.ids.lookup("$PACKER_GND_NET"),
            ctx.ids.lookup("$PACKER_VCC_NET"),
        ];
        loop {
            let mut did_something = false;
            for udata in 0..self.nets_by_udata.len() {
                let net = self.nets_by_udata[udata];
                let ctx = self.arch.ctx();
                // Packed constant nets would claim corridors by net order alone.
                if skip.contains(&Some(ctx.net(net).name)) {
                    continue;
                }
                if self.arch.net_source_wire(net).is_none() {
                    continue;
                }
                let users: Vec<PortRef> = ctx.net(net).users.iter().map(|(_, u)| *u).collect();
                let mut sinks = FxSet::default();
                for &u in &users {
                    sinks.extend(self.arch.net_sink_wires(u));
                }
                did_something |= self.reserve_driver_wires_for_arc(net, udata as i32, &sinks);
                for &u in &users {
                    did_something |= self.reserve_sink_wires_for_arc(net, udata as i32, u);
                }
            }
            if !did_something {
                break;
            }
        }
    }

    fn partition_nets(&mut self) {
        let mut cxs: BTreeMap<i32, i32> = BTreeMap::new();
        let mut cys: BTreeMap<i32, i32> = BTreeMap::new();
        for nm in &mut self.nets {
            let n = nm.get_mut().unwrap();
            if n.cx != -1 {
                *cxs.entry(n.cx).or_default() += 1;
            }
            if n.cy != -1 {
                *cys.entry(n.cy).or_default() += 1;
            }
        }
        let halfway = self.nets.len() as i32 / 2;
        let (mut ax, mut ay) = (0, 0);
        for (&k, &v) in &cxs {
            if ax < halfway && ax + v >= halfway {
                self.mid_x = k;
            }
            ax += v;
        }
        for (&k, &v) in &cys {
            if ay < halfway && ay + v >= halfway {
                self.mid_y = k;
            }
            ay += v;
        }
    }

    fn do_route(&mut self, rng: &mut DeterministicRng) -> Result<()> {
        let n_wires = self.wires.len();
        let take_visit =
            |pool: &mut Vec<Vec<Visit>>| pool.pop().unwrap_or_else(|| vec![UNVISITED; n_wires]);
        if self.route_queue.len() < 200 {
            let mut st = ThreadContext::new(
                take_visit(&mut self.visit_pool),
                BoundingBox::new(0, 0, i32::MAX, i32::MAX),
                rng.rng64(),
            );
            let queue = std::mem::take(&mut self.route_queue);
            let res = {
                let sh = self.shared();
                let ctx = self.arch.ctx();
                queue.iter().try_for_each(|&n| {
                    ctx.check_deadline()?;
                    sh.route_net(&mut st, n, false).map(|_| ())
                })
            };
            self.route_queue = queue;
            self.visit_pool.push(st.visit);
            return res;
        }
        const NQ: usize = 4;
        const NV: usize = 2;
        const NH: usize = 2;
        const N: usize = NQ + NV + NH;
        let (mx, my) = (self.mid_x, self.mid_y);
        let max = i32::MAX;
        let bbs = [
            BoundingBox::new(0, 0, mx, my),
            BoundingBox::new(mx + 1, 0, max, my),
            BoundingBox::new(0, my + 1, mx, max),
            BoundingBox::new(mx + 1, my + 1, max, max),
            BoundingBox::new(0, 0, max, my),
            BoundingBox::new(0, my + 1, max, max),
            BoundingBox::new(0, 0, mx, max),
            BoundingBox::new(mx + 1, 0, max, max),
            BoundingBox::new(0, 0, max, max),
        ];
        let mut tcs: Vec<ThreadContext> = bbs
            .iter()
            .map(|&bb| ThreadContext::new(take_visit(&mut self.visit_pool), bb, rng.rng64()))
            .collect();
        for &n in &self.route_queue {
            // A thread reads and writes congestion only inside its partition,
            // so a net whose current route leaves the partition (ripping it up
            // touches those wires) is binned by the extent of that route too.
            // Otherwise threaded routing depends on thread timing.
            let mut b = self.nets[n].get_mut().unwrap().bb;
            for w in self.nets[n].get_mut().unwrap().wires.keys() {
                let wd = &self.wires[w.index()];
                b.x0 = b.x0.min(wd.x);
                b.x1 = b.x1.max(wd.x);
                b.y0 = b.y0.min(wd.y);
                b.y1 = b.y1.max(wd.y);
            }
            let bin = if b.x0 < mx && b.x1 < mx && b.y0 < my && b.y1 < my {
                0
            } else if b.x0 >= mx && b.x1 >= mx && b.y0 < my && b.y1 < my {
                1
            } else if b.x0 < mx && b.x1 < mx && b.y0 >= my && b.y1 >= my {
                2
            } else if b.x0 >= mx && b.x1 >= mx && b.y0 >= my && b.y1 >= my {
                3
            } else if b.y0 < my && b.y1 < my {
                NQ
            } else if b.y0 >= my && b.y1 >= my {
                NQ + 1
            } else if b.x0 < mx && b.x1 < mx {
                NQ + NV
            } else if b.x0 >= mx && b.x1 >= mx {
                NQ + NV + 1
            } else {
                N
            };
            tcs[bin].route_nets.push(n);
        }
        let res = {
            let sh = self.shared();
            let threads = self.cfg.threads;
            let run = |t: &mut ThreadContext| {
                let nets = std::mem::take(&mut t.route_nets);
                for &n in &nets {
                    // Errors only occur single-threaded.
                    if !sh.route_net(t, n, true).unwrap_or(false) {
                        t.failed_nets.push(n);
                    }
                }
                t.route_nets = nets;
            };
            let run = &run;
            for range in [0..NQ, NQ..NQ + NV, NQ + NV..N] {
                if threads {
                    std::thread::scope(|s| {
                        for t in &mut tcs[range] {
                            crate::parallel::spawn(s, move || run(t));
                        }
                    });
                } else {
                    for t in &mut tcs[range] {
                        run(t);
                    }
                }
            }
            let (parts, last) = tcs.split_at_mut(N);
            let st = &mut last[0];
            let mut res = Ok(());
            for &n in &st.route_nets.clone() {
                if let Err(e) = sh.route_net(st, n, false) {
                    res = Err(e);
                    break;
                }
            }
            if res.is_ok() {
                'outer: for p in parts.iter() {
                    for &n in &p.failed_nets {
                        if let Err(e) = sh.route_net(st, n, false) {
                            res = Err(e);
                            break 'outer;
                        }
                    }
                }
            }
            res
        };
        self.visit_pool.extend(tcs.into_iter().map(|t| t.visit));
        res
    }

    fn get_route_delay(&self, nd: &PerNetData, slot: usize, phys: usize) -> f32 {
        if !nd.constant_value.is_none() {
            return 0.0;
        }
        let mut cursor = nd.arcs[slot][phys].sink_wire;
        if cursor.is_none() || nd.src_wire.is_none() {
            return 0.0;
        }
        let dev = &self.arch.ctx().dev;
        let mut delay = 0.0f32;
        loop {
            delay += self.arch.wire_delay(cursor).max_delay();
            let Some(&(pip, _)) = nd.wires.get(&cursor) else {
                break;
            };
            if pip.is_none() {
                break;
            }
            delay += self.arch.pip_delay(pip).max_delay();
            cursor = dev.pip(pip).src;
        }
        debug_assert_eq!(cursor, nd.src_wire);
        delay
    }

    fn update_route_delays(&mut self) {
        for qi in 0..self.route_queue.len() {
            let n = self.route_queue[qi];
            let nd = self.nets[n].lock().unwrap();
            let mut updates = Vec::with_capacity(nd.users.len());
            for &(slot, _, port) in &nd.users {
                let mut d = 0.0f32;
                for j in 0..nd.arcs[slot].len() {
                    d = cmax(d, self.get_route_delay(&nd, slot, j));
                }
                updates.push((port, d));
            }
            drop(nd);
            for (port, d) in updates {
                if port != u32::MAX {
                    self.tmg.set_route_delay_at(port, DelayPair::new(d));
                }
            }
        }
    }

    fn update_congestion(&mut self) {
        self.total_wire_overuse = 0;
        self.overused_wires = 0;
        self.total_wire_use = 0;
        self.failed_nets.clear();
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.epoch = 1;
        }
        for i in 0..self.nets.len() {
            let nd = self.nets[i].get_mut().unwrap();
            for &w in nd.wires.keys() {
                self.total_wire_use += 1;
                let wi = w.index();
                let cc = *self.curr_cong[wi].get_mut();
                if cc > 1 {
                    if self.stamp[wi] == self.epoch {
                        self.total_wire_overuse += 1;
                    } else {
                        if self.curr_cong_weight > 0.0 {
                            let h = ((cc - 1) as f64)
                                .mul_add(self.hist_cong_weight, self.hist_cong[wi] as f64);
                            self.hist_cong[wi] = h.min(1e9) as f32;
                        }
                        self.stamp[wi] = self.epoch;
                        self.overused_wires += 1;
                    }
                    self.failed_nets.insert(i);
                }
            }
        }
        for &n in &self.failed_nets {
            let nd = self.nets[n].get_mut().unwrap();
            nd.fail_count += 1;
            if nd.fail_count % 3 == 0 {
                self.arch.expand_bounding_box(&mut nd.bb);
            }
        }
    }

    /// Router2 reroutes only arcs that sit on an overused wire, so a legal
    /// net occupying the wire a loser needs never moves, and in a full
    /// neighbourhood the conflict just hops to the next wire each iteration.
    /// In the endgame, queue every net with an arc through a tile holding an
    /// overused wire (those arcs are ripped up in `route_net`), and rip up
    /// small nets whose conflicts persist entirely, so they get a new tree.
    fn queue_neighbour_ripups(&mut self) {
        self.hot_tiles.clear();
        self.full_ripup.clear();
        if self.overused_wires == 0 || self.overused_wires as u32 >= self.cfg.neighbour_ripup {
            return;
        }
        if self.overuse_count.len() != self.wires.len() {
            self.overuse_count = vec![0; self.wires.len()];
        }
        for (w, c) in self.curr_cong.iter_mut().enumerate() {
            if *c.get_mut() > 1 {
                self.overuse_count[w] += 1;
                self.hot_tiles.insert((self.wires[w].x, self.wires[w].y));
            }
        }
        for i in 0..self.nets.len() {
            let nd = self.nets[i].get_mut().unwrap();
            if !nd.constant_value.is_none() || !nd.has_driver {
                continue;
            }
            if self.cfg.full_ripup_after > 0
                && nd.users.len() <= self.cfg.full_ripup_max_users
                && nd.wires.keys().any(|w| {
                    self.overuse_count[w.index()] >= self.cfg.full_ripup_after
                        && self.curr_cong[w.index()].load(Relaxed) > 1
                })
            {
                self.full_ripup.insert(i);
            }
            if !self.failed_nets.contains(&i)
                && nd.wires.keys().any(|w| {
                    let wd = &self.wires[w.index()];
                    wd.reserved_net == -1 && self.hot_tiles.contains(&(wd.x, wd.y))
                })
            {
                self.route_queue.push(i);
            }
        }
    }

    fn save_placement_heat(&self) {
        if self.arch.ctx().env.get("AGRV2K_ROUTING_HEAT_READ_ONLY") == Some("1") {
            return;
        }
        let Some(path) = self.arch.ctx().env.get("AGRV2K_ROUTING_HEAT") else {
            return;
        };
        let usage: Vec<_> = self
            .curr_cong
            .iter()
            .map(|count| count.load(Relaxed))
            .collect();
        let mut nets = BTreeMap::new();
        let mut unfinished = 0;
        for net in &self.nets {
            let data = net.lock().unwrap();
            let conflicts: f64 = data
                .wires
                .keys()
                .map(|w| f64::from((usage[w.index()] - 1).max(0)))
                .sum();
            if conflicts > 0.0 {
                nets.insert(self.arch.ctx().net_name(data.net).to_string(), conflicts);
            }
            unfinished += data
                .arcs
                .iter()
                .flatten()
                .filter(|a| a.sink_wire.is_some() && !a.routed)
                .count() as u64;
        }
        if let Err(error) = crate::place::congestion::RoutingHeat::write(
            self.arch.ctx(),
            std::path::Path::new(path),
            &usage,
            &nets,
            unfinished,
        ) {
            self.arch.log_info(&format!(
                "Warning: could not save placement congestion feedback: {error}\n"
            ));
        }
    }

    /// Each overused wire and the nets using it.
    fn overuse_report(&mut self) -> String {
        let ctx = self.arch.ctx();
        let mut users: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for nm in self.nets.iter_mut() {
            let nd = nm.get_mut().unwrap();
            for w in nd.wires.keys() {
                if self.curr_cong[w.index()].load(Relaxed) > 1 {
                    users
                        .entry(w.index())
                        .or_default()
                        .push(ctx.net_name(nd.net).to_string());
                }
            }
        }
        users
            .into_iter()
            .map(|(w, nets)| {
                format!(
                    "\n  {}: {}",
                    ctx.wire_name(WireId(w as u32)),
                    nets.join(", ")
                )
            })
            .collect()
    }

    fn bind_and_check(&mut self, udata: usize, slot: usize, phys: usize) -> Result<bool> {
        let net = self.nets_by_udata[udata];
        let nd = self.nets[udata].get_mut().unwrap();
        let ad = nd.arcs[slot][phys];
        let mut src = self.arch.net_source_wire(net);
        let cv = nd.constant_value;
        if src.is_none() && cv.is_none() {
            return Ok(true);
        }
        let dst = ad.sink_wire;
        if dst.is_none() {
            return Ok(true);
        }
        if !ad.routed {
            if src == dst && self.arch.ctx().bound_wire_net(dst) != Some(net) {
                self.arch.bind_wire(src, net, Strength::Weak)?;
            }
            return Ok(true);
        }
        let mut cursor = dst;
        let mut to_bind = Vec::new();
        let mut success = true;
        let arch = &*self.arch;
        let ctx = arch.ctx();
        while cursor != src {
            if !arch.check_wire_avail(cursor) && ctx.bound_wire_net(cursor) != Some(net) {
                success = false;
                break;
            }
            let Some(&(p, _)) = nd.wires.get(&cursor) else {
                bail!(
                    "Internal error; incomplete route tree for arc {} of net {}.",
                    slot,
                    ctx.net_name(net)
                );
            };
            if self.pip_ok[p.index()] && arch.check_pip_avail_for_net(p, net) {
                if ctx.bound_pip_net(p).is_none() {
                    to_bind.push(p);
                }
            } else if !ad.pre_routed || ctx.bound_pip_net(p) != Some(net) {
                success = false;
                break;
            }
            cursor = ctx.dev.pip(p).src;
            if !cv.is_none() && arch.wire_constant_value(cursor) == cv {
                src = cursor;
                break;
            }
        }
        if success {
            if self.arch.ctx().bound_wire_net(src).is_none() {
                self.arch.bind_wire(src, net, Strength::Weak)?;
            }
            for p in to_bind {
                self.arch.bind_pip(p, net, Strength::Weak)?;
            }
        } else {
            ripup_arc(&*self.arch, &self.curr_cong, nd, slot, phys);
            self.failed_nets.insert(udata);
        }
        Ok(success)
    }

    fn bind_and_check_all(&mut self) -> Result<bool> {
        let mut success = true;
        for udata in 0..self.nets_by_udata.len() {
            let net = self.nets_by_udata[udata];
            let wires: Vec<WireId> = self
                .arch
                .ctx()
                .net(net)
                .wires
                .iter()
                .filter(|(_, pm)| pm.strength <= Strength::Strong)
                .map(|(w, _)| *w)
                .collect();
            for w in wires {
                self.arch.unbind_wire(w)?;
            }
            let arcs: Vec<(usize, usize)> = {
                let nd = self.nets[udata].get_mut().unwrap();
                nd.users
                    .iter()
                    .flat_map(|&(slot, _, _)| (0..nd.arcs[slot].len()).map(move |j| (slot, j)))
                    .collect()
            };
            for (slot, j) in arcs {
                if !self.bind_and_check(udata, slot, j)? {
                    self.arch_fail += 1;
                    success = false;
                }
            }
        }
        Ok(success)
    }

    fn run(&mut self, rng: &mut DeterministicRng) -> Result<Negotiation> {
        self.arch.log_info("Running router2...\n");
        self.arch.log_info("Setting up routing resources...\n");
        let start = Instant::now();
        self.setup_nets()?;
        self.setup_wires();
        self.find_all_reserved_wires();
        self.partition_nets();
        self.stamp = vec![0; self.wires.len()];
        self.curr_cong_weight = self.cfg.init_curr_cong_weight as f64;
        self.hist_cong_weight = self.cfg.hist_cong_weight as f64;
        self.route_queue = (0..self.nets.len()).collect();
        self.timing_driven = self.cfg.timing_driven;
        self.timing_driven_ripup = self.timing_driven && self.cfg.tmg_ripup;
        self.arch.log_info("Running main router loop...\n");
        if self.timing_driven {
            self.tmg.run(&*self.arch, true, false, false);
        }
        let mut iter: u32 = 1;
        let mut best_overuse = i64::MAX;
        let mut best_iter = 0;
        loop {
            if let Err(error) = self.arch.ctx().check_deadline() {
                self.save_placement_heat();
                return Err(error);
            }
            rng.sorted_shuffle(&mut self.route_queue);
            if self.timing_driven && self.route_queue.len() >= 30 {
                for &n in &self.route_queue {
                    let nd = self.nets[n].get_mut().unwrap();
                    nd.max_crit = nd
                        .users
                        .iter()
                        .filter(|u| u.2 != u32::MAX)
                        .fold(0.0, |m, u| cmax(m, self.tmg.criticality_at(u.2)));
                }
                let crit: Vec<f32> = self
                    .nets
                    .iter_mut()
                    .map(|n| n.get_mut().unwrap().max_crit)
                    .collect();
                self.route_queue
                    .sort_by(|&a, &b| crit[b].partial_cmp(&crit[a]).unwrap_or(Ordering::Equal));
            }
            if let Err(error) = self.do_route(rng) {
                self.save_placement_heat();
                return Err(error);
            }
            self.update_route_delays();
            self.route_queue.clear();
            self.update_congestion();
            let mut tmgfail = 0;
            if self.timing_driven {
                self.tmg.run(&*self.arch, false, false, false);
            }
            if self.timing_driven_ripup && iter < 1500 {
                let sh = self.shared();
                let mut fails = Vec::new();
                for (i, nm) in self.nets.iter().enumerate() {
                    let nd = nm.lock().unwrap();
                    for u in &nd.users {
                        if sh.arc_failed_slack(u.2) {
                            fails.push(i);
                        }
                    }
                }
                tmgfail = fails.len();
                self.failed_nets.extend(fails);
            }
            if self.overused_wires == 0 && tmgfail == 0 {
                self.bind_and_check_all()?;
            }
            self.route_queue.extend(self.failed_nets.iter().copied());
            self.queue_neighbour_ripups();
            let archfail = if self.overused_wires > 0 || tmgfail > 0 {
                "NA".to_string()
            } else {
                self.arch_fail.to_string()
            };
            let msg = if self.timing_driven_ripup {
                format!(
                    "    iter={} wires={} overused={} overuse={} tmgfail={} archfail={}\n",
                    iter,
                    self.total_wire_use,
                    self.overused_wires,
                    self.total_wire_overuse,
                    tmgfail,
                    archfail
                )
            } else {
                format!(
                    "    iter={} wires={} overused={} overuse={} archfail={}\n",
                    iter,
                    self.total_wire_use,
                    self.overused_wires,
                    self.total_wire_overuse,
                    archfail
                )
            };
            self.arch.log_info(&msg);
            iter += 1;
            if self.curr_cong_weight < 1e9 {
                self.curr_cong_weight += self.cfg.curr_cong_mult as f64;
            }
            if self.failed_nets.is_empty() {
                break;
            }
            let overuse =
                self.overused_wires as i64 + self.total_wire_overuse as i64 + tmgfail as i64;
            if overuse < best_overuse {
                best_overuse = overuse;
                best_iter = iter;
            }
            if let Some(stall) = self.cfg.stall_iterations
                && iter - best_iter >= stall
            {
                // With no bind failures, negotiation has only changed private wire
                // occupancy. The original placement and locked pre-routes are intact.
                if self.cfg.retry_single_wire
                    && self.cfg.max_iterations.is_none()
                    && self.arch_fail == 0
                    && self.overused_wires == 1
                    && self.total_wire_overuse == 1
                    && tmgfail == 0
                {
                    let conflict = self.overuse_report();
                    self.arch.log_info(&format!(
                        "router2: retrying single-wire stall after {iter} iterations with timing-critical neighbours movable; overused:{conflict}"
                    ));
                    return Ok(Negotiation::RetrySingleWire(Router2Stats {
                        iterations: iter,
                        arch_fail: 0,
                        seconds: start.elapsed().as_secs_f32(),
                    }));
                }
                self.save_placement_heat();
                self.arch.ctx().log.event(crate::log::Event::Stalled);
                bail!(
                    "router2 stalled: overuse {best_overuse} has not improved for {stall} iterations, so this placement is probably unroutable (try another seed); overused:{}",
                    self.overuse_report()
                );
            }
            if self.cfg.max_iterations.is_some_and(|m| iter > m) {
                self.save_placement_heat();
                bail!(
                    "router2 gave up after {} iterations with {} nets failing; overused:{}",
                    iter - 1,
                    self.failed_nets.len(),
                    self.overuse_report()
                );
            }
        }
        if self.cfg.perf_profile {
            let mut by_time: Vec<(u64, Id)> = self
                .nets
                .iter_mut()
                .map(|n| {
                    let nd = n.get_mut().unwrap();
                    (nd.total_route_us, self.arch.ctx().net(nd.net).name)
                })
                .collect();
            by_time.sort_by(|a, b| b.cmp(a));
            self.arch.log_info("1000 slowest nets by runtime:\n");
            let ctx = self.arch.ctx();
            for (us, name) in by_time.iter().take(1000) {
                let n = ctx.net_by_name(*name).unwrap();
                self.arch.log(&format!(
                    "        {:>80} {:6} {:.1}ms\n",
                    ctx.s(*name),
                    ctx.net(n).users.len(),
                    *us as f64 / 1000.0
                ));
            }
        }
        let seconds = start.elapsed().as_secs_f32();
        self.arch.log_info(&format!("Router2 time {seconds:.2}s\n"));
        Ok(Negotiation::Routed(Router2Stats {
            iterations: iter - 1,
            arch_fail: self.arch_fail,
            seconds,
        }))
    }
}

/// Route every net with router2, then (if `cfg.final_check`) run router1's
/// legality check and the final timing report. `rng` is the context RNG.
pub fn router2<A: RouteArch + ?Sized>(
    arch: &mut A,
    cfg: &Router2Cfg,
    rng: &mut DeterministicRng,
) -> Result<Router2Stats> {
    let initial_rng = rng.clone();
    let mut pass = cfg.clone();
    let mut stats = Router2Stats::default();
    loop {
        let mut tmg = TimingAnalyser::new(pass.timing.clone());
        tmg.setup_only = false;
        tmg.with_clock_skew = true;
        tmg.setup(&*arch, false, false)?;
        let result = Router2::new(&mut *arch, &pass, tmg).run(rng)?;
        let (attempt, routed) = match result {
            Negotiation::Routed(stats) => (stats, true),
            Negotiation::RetrySingleWire(stats) => (stats, false),
        };
        stats.iterations += attempt.iterations;
        stats.seconds += attempt.seconds;
        stats.arch_fail += attempt.arch_fail;
        if routed {
            break;
        }
        pass.retry_single_wire = false;
        pass.forced_ripup_max_crit = f32::INFINITY;
        rng.clone_from(&initial_rng);
    }
    if cfg.final_check {
        arch.log_info("Running router1 to check that route is legal...\n");
        super::router1_check(arch, &cfg.timing, rng)?;
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::tests::{TestArch, cell, connect, grid};

    #[test]
    fn single_wire_retry_respects_timing_compaction_and_router_overrides() {
        let mut ctx = grid(2, 1, 1, 1, |_| true, false);
        let enabled = |ctx: &crate::ctx::Ctx| {
            crate::pnr::router2_cfg(ctx, TimingCfg::default()).retry_single_wire
        };
        assert!(!enabled(&ctx));
        let mut vars = vec![
            ("AGRV2K_TILE_COMPACT".into(), "1".into()),
            ("AGRV2K_TILE_COMPACT_TIMING".into(), "1".into()),
        ];
        ctx.env = crate::env::Env::from_vars(vars.clone());
        assert!(enabled(&ctx));
        vars.push(("NPR_FORCED_MAX_CRIT".into(), "0.8".into()));
        ctx.env = crate::env::Env::from_vars(vars);
        assert!(!enabled(&ctx));
    }

    /// A reservation walk that runs into another net's reserved wire drops
    /// that reservation with a warning instead of failing.
    #[test]
    fn reservation_conflict_degrades() {
        let mut ctx = grid(3, 1, 2, 2, |_| true, false);
        let a = cell(&mut ctx, "a", Some((0, 0, 0)));
        let c = cell(&mut ctx, "c", Some((2, 0, 0)));
        let b = cell(&mut ctx, "b", Some((0, 0, 1)));
        let d = cell(&mut ctx, "d", Some((2, 0, 1)));
        connect(&mut ctx, "na", (a, "F"), &[(c, "I[0]")]);
        connect(&mut ctx, "nb", (b, "F"), &[(d, "I[0]")]);
        let mut arch = TestArch::new(ctx);
        let cfg = Router2Cfg::default();
        let mut tmg = TimingAnalyser::new(TimingCfg::default());
        tmg.setup(&arch, false, false).unwrap();
        let sink = arch.ctx.dev.wire_by_name[&arch.ctx.ids.lookup("P2_0_0_I[0]").unwrap()];
        let mut r = Router2::new(&mut arch, &cfg, tmg);
        r.setup_nets().unwrap();
        r.setup_wires();
        let na = r
            .nets_by_udata
            .iter()
            .position(|&n| r.arch.ctx().net_name(n) == "na")
            .unwrap();
        let nb = 1 - na;
        r.wires[sink.index()].reserved_net = nb as i32;
        r.find_all_reserved_wires();
        let wd = r.wires[sink.index()];
        assert!(wd.reservation_blocked && wd.reserved_net == -1);
        // Blocked wires are never reserved again.
        r.find_all_reserved_wires();
        assert_eq!(r.wires[sink.index()].reserved_net, -1);
        let log = arch.log.lock().unwrap().clone();
        assert!(
            log.contains("Warning: dropping conflicting reservation of sink input path wire 'P2_0_0_I[0]' for nets 'nb' and 'na'"),
            "{log}"
        );
    }
}
