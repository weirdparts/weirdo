//! nextpnr's simulated-annealing placer (`placer1.cc`), standalone and as
//! HeAP's refinement pass.

use super::common::{constraints_distance, legalise_relative_constraints};
use super::fast_bels::FastBels;
use super::{
    BoundingBox, PlaceArch, PlaceTiming, check_all_bels, info, place_constraints,
    predict_arc_delay, region_bounds, setting_bool, setting_f64, update_timing,
};
use crate::collections::Dict;
use crate::ctx::{CellIdx, Ctx, NetIdx, Strength};
use crate::device::{BelId, Loc, PortType};
use crate::id::ids;
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

/// placer1 options (nextpnr's `Placer1Cfg`).
#[derive(Clone, Debug)]
pub struct Placer1Cfg {
    #[allow(missing_docs)]
    pub constraint_weight: f32,
    #[allow(missing_docs)]
    pub net_share_weight: f32,
    /// Cell types with fewer bels than this are picked from the whole grid.
    pub min_bels_for_grid_pick: i32,
    #[allow(missing_docs)]
    pub start_temp: f32,
    /// Nets with at least this many users carry no timing cost.
    pub timing_fanout_thresh: i32,
    #[allow(missing_docs)]
    pub timing_driven: bool,
    #[allow(missing_docs)]
    pub hpwl_scale_x: i32,
    #[allow(missing_docs)]
    pub hpwl_scale_y: i32,
}

impl Placer1Cfg {
    /// From `placer1/*` settings with nextpnr's defaults.
    pub fn from_ctx(ctx: &Ctx) -> Self {
        Placer1Cfg {
            constraint_weight: setting_f64(ctx, "placer1/constraintWeight", 10.0) as f32,
            net_share_weight: setting_f64(ctx, "placer1/netShareWeight", 0.0) as f32,
            min_bels_for_grid_pick: setting_f64(ctx, "placer1/minBelsForGridPick", 64.0) as i32,
            start_temp: setting_f64(ctx, "placer1/startTemp", 1.0) as f32,
            timing_fanout_thresh: i32::MAX,
            timing_driven: setting_bool(ctx, "timing_driven", true),
            hpwl_scale_x: 1,
            hpwl_scale_y: 1,
        }
    }
}

/// A net's bounding box and how many ports sit on each edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NetBounds {
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    nx0: i32,
    nx1: i32,
    ny0: i32,
    ny1: i32,
}

impl NetBounds {
    fn hpwl(&self, cfg: &Placer1Cfg) -> i64 {
        (cfg.hpwl_scale_x * (self.x1 - self.x0) + cfg.hpwl_scale_y * (self.y1 - self.y0)) as i64
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BoundChange {
    NoChange,
    MovedInwards,
    MovedOutwards,
    FullRecompute,
}

#[derive(Default)]
struct MoveChange {
    bounds_changed_x: Vec<usize>,
    bounds_changed_y: Vec<usize>,
    changed_arcs: Vec<(usize, usize)>,
    already_x: Vec<BoundChange>,
    already_y: Vec<BoundChange>,
    already_arcs: Vec<Vec<bool>>,
    new_net_bounds: Vec<NetBounds>,
    new_arc_costs: Vec<((usize, usize), f64)>,
    wirelen_delta: i64,
    timing_delta: f64,
}

impl MoveChange {
    fn reset(&mut self, net_bounds: &[NetBounds]) {
        for &bc in &self.bounds_changed_x {
            self.new_net_bounds[bc] = net_bounds[bc];
            self.already_x[bc] = BoundChange::NoChange;
        }
        for &bc in &self.bounds_changed_y {
            self.new_net_bounds[bc] = net_bounds[bc];
            self.already_y[bc] = BoundChange::NoChange;
        }
        for &(n, u) in &self.changed_arcs {
            self.already_arcs[n][u] = false;
        }
        self.bounds_changed_x.clear();
        self.bounds_changed_y.clear();
        self.changed_arcs.clear();
        self.new_arc_costs.clear();
        self.wirelen_delta = 0;
        self.timing_delta = 0.0;
    }
}

const EPSILON: f64 = 1e-20;
const LARGE_CELL_THRESH: usize = 50;
const LEGALISE_DIA: i32 = 4;

struct Sa<'a, A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized> {
    arch: &'a mut A,
    tmg: &'a mut T,
    cfg: Placer1Cfg,
    fast_bels: FastBels,
    max_x: i32,
    max_y: i32,
    diameter: i32,
    temp: f32,
    crit_exp: f32,
    lambda: f32,
    n_move: i32,
    n_accept: i32,
    require_legal: bool,
    region_bounds: Vec<BoundingBox>,
    cluster2cell: Dict<CellIdx, Vec<CellIdx>>,
    locked_bels: Vec<bool>,
    /// nextpnr's net `udata`: dense index by `NetIdx`.
    net_udata: Vec<usize>,
    net_by_udata: Vec<NetIdx>,
    net_bounds: Vec<NetBounds>,
    net_arc_tcost: Vec<Vec<f64>>,
    mc: MoveChange,
    last_wirelen_cost: i64,
    curr_wirelen_cost: i64,
    last_timing_cost: f64,
    curr_timing_cost: f64,
    total_net_share: i32,
    nets_by_tile: Vec<Vec<HashMap<NetIdx, i32>>>,
    scratch: Vec<(CellIdx, BelId)>,
}

/// Place everything from scratch with simulated annealing.
pub fn placer1<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
    arch: &mut A,
    tmg: &mut T,
    cfg: Placer1Cfg,
) -> Result<()> {
    Sa::new(arch, tmg, cfg).place(false)
}

