//! nextpnr's `place_common`: cluster constraint distance, the relative
//! constraint legaliser placer1 runs as it cools, and the wirelength metric.

use super::fast_bels::FastBels;
use super::{PlaceArch, PlaceTiming, info, predict_arc_delay, setting_bool};
use crate::collections::Dict;
use crate::ctx::{CellIdx, Ctx, NetIdx, Strength};
use crate::device::{BelId, Loc};
use crate::id::ids;
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::BTreeSet;

/// How far a cell (and, for a root, its cluster) is from satisfying its
/// cluster constraints; 100000 if unplaced or unplaceable.
pub fn constraints_distance<A: PlaceArch + ?Sized>(
    arch: &A,
    cell: CellIdx,
    scratch: &mut Vec<(CellIdx, BelId)>,
) -> i32 {
    let ctx = arch.ctx();
    let c = ctx.cell(cell);
    if c.bel.is_none() {
        return 100000;
    }
    let Some(root) = c.cluster else { return 0 };
    let loc = ctx.bel_location(c.bel);
    let mut dist = 0;
    if root == cell {
        if !arch.cluster_placement(cell, c.bel, scratch) {
            return 100000;
        }
        for &(pc, pb) in scratch.iter() {
            let b = ctx.cell(pc).bel;
            if b.is_none() {
                return 100000;
            }
            let (cl, pl) = (ctx.bel_location(b), ctx.bel_location(pb));
            dist += (cl.x - pl.x).abs() + (cl.y - pl.y).abs() + (cl.z - pl.z).abs();
        }
    } else {
        let rb = ctx.cell(root).bel;
        if rb.is_none() {
            return 100000;
        }
        let rl = ctx.bel_location(rb);
        let off = arch.cluster_offset(cell);
        dist += (rl.x + off.x - loc.x).abs() + (rl.y + off.y - loc.y).abs();
    }
    dist
}

/// nextpnr's `get_net_metric` with `MetricType::COST`.
fn net_metric<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
    arch: &A,
    tmg: &T,
    net: NetIdx,
) -> i64 {
    let ctx = arch.ctx();
    let n = ctx.net(net);
    let Some(drv) = n.driver else { return 0 };
    let db = ctx.cell(drv.cell).bel;
    if db.is_none() || ctx.dev.bel(db).gb {
        return 0;
    }
    let timing_driven =
        setting_bool(ctx, "timing_driven", true) && !tmg.is_ignored_driver(arch, drv);
    let mut worst_slack = f32::MAX;
    let dl = ctx.bel_location(db);
    let (mut xmin, mut xmax, mut ymin, mut ymax) = (dl.x, dl.x, dl.y, dl.y);
    for (_, &load) in n.users.iter() {
        let lb = ctx.cell(load.cell).bel;
        if lb.is_none() {
            continue;
        }
        if timing_driven {
            worst_slack = worst_slack.min(-predict_arc_delay(arch, net, load));
        }
        if ctx.dev.bel(lb).gb {
            continue;
        }
        let l = ctx.bel_location(lb);
        xmin = xmin.min(l.x);
        ymin = ymin.min(l.y);
        xmax = xmax.max(l.x);
        ymax = ymax.max(l.y);
    }
    let hpwl = ((ymax - ymin) + (xmax - xmin)) as f64;
    if timing_driven {
        (hpwl * 5f64.min(1.0 + libm::exp(-(worst_slack as f64) / 5.0))) as i64
    } else {
        hpwl as i64
    }
}

/// nextpnr's `get_cell_metric`: the metric over the cell's distinct nets.
pub fn cell_metric<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
    arch: &A,
    tmg: &T,
    cell: CellIdx,
) -> i64 {
    let ctx = arch.ctx();
    let mut nets: Vec<NetIdx> = ctx
        .cell(cell)
        .ports
        .values()
        .filter_map(|p| p.net)
        .collect();
    nets.sort_by_key(|&n| ctx.net(n).name);
    nets.dedup();
    nets.into_iter().map(|n| net_metric(arch, tmg, n)).sum()
}

struct DiameterSearch {
    start: i32,
    min: i32,
    max: i32,
    diameter: i32,
    sign: i32,
}

