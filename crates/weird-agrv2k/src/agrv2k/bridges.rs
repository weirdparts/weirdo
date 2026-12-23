//! Slice F1: `AgrvImpl` lines 11554-12665. Exit anchors, BRAM output, direct-D
//! and bridge terminals/entries, entry buffers, BRAM output reach bridges,
//! analog output bridges.

#![allow(clippy::needless_range_loop)] // pin indices mirror the C++ loops

use super::Arch;
use super::csv::Scan;
use super::pack_mcu::{
    McuDoutLane, assigned_or_requested_bram_bel, mcu_dout_exit_row, mcu_dout_lane,
};
use super::requirements::{
    native_direct_d_pool_cell, native_direct_d_pool_site, native_endpoint_requirement,
};
use super::state::BramAutoBridge;
use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef, Strength};
use crate::device::{BelId, Device, PipId, PortType, WireId};
use crate::generic_cells::create_generic_cell;
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

/// `I[0]`..`I[3]`.
const LUT_I: [Id; 4] = [ids::I0, ids::I1, ids::I2, ids::I3];

/// The 4-input LUT `INIT` passing input `I[k]` through.
const IDENTITY: [i64; 4] = [0xaaaa, 0xcccc, 0xf0f0, 0xff00];

/// `ctx->getBels()`.
fn all_bels(ctx: &Ctx) -> impl Iterator<Item = BelId> + use<> {
    (0..ctx.dev.bels.len()).map(|i| BelId(i as u32))
}

pub(super) struct BramOutputBridge {
    ram: CellIdx,
    port: Id,
    net: NetIdx,
    site: BelId,
    pin: usize,
    users: Vec<PortRef>,
}

/// `sscanf(name, "X%dY%d_<family>%d", ...) == 3`.
fn scan_tile_family(name: &str, family: &str) -> Option<(i32, i32, i32)> {
    let mut s = Scan::new(name);
    s.lit("X")?;
    let x = s.int()?;
    s.lit("Y")?;
    let y = s.int()?;
    s.lit("_")?;
    s.lit(family)?;
    Some((x, y, s.int()?))
}

/// `sscanf(name, "X%dY%d_", ...) == 2` (the trailing `_` is not counted).
fn scan_tile_xy(name: &str) -> Option<(i32, i32)> {
    let mut s = Scan::new(name);
    s.lit("X")?;
    let x = s.int()?;
    s.lit("Y")?;
    Some((x, s.int()?))
}

/// One dynamic MCU exit driver of `pack_exit_anchor`.
struct ExitItem {
    drv: CellIdx,
    source_port: Id,
    #[allow(dead_code)]
    bit: i32,
    label: String,
    target: WireId,
    candidates: Vec<BelId>,
}

/// `hard_source_reaches` of `pack_exit_anchor`: `target` is downhill of
/// `source`, cached per source.
fn hard_source_reaches(
    dev: &Device,
    cache: &mut HashMap<i32, HashSet<i32>>,
    source: WireId,
    target: WireId,
) -> bool {
    if source.is_none() || target.is_none() {
        return false;
    }
    let reach = cache.entry(source.0 as i32).or_insert_with(|| {
        let mut reach: HashSet<i32> = HashSet::from([source.0 as i32]);
        let mut queue = vec![source];
        let mut head = 0;
        while head < queue.len() {
            for &pip in dev.pips_downhill(queue[head]) {
                let dst = dev.pip(pip).dst;
                if reach.insert(dst.0 as i32) {
                    queue.push(dst);
                }
            }
            head += 1;
        }
        reach
    });
    reach.contains(&(target.0 as i32))
}

/// The bipartite matching state of `pack_exit_anchor`, keyed by source wire
/// (equivalent to the C++ key, the source wire's unique name).
struct ExitMatching<'a> {
    dev: &'a Device,
    items: &'a [ExitItem],
    excluded: Vec<HashSet<usize>>,
    owner: HashMap<WireId, usize>,
    chosen: Vec<i32>,
}

impl ExitMatching<'_> {
    fn source_wire_of(&self, ii: usize, b: BelId) -> WireId {
        self.dev.bel_pin_wire(b, self.items[ii].source_port)
    }

    /// `match`: an augmenting path for item `ii`.
    fn augment(&mut self, ii: usize, seen: &mut HashSet<WireId>) -> bool {
        for ci in 0..self.items[ii].candidates.len() {
            if self.excluded[ii].contains(&ci) {
                continue;
            }
            let b = self.items[ii].candidates[ci];
            let source = self.source_wire_of(ii, b);
            if !seen.insert(source) {
                continue;
            }
            let owner = self.owner.get(&source).copied();
            if owner.is_none_or(|o| self.augment(o, seen)) {
                self.owner.insert(source, ii);
                self.chosen[ii] = ci as i32;
                return true;
            }
        }
        false
    }

    /// `run_matching`.
    fn run(&mut self, order: &[usize]) -> Result<()> {
        self.owner.clear();
        self.chosen.fill(-1);
        for &ii in order {
            let mut seen = HashSet::new();
            if !self.augment(ii, &mut seen) {
                bail!(
                    "agrv2k: no simultaneous strict-graph BEL assignment for {}",
                    self.items[ii].label
                );
            }
        }
        Ok(())
    }

    /// `trial_bfs`: a path from item `ii`'s chosen source to its target
    /// avoiding bound wires and (unless `permissive`) other items' claims.
    /// `blockers` lists the claiming items on the path, first seen first.
    fn trial_bfs(
        &self,
        claim: &HashMap<i32, usize>,
        ii: usize,
        permissive: bool,
        ctx: &Ctx,
        path_wires: &mut Vec<i32>,
        blockers: &mut Vec<usize>,
    ) -> bool {
        path_wires.clear();
        blockers.clear();
        let source = self.source_wire_of(ii, self.items[ii].candidates[self.chosen[ii] as usize]);
        let target = self.items[ii].target;
        if source.is_none() || target.is_none() {
            return false;
        }
        let mut queue = vec![source];
        let mut previous: HashMap<i32, PipId> = HashMap::new();
        previous.insert(source.0 as i32, PipId::NONE);
        let mut head = 0;
        while head < queue.len() && !previous.contains_key(&(target.0 as i32)) {
            for &pip in self.dev.pips_downhill(queue[head]) {
                let dst = self.dev.pip(pip).dst;
                if ctx.bound_wire_net(dst).is_some() {
                    continue; // pre-existing hard binding (BRAM/IO buses)
                }
                if let Some(&cl) = claim.get(&(dst.0 as i32))
                    && cl != ii
                    && !permissive
                {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(e) = previous.entry(dst.0 as i32) {
                    e.insert(pip);
                    queue.push(dst);
                }
            }
            head += 1;
        }
        if !previous.contains_key(&(target.0 as i32)) {
            return false;
        }
        let mut cursor = target;
        while cursor != source {
            let pip = previous[&(cursor.0 as i32)];
            path_wires.push(cursor.0 as i32);
            if let Some(&cl) = claim.get(&(cursor.0 as i32))
                && cl != ii
                && !blockers.contains(&cl)
            {
                blockers.push(cl);
            }
            cursor = self.dev.pip(pip).src;
        }
        true
    }

    /// `corridor_trial`: trial-route the whole assignment against local wire
    /// claims; `Err(loser)` names the item that livelocked or has no corridor.
    fn corridor_trial(&self, order: &[usize], ctx: &Ctx) -> Result<(), usize> {
        let n = self.items.len();
        let mut claim: HashMap<i32, usize> = HashMap::new(); // wire index -> item
        let mut claimed: Vec<Vec<i32>> = vec![Vec::new(); n];
        let mut fails = vec![0i32; n];
        let mut pending: VecDeque<usize> = order.iter().copied().collect();
        let mut budget: i64 = 600;
        while let Some(ii) = pending.pop_front() {
            let mut path = Vec::new();
            let mut blockers = Vec::new();
            if self.trial_bfs(&claim, ii, false, ctx, &mut path, &mut blockers) {
                for &w in &path {
                    claim.insert(w, ii);
                }
                claimed[ii] = path;
                continue;
            }
            // Escalate to candidate exclusion only on TRUE infeasibility
            // (no path even through negotiable claims) or after sustained
            // thrash.  A sink-side funnel (one approach shared as transit
            // by other corridors) resolves through rip-up negotiation, not
            // by moving this item's driver.
            if !self.trial_bfs(&claim, ii, true, ctx, &mut path, &mut blockers)
                || blockers.is_empty()
                || {
                    fails[ii] += 1;
                    fails[ii] >= 12
                }
            {
                return Err(ii);
            }
            budget -= blockers.len() as i64;
            if budget < 0 {
                return Err(ii);
            }
            // The C++ iterates an `unordered_set<int>`; for a few small keys
            // both standard libraries yield the most recently inserted first.
            for &bi in blockers.iter().rev() {
                for w in std::mem::take(&mut claimed[bi]) {
                    claim.remove(&w);
                }
                pending.push_back(bi);
            }
            pending.push_front(ii);
        }
        Ok(())
    }
}

