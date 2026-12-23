//! Slice F1: `AgrvImpl` lines 10382-11553. Shared hard-input ingress checks,
//! graph reachability caches, tile conduction, MCU entry corridors, carry site
//! reservation, region bels, fixed endpoint reach, the MCU endpoint owner and
//! route audit, carry footprints. (`endpoint_escape_box`, 10601-10657, is in
//! `delay.rs`.)

use super::csv::Scan;
use super::requirements::{mcu_endpoint_intent, mcu_endpoint_requirement};
use super::state::{McuCorridorBounds, SharedIngressCheck, SharedIngressNet, WalkScratch};
use super::{Arch, tkey};
use crate::collections::Pool;
use crate::ctx::{CellIdx, Ctx, NetIdx, Strength};
use crate::device::{BelId, Loc, PipId, PortType, WireId};
use crate::id::{Id, ids};
use anyhow::{Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// `ctx->getBelPinWire` in a `const` predicate: nextpnr `log_error`s on an
/// absent pin, which ends the run; here that is a panic with the same text.
fn pin_wire(ctx: &Ctx, bel: BelId, pin: Id) -> WireId {
    ctx.bel_pin_wire_checked(bel, pin)
        .unwrap_or_else(|e| panic!("{e}"))
}

/// `sscanf(name, "X%dY%d_", &x, &y) == 2`.
fn scan_tile_xy(name: &str) -> Option<(i32, i32)> {
    let mut s = Scan::new(name);
    s.lit("X")?;
    let x = s.int()?;
    s.lit("Y")?;
    Some((x, s.int()?))
}

/// `ctx->getBels()`.
fn all_bels(ctx: &Ctx) -> impl Iterator<Item = BelId> {
    (0..ctx.dev.bels.len()).map(|i| BelId(i as u32))
}

impl Arch {
    /// `prepare_shared_ingress_checks`: for every first-hop wire two or more
    /// fixed-source nets can reach, record which wires each net reaches with
    /// and without passing it.
    ///
    /// The C++ keys the per-wire owners by `NetInfo *` (allocation order);
    /// here by net index, the same order for nets created in sequence.
    pub fn prepare_shared_ingress_checks(&mut self) -> Result<()> {
        self.ua.shared_ingress_checks.clear();
        self.ua.shared_ingress_by_net.clear();
        // A graph cut is a necessary ownership condition, not a choice of
        // routing policy. Compute it once before placement for fixed sources.
        let mut sharing: BTreeMap<i32, BTreeMap<NetIdx, WireId>> = BTreeMap::new();
        {
            let ctx = &self.ctx;
            for net in ctx.net_list() {
                let Some(driver) = ctx.net(net).driver else {
                    continue;
                };
                let dc = ctx.cell(driver.cell);
                if dc.ty == ids::GENERIC_SLICE {
                    continue;
                }
                let mut fixed = BelId::NONE;
                if let Some(&unique) = self.ua.unique_bel_by_type.get(&dc.ty) {
                    fixed = unique;
                }
                if dc.bel.is_some() && dc.bel_strength == Strength::Locked {
                    fixed = dc.bel;
                }
                // Do not freeze the topology of a movable multi-site hard cell.
                if fixed.is_none() {
                    continue;
                }
                let source = ctx.bel_pin_wire_checked(fixed, driver.port)?;
                if source.is_none() {
                    continue;
                }
                for &pip in ctx.dev.pips_downhill(source) {
                    sharing
                        .entry(ctx.dev.pip(pip).dst.0 as i32)
                        .or_default()
                        .insert(net, source);
                }
            }
        }
        let mut checks: Vec<SharedIngressCheck> = Vec::new();
        let mut by_net: HashMap<NetIdx, Vec<i32>> = HashMap::new();
        for (&wire_index, owners) in &sharing {
            if owners.len() < 2 {
                continue;
            }
            let mut check = SharedIngressCheck {
                wire: WireId(wire_index as u32),
                nets: Vec::new(),
            };
            for (&net, &source) in owners {
                let mut item = SharedIngressNet {
                    net,
                    reachable: self.reachable_from(source),
                    avoiding: Pool::new(),
                };
                let mut queue: VecDeque<WireId> = VecDeque::new();
                if source != check.wire {
                    item.avoiding.insert(source.0 as i32);
                    queue.push_back(source);
                }
                while let Some(wire) = queue.pop_front() {
                    for &pip in self.ctx.dev.pips_downhill(wire) {
                        let next = self.ctx.dev.pip(pip).dst;
                        if next != check.wire && item.avoiding.insert(next.0 as i32) {
                            queue.push_back(next);
                        }
                    }
                }
                by_net
                    .entry(item.net)
                    .or_default()
                    .push(checks.len() as i32);
                check.nets.push(item);
            }
            checks.push(check);
        }
        self.ua.shared_ingress_checks = checks;
        self.ua.shared_ingress_by_net = by_net;
        self.ctx.log.info(format!(
            "agrv2k: prepared {} shared hard-input first-hop checks",
            self.ua.shared_ingress_checks.len()
        ));
        Ok(())
    }

    /// `shared_ingress_valid`: refuse a candidate under which two distinct
    /// nets would both need the same shared first-hop wire.
    pub fn shared_ingress_valid(
        &self,
        cell: CellIdx,
        candidate: BelId,
        explain_invalid: bool,
    ) -> bool {
        let ctx = &self.ctx;
        let mut checked: Pool<i32> = Pool::new();
        for (_, port) in ctx.cell(cell).ports.iter() {
            let (PortType::In, Some(net)) = (port.dir, port.net) else {
                continue;
            };
            let Some(found) = self.ua.shared_ingress_by_net.get(&net) else {
                continue;
            };
            for &index in found {
                if !checked.insert(index) {
                    continue;
                }
                let check = &self.ua.shared_ingress_checks[index as usize];
                let mut required_owner: Option<NetIdx> = None;
                for owner in &check.nets {
                    let mut required = false;
                    for (_, user) in ctx.net(owner.net).users.iter() {
                        let target_bel = if user.cell == cell {
                            candidate
                        } else {
                            ctx.cell(user.cell).bel
                        };
                        if target_bel.is_none() {
                            continue;
                        }
                        let target = pin_wire(ctx, target_bel, user.port);
                        if target.is_some()
                            && owner.reachable.contains(&(target.0 as i32))
                            && !owner.avoiding.contains(&(target.0 as i32))
                        {
                            required = true;
                            break;
                        }
                    }
                    if !required {
                        continue;
                    }
                    if let Some(prev) = required_owner {
                        if explain_invalid {
                            ctx.log.info(format!(
                                "agrv2k validity: distinct nets '{}' and '{}' both require shared wire {}",
                                ctx.net_name(prev),
                                ctx.net_name(owner.net),
                                ctx.wire_name(check.wire)
                            ));
                        }
                        return false;
                    }
                    required_owner = Some(owner.net);
                }
            }
        }
        true
    }

    /// `tiles_conduct`: same tile, or a conducting (K-hop when configured)
    /// tile pair.
    pub fn tiles_conduct(&self, source_x: i32, source_y: i32, sink_x: i32, sink_y: i32) -> bool {
        if source_x == sink_x && source_y == sink_y {
            return true; // same tile: intra-tile crossbar (even-slot invariant guarantees the pair conducts)
        }
        let source = tkey(source_x, source_y);
        let sink = tkey(sink_x, sink_y);
        if !self.ua.tile_reach.is_empty() {
            return self
                .ua
                .tile_reach
                .get(&source)
                .is_some_and(|s| s.contains(&sink));
        }
        self.ua
            .tile_adj
            .get(&source)
            .is_some_and(|s| s.contains(&sink))
    }

    /// `reachable_from`: every wire downhill of `source` (itself included),
    /// cached by source.
    pub fn reachable_from(&self, source: WireId) -> Arc<HashSet<i32>> {
        if let Some(found) = self
            .ua
            .downhill_reach
            .lock()
            .unwrap()
            .get(&(source.0 as i32))
        {
            return found.clone();
        }
        let dev = &self.ctx.dev;
        let mut seen: HashSet<i32> = HashSet::from([source.0 as i32]);
        let mut queue = vec![source];
        let mut head = 0;
        while head < queue.len() {
            for &pip in dev.pips_downhill(queue[head]) {
                let dst = dev.pip(pip).dst;
                if seen.insert(dst.0 as i32) {
                    queue.push(dst);
                }
            }
            head += 1;
        }
        self.ua
            .downhill_reach
            .lock()
            .unwrap()
            .entry(source.0 as i32)
            .or_insert_with(|| Arc::new(seen))
            .clone()
    }

    /// `reaching`: every wire uphill of `target` (itself included), cached.
    pub fn reaching(&self, target: WireId) -> Arc<HashSet<i32>> {
        if let Some(found) = self.ua.uphill_reach.lock().unwrap().get(&(target.0 as i32)) {
            return found.clone();
        }
        let dev = &self.ctx.dev;
        let mut seen: HashSet<i32> = HashSet::from([target.0 as i32]);
        let mut queue = vec![target];
        let mut head = 0;
        while head < queue.len() {
            for &pip in dev.pips_uphill(queue[head]) {
                let src = dev.pip(pip).src;
                if seen.insert(src.0 as i32) {
                    queue.push(src);
                }
            }
            head += 1;
        }
        self.ua
            .uphill_reach
            .lock()
            .unwrap()
            .entry(target.0 as i32)
            .or_insert_with(|| Arc::new(seen))
            .clone()
    }

    /// `bounded_walk`: the wires downhill (or uphill) of `root`, root first in
    /// BFS order, or empty once more than 4096 wires are seen.
    pub fn bounded_walk(&self, root: WireId, downhill: bool) -> Vec<WireId> {
        let dev = &self.ctx.dev;
        let mut guard = self.ua.walk.lock().unwrap();
        let WalkScratch {
            stamp,
            epoch,
            queue,
        } = &mut *guard;
        if stamp.len() != dev.wires.len() {
            *stamp = vec![0; dev.wires.len()];
        }
        *epoch = epoch.wrapping_add(1);
        if *epoch == 0 {
            stamp.fill(0);
            *epoch = 1;
        }
        let epoch = *epoch;
        queue.clear();
        queue.push(root);
        stamp[root.index()] = epoch;
        let mut head = 0;
        while head < queue.len() {
            let wire = queue[head];
            let pips = if downhill {
                dev.pips_downhill(wire)
            } else {
                dev.pips_uphill(wire)
            };
            for &pip in pips {
                let next = if downhill {
                    dev.pip(pip).dst
                } else {
                    dev.pip(pip).src
                };
                if stamp[next.index()] == epoch {
                    continue;
                }
                stamp[next.index()] = epoch;
                queue.push(next);
                if queue.len() > 4096 {
                    queue.clear();
                    return Vec::new();
                }
            }
            head += 1;
        }
        queue.clone()
    }

    /// `local_input_can_be_driven_by`: `source` is in the bounded uphill walk
    /// of `target`; true when that walk is too large to bound.
    pub fn local_input_can_be_driven_by(&self, source: WireId, target: WireId) -> bool {
        let key = target.0 as i32;
        if self.ua.broad_input_roots.lock().unwrap().contains(&key) {
            return true;
        }
        let cached = self.ua.local_input_reach.lock().unwrap().get(&key).cloned();
        let set = match cached {
            Some(set) => set,
            None => {
                let queue = self.bounded_walk(target, false);
                if queue.is_empty() {
                    self.ua.broad_input_roots.lock().unwrap().insert(key);
                    return true;
                }
                let seen: HashSet<i32> = queue.iter().map(|w| w.0 as i32).collect();
                self.ua
                    .local_input_reach
                    .lock()
                    .unwrap()
                    .entry(key)
                    .or_insert_with(|| Arc::new(seen))
                    .clone()
            }
        };
        set.contains(&(source.0 as i32))
    }

    /// `reach_exact_enabled`: `AGRV2K_REACH_EXACT=1`.
    pub fn reach_exact_enabled(&self) -> bool {
        self.ua.hot.reach_exact
    }

    /// `local_output_can_reach`: whether `target` is downhill of `source`,
    /// optimistic for large components (exact with `AGRV2K_REACH_EXACT=1`).
    pub fn local_output_can_reach(&self, source: WireId, target: WireId) -> bool {
        if source.is_none() || target.is_none() {
            return false;
        }
        let dev = &self.ctx.dev;
        if self.reach_exact_enabled() {
            let cached = self
                .ua
                .exact_output_reach
                .lock()
                .unwrap()
                .get(&(source.0 as i32))
                .cloned();
            let seen = match cached {
                Some(seen) => seen,
                None => {
                    let mut seen = vec![false; dev.wires.len()];
                    seen[source.index()] = true;
                    let mut queue = vec![source];
                    let mut head = 0;
                    while head < queue.len() {
                        for &pip in dev.pips_downhill(queue[head]) {
                            let dst = dev.pip(pip).dst;
                            if !seen[dst.index()] {
                                seen[dst.index()] = true;
                                queue.push(dst);
                            }
                        }
                        head += 1;
                    }
                    self.ua
                        .exact_output_reach
                        .lock()
                        .unwrap()
                        .entry(source.0 as i32)
                        .or_insert_with(|| Arc::new(seen))
                        .clone()
                }
            };
            return seen[target.index()];
        }
        let key = source.0 as i32;
        if self.ua.broad_output_roots.lock().unwrap().contains(&key) {
            return self.local_input_can_be_driven_by(source, target);
        }
        let cached = self
            .ua
            .local_output_reach
            .lock()
            .unwrap()
            .get(&key)
            .cloned();
        let set = match cached {
            Some(set) => set,
            None => {
                let queue = self.bounded_walk(source, true);
                if queue.is_empty() {
                    self.ua.broad_output_roots.lock().unwrap().insert(key);
                    return self.local_input_can_be_driven_by(source, target);
                }
                let seen: HashSet<i32> = queue.iter().map(|w| w.0 as i32).collect();
                self.ua
                    .local_output_reach
                    .lock()
                    .unwrap()
                    .entry(key)
                    .or_insert_with(|| Arc::new(seen))
                    .clone()
            }
        };
        set.contains(&(target.0 as i32))
    }

    /// `local_slice_output_pairs_valid`: refuse slice-to-slice pairs proven
    /// unreachable in the admitted graph, and narrow outputs serving several
    /// slice users.
    pub fn local_slice_output_pairs_valid(
        &self,
        cell: CellIdx,
        candidate: BelId,
        explain_invalid: bool,
    ) -> bool {
        let ctx = &self.ctx;
        // Always reject pairs proven unreachable in the admitted graph. Large
        // components remain optimistic; this adds no routing edges or timing claim.
        let check = |net: NetIdx,
                     driver: Option<CellIdx>,
                     driver_port: Id,
                     user: Option<CellIdx>,
                     user_port: Id| {
            let (Some(driver), Some(user)) = (driver, user) else {
                return true;
            };
            if ctx.cell(driver).ty != ids::GENERIC_SLICE
                || ctx.cell(user).ty != ids::GENERIC_SLICE
                || user_port == ids::CLK
            {
                return true;
            }
            let source_bel = if driver == cell {
                candidate
            } else {
                ctx.cell(driver).bel
            };
            let target_bel = if user == cell {
                candidate
            } else {
                ctx.cell(user).bel
            };
            if source_bel.is_none() || target_bel.is_none() {
                return true;
            }
            let valid = self.local_output_can_reach(
                pin_wire(ctx, source_bel, driver_port),
                pin_wire(ctx, target_bel, user_port),
            );
            if !valid && explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: local output topology cannot conduct net '{}' from {}.{} to {}.{}",
                    ctx.net_name(net),
                    ctx.bel_name(source_bel),
                    ctx.s(driver_port),
                    ctx.bel_name(target_bel),
                    ctx.s(user_port)
                ));
            }
            valid
        };
        for (&port_name, port) in ctx.cell(cell).ports.iter() {
            let Some(net) = port.net else {
                continue;
            };
            let n = ctx.net(net);
            if port.dir == PortType::In {
                let (dc, dp) = n
                    .driver
                    .map_or((None, Id::NONE), |d| (Some(d.cell), d.port));
                if !check(net, dc, dp, Some(cell), port_name) {
                    return false;
                }
            }
            if port.dir == PortType::Out {
                for (_, user) in n.users.iter() {
                    if !check(net, Some(cell), port_name, Some(user.cell), user.port) {
                        return false;
                    }
                }
                // An output whose whole downstream graph is a few wires (the
                // X14Y4 SLICE0 route-through Q) cannot serve a net with several
                // slice users. Refuse it up front: once such a driver is placed,
                // the heap legaliser finds no tile for the users and never moves it.
                let slice_users = n
                    .users
                    .iter()
                    .filter(|(_, u)| ctx.cell(u.cell).ty == ids::GENERIC_SLICE)
                    .count();
                if slice_users > 1
                    && self.local_output_is_narrow(pin_wire(ctx, candidate, port_name))
                {
                    if explain_invalid {
                        ctx.log.info(format!(
                            "agrv2k validity: '{}' output {} at {} reaches only its own tile but net '{}' has {} slice users",
                            ctx.cell_name(cell),
                            ctx.s(port_name),
                            ctx.bel_name(candidate),
                            ctx.net_name(net),
                            slice_users
                        ));
                    }
                    return false;
                }
            }
        }
        true
    }

    /// `local_output_is_narrow`: the bounded downhill walk of `source` did
    /// not overflow.
    pub fn local_output_is_narrow(&self, source: WireId) -> bool {
        if source.is_none() || self.reach_exact_enabled() {
            return false;
        }
        self.local_output_can_reach(source, source);
        !self
            .ua
            .broad_output_roots
            .lock()
            .unwrap()
            .contains(&(source.0 as i32))
    }

    /// `first_slice_tiles_from`: the first slice tiles (`tkey`s) downhill of
    /// `source`, not walking past them. Cached.
    pub fn first_slice_tiles_from(&self, source: WireId) -> Arc<BTreeSet<i32>> {
        if let Some(found) = self
            .ua
            .first_slice_tiles
            .lock()
            .unwrap()
            .get(&(source.0 as i32))
        {
            return found.clone();
        }
        let ctx = &self.ctx;
        let mut entries: BTreeSet<i32> = BTreeSet::new();
        let mut seen: HashSet<i32> = HashSet::from([source.0 as i32]);
        let mut queue = vec![source];
        let mut head = 0;
        while head < queue.len() {
            for &pip in ctx.dev.pips_downhill(queue[head]) {
                let dst = ctx.dev.pip(pip).dst;
                if !seen.insert(dst.0 as i32) {
                    continue;
                }
                if let Some((x, y)) = scan_tile_xy(ctx.wire_name(dst))
                    && self.ua.slice_tiles.contains(&tkey(x, y))
                {
                    entries.insert(tkey(x, y));
                    continue; // first fabric tile only; do not wander across the mesh
                }
                queue.push(dst);
            }
            head += 1;
        }
        self.ua
            .first_slice_tiles
            .lock()
            .unwrap()
            .entry(source.0 as i32)
            .or_insert_with(|| Arc::new(entries))
            .clone()
    }

    /// `mcu_entry_corridor_contains`: whether `candidate` lies in the
    /// envelope of the first slice tiles of the X13 MCU_DIN roots feeding
    /// `cell` (always, for a cell driving a placed BRAM).
    pub fn mcu_entry_corridor_contains(&self, cell: CellIdx, candidate: BelId) -> bool {
        let ctx = &self.ctx;
        // The MCU entry-row envelope is a placement heuristic. A consumer
        // driving a fixed BRAM input has a competing physical constraint and
        // may use a conducting path across rows. Keep the exact input/output
        // reachability checks in fixed_endpoint_pins_reachable authoritative;
        // do not turn this attraction heuristic into an impossible intersection.
        for (_, port) in ctx.cell(cell).ports.iter() {
            let (PortType::Out, Some(net)) = (port.dir, port.net) else {
                continue;
            };
            for (_, user) in ctx.net(net).users.iter() {
                let uc = ctx.cell(user.cell);
                if uc.ty == ids::ALTA_BRAM9K && uc.bel.is_some() {
                    return true;
                }
            }
        }
        let cached = self
            .ua
            .mcu_corridor_bounds
            .lock()
            .unwrap()
            .get(&cell)
            .copied();
        let bounds = match cached {
            Some(b) => b,
            None => {
                let mut bounds = McuCorridorBounds::default();
                for (_, port) in ctx.cell(cell).ports.iter() {
                    let (PortType::In, Some(net)) = (port.dir, port.net) else {
                        continue;
                    };
                    let Some(driver) = ctx.net(net).driver else {
                        continue;
                    };
                    let dc = ctx.cell(driver.cell);
                    if dc.ty != ids::MCU_DIN || dc.bel.is_none() {
                        continue;
                    }
                    let source = pin_wire(ctx, dc.bel, driver.port);
                    match scan_tile_xy(ctx.wire_name(source)) {
                        Some((13, _)) => {}
                        _ => continue, // evidenced only at the fixed X13 wide-AHB boundary
                    }
                    for &entry in self.first_slice_tiles_from(source).iter() {
                        let (ex, ey) = (entry >> 8, entry & 0xff);
                        if !bounds.constrained {
                            bounds = McuCorridorBounds {
                                constrained: true,
                                min_x: ex,
                                min_y: ey,
                                max_y: ey,
                            };
                        } else {
                            bounds.min_x = bounds.min_x.max(ex);
                            bounds.min_y = bounds.min_y.min(ey);
                            bounds.max_y = bounds.max_y.max(ey);
                        }
                    }
                }
                *self
                    .ua
                    .mcu_corridor_bounds
                    .lock()
                    .unwrap()
                    .entry(cell)
                    .or_insert(bounds)
            }
        };
        if !bounds.constrained {
            return true;
        }
        let loc = ctx.bel_location(candidate);
        loc.x >= bounds.min_x && loc.y >= bounds.min_y && loc.y <= bounds.max_y
    }

    /// `carry_site_reserved`: whether `bel` is one of the at most 128 slice
    /// sites some narrow fixed MCU/IO/BRAM input can reach for an ordinary
    /// user. Computed (and logged) on first use.
    pub fn carry_site_reserved(&self, bel: BelId) -> bool {
        let reserved = self.ua.carry_reserved_bels.get_or_init(|| {
            let ctx = &self.ctx;
            let mut carry_reserved_bels: HashSet<i32> = HashSet::new();
            let slice = ids::GENERIC_SLICE;
            let slices: Vec<BelId> = all_bels(ctx)
                .filter(|&b| ctx.dev.bel(b).ty == slice)
                .collect();
            for cell in ctx.cell_list() {
                let ci = ctx.cell(cell);
                if ci.ty != slice
                    || ci.ports.contains_key(&ids::CIN)
                    || ci.ports.contains_key(&ids::COUT)
                {
                    continue;
                }
                for (&port_name, port) in ci.ports.iter() {
                    if port_name == ids::CLK || port.dir != PortType::In {
                        continue;
                    }
                    let Some(net) = port.net else {
                        continue;
                    };
                    let Some(driver) = ctx.net(net).driver else {
                        continue;
                    };
                    let dc = ctx.cell(driver.cell);
                    if driver.cell == cell || dc.ty == slice {
                        continue;
                    }
                    let mut driver_bel = dc.bel;
                    if driver_bel.is_none()
                        && let Some(&unique) = self.ua.unique_bel_by_type.get(&dc.ty)
                    {
                        driver_bel = unique;
                    }
                    if driver_bel.is_none() {
                        continue;
                    }
                    let source = pin_wire(ctx, driver_bel, driver.port);
                    if source.is_none() {
                        continue;
                    }
                    let reach = self.reachable_from(source);
                    let mut sites: Vec<i32> = Vec::new();
                    for &candidate in &slices {
                        let target = pin_wire(ctx, candidate, port_name);
                        if target.is_some()
                            && reach.contains(&(target.0 as i32))
                            && (dc.ty != ids::MCU_DIN
                                || self.mcu_entry_corridor_contains(cell, candidate))
                        {
                            sites.push(candidate.0 as i32);
                        }
                    }
                    // Only narrow inputs need protecting; a widely reachable
                    // driver leaves its users plenty of sites.
                    if sites.len() <= 128 {
                        carry_reserved_bels.extend(sites);
                    }
                }
            }
            ctx.log.info(format!(
                "agrv2k: {} slice site(s) reserved from carry segments for fixed-input users",
                carry_reserved_bels.len()
            ));
            carry_reserved_bels
        });
        reserved.contains(&(bel.0 as i32))
    }

    /// `in_constrained_region`: whether `bel` belongs to a region with
    /// constrained bels.
    pub fn in_constrained_region(&self, bel: BelId) -> bool {
        let region_bels = self.ua.region_bels.get_or_init(|| {
            let mut region_bels = HashSet::new();
            for region in &self.ctx.regions {
                if region.constr_bels {
                    for member in &region.bels {
                        region_bels.insert(member.0 as i32);
                    }
                }
            }
            region_bels
        });
        region_bels.contains(&(bel.0 as i32))
    }

    /// `fixed_endpoint_pins_reachable`: every fixed (non-slice) driver of
    /// `cell` reaches its pin at `candidate`, and every placed non-slice user
    /// is reachable from its output there.
    pub fn fixed_endpoint_pins_reachable(
        &self,
        cell: CellIdx,
        candidate: BelId,
        explain_invalid: bool,
    ) -> bool {
        let ctx = &self.ctx;
        let slice = ids::GENERIC_SLICE;
        for (&port_name, port) in ctx.cell(cell).ports.iter() {
            if port_name == ids::CLK {
                continue;
            }
            let Some(net) = port.net else {
                continue;
            };
            if port.dir == PortType::In
                && let Some(d) = ctx.net(net).driver
            {
                let driver = d.cell;
                let dc = ctx.cell(driver);
                let mut driver_bel = dc.bel;
                if driver_bel.is_none()
                    && let Some(&unique) = self.ua.unique_bel_by_type.get(&dc.ty)
                {
                    driver_bel = unique;
                }
                if driver != cell && dc.ty != slice && driver_bel.is_some() {
                    let source = pin_wire(ctx, driver_bel, d.port);
                    let target = pin_wire(ctx, candidate, port_name);
                    if (dc.ty == ids::MCU_DIN && !self.mcu_entry_corridor_contains(cell, candidate))
                        || source.is_none()
                        || target.is_none()
                        || !self.reachable_from(source).contains(&(target.0 as i32))
                    {
                        if explain_invalid {
                            ctx.log.info(format!(
                                "agrv2k validity: cell '{}' at {} cannot conduct fixed input net '{}' from '{}'",
                                ctx.cell_name(cell),
                                ctx.bel_name(candidate),
                                ctx.net_name(net),
                                ctx.cell_name(driver)
                            ));
                        }
                        return false;
                    }
                }
            }
            if port.dir != PortType::Out {
                continue;
            }
            let source = pin_wire(ctx, candidate, port_name);
            for (_, user) in ctx.net(net).users.iter() {
                let uc = ctx.cell(user.cell);
                if user.cell == cell || uc.ty == slice || uc.bel.is_none() {
                    continue;
                }
                let target = pin_wire(ctx, uc.bel, user.port);
                // The last fabric tile before an MCU sink is not a minimum
                // legal driver column. A source may reach it through the
                // mesh from the west; qualified registered observers do so.
                // Enforce real endpoint reachability, not that placement bias.
                if source.is_none()
                    || target.is_none()
                    || !self.reaching(target).contains(&(source.0 as i32))
                {
                    if explain_invalid {
                        ctx.log.info(format!(
                            "agrv2k validity: cell '{}' at {} cannot conduct fixed output net '{}' to '{}'",
                            ctx.cell_name(cell),
                            ctx.bel_name(candidate),
                            ctx.net_name(net),
                            ctx.cell_name(user.cell)
                        ));
                    }
                    return false;
                }
            }
        }
        true
    }

    /// `refresh_mcu_endpoint_owner`: find the one typed HWDATA25 endpoint and
    /// its owner net, refusing malformed, duplicate, misplaced or (once
    /// frozen) changed identities.
    pub fn refresh_mcu_endpoint_owner(
        &mut self,
        phase: &str,
        require_placement: bool,
        freeze: bool,
    ) -> Result<()> {
        let ctx = &self.ctx;
        let profile = &self.ua.mcu_endpoint_profile;
        let mut endpoint: Option<CellIdx> = None;
        let mut owner: Option<NetIdx> = None;
        let mut typed = 0;
        let mut active_sinks = 0;
        for cell in ctx.cell_list() {
            let intent = mcu_endpoint_intent(ctx, Some(cell));
            if !intent.present {
                continue;
            }
            typed += 1;
            if intent.malformed() {
                bail!(
                    "agrv2k: {} rejects malformed typed MCU endpoint '{}': {}",
                    phase,
                    ctx.cell_name(cell),
                    intent.error
                );
            }
            if endpoint.is_some() && endpoint != Some(cell) {
                bail!(
                    "agrv2k: {} rejects duplicate typed HWDATA25 endpoints",
                    phase
                );
            }
            endpoint = Some(cell);
            let bel = ctx.cell(cell).bel;
            if bel.is_some() && bel != profile.bel {
                bail!(
                    "agrv2k: {} typed HWDATA25 endpoint '{}' is at {}, not {}",
                    phase,
                    ctx.cell_name(cell),
                    ctx.bel_name(bel),
                    profile.hard_bel
                );
            }
            if require_placement && bel.is_none() {
                bail!(
                    "agrv2k: {} typed HWDATA25 endpoint '{}' has no bound hard BEL",
                    phase,
                    ctx.cell_name(cell)
                );
            }
            if !intent.active {
                continue;
            }
            let net = intent.net.expect("active typed endpoint has a net");
            let driver = ctx.net(net).driver;
            if driver.map(|d| d.cell) != Some(cell) || driver.map(|d| d.port) != Some(ids::DIN) {
                bail!(
                    "agrv2k: {} typed HWDATA25 signal has a contradictory driver",
                    phase
                );
            }
            owner = Some(net);
            for (_, user) in ctx.net(net).users.iter() {
                let requirement = mcu_endpoint_requirement(ctx, Some(user.cell));
                if requirement.malformed()
                    || !requirement.active
                    || requirement.endpoint != Some(cell)
                    || requirement.net != Some(net)
                {
                    bail!(
                        "agrv2k: {} typed HWDATA25 sink '{}.{}' is malformed: {}",
                        phase,
                        ctx.cell_name(user.cell),
                        ctx.s(user.port),
                        requirement.error
                    );
                }
                active_sinks += 1;
            }
        }
        if typed > 1 {
            bail!(
                "agrv2k: {} found more than one typed HWDATA25 endpoint",
                phase
            );
        }
        if self.ua.mcu_endpoint_owner_frozen
            && (endpoint != profile.endpoint || owner != profile.owner)
        {
            bail!(
                "agrv2k: {} changed the frozen typed HWDATA25 owner identity",
                phase
            );
        }
        self.ua.mcu_endpoint_profile.endpoint = endpoint;
        self.ua.mcu_endpoint_profile.owner = owner;
        if freeze {
            self.ua.mcu_endpoint_owner_frozen = true;
        }
        if let Some(owner) = owner {
            self.ctx.log.info(format!(
                "agrv2k: {} typed HWDATA25 owner '{}' has {} exact sink(s){}",
                phase,
                self.ctx.net_name(owner),
                active_sinks,
                if freeze { " and is frozen" } else { "" }
            ));
        }
        Ok(())
    }

    /// `mcu_endpoint_cell_admitted`: a typed HWDATA25 consumer only on a slice
    /// whose `I[0..3]` pins the profile's first-hop class reaches.
    pub fn mcu_endpoint_cell_admitted(
        &self,
        cell: CellIdx,
        candidate: BelId,
        explain_invalid: bool,
    ) -> bool {
        let ctx = &self.ctx;
        let profile = &self.ua.mcu_endpoint_profile;
        let requirement = mcu_endpoint_requirement(ctx, Some(cell));
        if requirement.malformed() {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: typed MCU endpoint consumer '{}' is malformed: {}",
                    ctx.cell_name(cell),
                    requirement.error
                ));
            }
            return false;
        }
        if !requirement.active {
            return true;
        }
        let endpoint = requirement
            .endpoint
            .expect("active requirement has an endpoint");
        if !profile.loaded
            || ctx.dev.bel(candidate).ty != ids::GENERIC_SLICE
            || ctx.cell(endpoint).bel != profile.bel
            || requirement.net != profile.owner
        {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: typed HWDATA25 consumer '{}' lacks its exact profile, source BEL, or net owner",
                    ctx.cell_name(cell)
                ));
            }
            return false;
        }
        for &port in &requirement.input_ports {
            let name = ctx.s(port);
            let b = name.as_bytes();
            if b.len() != 4 || !name.starts_with("I[") || b[2] < b'0' || b[2] > b'3' || b[3] != b']'
            {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: typed HWDATA25 consumer '{}' uses incompatible port {}",
                        ctx.cell_name(cell),
                        name
                    ));
                }
                return false;
            }
            let target = pin_wire(ctx, candidate, port);
            if target.is_none()
                || !self
                    .reachable_from(profile.after_first_hop)
                    .contains(&(target.0 as i32))
            {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: typed HWDATA25 first-hop class cannot reach {}.{} for '{}'",
                        ctx.bel_name(candidate),
                        name,
                        ctx.cell_name(cell)
                    ));
                }
                return false;
            }
        }
        true
    }

    /// `mcu_endpoint_pip_legal`: the exact first hop and its neighbourhood
    /// belong to the typed HWDATA25 owner only.
    pub fn mcu_endpoint_pip_legal(&self, pip: PipId, net: Option<NetIdx>) -> bool {
        let profile = &self.ua.mcu_endpoint_profile;
        if !profile.loaded || profile.owner.is_none() {
            return true;
        }
        let info = self.ctx.dev.pip(pip);
        let (src, dst) = (info.src, info.dst);
        if pip == profile.first_hop {
            return net == profile.owner;
        }
        if src == profile.root {
            return false; // the owner and every foreign net get only the exact first hop
        }
        if dst == profile.after_first_hop || src == profile.after_first_hop || dst == profile.root {
            return net == profile.owner;
        }
        true
    }

    /// `audit_mcu_endpoint_routes`: the typed HWDATA25 route uses exactly its
    /// mandatory first hop, one root, and reaches every sink.
    pub fn audit_mcu_endpoint_routes(&mut self, phase: &str, require_complete: bool) -> Result<()> {
        self.refresh_mcu_endpoint_owner(phase, require_complete, require_complete)?;
        let ctx = &self.ctx;
        let profile = &self.ua.mcu_endpoint_profile;
        let Some(owner) = profile.owner else {
            return Ok(());
        };
        let first_owner = ctx.bound_pip_net(profile.first_hop);
        if let Some(first) = first_owner
            && first != owner
        {
            bail!(
                "agrv2k: {} typed HWDATA25 first hop is owned by foreign net '{}'",
                phase,
                ctx.net_name(first)
            );
        }
        if require_complete && first_owner != Some(owner) {
            bail!(
                "agrv2k: {} typed HWDATA25 route omits its mandatory first hop",
                phase
            );
        }
        for &pip in ctx.dev.pips_downhill(profile.root) {
            let bound = ctx.bound_pip_net(pip);
            if bound == Some(owner) && pip != profile.first_hop {
                bail!(
                    "agrv2k: {} typed HWDATA25 owner uses a wrong/additional first hop {}",
                    phase,
                    ctx.pip_name(pip)
                );
            }
            if bound.is_some() && !self.mcu_endpoint_pip_legal(pip, bound) {
                bail!(
                    "agrv2k: {} typed HWDATA25 protected first-hop class has a foreign binding",
                    phase
                );
            }
        }
        if !require_complete {
            return Ok(());
        }
        let mut roots = 0;
        let mut sinks = 0;
        for (&wire, pm) in ctx.net(owner).wires.iter() {
            if pm.pip.is_none() {
                roots += 1;
                if wire != profile.root {
                    bail!(
                        "agrv2k: {} typed HWDATA25 route has an extra/wrong root {}",
                        phase,
                        ctx.wire_name(wire)
                    );
                }
            }
        }
        if roots != 1 {
            bail!(
                "agrv2k: {} typed HWDATA25 route requires exactly one source root",
                phase
            );
        }
        for (_, user) in ctx.net(owner).users.iter() {
            sinks += 1;
            let bel = ctx.cell(user.cell).bel;
            if bel.is_none() || !self.mcu_endpoint_cell_admitted(user.cell, bel, true) {
                bail!(
                    "agrv2k: {} typed HWDATA25 sink '{}' lacks an admitted BEL/input",
                    phase,
                    ctx.cell_name(user.cell)
                );
            }
            let target = ctx.bel_pin_wire_checked(bel, user.port)?;
            if target.is_none() || ctx.bound_wire_net(target) != Some(owner) {
                bail!(
                    "agrv2k: {} typed HWDATA25 route does not reach '{}.{}'",
                    phase,
                    ctx.cell_name(user.cell),
                    ctx.s(user.port)
                );
            }
        }
        if sinks == 0 {
            bail!("agrv2k: {} active typed HWDATA25 route has no sinks", phase);
        }
        ctx.log.info(format!(
            "agrv2k: {phase} typed HWDATA25 route audit verified mandatory first hop, one root, and {sinks} sink(s)"
        ));
        Ok(())
    }

    /// `direct_pip_exists`: a single pip joins `source` to `target`.
    pub fn direct_pip_exists(&self, source: WireId, target: WireId) -> bool {
        if source.is_none() || target.is_none() {
            return false;
        }
        let dev = &self.ctx.dev;
        dev.pips_downhill(source)
            .iter()
            .any(|&pip| dev.pip(pip).dst == target)
    }

    /// `typed_carry_pip_exists`: a `CARRY` pip (or, unless `local_only`, a
    /// `CARRY_SEAM` pip) joins `source` to `target`.
    pub fn typed_carry_pip_exists(&self, source: WireId, target: WireId, local_only: bool) -> bool {
        if source.is_none() || target.is_none() {
            return false;
        }
        let dev = &self.ctx.dev;
        for &pip in dev.pips_downhill(source) {
            let info = dev.pip(pip);
            if info.dst != target {
                continue;
            }
            if info.ty == ids::CARRY || (!local_only && info.ty == ids::CARRY_SEAM) {
                return true;
            }
        }
        false
    }

    /// `carry_cluster_footprint_valid`: the whole carry cluster `cell` belongs
    /// to, placed so that `cell` lands on `candidate`, is free, unreserved,
    /// in a legal z mode/root, and every CIN has its exact typed COUT pip.
    pub fn carry_cluster_footprint_valid(
        &self,
        cell: CellIdx,
        candidate: BelId,
        explain_invalid: bool,
        ignore_occupancy: bool,
    ) -> bool {
        let ctx = &self.ctx;
        let ci = ctx.cell(cell);
        let Some(cluster) = ci.cluster else {
            return true;
        };
        let mut members: Vec<CellIdx> = Vec::new();
        let mut root: Option<CellIdx> = None;
        // The fixed (`BEL`-attributed) cells outside the cluster, in
        // `ctx->cells` order, gathered in the same pass: the C++ rescans every
        // cell for each member.
        let mut fixed: Vec<(CellIdx, &str)> = Vec::new();
        for &member in ctx.cells.values() {
            let mc = ctx.cell(member);
            if mc.cluster != ci.cluster {
                if let Some(requested) = mc.attrs.get(&ids::BEL) {
                    fixed.push((member, requested.as_string()));
                }
                continue;
            }
            members.push(member);
            if member == cluster {
                root = Some(member);
            }
        }
        let Some(root) = root.filter(|_| !members.is_empty()) else {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: carry cell '{}' has an incomplete cluster identity",
                    ctx.cell_name(cell)
                ));
            }
            return false;
        };
        let rc = ctx.cell(root);
        let absolute_z = rc.constr_abs_z;
        let candidate_loc = ctx.bel_location(candidate);
        if ci.constr_abs_z != absolute_z || (absolute_z && candidate_loc.z != ci.constr_z) {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: carry cell '{}' at {} violates its cluster z mode",
                    ctx.cell_name(cell),
                    ctx.bel_name(candidate)
                ));
            }
            return false;
        }
        let root_loc = Loc::new(
            candidate_loc.x - ci.constr_x,
            candidate_loc.y - ci.constr_y,
            if absolute_z {
                rc.constr_z
            } else {
                candidate_loc.z - ci.constr_z
            },
        );
        // Both long templates are witnessed from this exact root. Adding the
        // second downward seam must not silently translate the 25-site family
        // onto a new footprint in rows 11/10.
        if absolute_z && (root_loc.x != 20 || root_loc.y != 12 || root_loc.z != 0) {
            if explain_invalid {
                ctx.log
                    .info("agrv2k validity: long carry root must be X20Y12_SLICE0");
            }
            return false;
        }
        let mut expected: HashMap<CellIdx, BelId> = HashMap::new();
        let mut occupied_locations: HashSet<u32> = HashSet::new();
        let mut relative_z: BTreeSet<i32> = BTreeSet::new();
        for &member in &members {
            let mc = ctx.cell(member);
            if mc.constr_abs_z != absolute_z {
                return false;
            }
            let loc = Loc::new(
                root_loc.x + mc.constr_x,
                root_loc.y + mc.constr_y,
                if absolute_z {
                    mc.constr_z
                } else {
                    root_loc.z + mc.constr_z
                },
            );
            let bel = ctx.dev.bel_by_location(loc);
            if bel.is_none()
                || ctx.dev.bel(bel).ty != ids::GENERIC_SLICE
                || !occupied_locations.insert(bel.0)
            {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: carry cluster rooted at X{}Y{}Z{} has an unavailable or duplicate member X{}Y{}Z{}",
                        root_loc.x, root_loc.y, root_loc.z, loc.x, loc.y, loc.z
                    ));
                }
                return false;
            }
            let occupant = ctx.bound_bel_cell(bel);
            if !ignore_occupancy && occupant.is_some() && occupant != Some(member) {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: carry cluster member '{}' requires occupied {}",
                        ctx.cell_name(member),
                        ctx.bel_name(bel)
                    ));
                }
                return false;
            }
            if !ignore_occupancy {
                for &(reserved_by, name) in &fixed {
                    let reserved = ctx
                        .find_id(name)
                        .and_then(|id| ctx.dev.bel_by_name.get(&id).copied())
                        .unwrap_or_else(|| panic!("no bel named {name}"));
                    if reserved == bel {
                        if explain_invalid {
                            ctx.log.info(format!(
                                "agrv2k validity: carry cluster member '{}' requires {}, reserved by fixed cell '{}'",
                                ctx.cell_name(member),
                                ctx.bel_name(bel),
                                ctx.cell_name(reserved_by)
                            ));
                        }
                        return false;
                    }
                }
            }
            expected.entry(member).or_insert(bel);
            if !absolute_z {
                if mc.constr_x != 0 || mc.constr_y != 0 {
                    return false;
                }
                relative_z.insert(mc.constr_z);
            }
        }
        if !absolute_z {
            if members.len() > ctx.carry_native_short_cap() || relative_z.len() != members.len() {
                return false;
            }
            for (position, &z) in relative_z.iter().enumerate() {
                if z != position as i32 {
                    return false;
                }
            }
            // The original <=9 range is an existing, any-tile checkpoint and
            // keeps its exact behaviour. Only the widened 10-16 range needs
            // its root tile to be a silicon-witnessed site: every intra-tile
            // CARRYOUT->CARRYIN pip the chain needs is ring-witnessed there
            // (chipdb/carry_qualified_sites.csv, tools/pipwit ledger). The
            // corner tile X20Y12 is one of 117 such sites, never the only
            // legal one, so a design with several legal roots is free to
            // spread away from it.
            if members.len() > 9
                && !self
                    .ua
                    .carry_qualified_wide_sites
                    .contains(&(root_loc.x, root_loc.y))
            {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: wide native carry chain rooted at X{}Y{} is not a silicon-witnessed site (chipdb/carry_qualified_sites.csv)",
                        root_loc.x, root_loc.y
                    ));
                }
                return false;
            }
        }
        for &member in &members {
            let Some(cin) = ctx.get_port(member, ids::CIN) else {
                continue;
            };
            let driver = ctx.net(cin).driver;
            let ok = match driver {
                Some(d) if d.port == ids::COUT => match expected.get(&d.cell) {
                    Some(&source_bel) => self.typed_carry_pip_exists(
                        pin_wire(ctx, source_bel, ids::COUT),
                        pin_wire(ctx, expected[&member], ids::CIN),
                        !absolute_z,
                    ),
                    None => false,
                },
                _ => false,
            };
            if !ok {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: carry cluster member '{}' lacks its exact typed COUT-to-CIN predecessor",
                        ctx.cell_name(member)
                    ));
                }
                return false;
            }
        }
        true
    }

    /// `dedicated_carry_pins_reachable`: the cluster footprint is valid and
    /// each placed CIN/COUT neighbour is one dedicated pip away.
    pub fn dedicated_carry_pins_reachable(
        &self,
        cell: CellIdx,
        candidate: BelId,
        explain_invalid: bool,
    ) -> bool {
        let ctx = &self.ctx;
        if ctx.cell(cell).cluster.is_some()
            && !self.carry_cluster_footprint_valid(cell, candidate, explain_invalid, false)
        {
            return false;
        }
        if let Some(cin) = ctx.get_port(cell, ids::CIN)
            && let Some(d) = ctx.net(cin).driver
            && ctx.cell(d.cell).bel.is_some()
        {
            let source = pin_wire(ctx, ctx.cell(d.cell).bel, d.port);
            let target = pin_wire(ctx, candidate, ids::CIN);
            if !self.direct_pip_exists(source, target) {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: carry cell '{}' at {} has no dedicated CIN pip from '{}'",
                        ctx.cell_name(cell),
                        ctx.bel_name(candidate),
                        ctx.cell_name(d.cell)
                    ));
                }
                return false;
            }
        }
        let Some(cout) = ctx.get_port(cell, ids::COUT) else {
            return true;
        };
        let source = pin_wire(ctx, candidate, ids::COUT);
        for (_, user) in ctx.net(cout).users.iter() {
            // Ordinary terminal consumers are driven by the export slice's
            // F output. COUT itself joins the admitted carry neighbour over
            // the exact one-hop dedicated resource.
            let uc = ctx.cell(user.cell);
            if uc.bel.is_none() || uc.ty != ids::GENERIC_SLICE || user.port != ids::CIN {
                continue;
            }
            let target = pin_wire(ctx, uc.bel, user.port);
            if !self.direct_pip_exists(source, target) {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: carry cell '{}' at {} has no dedicated COUT pip to '{}'",
                        ctx.cell_name(cell),
                        ctx.bel_name(candidate),
                        ctx.cell_name(user.cell)
                    ));
                }
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::agrv2k::Ua;
    use crate::device::Device;
    use crate::id::Interner;

    /// A tiny device: a chain of wires `w0 -> w1 -> ... -> w{n-1}` named
    /// `X{x}Y0_W{i}` at x = i, plus whatever `extra` adds.
    pub(in crate::agrv2k) fn chain_arch(
        n: usize,
        extra: impl FnOnce(&mut Interner, &mut Device),
    ) -> Arch {
        let mut ids = Interner::default();
        let mut dev = Device::default();
        let ty = ids.intern("WIRE");
        let pty = ids.intern("PIP");
        let mut wires = Vec::new();
        for i in 0..n {
            let name = ids.intern(&format!("X{i}Y0_W{i}"));
            wires.push(dev.add_wire(name, ty, i as i32, 0));
        }
        for i in 1..n {
            let name = ids.intern(&format!("P{i}"));
            dev.add_pip(
                name,
                pty,
                wires[i - 1],
                wires[i],
                0.1,
                Loc::new(i as i32, 0, 0),
            );
        }
        extra(&mut ids, &mut dev);
        Arch {
            ctx: Ctx::new(ids, dev),
            ua: Ua::new(String::new()),
        }
    }

    #[test]
    fn reach_and_reaching() {
        let arch = chain_arch(5, |_, _| {});
        let r = arch.reachable_from(WireId(2));
        assert_eq!(r.len(), 3);
        assert!(r.contains(&4) && !r.contains(&1));
        let u = arch.reaching(WireId(2));
        assert_eq!(u.len(), 3);
        assert!(u.contains(&0) && !u.contains(&3));
        assert!(arch.local_output_can_reach(WireId(0), WireId(4)));
        assert!(!arch.local_output_can_reach(WireId(4), WireId(0)));
        assert!(!arch.local_output_can_reach(WireId::NONE, WireId(0)));
        assert!(arch.local_output_is_narrow(WireId(0)));
        assert!(arch.direct_pip_exists(WireId(1), WireId(2)));
        assert!(!arch.direct_pip_exists(WireId(1), WireId(3)));
        assert!(!arch.typed_carry_pip_exists(WireId(1), WireId(2), false));
    }

    #[test]
    fn bounded_walk_caps_at_4096() {
        let arch = chain_arch(4096, |_, _| {});
        assert_eq!(arch.bounded_walk(WireId(0), true).len(), 4096);
        let arch = chain_arch(4097, |_, _| {});
        assert!(arch.bounded_walk(WireId(0), true).is_empty());
        assert_eq!(arch.bounded_walk(WireId(5), false).len(), 6);
        // A broad output is checked through the bounded uphill walk of the sink.
        assert!(arch.local_output_can_reach(WireId(0), WireId(3)));
        assert!(!arch.local_output_can_reach(WireId(3), WireId(0)));
        assert!(!arch.local_output_is_narrow(WireId(0)));
    }

    #[test]
    fn exact_reach_switch() {
        let mut arch = chain_arch(4098, |_, _| {});
        arch.ua.hot.reach_exact = true;
        assert!(arch.local_output_can_reach(WireId(0), WireId(4097)));
        assert!(!arch.local_output_can_reach(WireId(1), WireId(0)));
        assert!(!arch.local_output_is_narrow(WireId(0)));
    }

    #[test]
    fn tile_conduction() {
        let mut arch = chain_arch(1, |_, _| {});
        arch.ua
            .tile_adj
            .entry(tkey(1, 2))
            .or_default()
            .insert(tkey(2, 2));
        assert!(arch.tiles_conduct(5, 5, 5, 5));
        assert!(arch.tiles_conduct(1, 2, 2, 2));
        assert!(!arch.tiles_conduct(2, 2, 1, 2));
        arch.ua
            .tile_reach
            .entry(tkey(2, 2))
            .or_default()
            .insert(tkey(1, 2));
        assert!(!arch.tiles_conduct(1, 2, 2, 2));
        assert!(arch.tiles_conduct(2, 2, 1, 2));
    }

    #[test]
    fn first_slice_tiles_stop_at_fabric() {
        let mut arch = chain_arch(5, |_, _| {});
        arch.ua.slice_tiles.insert(tkey(2, 0));
        arch.ua.slice_tiles.insert(tkey(4, 0));
        let tiles = arch.first_slice_tiles_from(WireId(0));
        assert_eq!(tiles.iter().copied().collect::<Vec<_>>(), [tkey(2, 0)]);
    }

    #[test]
    fn mcu_endpoint_first_hop_class() {
        let mut arch = chain_arch(4, |ids, dev| {
            let (name, ty) = (ids.intern("PX"), ids.intern("PIP"));
            dev.add_pip(name, ty, WireId(0), WireId(2), 0.1, Loc::new(0, 0, 0));
        });
        // No owner: everything is legal.
        assert!(arch.mcu_endpoint_pip_legal(PipId(0), None));
        let owner = arch.ctx.create_net(Id(1));
        let other = arch.ctx.create_net(Id(2));
        let p = &mut arch.ua.mcu_endpoint_profile;
        p.loaded = true;
        p.owner = Some(owner);
        p.root = WireId(0);
        p.first_hop = PipId(0);
        p.after_first_hop = WireId(1);
        assert!(arch.mcu_endpoint_pip_legal(PipId(0), Some(owner)));
        assert!(!arch.mcu_endpoint_pip_legal(PipId(0), Some(other)));
        assert!(arch.mcu_endpoint_pip_legal(PipId(1), Some(owner)));
        assert!(!arch.mcu_endpoint_pip_legal(PipId(1), Some(other)));
        assert!(arch.mcu_endpoint_pip_legal(PipId(2), Some(other)));
        // A second pip out of the root is refused for everyone.
        assert!(!arch.mcu_endpoint_pip_legal(PipId(3), Some(owner)));
        assert!(!arch.mcu_endpoint_pip_legal(PipId(3), Some(other)));
    }
}