impl DiameterSearch {
    fn new(start: i32, min: i32, max: i32) -> Self {
        DiameterSearch {
            start,
            min,
            max,
            diameter: 0,
            sign: 0,
        }
    }
    fn done(&self) -> bool {
        self.diameter > self.max - self.min
    }
    fn get(&self) -> i32 {
        (self.start + self.sign * self.diameter)
            .max(self.min)
            .min(self.max)
    }
    fn next(&mut self) {
        if self.sign == 0 {
            self.sign = 1;
            self.diameter = 1;
        } else if self.sign == -1 {
            self.sign = 1;
            if self.start + self.sign * self.diameter > self.max {
                self.sign = -1;
            }
            self.diameter += 1;
        } else {
            self.sign = -1;
            if self.start + self.sign * self.diameter < self.min {
                self.sign = 1;
                self.diameter += 1;
            }
        }
    }
    fn reset(&mut self) {
        self.sign = 0;
        self.diameter = 0;
    }
}

struct Legaliser<'a, A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized> {
    arch: &'a mut A,
    tmg: &'a T,
    ripped: BTreeSet<(crate::id::Id, CellIdx)>,
    old_loc: Vec<Loc>,
    cluster2cells: Dict<CellIdx, Vec<CellIdx>>,
    fast_bels: FastBels,
    scratch: Vec<(CellIdx, BelId)>,
}