/// Refine an existing legal placement at near-zero temperature.
pub fn placer1_refine<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
    arch: &mut A,
    tmg: &mut T,
    cfg: Placer1Cfg,
) -> Result<()> {
    Sa::new(arch, tmg, cfg).place(true)
}

impl<'a, A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized> Sa<'a, A, T> {
    fn new(arch: &'a mut A, tmg: &'a mut T, cfg: Placer1Cfg) -> Self {
        let ctx = arch.ctx();
        let (mut max_x, mut max_y) = (1, 1);
        for b in &ctx.dev.bels {
            max_x = max_x.max(b.loc.x);
            max_y = max_y.max(b.loc.y);
        }
        let mut fast_bels = FastBels::new(false, cfg.min_bels_for_grid_pick);
        let mut types: Dict<crate::id::Id, ()> = Dict::new();
        for &c in ctx.cells.values() {
            types.insert(ctx.cell(c).ty, ());
        }
        for &t in types.keys() {
            fast_bels.add_cell_type(arch, t);
        }
        let mut net_udata = vec![usize::MAX; ctx.net_capacity()];
        let mut net_by_udata = Vec::new();
        let mut net_arc_tcost = Vec::new();
        for &n in ctx.nets.values() {
            net_udata[n.0 as usize] = net_by_udata.len();
            net_by_udata.push(n);
            net_arc_tcost.push(vec![0.0; ctx.net(n).users.capacity()]);
        }
        let mut cluster2cell: Dict<CellIdx, Vec<CellIdx>> = Dict::new();
        for &c in ctx.cells.values() {
            if let Some(r) = ctx.cell(c).cluster {
                cluster2cell.entry_or_default(r).push(c);
            }
        }
        let nn = net_by_udata.len();
        Sa {
            region_bounds: region_bounds(ctx, max_x, max_y),
            locked_bels: vec![false; ctx.dev.bels.len()],
            diameter: max_x.max(max_y) + 1,
            arch,
            tmg,
            cfg,
            fast_bels,
            max_x,
            max_y,
            temp: 10.0,
            crit_exp: 8.0,
            lambda: 0.5,
            n_move: 0,
            n_accept: 0,
            require_legal: true,
            cluster2cell,
            net_udata,
            net_by_udata,
            net_bounds: vec![NetBounds::default(); nn],
            net_arc_tcost,
            mc: MoveChange::default(),
            last_wirelen_cost: 0,
            curr_wirelen_cost: 0,
            last_timing_cost: 0.0,
            curr_timing_cost: 0.0,
            total_net_share: 0,
            nets_by_tile: Vec::new(),
            scratch: Vec::new(),
        }
    }