impl Arch {
    /// `pack_exit_anchor`: bind every dynamic MCU_DOUT (and AHB response)
    /// driver to a slice output that reaches its lane's exact sink, by a
    /// global source-wire matching refined by a corridor trial.
    pub fn pack_exit_anchor(&mut self) -> Result<()> {
        let mut items: Vec<ExitItem> = Vec::new();
        let mut seen_drivers: HashSet<CellIdx> = HashSet::new();
        let mut downhill_cache: HashMap<i32, HashSet<i32>> = HashMap::new();
        let addr_mode = self.ctx.cell_list().into_iter().any(|c| {
            self.ctx.cell(c).ty == ids::MCU_DIN && self.ctx.cell_name(c).contains("haddr")
        });
        for mcu in self.ctx.cell_list() {
            let (mty, mbel) = (self.ctx.cell(mcu).ty, self.ctx.cell(mcu).bel);
            let master_ready = mty == ids::MCU_SLAVE_AHB_HREADY;
            let response_sink =
                mty == ids::MCU_AHB_HREADYOUT || mty == ids::MCU_AHB_HRESP || master_ready;
            if (mty != ids::MCU_DOUT && !response_sink) || mbel.is_none() {
                continue;
            }
            let Some(net) = self.ctx.get_port(mcu, ids::DOUT) else {
                continue;
            };
            let Some(nd) = self.ctx.net(net).driver else {
                continue;
            };
            let drv = nd.cell;
            // A response lane's driver is a one-cell boundary cluster, which
            // only has to reach the lane from somewhere. Its path is timed
            // against the system clock, so anchor it by distance like the rest.
            {
                let dc = self.ctx.cell(drv);
                if response_sink
                    && dc.ty == ids::GENERIC_SLICE
                    && dc.bel.is_none()
                    && dc.cluster == Some(drv)
                {
                    let cluster = dc.cluster;
                    let alone = !self
                        .ctx
                        .cell_list()
                        .into_iter()
                        .any(|other| other != drv && self.ctx.cell(other).cluster == cluster);
                    if alone {
                        self.ctx.cell_mut(drv).cluster = None;
                    }
                }
            }
            let ctx = &self.ctx;
            let dc = ctx.cell(drv);
            if dc.ty != ids::GENERIC_SLICE || dc.bel.is_some() || dc.cluster.is_some() {
                continue;
            }
            if native_direct_d_pool_cell(ctx, Some(drv)) {
                continue; // HeAP chooses the pool site; router2 negotiates the exit
            }
            let endpoint = native_endpoint_requirement(ctx, Some(drv));
            if endpoint.malformed() {
                bail!(
                    "agrv2k: exit anchor rejects malformed native endpoint on '{}': {}",
                    ctx.cell_name(drv),
                    endpoint.error
                );
            }
            if endpoint.active() {
                continue; // all of its fixed hard endpoints are native legality constraints
            }
            // One fabric net may intentionally fan out to several MCU_DOUT
            // lanes.  It has one physical driver and therefore needs one BEL
            // assignment; the corridor locker below builds the shared tree.
            if !seen_drivers.insert(drv) {
                continue;
            }
            let target = ctx.bel_pin_wire_checked(mbel, ids::DOUT)?;
            if target.is_none() {
                continue;
            }
            let mut reach: HashMap<i32, i32> = HashMap::new();
            let mut q = vec![target];
            reach.insert(target.0 as i32, 0);
            let mut h = 0;
            while h < q.len() {
                let d = reach[&(q[h].0 as i32)] + 1;
                for &pip in ctx.dev.pips_uphill(q[h]) {
                    let src = ctx.dev.pip(pip).src;
                    if let std::collections::hash_map::Entry::Vacant(e) = reach.entry(src.0 as i32)
                    {
                        e.insert(d);
                        q.push(src);
                    }
                }
                h += 1;
            }
            let mut bit = -1;
            let kind = if response_sink {
                McuDoutLane::None
            } else {
                mcu_dout_lane(ctx.cell_name(mcu), &mut bit)
            };
            let bus = match kind {
                McuDoutLane::Shaddr => "slave_ahb_haddr",
                McuDoutLane::Shwdata => "slave_ahb_hwdata",
                _ => "hrdata",
            };
            let label = if master_ready {
                "slave_ahb_hready".to_string()
            } else if response_sink {
                if mty == ids::MCU_AHB_HRESP {
                    "hresp".to_string()
                } else {
                    "hreadyout".to_string()
                }
            } else {
                format!("{bus}[{bit}]")
            };
            let exy = if master_ready {
                10
            } else if response_sink {
                12
            } else {
                mcu_dout_exit_row(kind, bit)
            };
            let requested_bel = dc.attrs.get(&ids::BEL).map(|p| p.as_string().to_string());
            let mut scored: Vec<(i32, BelId)> = Vec::new();
            for b in all_bels(ctx) {
                if ctx.dev.bel(b).ty != ids::GENERIC_SLICE || !self.check_bel_avail(b) {
                    continue;
                }
                if let Some(req) = &requested_bel
                    && ctx.bel_name(b) != req
                {
                    continue;
                }
                let ow = ctx.bel_pin_wire_checked(b, nd.port)?;
                let Some(&ri) = reach.get(&(ow.0 as i32)).filter(|_| ow.is_some()) else {
                    continue;
                };
                // A registered AHB readback cell is both an exit driver and a
                // direct consumer of one fixed HWDATA source.  Candidate BELs
                // must satisfy both halves.  Output-only matching previously
                // chose an excellent HRDATA exit whose D pin was unreachable
                // from the assigned hard input, so router2 failed on a tiny
                // four-register slave despite each side being routable alone.
                let mut hard_inputs_ok = true;
                for (&port_name, port) in ctx.cell(drv).ports.iter() {
                    let (PortType::In, Some(pn)) = (port.dir, port.net) else {
                        continue;
                    };
                    let Some(pd) = ctx.net(pn).driver else {
                        continue;
                    };
                    let din = ctx.cell(pd.cell);
                    if din.ty != ids::MCU_DIN {
                        continue;
                    }
                    if din.bel.is_none() {
                        hard_inputs_ok = false;
                        break;
                    }
                    let iw = ctx.bel_pin_wire_checked(din.bel, pd.port)?;
                    let tw = ctx.bel_pin_wire_checked(b, port_name)?;
                    if !hard_source_reaches(&ctx.dev, &mut downhill_cache, iw, tw) {
                        hard_inputs_ok = false;
                        break;
                    }
                }
                if !hard_inputs_ok {
                    continue;
                }
                let loc = ctx.bel_location(b);
                // Prefer the electrically shortest known path first.  Pure
                // geometry packs every lane into the boundary row even when
                // that output reaches its endpoint only through a long shared
                // corridor, which makes the simultaneous 32-bit bus
                // impossible despite every lane being individually reachable.
                let mut score =
                    ri * 1000 + ((loc.x - 14).abs() + (loc.y - exy).abs()) * 100 + loc.z;
                let hw_buffer_bel = |bit: i32| match bit {
                    1 => Some("X14Y10_SLICE3"),
                    5 => Some("X14Y12_SLICE15"),
                    6 => Some("X14Y10_SLICE1"),
                    19 => Some("X14Y9_SLICE8"),
                    21 => Some("X14Y9_SLICE7"),
                    _ => None,
                };
                let addr_buffer_bel = |bit: i32| match bit {
                    // Native x9 BRAM control uses these two identity buffers
                    // on hrdata[0:1] before the External-AHB sink boundary.
                    0 => Some("X14Y4_SLICE5"),
                    1 => Some("X14Y8_SLICE8"),
                    9 => Some("X14Y11_SLICE4"),
                    15 => Some("X14Y11_SLICE13"),
                    _ => None,
                };
                let preferred = if addr_mode {
                    addr_buffer_bel(bit)
                } else {
                    hw_buffer_bel(bit)
                };
                if preferred.is_some_and(|vb| ctx.bel_name(b) == vb) {
                    score -= 1000000;
                }
                scored.push((score, b));
            }
            scored.sort_by_key(|s| s.0);
            let item = ExitItem {
                drv,
                source_port: nd.port,
                bit,
                label,
                target,
                candidates: scored.into_iter().map(|s| s.1).collect(),
            };
            if item.candidates.is_empty() {
                ctx.log.warning(format!(
                    "agrv2k: no strict-graph slice output reaches {} for '{}'",
                    item.label,
                    ctx.cell_name(drv)
                ));
            } else {
                items.push(item);
            }
        }

        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&i| items[i].candidates.len());
        // Two adjacent slice BELs can expose the same physical OMUX wire.
        // Match on that source wire, not on the BEL name, or a nominally
        // unique 32-BEL assignment can still double-book half its exits.
        // Candidates on an item's exclusion list (corridor-infeasible from a
        // previous trial round) are skipped during re-matching.
        // CORRIDOR TRIAL.  A source-wire-unique assignment can still be
        // corridor-infeasible: several chosen BELs may reach their sinks only
        // through one shared boundary approach (observed as a rip-up livelock
        // among hrdata lanes).  Trial-route the whole assignment against local
        // wire claims; when a lane livelocks or has no corridor, exclude that
        // candidate and re-match.  Wires already bound in ctx stay hard
        // obstacles.  Nothing is bound here — the post-placement corridor
        // locker performs the real binding on the surviving assignment.
        //
        // The trial is a warm start, not a gate: full corridor-disjointness
        // before placement is stronger than required, because the post-
        // placement corridor locker still negotiates with rip-up and swap
        // re-anchoring.  On non-convergence, keep the best assignment.
        let chosen = {
            let ctx = &self.ctx;
            let mut m = ExitMatching {
                dev: &ctx.dev,
                items: &items,
                excluded: vec![HashSet::new(); items.len()],
                owner: HashMap::new(),
                chosen: vec![-1; items.len()],
            };
            if !items.is_empty() {
                m.run(&order)?;
                let mut attempt = 0;
                while !ctx.env.is_set("AGRV2K_NO_EXIT_TRIAL") && attempt < 16 {
                    let Err(loser) = m.corridor_trial(&order, ctx) else {
                        break;
                    };
                    if attempt == 15 {
                        ctx.log.info(format!(
                            "agrv2k: exit-corridor trial did not fully converge (last conflict at {}); deferring to lock-stage negotiation",
                            items[loser].label
                        ));
                        break;
                    }
                    let lost = m.chosen[loser] as usize;
                    ctx.log.info(format!(
                        "agrv2k: {} corridor-infeasible from {}; re-anchoring",
                        items[loser].label,
                        ctx.bel_name(items[loser].candidates[lost])
                    ));
                    m.excluded[loser].insert(lost);
                    m.run(&order)?;
                    attempt += 1;
                }
            }
            m.chosen
        };
        let mut bound = 0;
        for (i, item) in items.iter().enumerate() {
            if chosen[i] < 0 {
                continue;
            }
            let b = item.candidates[chosen[i] as usize];
            self.ctx
                .cell_mut(item.drv)
                .attrs
                .insert(ids::AGRV2K_MCU_PINPACKED, Property::from(1));
            self.bind_bel(b, item.drv, Strength::Locked);
            // A source-level BEL constraint helped select this exact corridor.
            // The cell is now already locked there; leaving the attribute for
            // nextpnr's generic constraint pass attempts to bind it a second
            // time and reports a self-conflict.
            self.ctx.cell_mut(item.drv).attrs.remove(&ids::BEL);
            bound += 1;
            self.ctx.log.info(format!(
                "agrv2k: MCU-pin packed {} driver '{}' -> {}",
                item.label,
                self.ctx.cell_name(item.drv),
                self.ctx.bel_name(b)
            ));
        }
        if bound != 0 {
            self.ctx.log.info(format!(
                "agrv2k: MCU-pin packed {bound} dynamic MCU exit driver(s)"
            ));
        }
        Ok(())
    }

    /// `bram_bridge_reach`: every wire downhill (or uphill) of `root`, itself
    /// included; empty for no wire.
    pub fn bram_bridge_reach(&self, root: WireId, uphill: bool) -> HashSet<i32> {
        let mut seen = HashSet::new();
        if root.is_none() {
            return seen;
        }
        let dev = &self.ctx.dev;
        let mut queue = vec![root];
        seen.insert(root.0 as i32);
        let mut head = 0;
        while head < queue.len() {
            let pips = if uphill {
                dev.pips_uphill(queue[head])
            } else {
                dev.pips_downhill(queue[head])
            };
            for &pip in pips {
                let wire = if uphill {
                    dev.pip(pip).src
                } else {
                    dev.pip(pip).dst
                };
                if seen.insert(wire.0 as i32) {
                    queue.push(wire);
                }
            }
            head += 1;
        }
        seen
    }

    /// `create_bram_identity`: a new identity-LUT slice (`I[0]` pass-through,
    /// no FF) named after `stem` and its `$out` net, driven from `F`.
    pub fn create_bram_identity(&mut self, stem: &str) -> Result<(CellIdx, NetIdx)> {
        let ctx = &mut self.ctx;
        let mut name = stem.to_string();
        let mut suffix: u32 = 0;
        loop {
            let cell_id = ctx.id(&name);
            if !ctx.cells.contains_key(&cell_id) {
                let net_id = ctx.id(&format!("{name}$out"));
                if !ctx.nets.contains_key(&net_id) {
                    break;
                }
            }
            name = format!("{stem}${suffix}");
            suffix += 1;
        }
        let cell = create_generic_cell(ctx, ids::GENERIC_SLICE, &name)?;
        ctx.cell_mut(cell)
            .params
            .insert(ids::FF_USED, Property::from(0));
        ctx.cell_mut(cell)
            .params
            .insert(ids::INIT, Property::int(0xaaaa, 16));
        let net_name = ctx.id(&format!("{name}$out"));
        let net = ctx.new_detached_net(net_name);
        ctx.connect_port(cell, ids::F, net);
        ctx.attach_cell(cell);
        ctx.attach_net(net);
        Ok((cell, net))
    }

    /// `pack_bram_output_bridges`: re-drive a single-user BRAM output whose
    /// forced chain conflicts with another's through a one-stage identity LUT
    /// (`AGRV2K_BRAM_PINPACK`, unless `AGRV2K_NO_BRAM_OUTPUT_AUTOBRIDGE`).
    pub fn pack_bram_output_bridges(&mut self) -> Result<()> {
        if self.ctx.env.is_set("AGRV2K_NO_BRAM_OUTPUT_AUTOBRIDGE")
            || !self.ctx.env.is_set("AGRV2K_BRAM_PINPACK")
        {
            return Ok(());
        }
        struct Task {
            ram: CellIdx,
            port: Id,
            net: NetIdx,
            user: PortRef,
            source: WireId,
            sink: WireId,
        }
        let mut tasks: Vec<Task> = Vec::new();
        let mut pending: Vec<Task> = Vec::new();
        {
            let ctx = &self.ctx;
            for ram in ctx.cell_list() {
                if ctx.cell(ram).ty != ids::ALTA_BRAM9K {
                    continue;
                }
                let bel = assigned_or_requested_bram_bel(ctx, ram)?;
                if bel.is_none() {
                    continue;
                }
                for (&port_name, port) in ctx.cell(ram).ports.iter() {
                    let (PortType::Out, Some(net)) = (port.dir, port.net) else {
                        continue;
                    };
                    if ctx.net(net).users.len() != 1 {
                        continue;
                    }
                    let user = *ctx.net(net).users.iter().next().unwrap().1;
                    let user_bel = ctx.cell(user.cell).bel;
                    if user_bel.is_none() {
                        continue;
                    }
                    let source = ctx.bel_pin_wire_checked(bel, port_name)?;
                    let sink = ctx.bel_pin_wire_checked(user_bel, user.port)?;
                    if source.is_some() && sink.is_some() {
                        tasks.push(Task {
                            ram,
                            port: port_name,
                            net,
                            user,
                            source,
                            sink,
                        });
                    }
                }
            }
            tasks.sort_by(|a, b| {
                (ctx.cell_name(a.ram), ctx.s(a.port)).cmp(&(ctx.cell_name(b.ram), ctx.s(b.port)))
            });
        }
        let mut mandatory: HashMap<i32, NetIdx> = HashMap::new();
        for task in tasks {
            let reaches = self.bram_bridge_reach(task.sink, true);
            let dev = &self.ctx.dev;
            let mut chain: Vec<WireId> = Vec::new();
            let mut visited: HashSet<WireId> = HashSet::new();
            let mut cursor = task.source;
            let mut conflict = !reaches.contains(&(cursor.0 as i32));
            while !conflict && visited.insert(cursor) {
                if let Some(&owner) = mandatory.get(&(cursor.0 as i32))
                    && owner != task.net
                {
                    conflict = true;
                    break;
                }
                chain.push(cursor);
                if cursor == task.sink {
                    break;
                }
                let mut next = WireId::NONE;
                let mut count = 0;
                for &pip in dev.pips_downhill(cursor) {
                    let dst = dev.pip(pip).dst;
                    if !reaches.contains(&(dst.0 as i32)) {
                        continue;
                    }
                    next = dst;
                    count += 1;
                    if count > 1 {
                        break;
                    }
                }
                if count != 1 {
                    break;
                }
                cursor = next;
            }
            if conflict {
                pending.push(task);
            } else {
                for wire in chain {
                    mandatory.entry(wire.0 as i32).or_insert(task.net);
                }
            }
        }
        for task in &pending {
            let distances = |root: WireId, uphill: bool| {
                let ctx = &self.ctx;
                let mut distance: HashMap<i32, i32> = HashMap::new();
                let mut queue = vec![root];
                distance.insert(root.0 as i32, 0);
                let mut head = 0;
                while head < queue.len() {
                    let d = distance[&(queue[head].0 as i32)] + 1;
                    let pips = if uphill {
                        ctx.dev.pips_uphill(queue[head])
                    } else {
                        ctx.dev.pips_downhill(queue[head])
                    };
                    for &pip in pips {
                        let dst = if uphill {
                            ctx.dev.pip(pip).src
                        } else {
                            ctx.dev.pip(pip).dst
                        };
                        if mandatory
                            .get(&(dst.0 as i32))
                            .is_some_and(|&o| o != task.net)
                        {
                            continue;
                        }
                        if ctx.bound_wire_net(dst).is_some_and(|b| b != task.net) {
                            continue;
                        }
                        if let std::collections::hash_map::Entry::Vacant(e) =
                            distance.entry(dst.0 as i32)
                        {
                            e.insert(d);
                            queue.push(dst);
                        }
                    }
                    head += 1;
                }
                distance
            };
            let before = distances(task.source, false);
            let after = distances(task.sink, true);
            let stem = format!(
                "{}$output_bridge${}",
                self.ctx.cell_name(task.ram),
                self.ctx.s(task.port)
            );
            let (bridge_cell, bridge_net) = self.create_bram_identity(&stem)?;
            self.ctx.disconnect_port(task.user.cell, task.user.port);
            self.ctx
                .connect_port(task.user.cell, task.user.port, bridge_net);
            let mut best = BelId::NONE;
            let mut best_pin: i32 = -1;
            let mut best_cost: i32 = 100000000;
            let mut best_name = String::new();
            for bel in all_bels(&self.ctx) {
                if self.ctx.dev.bel(bel).ty != ids::GENERIC_SLICE || !self.check_bel_avail(bel) {
                    continue;
                }
                let output = self.ctx.bel_pin_wire_checked(bel, ids::F)?;
                let Some(&after_output) =
                    after.get(&(output.0 as i32)).filter(|_| output.is_some())
                else {
                    continue;
                };
                for pin in 0..4i32 {
                    let input = self.ctx.bel_pin_wire_checked(bel, LUT_I[pin as usize])?;
                    let Some(&before_input) =
                        before.get(&(input.0 as i32)).filter(|_| input.is_some())
                    else {
                        continue;
                    };
                    let cost = before_input + after_output;
                    let name = self.ctx.bel_name(bel).to_string();
                    if best.is_none() || (cost, &name, pin) < (best_cost, &best_name, best_pin) {
                        let input_port = LUT_I[pin as usize];
                        self.ctx.connect_port(bridge_cell, input_port, task.net);
                        self.ctx
                            .cell_mut(bridge_cell)
                            .params
                            .insert(ids::INIT, Property::int(IDENTITY[pin as usize], 16));
                        self.bind_bel(bel, bridge_cell, Strength::Weak);
                        let legal = self.is_bel_location_valid(bel, false);
                        self.unbind_bel(bel);
                        self.ctx.disconnect_port(bridge_cell, input_port);
                        if !legal {
                            continue;
                        }
                        best = bel;
                        best_pin = pin;
                        best_cost = cost;
                        best_name = name;
                    }
                }
            }
            if best.is_none() {
                self.ctx.disconnect_port(task.user.cell, task.user.port);
                self.ctx
                    .connect_port(task.user.cell, task.user.port, task.net);
                self.ctx.disconnect_port(bridge_cell, ids::F);
                let cell_name = self.ctx.cell(bridge_cell).name;
                let net_name = self.ctx.net(bridge_net).name;
                self.ctx.erase_cell(cell_name);
                self.ctx.erase_net(net_name);
                // Failure of this one-stage heuristic is not a proof that
                // placement or a later routing strategy cannot realize the
                // original net. Do not mutate it or make pack-only a router.
                self.ctx.log.info(format!(
                    "agrv2k: no available one-stage output identity for {}.{}; retaining original net for routing",
                    self.ctx.cell_name(task.ram),
                    self.ctx.s(task.port)
                ));
                continue;
            }
            self.ctx
                .cell_mut(bridge_cell)
                .params
                .insert(ids::INIT, Property::int(IDENTITY[best_pin as usize], 16));
            self.ctx
                .connect_port(bridge_cell, LUT_I[best_pin as usize], task.net);
            self.bind_bel(best, bridge_cell, Strength::Locked);
            self.ctx.log.info(format!(
                "agrv2k: automatic output identity for {}.{} uses {} I[{}] (graph cost {})",
                self.ctx.cell_name(task.ram),
                self.ctx.s(task.port),
                best_name,
                best_pin,
                best_cost
            ));
        }
        Ok(())
    }

    /// `pack_bram_direct_d_terminals`: one shared identity LUT per native
    /// direct-D source feeding BRAM inputs (`AGRV2K_BRAM_PINPACK`).
    pub fn pack_bram_direct_d_terminals(&mut self) -> Result<()> {
        if !self.ctx.env.is_set("AGRV2K_BRAM_PINPACK") {
            return Ok(());
        }
        let mut tasks: BTreeMap<String, Vec<(CellIdx, Id)>> = BTreeMap::new();
        {
            let ctx = &self.ctx;
            for ram in ctx.cell_list() {
                if ctx.cell(ram).ty != ids::ALTA_BRAM9K {
                    continue;
                }
                for (&port_name, port) in ctx.cell(ram).ports.iter() {
                    let (PortType::In, Some(net)) = (port.dir, port.net) else {
                        continue;
                    };
                    if !native_direct_d_pool_cell(ctx, ctx.net(net).driver.map(|d| d.cell))
                        || port_name == ids::CLK0
                        || port_name == ids::CLK1
                    {
                        continue;
                    }
                    tasks
                        .entry(ctx.net_name(net).to_string())
                        .or_default()
                        .push((ram, port_name));
                }
            }
        }
        for (name, sinks) in &tasks {
            let (front_cell, front_port) = sinks[0];
            let source = self
                .ctx
                .get_port(front_cell, front_port)
                .expect("direct-D task has a net");
            let (bridge_cell, bridge_net) =
                self.create_bram_identity(&format!("{name}$bram_direct_d_bridge"))?;
            self.ctx.connect_port(bridge_cell, ids::I0, source);
            for &(cell, port) in sinks {
                self.ctx.disconnect_port(cell, port);
                self.ctx.connect_port(cell, port, bridge_net);
            }
            self.ua.bram_direct_d_bridges.push((bridge_cell, source));
            self.ctx.log.info(format!(
                "agrv2k: inserted shared BRAM identity for native direct-D source {} ({} terminals)",
                name,
                sinks.len()
            ));
        }
        Ok(())
    }

    /// `pack_bram_direct_d_entries`: jointly choose, for every direct-D BRAM
    /// identity, a terminal input reachable from a distinct pool site, either
    /// directly or through a distinct locked entry identity.
    pub fn pack_bram_direct_d_entries(&mut self) -> Result<()> {
        if self.ua.bram_direct_d_bridges.is_empty() {
            return Ok(());
        }
        // Choose entry identities jointly. A common input across all pool
        // sites need not exist, while distinct source/entry pairs can exist.
        // Source BELs here are matching witnesses only: register binding and
        // all direct-D legality remain owned by the normal placer.
        #[derive(Clone, Copy, Default)]
        struct Choice {
            source: BelId,
            entry: BelId,
            input: i32,
            terminal: i32,
        }
        let bridges = self.ua.bram_direct_d_bridges.clone();
        let mut choices: Vec<Vec<Choice>> = vec![Vec::new(); bridges.len()];
        for (ii, &(terminal, source_net)) in bridges.iter().enumerate() {
            let ctx = &self.ctx;
            let tbel = ctx.cell(terminal).bel;
            if tbel.is_none() {
                bail!("agrv2k: direct-D BRAM identity has no assigned terminal");
            }
            let mut backwards: [HashSet<i32>; 4] = Default::default();
            for pin in 0..4 {
                let input = ctx.bel_pin_wire_checked(tbel, LUT_I[pin])?;
                if input.is_some() {
                    backwards[pin] = self.bram_bridge_reach(input, true);
                }
            }
            let driver_port = ctx.net(source_net).driver.map_or(Id::NONE, |d| d.port);
            for source in all_bels(ctx) {
                if !native_direct_d_pool_site(ctx, source) || !self.check_bel_avail(source) {
                    continue;
                }
                let root = ctx.bel_pin_wire_checked(source, driver_port)?;
                if root.is_none() {
                    continue;
                }
                let forward = self.bram_bridge_reach(root, false);
                for tp in 0..4 {
                    let input = ctx.bel_pin_wire_checked(tbel, LUT_I[tp])?;
                    if input.is_some() && forward.contains(&(input.0 as i32)) {
                        choices[ii].push(Choice {
                            source,
                            entry: BelId::NONE,
                            input: -1,
                            terminal: tp as i32,
                        });
                    }
                }
                for entry in all_bels(ctx) {
                    if ctx.dev.bel(entry).ty != ids::GENERIC_SLICE
                        || native_direct_d_pool_site(ctx, entry)
                        || !self.check_bel_avail(entry)
                    {
                        continue;
                    }
                    let output = ctx.bel_pin_wire_checked(entry, ids::F)?;
                    if output.is_none() {
                        continue;
                    }
                    for ep in 0..4 {
                        let input = ctx.bel_pin_wire_checked(entry, LUT_I[ep])?;
                        if input.is_none() || !forward.contains(&(input.0 as i32)) {
                            continue;
                        }
                        for tp in 0..4 {
                            if backwards[tp].contains(&(output.0 as i32)) {
                                choices[ii].push(Choice {
                                    source,
                                    entry,
                                    input: ep as i32,
                                    terminal: tp as i32,
                                });
                            }
                        }
                    }
                }
            }
            // C++ `BelId().index` is -1, so a direct choice sorts first.
            choices[ii].sort_by_key(|c| (c.source.0 as i32, c.entry.0 as i32, c.input, c.terminal));
        }
        struct DdMatch<'a> {
            choices: &'a [Vec<Choice>],
            drivers: Vec<Option<CellIdx>>,
            selected: Vec<Choice>,
            source_assignment: HashMap<Option<CellIdx>, BelId>,
            source_used: HashSet<u32>,
            entry_used: HashSet<u32>,
        }
        impl DdMatch<'_> {
            fn run(&mut self, ii: usize) -> bool {
                if ii == self.choices.len() {
                    return true;
                }
                let driver = self.drivers[ii];
                for &candidate in &self.choices[ii] {
                    let existing = self.source_assignment.get(&driver).copied();
                    let fresh = existing.is_none();
                    if (candidate.entry.is_some() && self.entry_used.contains(&candidate.entry.0))
                        || (if fresh {
                            self.source_used.contains(&candidate.source.0)
                        } else {
                            existing != Some(candidate.source)
                        })
                    {
                        continue;
                    }
                    if fresh {
                        self.source_assignment.insert(driver, candidate.source);
                        self.source_used.insert(candidate.source.0);
                    }
                    if candidate.entry.is_some() {
                        self.entry_used.insert(candidate.entry.0);
                    }
                    self.selected[ii] = candidate;
                    if self.run(ii + 1) {
                        return true;
                    }
                    if candidate.entry.is_some() {
                        self.entry_used.remove(&candidate.entry.0);
                    }
                    if fresh {
                        self.source_assignment.remove(&driver);
                        self.source_used.remove(&candidate.source.0);
                    }
                }
                false
            }
        }
        let mut m = DdMatch {
            choices: &choices,
            drivers: bridges
                .iter()
                .map(|&(_, n)| self.ctx.net(n).driver.map(|d| d.cell))
                .collect(),
            selected: vec![Choice::default(); bridges.len()],
            source_assignment: HashMap::new(),
            source_used: HashSet::new(),
            entry_used: HashSet::new(),
        };
        if !m.run(0) {
            bail!("agrv2k: no distinct source/entry assignment for direct-D BRAM identities");
        }
        let selected = m.selected;
        for (ii, &(terminal, source_net)) in bridges.iter().enumerate() {
            let choice = selected[ii];
            if choice.entry.is_none() {
                self.ctx.disconnect_port(terminal, ids::I0);
                self.ctx
                    .connect_port(terminal, LUT_I[choice.terminal as usize], source_net);
                self.ctx.cell_mut(terminal).params.insert(
                    ids::INIT,
                    Property::int(IDENTITY[choice.terminal as usize], 16),
                );
                let driver_port = self.ctx.net(source_net).driver.map_or(Id::NONE, |d| d.port);
                self.ctx.log.info(format!(
                    "agrv2k: direct-D BRAM identity {} uses direct {} input I[{}]; source remains placer-owned",
                    self.ctx.cell_name(terminal),
                    self.ctx.s(driver_port),
                    choice.terminal
                ));
                continue;
            }
            let stem = format!("{}$entry", self.ctx.cell_name(terminal));
            let (entry_cell, entry_net) = self.create_bram_identity(&stem)?;
            self.ctx.cell_mut(entry_cell).params.insert(
                ids::INIT,
                Property::int(IDENTITY[choice.input as usize], 16),
            );
            self.ctx
                .connect_port(entry_cell, LUT_I[choice.input as usize], source_net);
            self.bind_bel(choice.entry, entry_cell, Strength::Locked);
            self.ctx.disconnect_port(terminal, ids::I0);
            self.ctx
                .connect_port(terminal, LUT_I[choice.terminal as usize], entry_net);
            self.ctx.cell_mut(terminal).params.insert(
                ids::INIT,
                Property::int(IDENTITY[choice.terminal as usize], 16),
            );
            self.ctx.log.info(format!(
                "agrv2k: joint direct-D BRAM entry {} I[{}] -> {} I[{}]; source remains placer-owned",
                self.ctx.bel_name(choice.entry),
                choice.input,
                self.ctx.bel_name(self.ctx.cell(terminal).bel),
                choice.terminal
            ));
        }
        Ok(())
    }

    /// `pack_bram_bridge_terminals`: put an identity terminal on every BRAM
    /// input whose MCU_DIN source cannot reach it in the graph
    /// (`AGRV2K_BRAM_PINPACK`, unless `AGRV2K_NO_BRAM_AUTOBRIDGE`).
    pub fn pack_bram_bridge_terminals(&mut self) -> Result<()> {
        if self.ctx.env.is_set("AGRV2K_NO_BRAM_AUTOBRIDGE")
            || !self.ctx.env.is_set("AGRV2K_BRAM_PINPACK")
        {
            return Ok(());
        }
        let mut tasks: Vec<(CellIdx, Id)> = Vec::new();
        {
            let ctx = &self.ctx;
            for bram in ctx.cell_list() {
                if ctx.cell(bram).ty != ids::ALTA_BRAM9K {
                    continue;
                }
                for (&port_name, port) in ctx.cell(bram).ports.iter() {
                    let (PortType::In, Some(net)) = (port.dir, port.net) else {
                        continue;
                    };
                    if ctx
                        .net(net)
                        .driver
                        .is_some_and(|d| ctx.cell(d.cell).ty == ids::MCU_DIN)
                        && port_name != ids::CLK0
                        && port_name != ids::CLK1
                    {
                        tasks.push((bram, port_name));
                    }
                }
            }
            tasks.sort_by(|a, b| {
                (ctx.cell_name(a.0), ctx.s(a.1)).cmp(&(ctx.cell_name(b.0), ctx.s(b.1)))
            });
        }
        for (bram, port) in tasks {
            let ctx = &self.ctx;
            let net = ctx
                .get_port(bram, port)
                .expect("BRAM bridge task has a net");
            let driver = ctx.net(net).driver.expect("BRAM bridge task has a driver");
            let mut bel = assigned_or_requested_bram_bel(ctx, bram)?;
            if bel.is_none() {
                bel = ctx.bel_by_name_str("X13Y4_BRAM");
            }
            let driver_bel = ctx.cell(driver.cell).bel;
            if bel.is_none() || driver_bel.is_none() {
                bail!("agrv2k: automatic BRAM bridge requires assigned endpoints");
            }
            let source = ctx.bel_pin_wire_checked(driver_bel, driver.port)?;
            let target = ctx.bel_pin_wire_checked(bel, port)?;
            if source.is_none() || target.is_none() {
                bail!(
                    "agrv2k: automatic BRAM bridge has missing endpoint wire for {}",
                    ctx.s(port)
                );
            }
            if self
                .bram_bridge_reach(source, false)
                .contains(&(target.0 as i32))
            {
                continue;
            }
            let stem = format!("{}$bridge${}", ctx.cell_name(bram), ctx.s(port));
            let (bridge_cell, bridge_net) = self.create_bram_identity(&stem)?;
            self.ctx.connect_port(bridge_cell, ids::I0, net);
            self.ctx.disconnect_port(bram, port);
            self.ctx.connect_port(bram, port, bridge_net);
            self.ua.bram_auto_bridges.push(BramAutoBridge {
                terminal: bridge_cell,
                original: net,
            });
            self.ctx.log.info(format!(
                "agrv2k: inserted graph-disconnected BRAM terminal bridge for {}.{}",
                self.ctx.cell_name(bram),
                self.ctx.s(port)
            ));
        }
        Ok(())
    }

    /// `pack_bram_bridge_entries`: give each placed BRAM bridge terminal a
    /// direct source input, or else a movable entry identity on the
    /// best-scoring reachable two-stage path.
    pub fn pack_bram_bridge_entries(&mut self) -> Result<()> {
        let bridges = self.ua.bram_auto_bridges.clone();
        for bridge in &bridges {
            let terminal = bridge.terminal;
            let tbel = self.ctx.cell(terminal).bel;
            if tbel.is_none() {
                bail!("agrv2k: automatic BRAM bridge terminal was not assigned");
            }
            let driver = self
                .ctx
                .net(bridge.original)
                .driver
                .expect("BRAM bridge source has a driver");
            let driver_bel = self.ctx.cell(driver.cell).bel;
            let root = self.ctx.bel_pin_wire_checked(driver_bel, driver.port)?;
            let source_reach = self.bram_bridge_reach(root, false);
            let mut direct: i32 = -1;
            let mut terminal_reach: [HashSet<i32>; 4] = Default::default();
            for pin in 0..4 {
                let target = self.ctx.bel_pin_wire_checked(tbel, LUT_I[pin])?;
                if target.is_some()
                    && source_reach.contains(&(target.0 as i32))
                    && direct < 0
                    && self.mcu_entry_corridor_contains(terminal, tbel)
                {
                    direct = pin as i32;
                }
                terminal_reach[pin] = self.bram_bridge_reach(target, true);
            }
            if direct >= 0 {
                self.ctx.disconnect_port(terminal, ids::I0);
                self.ctx
                    .connect_port(terminal, LUT_I[direct as usize], bridge.original);
                self.ctx
                    .cell_mut(terminal)
                    .params
                    .insert(ids::INIT, Property::int(IDENTITY[direct as usize], 16));
                self.ctx.log.info(format!(
                    "agrv2k: automatic BRAM bridge {} uses one stage on I[{}]",
                    self.ctx.cell_name(terminal),
                    direct
                ));
                continue;
            }
            let mut best = BelId::NONE;
            let mut best_entry_pin: i32 = -1;
            let mut best_terminal_pin: i32 = -1;
            let mut best_score: i32 = 100000000;
            let mut source_loc = self.ctx.bel_location(driver_bel);
            if let Some((source_x, source_y)) = scan_tile_xy(self.ctx.wire_name(root)) {
                source_loc = crate::device::Loc::new(source_x, source_y, 0);
            }
            for bel in all_bels(&self.ctx) {
                if self.ctx.dev.bel(bel).ty != ids::GENERIC_SLICE || !self.check_bel_avail(bel) {
                    continue;
                }
                if !self.mcu_entry_corridor_contains(terminal, bel) {
                    continue;
                }
                let output = self.ctx.bel_pin_wire_checked(bel, ids::F)?;
                if output.is_none() {
                    continue;
                }
                let loc = self.ctx.bel_location(bel);
                for ep in 0..4 {
                    let pin = self.ctx.bel_pin_wire_checked(bel, LUT_I[ep])?;
                    if pin.is_none() || !source_reach.contains(&(pin.0 as i32)) {
                        continue;
                    }
                    for tp in 0..4 {
                        if !terminal_reach[tp].contains(&(output.0 as i32)) {
                            continue;
                        }
                        let score = ((loc.x - source_loc.x).abs() + (loc.y - source_loc.y).abs())
                            * 1000
                            + tp as i32 * 100
                            + ep as i32 * 20
                            + loc.z;
                        if score < best_score
                            || (score == best_score && (bel.0 as i32) < (best.0 as i32))
                        {
                            best = bel;
                            best_score = score;
                            best_entry_pin = ep as i32;
                            best_terminal_pin = tp as i32;
                        }
                    }
                }
            }
            if best.is_none() {
                bail!(
                    "agrv2k: no available two-stage graph bridge for {}",
                    self.ctx.cell_name(terminal)
                );
            }
            let stem = format!("{}$entry", self.ctx.cell_name(terminal));
            let (entry_cell, entry_net) = self.create_bram_identity(&stem)?;
            self.ctx.cell_mut(entry_cell).params.insert(
                ids::INIT,
                Property::int(IDENTITY[best_entry_pin as usize], 16),
            );
            self.ctx
                .connect_port(entry_cell, LUT_I[best_entry_pin as usize], bridge.original);
            // The witness establishes feasible pins, not a joint placement.
            // Leave the entry movable so native placement can spread competing
            // MCU roots; its ordinary fixed-input/corridor checks still apply.
            self.ctx.disconnect_port(terminal, ids::I0);
            self.ctx
                .connect_port(terminal, LUT_I[best_terminal_pin as usize], entry_net);
            self.ctx.cell_mut(terminal).params.insert(
                ids::INIT,
                Property::int(IDENTITY[best_terminal_pin as usize], 16),
            );
            if self.ctx.net(bridge.original).users.len() == 1 {
                let mut possible: Vec<i32> = Vec::new();
                for bel in all_bels(&self.ctx) {
                    if self.ctx.dev.bel(bel).ty != ids::GENERIC_SLICE
                        || !self.mcu_entry_corridor_contains(entry_cell, bel)
                    {
                        continue;
                    }
                    let incoming = self
                        .ctx
                        .bel_pin_wire_checked(bel, LUT_I[best_entry_pin as usize])?;
                    let outgoing = self.ctx.bel_pin_wire_checked(bel, ids::F)?;
                    if incoming.is_some()
                        && outgoing.is_some()
                        && source_reach.contains(&(incoming.0 as i32))
                        && terminal_reach[best_terminal_pin as usize].contains(&(outgoing.0 as i32))
                    {
                        possible.push(incoming.0 as i32);
                    }
                }
                self.ua
                    .bram_entry_possible_inputs
                    .entry(bridge.original)
                    .or_default()
                    .extend(possible);
            }
            self.ua
                .mcu_corridor_bounds
                .lock()
                .unwrap()
                .remove(&terminal); // it no longer has a direct MCU input
            self.ctx.log.info(format!(
                "agrv2k: automatic BRAM bridge {} uses two stages (feasible entry {} I[{}] -> I[{}], movable)",
                self.ctx.cell_name(terminal),
                self.ctx.bel_name(best),
                best_entry_pin,
                best_terminal_pin
            ));
        }
        Ok(())
    }

    /// `pack_entry_buffers`: buffer each MCU entry lane (one identity LUT per
    /// lane) of an unplaced slice no available site can receive directly.
    pub fn pack_entry_buffers(&mut self) -> Result<()> {
        let mut new_cells: Vec<CellIdx> = Vec::new();
        let mut new_nets: Vec<NetIdx> = Vec::new();
        let mut n_buf = 0;
        let mut victims: Vec<(CellIdx, Vec<Id>)> = Vec::new();
        let mut reach_cache: HashMap<i32, HashSet<i32>> = HashMap::new();
        {
            let ctx = &self.ctx;
            let mut reach = |root: WireId, target: i32| -> bool {
                let set = reach_cache.entry(root.0 as i32).or_insert_with(|| {
                    let mut seen = HashSet::new();
                    let mut q = Vec::new();
                    if root.is_some() {
                        seen.insert(root.0 as i32);
                        q.push(root);
                    }
                    let mut head = 0;
                    while head < q.len() {
                        for &pip in ctx.dev.pips_downhill(q[head]) {
                            let dst = ctx.dev.pip(pip).dst;
                            if seen.insert(dst.0 as i32) {
                                q.push(dst);
                            }
                        }
                        head += 1;
                    }
                    seen
                });
                set.contains(&target)
            };
            for ci in ctx.cell_list() {
                let c = ctx.cell(ci);
                if c.ty != ids::GENERIC_SLICE || c.bel.is_some() || c.cluster.is_some() {
                    continue;
                }
                let direct_d_pool = native_direct_d_pool_cell(ctx, Some(ci));
                let mut mcu_pins: Vec<Id> = Vec::new();
                for (&port_name, port) in c.ports.iter() {
                    if port.dir == PortType::In
                        && let Some(net) = port.net
                        && ctx
                            .net(net)
                            .driver
                            .is_some_and(|d| ctx.cell(d.cell).ty == ids::MCU_DIN)
                    {
                        mcu_pins.push(port_name);
                    }
                }
                if mcu_pins.is_empty() || (!direct_d_pool && mcu_pins.len() < 2) {
                    continue;
                }
                let mut direct_site = false;
                for bel in all_bels(ctx) {
                    if ctx.dev.bel(bel).ty != ids::GENERIC_SLICE || !self.check_bel_avail(bel) {
                        continue;
                    }
                    // A reachable ordinary site is not a solution for a register
                    // constrained to the direct-D pool. Even a single MCU input
                    // needs an entry buffer when no allowed site can receive it.
                    if direct_d_pool
                        && (!native_direct_d_pool_site(ctx, bel)
                            || !self.mcu_entry_corridor_contains(ci, bel))
                    {
                        continue;
                    }
                    let mut all = true;
                    for &pin in &mcu_pins {
                        let net = ctx.get_port(ci, pin).unwrap();
                        let d = ctx.net(net).driver.unwrap();
                        let root = ctx.bel_pin_wire_checked(ctx.cell(d.cell).bel, d.port)?;
                        let target = ctx.bel_pin_wire_checked(bel, pin)?;
                        if target.is_none() || !reach(root, target.0 as i32) {
                            all = false;
                            break;
                        }
                    }
                    if all {
                        direct_site = true;
                        break;
                    }
                }
                if !direct_site {
                    victims.push((ci, mcu_pins));
                }
            }
        }
        // ONE buffer per entry net (the vendor has one identity buffer per
        // lane); every victim pin of that lane reconnects to the shared
        // buffered net.  Single-entry consumers keep their direct connection.
        let mut buffered: HashMap<NetIdx, NetIdx> = HashMap::new();
        for (ci, pins) in &victims {
            let ci = *ci;
            for &pin in pins {
                let entry_net = self.ctx.get_port(ci, pin).unwrap();
                let bnet = if let Some(&existing) = buffered.get(&entry_net) {
                    existing
                } else {
                    // The lane's conducting cone reaches only the IMUX index
                    // the vendor identity site used; pick the buffer's input
                    // pin from what the cone actually offers.
                    let ctx = &self.ctx;
                    let d = ctx.net(entry_net).driver.unwrap();
                    let din = d.cell;
                    let root = ctx.bel_pin_wire_checked(ctx.cell(din).bel, d.port)?;
                    let mut pin_seen = [false; 4];
                    let mut seen: HashSet<i32> = HashSet::new();
                    if root.is_some() {
                        seen.insert(root.0 as i32);
                        let mut q = vec![root];
                        let mut h = 0;
                        while h < q.len() {
                            for &pip in ctx.dev.pips_downhill(q[h]) {
                                let dst = ctx.dev.pip(pip).dst;
                                if !seen.insert(dst.0 as i32) {
                                    continue;
                                }
                                q.push(dst);
                            }
                            h += 1;
                        }
                        // Do not infer a LUT pin merely from an IMUX-number
                        // suffix.  The cone can also enter BRAM terminals
                        // (HADDR[4], for example, reaches BramTILE IMUX07),
                        // which previously selected I[3] even though no logic
                        // slice exposed a reachable I[3].  Query actual slice
                        // BEL pins so the inserted identity buffer is
                        // guaranteed to have at least one legal placement.
                        for b in all_bels(ctx) {
                            if ctx.dev.bel(b).ty != ids::GENERIC_SLICE || !self.check_bel_avail(b) {
                                continue;
                            }
                            for cand in 0..4 {
                                let pw = ctx.bel_pin_wire_checked(b, LUT_I[cand])?;
                                if pw.is_some() && seen.contains(&(pw.0 as i32)) {
                                    pin_seen[cand] = true;
                                }
                            }
                        }
                    }
                    let Some(k) = [3usize, 2, 1, 0].into_iter().find(|&cand| pin_seen[cand]) else {
                        bail!(
                            "agrv2k: entry {} reaches no LUT input pin; cannot buffer it",
                            ctx.cell_name(din)
                        );
                    };
                    let bname = format!("{}_MCUBUF", ctx.cell_name(din));
                    let width = 1usize << self.ctx.dev.lut_k;
                    let buf = create_generic_cell(&mut self.ctx, ids::GENERIC_SLICE, &bname)?;
                    self.ctx
                        .cell_mut(buf)
                        .params
                        .insert(ids::INIT, Property::int(IDENTITY[k], width));
                    let bnet_name = self.ctx.id(&format!("{bname}_NET"));
                    let bnet = self.ctx.new_detached_net(bnet_name);
                    self.ctx.connect_port(buf, LUT_I[k], entry_net);
                    self.ctx.connect_port(buf, ids::F, bnet);
                    new_nets.push(bnet);
                    new_cells.push(buf);
                    buffered.insert(entry_net, bnet);
                    n_buf += 1;
                    bnet
                };
                self.ctx.disconnect_port(ci, pin);
                self.ctx.connect_port(ci, pin, bnet);
            }
            self.ua.mcu_corridor_bounds.lock().unwrap().remove(&ci); // direct MCU inputs now terminate at the buffer
        }
        for nc in new_cells {
            self.ctx.attach_cell(nc);
        }
        for nn in new_nets {
            self.ctx.attach_net(nn);
        }
        if n_buf != 0 {
            self.ctx.log.info(format!(
                "agrv2k: buffered {n_buf} multi-entry MCU input pin(s) through identity LUT(s)"
            ));
        }
        Ok(())
    }

    /// `pack_bram_output_reach_bridges`: re-drive a BRAM output lane whose
    /// egress reaches slice pins in at most two tiles through one locked
    /// identity LUT (`AGRV2K_BRAM_PINPACK`, unless
    /// `AGRV2K_NO_BRAM_OUTPUT_REACH_BRIDGE`).
    pub(super) fn plan_bram_output_reach_bridges(
        &self,
        input_sites: &HashSet<BelId>,
        input_drivers: &HashSet<CellIdx>,
    ) -> Result<Vec<BramOutputBridge>> {
        if !self.ctx.env.is_set("AGRV2K_BRAM_PINPACK")
            || self.ctx.env.is_set("AGRV2K_NO_BRAM_OUTPUT_REACH_BRIDGE")
        {
            return Ok(Vec::new());
        }
        let slice = ids::GENERIC_SLICE;
        const NARROW_TILES: usize = 2;
        let mut bridges: Vec<BramOutputBridge> = Vec::new();
        {
            let ctx = &self.ctx;
            let mut rams: Vec<Id> = ctx
                .cells
                .iter()
                .filter(|&(_, &c)| ctx.cell(c).ty == ids::ALTA_BRAM9K)
                .map(|(&n, _)| n)
                .collect();
            rams.sort_by(|&a, &b| ctx.s(a).cmp(ctx.s(b)));
            let mut taken: HashSet<BelId> = HashSet::new();
            for ram_name in rams {
                let ram = ctx.cell_by_name(ram_name).unwrap();
                let mut bel = assigned_or_requested_bram_bel(ctx, ram)?;
                if bel.is_none() {
                    bel = ctx.bel_by_name_str("X13Y4_BRAM");
                }
                if bel.is_none() {
                    continue;
                }
                let mut ports: Vec<Id> = ctx
                    .cell(ram)
                    .ports
                    .iter()
                    .filter(|(_, p)| p.dir == PortType::Out && p.net.is_some())
                    .map(|(&n, _)| n)
                    .collect();
                ports.sort_by(|&a, &b| ctx.s(a).cmp(ctx.s(b)));
                for port in ports {
                    let net = ctx.get_port(ram, port).unwrap();
                    let users: Vec<PortRef> = ctx
                        .net(net)
                        .users
                        .iter()
                        .map(|(_, u)| *u)
                        .filter(|u| {
                            ctx.cell(u.cell).ty == slice
                                && ctx.cell(u.cell).bel.is_none()
                                && !input_drivers.contains(&u.cell)
                        })
                        .collect();
                    if users.is_empty() {
                        continue;
                    }
                    let source = ctx.bel_pin_wire_checked(bel, port)?;
                    if source.is_none() {
                        continue;
                    }
                    let reach = self.reachable_from(source);
                    let mut tiles: BTreeSet<i32> = BTreeSet::new();
                    let mut sites: Vec<(BelId, usize)> = Vec::new();
                    for b in all_bels(ctx) {
                        if ctx.dev.bel(b).ty != slice {
                            continue;
                        }
                        for k in 0..4 {
                            let pw = ctx.bel_pin_wire_checked(b, LUT_I[k])?;
                            if pw.is_none() || !reach.contains(&(pw.0 as i32)) {
                                continue;
                            }
                            let l = ctx.bel_location(b);
                            tiles.insert((l.x << 8) | (l.y & 0xff));
                            if self.check_bel_avail(b)
                                && !taken.contains(&b)
                                && !input_sites.contains(&b)
                            {
                                sites.push((b, k));
                            }
                        }
                    }
                    if tiles.len() > NARROW_TILES {
                        continue;
                    }
                    if sites.is_empty() {
                        bail!(
                            "agrv2k: BRAM output {} reaches slice input pins in only {} tile(s) and none of them is free for an identity bridge",
                            ctx.s(port),
                            tiles.len()
                        );
                    }
                    sites.sort_by_key(|&(b, k)| {
                        let l = ctx.bel_location(b);
                        (k, l.x, l.y, l.z)
                    });
                    taken.insert(sites[0].0);
                    bridges.push(BramOutputBridge {
                        ram,
                        port,
                        net,
                        site: sites[0].0,
                        pin: sites[0].1,
                        users,
                    });
                }
            }
        }
        Ok(bridges)
    }

    pub fn pack_bram_output_reach_bridges(&mut self) -> Result<()> {
        let bridges = self.plan_bram_output_reach_bridges(&HashSet::new(), &HashSet::new())?;
        let slice = ids::GENERIC_SLICE;
        for bridge in &bridges {
            let lane: String = self
                .ctx
                .s(bridge.port)
                .chars()
                .map(|ch| if ch == '[' || ch == ']' { '_' } else { ch })
                .collect();
            let bname = format!("{}_{}OUTBRIDGE", self.ctx.cell_name(bridge.ram), lane);
            let width = 1usize << self.ctx.dev.lut_k;
            let port_str = self.ctx.s(bridge.port).to_string();
            let buf = create_generic_cell(&mut self.ctx, slice, &bname)?;
            self.ctx
                .cell_mut(buf)
                .params
                .insert(ids::INIT, Property::int(IDENTITY[bridge.pin], width));
            self.ctx
                .cell_mut(buf)
                .attrs
                .insert(ids::AGRV2K_BRAM_OUTPUT_BRIDGE, Property::string(port_str));
            let bnet_name = self.ctx.id(&format!("{bname}_NET"));
            let bnet = self.ctx.new_detached_net(bnet_name);
            for user in &bridge.users {
                self.ctx.disconnect_port(user.cell, user.port);
                self.ctx.connect_port(user.cell, user.port, bnet);
            }
            self.ctx.connect_port(buf, LUT_I[bridge.pin], bridge.net);
            self.ctx.connect_port(buf, ids::F, bnet);
            self.ctx.attach_cell(buf);
            self.ctx.attach_net(bnet);
            self.bind_bel(bridge.site, buf, Strength::Locked);
            self.ctx.log.info(format!(
                "agrv2k: BRAM output {} egress reaches few slice pins; bridged {} consumer(s) through identity LUT '{}' at {}.I[{}]",
                self.ctx.s(bridge.port),
                bridge.users.len(),
                bname,
                self.ctx.bel_name(bridge.site),
                bridge.pin
            ));
        }
        Ok(())
    }

    /// `pack_analog_output_bridges`: re-drive every narrow-egress MCU/analog
    /// lane output with unplaced slice consumers through one identity LUT
    /// locked at the reachable slice pin nearest the block (unless
    /// `AGRV2K_NO_ANALOG_OUTPUT_BRIDGE`).
    pub fn pack_analog_output_bridges(&mut self) -> Result<()> {
        if self.ctx.env.is_set("AGRV2K_NO_ANALOG_OUTPUT_BRIDGE") {
            return Ok(());
        }
        let slice = ids::GENERIC_SLICE;
        let lane_bel = |arch: &Arch, cell: CellIdx| {
            let c = arch.ctx.cell(cell);
            if c.bel.is_some() {
                return c.bel;
            }
            arch.ua
                .unique_bel_by_type
                .get(&c.ty)
                .copied()
                .unwrap_or(BelId::NONE)
        };
        let mut names: Vec<Id> = self
            .ctx
            .cells
            .iter()
            .filter(|&(_, &c)| {
                self.ctx.s(self.ctx.cell(c).ty).starts_with("MCU_") && lane_bel(self, c).is_some()
            })
            .map(|(&n, _)| n)
            .collect();
        names.sort_by(|&a, &b| self.ctx.s(a).cmp(self.ctx.s(b)));
        // Slices where bitgen reads an identity LUT as a characterized
        // route-through and insists on its one known input edge.
        let mut route_through_sites: BTreeSet<(i32, i32, i32)> = BTreeSet::new();
        if let Some(data) = self.ctx.env.get("AGRV2K_DATA")
            && let Ok(bytes) = std::fs::read(format!("{data}/route_through_footprints.csv"))
        {
            let text = String::from_utf8_lossy(&bytes);
            for line in text.split('\n').skip(1) {
                if !line.contains("fail_closed") {
                    continue;
                }
                let mut s = Scan::new(line);
                let parsed = (|| {
                    let x = s.int()?;
                    s.lit(",")?;
                    let y = s.int()?;
                    s.lit(",")?;
                    Some((x, y, s.int()?))
                })();
                if let Some(xyz) = parsed {
                    route_through_sites.insert(xyz);
                }
            }
        }
        let mut taken: HashSet<BelId> = HashSet::new();
        for name in names {
            let din = self.ctx.cell_by_name(name).unwrap();
            let ports: Vec<(Id, PortType, Option<NetIdx>)> = self
                .ctx
                .cell(din)
                .ports
                .iter()
                .map(|(&n, p)| (n, p.dir, p.net))
                .collect();
            for (port_name, dir, net) in ports {
                let (PortType::Out, Some(net)) = (dir, net) else {
                    continue;
                };
                let ctx = &self.ctx;
                let source = ctx.bel_pin_wire_checked(lane_bel(self, din), port_name)?;
                if source.is_none() {
                    continue;
                }
                let ty = ctx.s(ctx.cell(din).ty);
                // The QFN-32 lanes of the AHB master port, DMA handshake, MAC0
                // and SPI0's quad lines leave through a BufMUX and reach as
                // little of the fabric.
                let package_lane = ty.starts_with("MCU_SLAVE_AHB_")
                    || ty.starts_with("MCU_DMA_")
                    || ty.starts_with("MCU_MAC0_")
                    || ty.starts_with("MCU_SPI0_IO");
                let source_name = ctx.wire_name(source);
                let (sx, sy) = if package_lane {
                    match scan_tile_family(source_name, "BufMUX") {
                        Some((x, y, _)) => (x, y),
                        None => continue,
                    }
                } else {
                    match scan_tile_family(source_name, "InputMUX") {
                        Some((x, y, _)) if x == 22 && (7..=12).contains(&y) => (x, y),
                        _ => continue,
                    }
                };
                let users: Vec<PortRef> = ctx
                    .net(net)
                    .users
                    .iter()
                    .map(|(_, u)| *u)
                    .filter(|u| ctx.cell(u.cell).ty == slice && ctx.cell(u.cell).bel.is_none())
                    .collect();
                if users.is_empty() {
                    continue;
                }
                let reach = self.reachable_from(source);
                let mut best = BelId::NONE;
                let mut best_pin: usize = 0;
                let mut best_cost = i32::MAX;
                for b in all_bels(ctx) {
                    if ctx.dev.bel(b).ty != slice || !self.check_bel_avail(b) || taken.contains(&b)
                    {
                        continue;
                    }
                    let l = ctx.bel_location(b);
                    if route_through_sites.contains(&(l.x, l.y, l.z)) {
                        continue;
                    }
                    for k in 0..4 {
                        let pw = ctx.bel_pin_wire_checked(b, LUT_I[k])?;
                        if pw.is_none() || !reach.contains(&(pw.0 as i32)) {
                            continue;
                        }
                        // A bridge is an identity LUT, which bitgen emits only
                        // behind a characterized final hop: one from its own tile.
                        if package_lane {
                            let tile = format!("X{}Y{}_", l.x, l.y);
                            let mut local = false;
                            for &pip in ctx.dev.pips_uphill(pw) {
                                let src = ctx.dev.pip(pip).src;
                                local |= reach.contains(&(src.0 as i32))
                                    && ctx.wire_name(src).starts_with(&tile);
                            }
                            if !local {
                                continue;
                            }
                        }
                        let cost = ((l.x - sx).abs() + (l.y - sy).abs()) * 64 + l.z * 4 + k as i32;
                        if cost < best_cost {
                            best = b;
                            best_pin = k;
                            best_cost = cost;
                        }
                    }
                }
                if best.is_none() {
                    bail!(
                        "agrv2k: lane output {} reaches no free slice input pin",
                        ctx.net_name(net)
                    );
                }
                taken.insert(best);
                let bname = format!("{}_REACHBRIDGE", ctx.s(name));
                let width = 1usize << ctx.dev.lut_k;
                let buf = create_generic_cell(&mut self.ctx, slice, &bname)?;
                self.ctx
                    .cell_mut(buf)
                    .params
                    .insert(ids::INIT, Property::int(IDENTITY[best_pin], width));
                let bnet_name = self.ctx.id(&format!("{bname}_NET"));
                let bnet = self.ctx.new_detached_net(bnet_name);
                for user in &users {
                    self.ctx.disconnect_port(user.cell, user.port);
                    self.ctx.connect_port(user.cell, user.port, bnet);
                }
                self.ctx.connect_port(buf, LUT_I[best_pin], net);
                self.ctx.connect_port(buf, ids::F, bnet);
                self.ctx.attach_cell(buf);
                self.ctx.attach_net(bnet);
                self.bind_bel(best, buf, Strength::Locked);
                self.ctx.log.info(format!(
                    "agrv2k: lane output {} bridged for {} consumer(s) through '{}' at {}.I[{}]",
                    self.ctx.net_name(net),
                    users.len(),
                    bname,
                    self.ctx.bel_name(best),
                    best_pin
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agrv2k::reach::tests::chain_arch;

    #[test]
    fn bridge_reach_both_directions() {
        let arch = chain_arch(4, |_, _| {});
        assert!(arch.bram_bridge_reach(WireId::NONE, false).is_empty());
        assert_eq!(
            arch.bram_bridge_reach(WireId(1), false),
            HashSet::from([1, 2, 3])
        );
        assert_eq!(
            arch.bram_bridge_reach(WireId(1), true),
            HashSet::from([0, 1])
        );
    }

    #[test]
    fn identity_names_avoid_collisions() {
        let mut arch = chain_arch(1, |_, _| {});
        let (c0, n0) = arch.create_bram_identity("ram$bridge$A").unwrap();
        let (c1, n1) = arch.create_bram_identity("ram$bridge$A").unwrap();
        assert_eq!(arch.ctx.cell_name(c0), "ram$bridge$A");
        assert_eq!(arch.ctx.net_name(n0), "ram$bridge$A$out");
        assert_eq!(arch.ctx.cell_name(c1), "ram$bridge$A$0");
        assert_eq!(arch.ctx.net_name(n1), "ram$bridge$A$0$out");
        assert_eq!(arch.ctx.net(n1).driver.unwrap().cell, c1);
        let init = arch.ctx.cell(c1).params.get(&ids::INIT).unwrap();
        assert_eq!((init.as_int64(), init.size()), (0xaaaa, 16));
        // A net alone taking the name also forces a suffix.
        let taken = arch.ctx.id("x$out");
        arch.ctx.create_net(taken);
        let (c2, _) = arch.create_bram_identity("x").unwrap();
        assert_eq!(arch.ctx.cell_name(c2), "x$0");
    }

    #[test]
    fn sscanf_shapes() {
        assert_eq!(
            scan_tile_family("X22Y10_InputMUX00", "InputMUX"),
            Some((22, 10, 0))
        );
        assert_eq!(scan_tile_family("X22Y10_BufMUX3", "InputMUX"), None);
        assert_eq!(scan_tile_xy("X13Y9_RMUX1"), Some((13, 9)));
        assert_eq!(scan_tile_xy("X13Y9"), Some((13, 9)));
        assert_eq!(scan_tile_xy("Y13X9_"), None);
    }
}