impl<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized> Legaliser<'_, A, T> {
    fn strongly_bound_in_tile(&self, loc: Loc) -> bool {
        self.arch
            .ctx()
            .dev
            .bels_by_tile(loc.x, loc.y)
            .iter()
            .any(|&b| {
                self.arch
                    .ctx()
                    .bound_bel_cell(b)
                    .is_some_and(|c| self.arch.ctx().cell(c).bel_strength >= Strength::Strong)
            })
    }

    fn conflict_is_strong(&self, bel: BelId) -> bool {
        !self.arch.check_bel_avail(bel)
            && self
                .arch
                .ctx()
                .bound_bel_cell(bel)
                .is_some_and(|c| self.arch.ctx().cell(c).bel_strength >= Strength::Strong)
    }

    fn valid_loc_for(
        &mut self,
        cell: CellIdx,
        loc: Loc,
        solution: &mut Dict<CellIdx, Loc>,
    ) -> bool {
        let bel = self.arch.ctx().dev.bel_by_location(loc);
        if bel.is_none() {
            return false;
        }
        let c = self.arch.ctx().cell(cell);
        match c.cluster {
            None => {
                if !self.arch.is_valid_bel_for_cell_type(c.ty, bel) {
                    return false;
                }
                if self.conflict_is_strong(bel) || self.strongly_bound_in_tile(loc) {
                    return false;
                }
                solution.insert(cell, loc);
            }
            Some(root) => {
                let mut placement = std::mem::take(&mut self.scratch);
                let ok = self.arch.cluster_placement(root, bel, &mut placement)
                    && placement.iter().all(|&(pc, pb)| {
                        let pl = self.arch.ctx().bel_location(pb);
                        if self.conflict_is_strong(pb) || self.strongly_bound_in_tile(pl) {
                            return false;
                        }
                        solution.insert(pc, pl);
                        true
                    });
                self.scratch = placement;
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    fn lockdown_chain(&mut self, root: CellIdx) {
        self.arch.ctx_mut().cell_mut(root).bel_strength = Strength::Strong;
        if self.arch.ctx().cell(root).cluster.is_some() {
            for &child in self.cluster2cells.get(&root).unwrap() {
                self.arch.ctx_mut().cell_mut(child).bel_strength = Strength::Strong;
            }
        }
    }

    fn satisfied(&mut self, cell: CellIdx) -> bool {
        constraints_distance(self.arch, cell, &mut self.scratch) == 0
    }

    fn legalise_cell(&mut self, cell: CellIdx) -> bool {
        let c = self.arch.ctx().cell(cell);
        if c.cluster.is_some_and(|r| r != cell) {
            return true;
        }
        if self.satisfied(cell) {
            if self.arch.ctx().cell(cell).cluster.is_some() {
                self.lockdown_chain(cell);
            }
            return true;
        }
        let bel = self.arch.ctx().cell(cell).bel;
        let cur = if bel.is_some() {
            self.arch.ctx().bel_location(bel)
        } else {
            self.old_loc[cell.0 as usize]
        };
        let (gx, gy) = (self.arch.ctx().dev.grid_x, self.arch.ctx().dev.grid_y);
        let dim_z = tile_bel_dim_z(self.arch.ctx(), cur.x, cur.y);
        let mut xs = DiameterSearch::new(cur.x, 0, gx - 1);
        let mut ys = DiameterSearch::new(cur.y, 0, gy - 1);
        let mut zs = DiameterSearch::new(cur.z, 0, dim_z);
        while !xs.done() {
            let root_loc = Loc::new(xs.get(), ys.get(), zs.get());
            zs.next();
            if zs.done() {
                zs.reset();
                ys.next();
                if ys.done() {
                    ys.reset();
                    xs.next();
                }
            }
            let mut solution = Dict::new();
            if !self.valid_loc_for(cell, root_loc, &mut solution) {
                continue;
            }
            for (&c, _) in solution.iter() {
                let b = self.arch.ctx().cell(c).bel;
                if b.is_some() {
                    self.arch.unbind_bel(b);
                }
            }
            for (&c, &l) in solution.iter() {
                let target = self.arch.ctx().dev.bel_by_location(l);
                if !self.arch.check_bel_avail(target)
                    && let Some(confl) = self.arch.ctx().bound_bel_cell(target)
                {
                    assert!(self.arch.ctx().cell(confl).bel_strength < Strength::Strong);
                    self.arch.unbind_bel(target);
                    self.ripped
                        .insert((self.arch.ctx().cell(confl).name, confl));
                }
                self.arch.bind_bel(target, c, Strength::Strong);
                self.ripped.remove(&(self.arch.ctx().cell(c).name, c));
            }
            for (_, &l) in solution.iter() {
                for &b in self.arch.ctx().dev.bels_by_tile(l.x, l.y).to_vec().iter() {
                    if let Some(bc) = self.arch.ctx().bound_bel_cell(b)
                        && !solution.contains_key(&bc)
                        && !self.arch.is_bel_location_valid(b, false)
                    {
                        assert!(self.arch.ctx().cell(bc).bel_strength < Strength::Strong);
                        self.arch.unbind_bel(b);
                        self.ripped.insert((self.arch.ctx().cell(bc).name, bc));
                    }
                }
            }
            assert!(self.satisfied(cell));
            return true;
        }
        false
    }

    fn place_single_cell(&mut self, start: CellIdx) {
        let mut diameter = 1;
        let mut cur = Some(start);
        let (gx, gy) = (self.arch.ctx().dev.grid_x, self.arch.ctx().dev.grid_y);
        while let Some(cell) = cur {
            let b = self.arch.ctx().cell(cell).bel;
            if b.is_some() {
                self.arch.unbind_bel(b);
            }
            let ty = self.arch.ctx().cell(cell).ty;
            let (data, _) = self.fast_bels.for_cell_type(self.arch, ty);
            let mut iter = 0;
            let mut best_bel = BelId::NONE;
            let mut best_metric = i64::MAX;
            loop {
                iter += 1;
                if iter >= 5 * diameter {
                    iter = 0;
                    if diameter < gx.max(gy) {
                        diameter += 1;
                    }
                    if best_bel.is_some() {
                        break;
                    }
                }
                let old = self.old_loc[cell.0 as usize];
                let nx = old.x - diameter / 2 + self.arch.ctx_mut().rng.rng_n(diameter);
                let ny = old.y - diameter / 2 + self.arch.ctx_mut().rng.rng_n(diameter);
                if nx < 0
                    || nx as usize >= data.len()
                    || ny < 0
                    || ny as usize >= data[nx as usize].len()
                {
                    continue;
                }
                let fb = &data[nx as usize][ny as usize];
                if fb.is_empty() {
                    continue;
                }
                let bel = fb[self.arch.ctx_mut().rng.rng_n(fb.len() as i32) as usize];
                if !region_allows(self.arch.ctx(), cell, bel)
                    || !self.arch.is_valid_bel_for_cell_type(ty, bel)
                {
                    continue;
                }
                let ripup = self.arch.ctx().bound_bel_cell(bel);
                if let Some(r) = ripup {
                    let rc = self.arch.ctx().cell(r);
                    if rc.bel_strength > Strength::Strong || rc.cluster.is_some() {
                        continue;
                    }
                    self.arch.unbind_bel(bel);
                } else if !self.arch.check_bel_avail(bel) {
                    continue;
                }
                self.arch.bind_bel(bel, cell, Strength::Weak);
                if !self.arch.is_bel_location_valid(bel, false) {
                    self.arch.unbind_bel(bel);
                    if let Some(r) = ripup {
                        self.arch.bind_bel(bel, r, Strength::Weak);
                    }
                    continue;
                }
                let mut metric = cell_metric(self.arch, self.tmg, cell);
                if ripup.is_some() {
                    metric *= 5;
                }
                if metric < best_metric {
                    best_bel = bel;
                    best_metric = metric;
                }
                self.arch.unbind_bel(bel);
                if let Some(r) = ripup {
                    self.arch.bind_bel(bel, r, Strength::Weak);
                }
            }
            let ripup = self.arch.ctx().bound_bel_cell(best_bel);
            if ripup.is_some() {
                self.arch.unbind_bel(best_bel);
            }
            self.arch.bind_bel(best_bel, cell, Strength::Weak);
            let name = self.arch.ctx().bel_name(best_bel).to_string();
            self.arch
                .ctx_mut()
                .cell_mut(cell)
                .attrs
                .insert(ids::BEL, Property::string(name));
            cur = ripup;
        }
    }

    fn print_stats(&self, point: &str) -> usize {
        let (mut sum, mut max, mut moved, mut unplaced) = (0f32, 0f32, 0, 0);
        for &c in self.arch.ctx().cells.values() {
            let b = self.arch.ctx().cell(c).bel;
            if b.is_none() {
                unplaced += 1;
                continue;
            }
            let (n, o) = (self.arch.ctx().bel_location(b), self.old_loc[c.0 as usize]);
            if n != o {
                let d = (((n.x - o.x).pow(2) + (n.y - o.y).pow(2)) as f32).sqrt();
                moved += 1;
                sum += d;
                max = max.max(d);
            }
        }
        info(
            self.arch.ctx(),
            format_args!("    moved {moved} cells, {unplaced} unplaced (after {point})"),
        );
        if moved > 0 {
            info(
                self.arch.ctx(),
                format_args!("       average distance {}", sum / moved as f32),
            );
            info(
                self.arch.ctx(),
                format_args!("       maximum distance {max}"),
            );
        }
        moved + unplaced
    }
}

/// Whether a region constraint allows `bel` (placer1's inline check).
pub(crate) fn region_allows(ctx: &Ctx, cell: CellIdx, bel: BelId) -> bool {
    match ctx.cell(cell).region {
        Some(r) => {
            let r = &ctx.regions[r.0 as usize];
            !r.constr_bels || r.bels.contains(&bel)
        }
        None => true,
    }
}

/// nextpnr's generic `getTileBelDimZ`: one more than the highest z in the tile.
pub(crate) fn tile_bel_dim_z(ctx: &Ctx, x: i32, y: i32) -> i32 {
    ctx.dev
        .bels_by_tile(x, y)
        .iter()
        .map(|&b| ctx.bel_location(b).z + 1)
        .max()
        .unwrap_or(0)
}

/// Move cluster roots to where their whole cluster fits, rip up and re-place
/// what they displace, and lock satisfied clusters strong. Returns whether
/// anything moved.
pub fn legalise_relative_constraints<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
    arch: &mut A,
    tmg: &T,
) -> Result<bool> {
    let ctx = arch.ctx();
    let mut cluster2cells: Dict<CellIdx, Vec<CellIdx>> = Dict::new();
    for &c in ctx.cells.values() {
        if let Some(r) = ctx.cell(c).cluster {
            cluster2cells.entry_or_default(r).push(c);
        }
    }
    let mut old_loc = vec![Loc::default(); ctx.cell_capacity()];
    for &c in ctx.cells.values() {
        let b = ctx.cell(c).bel;
        if b.is_some() {
            old_loc[c.0 as usize] = ctx.bel_location(b);
        }
    }
    let mut lg = Legaliser {
        arch,
        tmg,
        ripped: BTreeSet::new(),
        old_loc,
        cluster2cells,
        fast_bels: FastBels::new(false, 0),
        scratch: Vec::new(),
    };
    info(
        lg.arch.ctx(),
        format_args!("Legalising relative constraints..."),
    );
    for c in lg.arch.ctx().cell_list() {
        if !lg.legalise_cell(c) {
            bail!(
                "failed to place chain starting at cell '{}'",
                lg.arch.ctx().cell_name(c)
            );
        }
    }
    if lg.print_stats("legalising chains") == 0 {
        return Ok(false);
    }
    for (_, c) in std::mem::take(&mut lg.ripped) {
        lg.place_single_cell(c);
    }
    let score = lg.print_stats("replacing ripped up cells");
    for c in lg.arch.ctx().cell_list() {
        if constraints_distance(lg.arch, c, &mut lg.scratch) != 0 {
            let b = lg.arch.ctx().cell(c).bel;
            let bel = if b.is_some() {
                lg.arch.ctx().bel_name(b).to_string()
            } else {
                String::new()
            };
            bail!(
                "constraint satisfaction check failed for cell '{}' at Bel '{bel}'",
                lg.arch.ctx().cell_name(c)
            );
        }
    }
    Ok(score > 0)
}