    fn place(&mut self, refine: bool) -> Result<()> {
        let mut autoplaced: Vec<CellIdx> = Vec::new();
        let mut chain_basis: Vec<CellIdx> = Vec::new();
        if !refine {
            for bel in place_constraints(self.arch)? {
                self.locked_bels[bel.index()] = true;
            }
            for &c in self.arch.ctx().cells.values() {
                if self.arch.ctx().cell(c).bel.is_none() {
                    autoplaced.push(c);
                }
            }
            autoplaced.sort_by_key(|&c| self.arch.ctx().cell(c).name);
            self.arch.ctx_mut().rng.shuffle(&mut autoplaced);
            let t = Instant::now();
            info(
                self.arch.ctx(),
                format_args!(
                    "Creating initial placement for remaining {} cells.",
                    autoplaced.len()
                ),
            );
            for (i, &c) in autoplaced.iter().enumerate() {
                self.place_initial(c);
                if (i + 1) % 500 == 0 {
                    info(
                        self.arch.ctx(),
                        format_args!(
                            "  initial placement placed {}/{} cells",
                            i + 1,
                            autoplaced.len()
                        ),
                    );
                }
            }
            if !autoplaced.len().is_multiple_of(500) {
                info(
                    self.arch.ctx(),
                    format_args!(
                        "  initial placement placed {}/{} cells",
                        autoplaced.len(),
                        autoplaced.len()
                    ),
                );
            }
            info(
                self.arch.ctx(),
                format_args!("Initial placement time {:.2}s", t.elapsed().as_secs_f64()),
            );
            info(
                self.arch.ctx(),
                format_args!("Running simulated annealing placer."),
            );
        } else {
            for &c in self.arch.ctx().cells.values() {
                let cell = self.arch.ctx().cell(c);
                if cell.bel_strength > Strength::Strong {
                    continue;
                }
                match cell.cluster {
                    Some(r) if r == c => chain_basis.push(c),
                    Some(_) => {}
                    None => autoplaced.push(c),
                }
            }
            self.require_legal = false;
            self.diameter = 3;
            info(
                self.arch.ctx(),
                format_args!("Running simulated annealing placer for refinement."),
            );
        }
        let start = Instant::now();
        update_timing(self.arch, self.tmg);
        self.setup_costs();
        self.init_move_change();
        self.curr_wirelen_cost = self.total_wirelen_cost();
        self.curr_timing_cost = self.total_timing_cost();
        self.last_wirelen_cost = self.curr_wirelen_cost;
        self.last_timing_cost = self.curr_timing_cost;
        if self.cfg.net_share_weight > 0.0 {
            self.setup_nets_by_tile();
        }
        let mut avg_wirelen = self.curr_wirelen_cost;
        let mut min_wirelen = self.curr_wirelen_cost;
        let mut n_no_progress = 0;
        self.temp = if refine { 1e-7 } else { self.cfg.start_temp };

        let mut iter = 1;
        loop {
            self.arch.ctx().check_deadline()?;
            self.n_move = 0;
            self.n_accept = 0;
            if iter % 5 == 0 || iter == 1 {
                info(
                    self.arch.ctx(),
                    format_args!(
                        "  at iteration #{iter}: temp = {:.6}, timing cost = {:.0}, wirelen = {}",
                        self.temp, self.curr_timing_cost, self.curr_wirelen_cost
                    ),
                );
            }
            for _ in 0..15 {
                for &cell in &autoplaced {
                    let try_bel = self.random_bel_for_cell(cell, -1);
                    if try_bel.is_some() && try_bel != self.arch.ctx().cell(cell).bel {
                        self.try_swap_position(cell, try_bel);
                    }
                }
                for &cb in &chain_basis {
                    let z = self.arch.ctx().bel_location(self.arch.ctx().cell(cb).bel).z;
                    let try_base = self.random_bel_for_cell(cb, z);
                    if try_base.is_some() && try_base != self.arch.ctx().cell(cb).bel {
                        self.try_swap_chain(cb, try_base);
                    }
                }
            }
            let improved = self.curr_wirelen_cost < min_wirelen;
            if improved {
                min_wirelen = self.curr_wirelen_cost;
                n_no_progress = 0;
            } else {
                n_no_progress += 1;
            }
            if self.temp as f64 <= 1e-7 && n_no_progress >= if refine { 1 } else { 5 } {
                info(
                    self.arch.ctx(),
                    format_args!(
                        "  at iteration #{iter}: temp = {:.6}, timing cost = {:.0}, wirelen = {}",
                        self.temp, self.curr_timing_cost, self.curr_wirelen_cost
                    ),
                );
                break;
            }
            let r_accept = self.n_accept as f64 / self.n_move as f64;
            let m = self.max_x.max(self.max_y) + 1;
            if (self.curr_wirelen_cost as f64) < 0.95 * avg_wirelen as f64
                && self.curr_wirelen_cost > 0
            {
                // Fused, as nextpnr's build contracts it.
                avg_wirelen =
                    0.8f64.mul_add(avg_wirelen as f64, 0.2 * self.curr_wirelen_cost as f64) as i64;
            } else {
                let diam_next = self.diameter as f64 * (1.0 - 0.44 + r_accept);
                self.diameter = 1.max(m.min((diam_next + 0.5) as i32));
                self.temp *= if r_accept > 0.96 {
                    0.5
                } else if r_accept > 0.8 {
                    0.9
                } else if r_accept > 0.15 && self.diameter > 1 {
                    0.95
                } else {
                    0.8
                };
            }
            if self.diameter < LEGALISE_DIA && self.require_legal {
                if legalise_relative_constraints(self.arch, self.tmg)? {
                    autoplaced.clear();
                    chain_basis.clear();
                    for &c in self.arch.ctx().cells.values() {
                        let cell = self.arch.ctx().cell(c);
                        if cell.bel_strength <= Strength::Strong && cell.cluster == Some(c) {
                            chain_basis.push(c);
                        } else if cell.bel_strength < Strength::Strong {
                            autoplaced.push(c);
                        }
                    }
                    self.arch.ctx_mut().rng.shuffle(&mut autoplaced);
                }
                self.require_legal = false;
            }
            if self.cfg.timing_driven {
                update_timing(self.arch, self.tmg);
            }
            self.setup_costs();
            self.mc.reset(&self.net_bounds);
            self.mc.new_net_bounds = self.net_bounds.clone();
            self.curr_wirelen_cost = self.total_wirelen_cost();
            self.curr_timing_cost = self.total_timing_cost();
            self.last_wirelen_cost = self.curr_wirelen_cost;
            self.last_timing_cost = self.curr_timing_cost;
            iter += 1;
        }
        info(
            self.arch.ctx(),
            format_args!("SA placement time {:.2}s", start.elapsed().as_secs_f64()),
        );
        let bad = check_all_bels(self.arch);
        if let Some(first) = bad.first() {
            bail!("{first}");
        }
        if let Some(cfg) = self.tmg.report_cfg() {
            crate::timing::timing_analysis(&*self.arch, &cfg, true, true, false, false)?;
        }
        Ok(())
    }

    fn place_initial(&mut self, start: CellIdx) {
        let mut cur = Some(start);
        while let Some(cell) = cur {
            let b = self.arch.ctx().cell(cell).bel;
            if b.is_some() {
                self.arch.unbind_bel(b);
            }
            let ty = self.arch.ctx().cell(cell).ty;
            let (data, type_cnt) = self.fast_bels.for_cell_type(self.arch, ty);
            let ripup = loop {
                let mut nx = self.arch.ctx_mut().rng.rng_n(self.max_x + 1);
                let mut ny = self.arch.ctx_mut().rng.rng_n(self.max_y + 1);
                if self.cfg.min_bels_for_grid_pick >= 0
                    && type_cnt < self.cfg.min_bels_for_grid_pick
                {
                    nx = 0;
                    ny = 0;
                }
                if nx as usize >= data.len() || ny as usize >= data[nx as usize].len() {
                    continue;
                }
                let fb = &data[nx as usize][ny as usize];
                if fb.is_empty() {
                    continue;
                }
                let bel = fb[self.arch.ctx_mut().rng.rng_n(fb.len() as i32) as usize];
                if !super::common::region_allows(self.arch.ctx(), cell, bel)
                    || !self.arch.is_valid_bel_for_cell_type(ty, bel)
                {
                    continue;
                }
                let ripup = self.arch.ctx().bound_bel_cell(bel);
                if let Some(r) = ripup {
                    if self.arch.ctx().cell(r).bel_strength > Strength::Strong {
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
                break ripup;
            };
            let name = self
                .arch
                .ctx()
                .bel_name(self.arch.ctx().cell(cell).bel)
                .to_string();
            self.arch
                .ctx_mut()
                .cell_mut(cell)
                .attrs
                .insert(ids::BEL, Property::string(name));
            cur = ripup;
        }
    }

    fn dist(&mut self, c: CellIdx) -> i32 {
        constraints_distance(self.arch, c, &mut self.scratch)
    }

    fn try_swap_position(&mut self, cell: CellIdx, new_bel: BelId) -> bool {
        self.mc.reset(&self.net_bounds);
        if !self.require_legal && self.arch.ctx().cell(cell).cluster.is_some() {
            return false;
        }
        let old_bel = self.arch.ctx().cell(cell).bel;
        let other = self.arch.ctx().bound_bel_cell(new_bel);
        if !self.require_legal
            && let Some(o) = other
        {
            let oc = self.arch.ctx().cell(o);
            if oc.cluster.is_some() || oc.bel_strength > Strength::Weak {
                return false;
            }
        }
        let mut old_dist = self.dist(cell);
        if let Some(o) = other {
            old_dist += self.dist(o);
        }
        if !self
            .arch
            .is_valid_bel_for_cell_type(self.arch.ctx().cell(cell).ty, new_bel)
        {
            return false;
        }
        if let Some(o) = other
            && !self
                .arch
                .is_valid_bel_for_cell_type(self.arch.ctx().cell(o).ty, old_bel)
        {
            return false;
        }
        let share = self.cfg.net_share_weight > 0.0;
        let mut net_delta_score = 0;
        if share {
            let (ol, nl) = (
                self.arch.ctx().bel_location(old_bel),
                self.arch.ctx().bel_location(new_bel),
            );
            net_delta_score += self.update_nets_by_tile(cell, ol, nl);
        }
        self.arch.unbind_bel(old_bel);
        if other.is_some() {
            self.arch.unbind_bel(new_bel);
        }
        self.arch.bind_bel(new_bel, cell, Strength::Weak);
        if let Some(o) = other {
            self.arch.bind_bel(old_bel, o, Strength::Weak);
            if share {
                let (nl, ol) = (
                    self.arch.ctx().bel_location(new_bel),
                    self.arch.ctx().bel_location(old_bel),
                );
                net_delta_score += self.update_nets_by_tile(o, nl, ol);
            }
        }
        self.add_move_cell(cell, old_bel);
        if let Some(o) = other {
            self.add_move_cell(o, new_bel);
        }
        let mut accepted = false;
        let legal = self.arch.is_bel_location_valid(new_bel, false)
            && self.arch.is_bel_location_valid(old_bel, false);
        if legal {
            self.compute_cost_changes();
            let mut new_dist = self.dist(cell);
            if let Some(o) = other {
                new_dist += self.dist(o);
            }
            // nextpnr's build fuses the timing term into the (float `1 - lambda`) wirelength term.
            let mut delta = (self.lambda as f64).mul_add(
                self.mc.timing_delta / self.last_timing_cost.max(EPSILON),
                (1.0 - self.lambda) as f64
                    * (self.mc.wirelen_delta as f64 / (self.last_wirelen_cost as f64).max(EPSILON)),
            );
            delta += ((self.cfg.constraint_weight / self.temp) * (new_dist - old_dist) as f32
                / self.last_wirelen_cost as f32) as f64;
            if share {
                delta = (-self.cfg.net_share_weight as f64).mul_add(
                    net_delta_score as f64 / (self.total_net_share as f64).max(EPSILON),
                    delta,
                );
            }
            self.n_move += 1;
            if delta < 0.0
                || (self.temp as f64 > 1e-8
                    && self.accept_draw() as f64 <= libm::exp(-delta / self.temp as f64))
            {
                self.n_accept += 1;
                accepted = true;
            }
        }
        if accepted {
            self.commit_cost_changes();
            return true;
        }
        if legal {
            if other.is_some() {
                self.arch.unbind_bel(old_bel);
            }
            self.arch.unbind_bel(new_bel);
        } else {
            self.arch.unbind_bel(new_bel);
            if other.is_some() {
                self.arch.unbind_bel(old_bel);
            }
        }
        self.arch.bind_bel(old_bel, cell, Strength::Weak);
        if let Some(o) = other {
            self.arch.bind_bel(new_bel, o, Strength::Weak);
            if share {
                let (ol, nl) = (
                    self.arch.ctx().bel_location(old_bel),
                    self.arch.ctx().bel_location(new_bel),
                );
                self.update_nets_by_tile(o, ol, nl);
            }
        }
        if share {
            let (nl, ol) = (
                self.arch.ctx().bel_location(new_bel),
                self.arch.ctx().bel_location(old_bel),
            );
            self.update_nets_by_tile(cell, nl, ol);
        }
        false
    }

    fn accept_draw(&mut self) -> f32 {
        self.arch.ctx_mut().rng.rng() as f32 / 0x3fffffff as f32
    }

    fn try_swap_chain(&mut self, cell: CellIdx, new_base: BelId) -> bool {
        let mut moved: Dict<CellIdx, BelId> = Dict::new();
        let orig_share_cost = self.total_net_share;
        self.mc.reset(&self.net_bounds);
        let ok = self.chain_swap_moves(cell, new_base, &mut moved);
        let mut accepted = false;
        if ok {
            let mut legal = true;
            for (&c, &old) in moved.iter() {
                self.add_move_cell(c, old);
                let cur = self.arch.ctx().cell(c).bel;
                if self.cfg.net_share_weight > 0.0 {
                    let (ol, cl) = (
                        self.arch.ctx().bel_location(old),
                        self.arch.ctx().bel_location(cur),
                    );
                    self.update_nets_by_tile(c, ol, cl);
                }
                if !self.arch.is_bel_location_valid(cur, false)
                    || !self.arch.ctx().test_region(c, cur)
                {
                    legal = false;
                    break;
                }
            }
            if legal {
                self.compute_cost_changes();
                let mut delta = (self.lambda as f64).mul_add(
                    self.mc.timing_delta / self.last_timing_cost,
                    (1.0 - self.lambda) as f64
                        * (self.mc.wirelen_delta as f64 / self.last_wirelen_cost as f64),
                );
                if self.cfg.net_share_weight > 0.0 {
                    delta += self.cfg.net_share_weight as f64
                        * (orig_share_cost - self.total_net_share) as f64
                        / (self.total_net_share as f64).max(1e-20);
                }
                self.n_move += 1;
                if delta < 0.0
                    || (self.temp as f64 > 1e-8
                        && self.accept_draw() as f64 <= libm::exp(-delta / self.temp as f64))
                {
                    self.n_accept += 1;
                    accepted = true;
                }
            }
        }
        if accepted {
            self.commit_cost_changes();
            return true;
        }
        for (&c, _) in moved.iter() {
            let b = self.arch.ctx().cell(c).bel;
            if b.is_some() {
                self.arch.unbind_bel(b);
            }
        }
        for (&c, &b) in moved.iter() {
            self.arch.bind_bel(b, c, Strength::Weak);
        }
        false
    }

    /// The displacement part of `try_swap_chain`; `false` means `swap_fail`.
    fn chain_swap_moves(
        &mut self,
        cell: CellIdx,
        new_base: BelId,
        moved: &mut Dict<CellIdx, BelId>,
    ) -> bool {
        let mut displaced: VecDeque<(CellIdx, BelId)> = VecDeque::new();
        displaced.push_back((self.arch.ctx().cell(cell).cluster.unwrap(), new_base));
        let mut dest = Vec::new();
        while let Some((cluster, base)) = displaced.pop_front() {
            if !self.arch.cluster_placement(cluster, base, &mut dest) {
                return false;
            }
            for &(dc, _) in &dest {
                let b = self.arch.ctx().cell(dc).bel;
                if b.is_some() {
                    moved.insert(dc, b);
                    self.arch.unbind_bel(b);
                }
            }
            for &(dc, db) in &dest {
                let bound = self.arch.ctx().bound_bel_cell(db);
                let old_bel = *moved.get(&dc).unwrap();
                if !self.arch.check_bel_avail(old_bel) && bound.is_some() {
                    return false;
                }
                if let Some(b) = bound {
                    let bc = self.arch.ctx().cell(b);
                    if moved.contains_key(&b) || bc.bel_strength > Strength::Strong {
                        return false;
                    }
                    if let Some(broot) = bc.cluster {
                        let old_loc = self.arch.ctx().bel_location(old_bel);
                        let bound_loc = self.arch.ctx().bel_location(bc.bel);
                        let root_loc = self
                            .arch
                            .ctx()
                            .bel_location(self.arch.ctx().cell(broot).bel);
                        let new_loc = Loc::new(
                            old_loc.x + (root_loc.x - bound_loc.x),
                            old_loc.y + (root_loc.y - bound_loc.y),
                            old_loc.z + (root_loc.z - bound_loc.z),
                        );
                        if new_loc.x < 0
                            || new_loc.x >= self.arch.ctx().dev.grid_x
                            || new_loc.y < 0
                            || new_loc.y >= self.arch.ctx().dev.grid_y
                        {
                            return false;
                        }
                        let new_root = self.arch.ctx().dev.bel_by_location(new_loc);
                        if new_root.is_none() {
                            return false;
                        }
                        for cc in self.cluster2cell.get(&broot).unwrap().clone() {
                            let cb = self.arch.ctx().cell(cc).bel;
                            moved.insert(cc, cb);
                            self.arch.unbind_bel(cb);
                        }
                        displaced.push_back((broot, new_root));
                    } else {
                        let bb = bc.bel;
                        moved.insert(b, bb);
                        self.arch.unbind_bel(bb);
                        self.arch.bind_bel(old_bel, b, Strength::Weak);
                    }
                } else if !self.arch.check_bel_avail(db) {
                    return false;
                }
                self.arch.bind_bel(db, dc, Strength::Weak);
            }
        }
        true
    }

    fn random_bel_for_cell(&mut self, cell: CellIdx, force_z: i32) -> BelId {
        let c = self.arch.ctx().cell(cell);
        let ty = c.ty;
        let mut curr = self.arch.ctx().bel_location(c.bel);
        let (mut dx, mut dy) = (self.diameter, self.diameter);
        if let Some(r) = c.region
            && self.arch.ctx().regions[r.0 as usize].constr_bels
        {
            let bb = self.region_bounds[r.0 as usize];
            dx = (self.cfg.hpwl_scale_x * self.diameter).min(bb.x1 - bb.x0 + 1);
            dy = (self.cfg.hpwl_scale_y * self.diameter).min(bb.y1 - bb.y0 + 1);
            curr.x = curr.x.max(bb.x0).min(bb.x1);
            curr.y = curr.y.max(bb.y0).min(bb.y1);
        }
        let (data, type_cnt) = self.fast_bels.for_cell_type(self.arch, ty);
        loop {
            let mut nx = self.arch.ctx_mut().rng.rng_n(2 * dx + 1) + (curr.x - dx).max(0);
            let mut ny = self.arch.ctx_mut().rng.rng_n(2 * dy + 1) + (curr.y - dy).max(0);
            if self.cfg.min_bels_for_grid_pick >= 0 && type_cnt < self.cfg.min_bels_for_grid_pick {
                nx = 0;
                ny = 0;
            }
            if nx as usize >= data.len() || ny as usize >= data[nx as usize].len() {
                continue;
            }
            let fb = &data[nx as usize][ny as usize];
            if fb.is_empty() {
                continue;
            }
            let bel = fb[self.arch.ctx_mut().rng.rng_n(fb.len() as i32) as usize];
            if force_z != -1 && self.arch.ctx().bel_location(bel).z != force_z {
                continue;
            }
            if !self.arch.ctx().test_region(cell, bel) || self.locked_bels[bel.index()] {
                continue;
            }
            return bel;
        }
    }

    fn ignore_net(&self, n: NetIdx) -> bool {
        match self.arch.ctx().net(n).driver {
            None => true,
            Some(d) => {
                let b = self.arch.ctx().cell(d.cell).bel;
                b.is_none() || self.arch.ctx().dev.bel(b).gb
            }
        }
    }

    fn net_bounds_of(&self, n: NetIdx) -> NetBounds {
        let net = self.arch.ctx().net(n);
        let d = self
            .arch
            .ctx()
            .bel_location(self.arch.ctx().cell(net.driver.unwrap().cell).bel);
        let mut bb = NetBounds {
            x0: d.x,
            x1: d.x,
            y0: d.y,
            y1: d.y,
            nx0: 1,
            nx1: 1,
            ny0: 1,
            ny1: 1,
        };
        for (_, u) in net.users.iter() {
            let ub = self.arch.ctx().cell(u.cell).bel;
            if ub.is_none() {
                continue;
            }
            let l = self.arch.ctx().bel_location(ub);
            if bb.x0 == l.x {
                bb.nx0 += 1;
            } else if l.x < bb.x0 {
                bb.x0 = l.x;
                bb.nx0 = 1;
            }
            if bb.x1 == l.x {
                bb.nx1 += 1;
            } else if l.x > bb.x1 {
                bb.x1 = l.x;
                bb.nx1 = 1;
            }
            if bb.y0 == l.y {
                bb.ny0 += 1;
            } else if l.y < bb.y0 {
                bb.y0 = l.y;
                bb.ny0 = 1;
            }
            if bb.y1 == l.y {
                bb.ny1 += 1;
            } else if l.y > bb.y1 {
                bb.y1 = l.y;
                bb.ny1 = 1;
            }
        }
        bb
    }

    fn timing_cost(&self, n: NetIdx, user: usize) -> f64 {
        let net = self.arch.ctx().net(n);
        let Some(drv) = net.driver else { return 0.0 };
        if self.tmg.is_ignored_driver(self.arch, drv) {
            return 0.0;
        }
        let u = *net.users.get(user).unwrap();
        let crit = self.tmg.criticality(u);
        let delay = predict_arc_delay(self.arch, n, u) as f64;
        delay * libm::powf(crit, self.crit_exp) as f64
    }

    fn setup_costs(&mut self) {
        for i in 0..self.net_by_udata.len() {
            let n = self.net_by_udata[i];
            if self.ignore_net(n) {
                continue;
            }
            self.net_bounds[i] = self.net_bounds_of(n);
            let users = &self.arch.ctx().net(n).users;
            if self.cfg.timing_driven && (users.len() as i32) < self.cfg.timing_fanout_thresh {
                let slots: Vec<usize> = users.iter().map(|(s, _)| s).collect();
                for s in slots {
                    self.net_arc_tcost[i][s] = self.timing_cost(n, s);
                }
            }
        }
    }

    fn total_wirelen_cost(&self) -> i64 {
        self.net_bounds.iter().map(|b| b.hpwl(&self.cfg)).sum()
    }

    fn total_timing_cost(&self) -> f64 {
        self.net_arc_tcost.iter().flatten().sum()
    }

    fn init_move_change(&mut self) {
        let nn = self.net_by_udata.len();
        self.mc.already_x = vec![BoundChange::NoChange; nn];
        self.mc.already_y = vec![BoundChange::NoChange; nn];
        self.mc.already_arcs = self
            .net_by_udata
            .iter()
            .map(|&n| vec![false; self.arch.ctx().net(n).users.capacity()])
            .collect();
        self.mc.new_net_bounds = self.net_bounds.clone();
    }

    fn add_move_cell(&mut self, cell: CellIdx, old_bel: BelId) {
        let curr = self.arch.ctx().bel_location(self.arch.ctx().cell(cell).bel);
        let old = self.arch.ctx().bel_location(old_bel);
        let ports: Vec<(crate::id::Id, PortType, NetIdx, Option<usize>)> = self
            .arch
            .ctx()
            .cell(cell)
            .ports
            .iter()
            .filter_map(|(&name, p)| p.net.map(|n| (name, p.dir, n, p.user_idx)))
            .collect();
        for (_, dir, pn, user_idx) in ports {
            if self.ignore_net(pn) {
                continue;
            }
            let u = self.net_udata[pn.0 as usize];
            let mc = &mut self.mc;
            update_axis(
                &mut mc.new_net_bounds[u],
                &mut mc.already_x[u],
                &mut mc.bounds_changed_x,
                u,
                curr.x,
                old.x,
                false,
            );
            update_axis(
                &mut mc.new_net_bounds[u],
                &mut mc.already_y[u],
                &mut mc.bounds_changed_y,
                u,
                curr.y,
                old.y,
                true,
            );
            let users = &self.arch.ctx().net(pn).users;
            if self.cfg.timing_driven && (users.len() as i32) < self.cfg.timing_fanout_thresh {
                match dir {
                    PortType::Out => {
                        // getPortTimingClass(cell, port) != TMG_IGNORE
                        let drv = self.arch.ctx().net(pn).driver.unwrap();
                        if !self.tmg.is_ignored_driver(self.arch, drv) {
                            for (s, _) in users.iter() {
                                if !self.mc.already_arcs[u][s] {
                                    self.mc.changed_arcs.push((u, s));
                                    self.mc.already_arcs[u][s] = true;
                                }
                            }
                        }
                    }
                    PortType::In => {
                        let s = user_idx.unwrap();
                        if !self.mc.already_arcs[u][s] {
                            self.mc.changed_arcs.push((u, s));
                            self.mc.already_arcs[u][s] = true;
                        }
                    }
                    PortType::Inout => {}
                }
            }
        }
    }

    fn compute_cost_changes(&mut self) {
        for i in 0..self.mc.bounds_changed_x.len() {
            let bc = self.mc.bounds_changed_x[i];
            if self.mc.already_x[bc] == BoundChange::FullRecompute {
                self.mc.new_net_bounds[bc] = self.net_bounds_of(self.net_by_udata[bc]);
            }
        }
        for i in 0..self.mc.bounds_changed_y.len() {
            let bc = self.mc.bounds_changed_y[i];
            if self.mc.already_x[bc] != BoundChange::FullRecompute
                && self.mc.already_y[bc] == BoundChange::FullRecompute
            {
                self.mc.new_net_bounds[bc] = self.net_bounds_of(self.net_by_udata[bc]);
            }
        }
        let cfg = &self.cfg;
        for &bc in &self.mc.bounds_changed_x {
            self.mc.wirelen_delta +=
                self.mc.new_net_bounds[bc].hpwl(cfg) - self.net_bounds[bc].hpwl(cfg);
        }
        for &bc in &self.mc.bounds_changed_y {
            if self.mc.already_x[bc] == BoundChange::NoChange {
                self.mc.wirelen_delta +=
                    self.mc.new_net_bounds[bc].hpwl(cfg) - self.net_bounds[bc].hpwl(cfg);
            }
        }
        if self.cfg.timing_driven {
            for i in 0..self.mc.changed_arcs.len() {
                let (n, s) = self.mc.changed_arcs[i];
                let old = self.net_arc_tcost[n][s];
                let new = self.timing_cost(self.net_by_udata[n], s);
                self.mc.new_arc_costs.push(((n, s), new));
                self.mc.timing_delta += new - old;
                self.mc.already_arcs[n][s] = false;
            }
        }
    }

    fn commit_cost_changes(&mut self) {
        for &bc in &self.mc.bounds_changed_x {
            self.net_bounds[bc] = self.mc.new_net_bounds[bc];
        }
        for &bc in &self.mc.bounds_changed_y {
            self.net_bounds[bc] = self.mc.new_net_bounds[bc];
        }
        for &((n, s), c) in &self.mc.new_arc_costs {
            self.net_arc_tcost[n][s] = c;
        }
        self.curr_wirelen_cost += self.mc.wirelen_delta;
        self.curr_timing_cost += self.mc.timing_delta;
    }

    fn share_counts(&self, c: CellIdx) -> Option<Vec<NetIdx>> {
        let cell = self.arch.ctx().cell(c);
        if cell.ports.len() > LARGE_CELL_THRESH {
            return None;
        }
        Some(
            cell.ports
                .values()
                .filter_map(|p| p.net)
                .filter(|&n| match self.arch.ctx().net(n).driver {
                    None => false,
                    Some(d) => {
                        let b = self.arch.ctx().cell(d.cell).bel;
                        !(b.is_some() && self.arch.ctx().dev.bel(b).gb)
                    }
                })
                .collect(),
        )
    }

    fn setup_nets_by_tile(&mut self) {
        self.total_net_share = 0;
        self.nets_by_tile =
            vec![vec![HashMap::new(); self.max_y as usize + 1]; self.max_x as usize + 1];
        for c in self.arch.ctx().cell_list() {
            let Some(nets) = self.share_counts(c) else {
                continue;
            };
            let l = self.arch.ctx().bel_location(self.arch.ctx().cell(c).bel);
            for n in nets {
                let s = self.nets_by_tile[l.x as usize][l.y as usize]
                    .entry(n)
                    .or_insert(0);
                if *s > 0 {
                    self.total_net_share += 1;
                }
                *s += 1;
            }
        }
    }

    fn update_nets_by_tile(&mut self, c: CellIdx, old: Loc, new: Loc) -> i32 {
        let Some(nets) = self.share_counts(c) else {
            return 0;
        };
        let (mut loss, mut gain) = (0, 0);
        for n in nets {
            let o = self.nets_by_tile[old.x as usize][old.y as usize]
                .entry(n)
                .or_insert(0);
            *o -= 1;
            assert!(*o >= 0);
            if *o > 0 {
                loss += 1;
            }
            let nn = self.nets_by_tile[new.x as usize][new.y as usize]
                .entry(n)
                .or_insert(0);
            if *nn > 0 {
                gain += 1;
            }
            *nn += 1;
        }
        let delta = gain - loss;
        self.total_net_share += delta;
        delta
    }
}

/// One axis of `add_move_cell`'s incremental bounding-box update.
fn update_axis(
    b: &mut NetBounds,
    already: &mut BoundChange,
    changed: &mut Vec<usize>,
    u: usize,
    curr: i32,
    old: i32,
    yaxis: bool,
) {
    if *already == BoundChange::FullRecompute {
        return;
    }
    let (lo, hi, nlo, nhi) = if yaxis {
        (&mut b.y0, &mut b.y1, &mut b.ny0, &mut b.ny1)
    } else {
        (&mut b.x0, &mut b.x1, &mut b.nx0, &mut b.nx1)
    };
    let outwards = |already: &mut BoundChange, changed: &mut Vec<usize>| {
        if *already == BoundChange::NoChange {
            *already = BoundChange::MovedOutwards;
            changed.push(u);
        }
    };
    if curr < *lo {
        *lo = curr;
        *nlo = 1;
        outwards(already, changed);
    } else if curr == *lo && old > *lo {
        *nlo += 1;
        outwards(already, changed);
    } else if old == *lo && curr > *lo {
        if *already == BoundChange::NoChange {
            changed.push(u);
        }
        if *nlo == 1 {
            *already = BoundChange::FullRecompute;
        } else {
            *nlo -= 1;
            if *already == BoundChange::NoChange {
                *already = BoundChange::MovedInwards;
            }
        }
    }
    if curr > *hi {
        *hi = curr;
        *nhi = 1;
        outwards(already, changed);
    } else if curr == *hi && old < *hi {
        *nhi += 1;
        outwards(already, changed);
    } else if old == *hi && curr < *hi {
        if *already == BoundChange::NoChange {
            changed.push(u);
        }
        if *nhi == 1 {
            *already = BoundChange::FullRecompute;
        } else {
            *nhi -= 1;
            if *already == BoundChange::NoChange {
                *already = BoundChange::MovedInwards;
            }
        }
    }
}
