//! nextpnr's HeAP analytic placer (`placer_heap.cc`): quadratic solves with
//! bound-to-bound net models, cut-based spreading, strict greedy
//! legalisation, then placer1 refinement.

use super::fast_bels::{FastBels, FastBelsData};
use super::sa::{Placer1Cfg, placer1_refine};
use super::solver::EquationSystem;
use super::{
    BoundingBox, PlaceArch, PlaceTiming, check_all_bels, info, place_constraints, region_bounds,
    setting_bool, setting_f64, update_timing,
};
use crate::collections::Dict;
use crate::ctx::{CellIdx, Ctx, PortRef, Strength};
use crate::device::{BelId, Loc, PortType};
use crate::id::Id;
use anyhow::{Result, bail};
use std::collections::{BinaryHeap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

/// HeAP options (nextpnr's `PlacerHeapCfg`; control-set legalisation is not ported).
#[derive(Clone, Debug)]
pub struct HeapCfg {
    #[allow(missing_docs)]
    pub alpha: f32,
    /// Spreading target utilisation.
    pub beta: f32,
    #[allow(missing_docs)]
    pub criticality_exponent: f32,
    #[allow(missing_docs)]
    pub timing_weight: f32,
    #[allow(missing_docs)]
    pub timing_driven: bool,
    #[allow(missing_docs)]
    pub solver_tolerance: f64,
    /// Never solve single buckets on their own.
    pub place_all_at_once: bool,
    /// Passed on to placer1 refinement.
    pub net_share_weight: f32,
    /// Allow legalisation to rip up clusters as a last resort.
    pub chain_ripup: bool,
    /// Attempts per cell before giving up; 0 for none.
    pub cell_placement_timeout: i32,
    #[allow(missing_docs)]
    pub hpwl_scale_x: i32,
    #[allow(missing_docs)]
    pub hpwl_scale_y: i32,
    #[allow(missing_docs)]
    pub spread_scale_x: i32,
    #[allow(missing_docs)]
    pub spread_scale_y: i32,
    /// Cell types placed randomly and locked, to keep the system non-singular.
    pub io_buf_types: Vec<Id>,
    /// Buckets always spread together.
    pub cell_groups: Vec<Vec<Id>>,
}

impl HeapCfg {
    /// From `placerHeap/*` settings with nextpnr's command-line defaults.
    pub fn from_ctx(ctx: &Ctx) -> Self {
        let timeout_divisor = setting_f64(ctx, "placerHeap/cellPlacementTimeout", 8.0) as i64;
        let n = ctx.cells.len() as i64;
        HeapCfg {
            alpha: setting_f64(ctx, "placerHeap/alpha", 0.1) as f32,
            beta: setting_f64(ctx, "placerHeap/beta", 0.9) as f32,
            criticality_exponent: setting_f64(ctx, "placerHeap/criticalityExponent", 2.0) as i32
                as f32,
            timing_weight: setting_f64(ctx, "placerHeap/timingWeight", 10.0) as i32 as f32,
            timing_driven: setting_bool(ctx, "timing_driven", true),
            // nextpnr's `solverTolerance` is a float.
            solver_tolerance: 1e-5f32 as f64,
            place_all_at_once: false,
            net_share_weight: setting_f64(ctx, "placerHeap/netShareWeight", 0.0) as f32,
            chain_ripup: false,
            cell_placement_timeout: if timeout_divisor > 0 {
                10000.max((n as i32).wrapping_mul(n as i32) / timeout_divisor as i32)
            } else {
                0
            },
            hpwl_scale_x: 1,
            hpwl_scale_y: 1,
            spread_scale_x: 1,
            spread_scale_y: 1,
            io_buf_types: Vec::new(),
            cell_groups: Vec::new(),
        }
    }
}

const DONT_SOLVE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, Default)]
struct CellLocation {
    x: i32,
    y: i32,
    legal_x: i32,
    legal_y: i32,
    rawx: f64,
    rawy: f64,
    locked: bool,
    global: bool,
}

impl CellLocation {
    fn pos(&self, yaxis: bool) -> i32 {
        if yaxis { self.y } else { self.x }
    }
}

/// Read-only data one axis solve needs, shareable across threads.
struct AxisInput<'a> {
    ctx: &'a Ctx,
    cfg: &'a HeapCfg,
    locs: &'a [Option<CellLocation>],
    row: &'a [u32],
    solve_cells: &'a [CellIdx],
    offset: &'a [Loc],
    crit: &'a [Vec<f32>],
    region_bounds: &'a [BoundingBox],
    routing_heat: &'a super::congestion::RoutingHeat,
    max: i32,
}

impl AxisInput<'_> {
    /// Five rounds of build and solve along one axis; returns the new integer
    /// and raw positions of the solve cells.
    fn solve(&self, yaxis: bool, iter: i32) -> (Vec<i32>, Vec<f64>) {
        let mut pos: Vec<i32> = self
            .locs
            .iter()
            .map(|l| l.map_or(0, |l| l.pos(yaxis)))
            .collect();
        let mut raw = vec![0.0; self.solve_cells.len()];
        for _ in 0..5 {
            let es = self.build(&pos, yaxis, iter);
            let mut vals: Vec<f64> = self
                .solve_cells
                .iter()
                .map(|c| pos[c.0 as usize] as f64)
                .collect();
            es.solve(&mut vals, self.cfg.solver_tolerance);
            for (i, &c) in self.solve_cells.iter().enumerate() {
                raw[i] = vals[i];
                let mut p = (vals[i] as i32).max(0).min(self.max);
                if let Some(r) = self.ctx.cell(c).region {
                    let bb = self.region_bounds[r.0 as usize];
                    let (lo, hi) = if yaxis {
                        (bb.y0, bb.y1)
                    } else {
                        (bb.x0, bb.x1)
                    };
                    p = p.min(hi).max(lo);
                }
                pos[c.0 as usize] = p;
            }
        }
        let new_pos = self.solve_cells.iter().map(|c| pos[c.0 as usize]).collect();
        (new_pos, raw)
    }

    fn build(&self, pos: &[i32], yaxis: bool, iter: i32) -> EquationSystem {
        let ctx = self.ctx;
        let mut es = EquationSystem::new(self.solve_cells.len());
        let scale = if yaxis {
            self.cfg.hpwl_scale_y
        } else {
            self.cfg.hpwl_scale_x
        } as f64;
        let mut ports: Vec<(PortRef, Option<usize>)> = Vec::new();
        for &n in ctx.nets.values() {
            let ni = ctx.net(n);
            let Some(drv) = ni.driver else { continue };
            if ni.users.is_empty() {
                continue;
            }
            if self.locs[drv.cell.0 as usize].unwrap().global {
                continue;
            }
            ports.clear();
            ports.push((drv, None));
            ports.extend(ni.users.iter().map(|(i, &u)| (u, Some(i))));
            let cpos = |p: &PortRef| pos[p.cell.0 as usize];
            let (mut lb, mut ub) = (0, 0);
            let (mut lbpos, mut ubpos) = (i32::MAX, i32::MIN);
            for (i, (p, _)) in ports.iter().enumerate() {
                let v = cpos(p);
                if v < lbpos {
                    lbpos = v;
                    lb = i;
                }
                if v > ubpos {
                    ubpos = v;
                    ub = i;
                }
            }
            let nusers = ni.users.len() as f64;
            let stamp = |es: &mut EquationSystem, var: &PortRef, eqn: &PortRef, weight: f64| {
                let row = self.row[eqn.cell.0 as usize];
                if row == DONT_SOLVE {
                    return;
                }
                let vrow = self.row[var.cell.0 as usize];
                if vrow != DONT_SOLVE {
                    es.add_coeff(row, vrow, weight);
                } else {
                    es.add_rhs(row, -(cpos(var) as f64) * weight);
                }
                if ctx.cell(var.cell).cluster.is_some() {
                    let off = self.offset[var.cell.0 as usize];
                    es.add_rhs(row, -((if yaxis { off.y } else { off.x }) as f64) * weight);
                }
            };
            for (i, (port, user_idx)) in ports.iter().enumerate() {
                let this_pos = cpos(port);
                for other_i in [lb, ub] {
                    if other_i == i {
                        continue;
                    }
                    let other = &ports[other_i].0;
                    let o_pos = cpos(other);
                    let mut weight =
                        1.0 / (nusers * 1f64.max(scale * (o_pos - this_pos).abs() as f64));
                    weight *= self.routing_heat.net_factor(ctx.net_name(n));
                    if self.cfg.timing_driven
                        && let Some(ui) = user_idx
                    {
                        let crit = self
                            .crit
                            .get(n.0 as usize)
                            .and_then(|c| c.get(*ui))
                            .copied()
                            .unwrap_or(0.0);
                        // float `pow` and product, as nextpnr's float operands select.
                        weight *= 1.0
                            + (self.cfg.timing_weight
                                * libm::powf(crit, self.cfg.criticality_exponent))
                                as f64;
                    }
                    stamp(&mut es, port, port, weight);
                    stamp(&mut es, port, other, -weight);
                    stamp(&mut es, other, other, weight);
                    stamp(&mut es, other, port, -weight);
                }
            }
        }
        if iter != -1 {
            // `alpha * iter` is a float product in nextpnr.
            let alpha_iter = (self.cfg.alpha * iter as f32) as f64;
            for (row, &c) in self.solve_cells.iter().enumerate() {
                let l = self.locs[c.0 as usize].unwrap();
                let l_pos = if yaxis { l.legal_y } else { l.legal_x };
                let c_pos = pos[c.0 as usize];
                let weight = alpha_iter / 1f64.max(scale * (l_pos - c_pos).abs() as f64);
                es.add_coeff(row as u32, row as u32, weight);
                es.add_rhs(row as u32, weight * l_pos as f64);
            }
        }
        es
    }
}

struct Heap<'a, A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized> {
    arch: &'a mut A,
    tmg: &'a mut T,
    cfg: HeapCfg,
    max_x: i32,
    max_y: i32,
    fast_bels: FastBels,
    region_bounds: Vec<BoundingBox>,
    cell_locs: Vec<Option<CellLocation>>,
    place_cells: Vec<CellIdx>,
    solve_cells: Vec<CellIdx>,
    row: Vec<u32>,
    cluster2cells: Dict<CellIdx, Vec<CellIdx>>,
    /// Per cell; 0 where nextpnr's map has no entry.
    chain_size: Vec<i32>,
    offset: Vec<Loc>,
    bucket: Vec<Id>,
    crit: Vec<Vec<f32>>,
    routing_heat: super::congestion::RoutingHeat,
    solve_time: f64,
    cl_time: f64,
    sl_time: f64,
    iter: i32,
}

/// Run HeAP, then placer1 refinement.
/// Returns whether the placement passed the post-placement validity check
/// (nextpnr's `placer_heap` returns false otherwise, before refinement).
pub fn place_heap<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
    arch: &mut A,
    tmg: &mut T,
    cfg: HeapCfg,
) -> Result<bool> {
    let ctx = arch.ctx();
    let n = ctx.cell_capacity();
    let mut cluster2cells: Dict<CellIdx, Vec<CellIdx>> = Dict::new();
    let mut offset = vec![Loc::default(); n];
    let mut bucket = vec![Id::NONE; n];
    for &c in ctx.cells.values() {
        bucket[c.0 as usize] = arch.bel_bucket_for_cell_type(ctx.cell(c).ty);
        if let Some(r) = ctx.cell(c).cluster {
            cluster2cells.entry_or_default(r).push(c);
            offset[c.0 as usize] = arch.cluster_offset(c);
        }
    }
    update_timing(arch, tmg);
    let routing_heat = super::congestion::RoutingHeat::load(arch.ctx())?;
    let mut p = Heap {
        arch,
        tmg,
        cfg,
        max_x: 0,
        max_y: 0,
        fast_bels: FastBels::new(true, -1),
        region_bounds: Vec::new(),
        cell_locs: vec![None; n],
        place_cells: Vec::new(),
        solve_cells: Vec::new(),
        row: vec![DONT_SOLVE; n],
        cluster2cells,
        chain_size: vec![0; n],
        offset,
        bucket,
        crit: Vec::new(),
        routing_heat,
        solve_time: 0.0,
        cl_time: 0.0,
        sl_time: 0.0,
        iter: 0,
    };
    p.refresh_crit();
    p.place()
}

impl<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized> Heap<'_, A, T> {
    fn refresh_crit(&mut self) {
        let ctx = self.arch.ctx();
        self.crit = vec![Vec::new(); ctx.net_capacity()];
        if !self.cfg.timing_driven {
            return;
        }
        for &n in ctx.nets.values() {
            let users = &ctx.net(n).users;
            let mut v = vec![0.0; users.capacity()];
            for (i, &u) in users.iter() {
                v[i] = self.tmg.criticality(u);
            }
            self.crit[n.0 as usize] = v;
        }
    }

    fn loc(&self, c: CellIdx) -> &CellLocation {
        self.cell_locs[c.0 as usize]
            .as_ref()
            .expect("cell without a location")
    }

    fn loc_mut(&mut self, c: CellIdx) -> &mut CellLocation {
        self.cell_locs[c.0 as usize].get_or_insert_with(CellLocation::default)
    }

    fn place(&mut self) -> Result<bool> {
        let startt = Instant::now();
        place_constraints(self.arch)?;
        self.build_fast_bels();
        self.seed_placement()?;
        self.update_all_chains();
        let hpwl = self.total_hpwl();
        info(
            self.arch.ctx(),
            format_args!(
                "Creating initial analytic placement for {} cells, random placement wirelen = {hpwl}.",
                self.place_cells.len()
            ),
        );
        for i in 0..4 {
            self.setup_solve_cells(None);
            let t = Instant::now();
            self.build_solve(-1, true);
            self.solve_time += t.elapsed().as_secs_f64();
            self.update_all_chains();
            info(
                self.arch.ctx(),
                format_args!(
                    "    at initial placer iter {i}, wirelen = {}",
                    self.total_hpwl()
                ),
            );
        }

        let (mut solved_hpwl, mut legal_hpwl, mut best_hpwl) = (0i64, 0i64, i64::MAX);
        self.iter = 0;
        let mut stalled = 0;
        let mut solution: Vec<(CellIdx, BelId, Strength)> = Vec::new();

        let mut heap_runs: Vec<Vec<Id>> = Vec::new();
        let mut all_buckets: Dict<Id, ()> = Dict::new();
        let mut bucket_count: Dict<Id, i32> = Dict::new();
        for &c in &self.place_cells {
            let b = self.bucket[c.0 as usize];
            if !all_buckets.contains_key(&b) {
                heap_runs.push(vec![b]);
                all_buckets.insert(b, ());
            }
            *bucket_count.entry_or_default(b) += 1;
        }
        if bucket_count
            .values()
            .any(|&n| n as f64 >= 0.98 * self.place_cells.len() as f64)
            || self.cfg.place_all_at_once
        {
            heap_runs.clear();
        }
        heap_runs.push(all_buckets.keys().copied().collect());
        if self.cfg.cell_placement_timeout > 0 {
            info(
                self.arch.ctx(),
                format_args!(
                    "Running main analytical placer, max placement attempts per cell = {}.",
                    self.cfg.cell_placement_timeout
                ),
            );
        } else {
            info(
                self.arch.ctx(),
                format_args!("Running main analytical placer."),
            );
        }
        while stalled < 5 && (solved_hpwl as f64) <= legal_hpwl as f64 * 0.8 {
            self.arch.ctx().check_deadline()?;
            for run in &heap_runs {
                let run_startt = Instant::now();
                self.setup_solve_cells(Some(run));
                if self.solve_cells.is_empty() {
                    continue;
                }
                let t = Instant::now();
                let it = if self.iter == 0 { -1 } else { self.iter };
                self.build_solve(it, self.solve_cells.len() >= 500);
                self.solve_time += t.elapsed().as_secs_f64();
                self.update_all_chains();
                solved_hpwl = self.total_hpwl();
                self.update_all_chains();

                for group in self.cfg.cell_groups.clone() {
                    CutSpreader::new(self, group).run()?;
                }
                for &ty in run {
                    if self.cfg.cell_groups.iter().all(|g| !g.contains(&ty)) {
                        CutSpreader::new(self, vec![ty]).run()?;
                    }
                }
                self.update_all_chains();
                let spread_hpwl = self.total_hpwl();
                StrictLegaliser::run(self)?;
                self.update_all_chains();
                legal_hpwl = self.total_hpwl();
                let name = if run.len() > 1 {
                    "ALL"
                } else {
                    self.arch.ctx().s(run[0])
                };
                info(
                    self.arch.ctx(),
                    format_args!(
                        "    at iteration #{}, type {name}: wirelen solved = {solved_hpwl}, spread = {spread_hpwl}, legal = {legal_hpwl}; time = {:.2}s",
                        self.iter + 1,
                        run_startt.elapsed().as_secs_f64()
                    ),
                );
            }
            if self.cfg.timing_driven {
                update_timing(self.arch, self.tmg);
                self.refresh_crit();
            }
            if legal_hpwl < best_hpwl {
                best_hpwl = legal_hpwl;
                stalled = 0;
                solution.clear();
                for &c in self.arch.ctx().cells.values() {
                    let cell = self.arch.ctx().cell(c);
                    solution.push((c, cell.bel, cell.bel_strength));
                }
            } else {
                stalled += 1;
            }
            for l in self.cell_locs.iter_mut().flatten() {
                l.legal_x = l.x;
                l.legal_y = l.y;
            }
            self.iter += 1;
        }

        for &(c, _, _) in &solution {
            let b = self.arch.ctx().cell(c).bel;
            if b.is_some() {
                self.arch.unbind_bel(b);
            }
        }
        for &(c, bel, s) in &solution {
            if bel.is_some() {
                self.arch.bind_bel(bel, c, s);
            }
        }
        let mut errors = 0;
        for &c in self.arch.ctx().cells.values() {
            let cell = self.arch.ctx().cell(c);
            if cell.bel.is_none() {
                self.arch.ctx().log.raw(&format!(
                    "ERROR: Found unbound cell '{}' of type '{}'\n",
                    self.arch.ctx().s(cell.name),
                    self.arch.ctx().s(cell.ty)
                ));
                errors += 1;
            } else if self.arch.ctx().bound_bel_cell(cell.bel) != Some(c) {
                self.arch.ctx().log.raw(&format!(
                    "ERROR: Found mismatched binding for '{}' or type '{}'\n",
                    self.arch.ctx().s(cell.name),
                    self.arch.ctx().s(cell.ty)
                ));
                errors += 1;
            }
        }
        if errors > 0 {
            bail!("Stopping the program after {errors} errors found");
        }
        let bad = check_all_bels(self.arch);
        if !bad.is_empty() {
            for b in &bad {
                self.arch.ctx().log.warning(b);
            }
            return Ok(false);
        }
        info(
            self.arch.ctx(),
            format_args!("HeAP Placer Time: {:.2}s", startt.elapsed().as_secs_f64()),
        );
        info(
            self.arch.ctx(),
            format_args!("  of which solving equations: {:.2}s", self.solve_time),
        );
        info(
            self.arch.ctx(),
            format_args!("  of which spreading cells: {:.2}s", self.cl_time),
        );
        info(
            self.arch.ctx(),
            format_args!("  of which strict legalisation: {:.2}s", self.sl_time),
        );

        let mut p1 = Placer1Cfg::from_ctx(self.arch.ctx());
        p1.hpwl_scale_x = self.cfg.hpwl_scale_x;
        p1.hpwl_scale_y = self.cfg.hpwl_scale_y;
        p1.net_share_weight = self.cfg.net_share_weight;
        placer1_refine(self.arch, self.tmg, p1)?;
        Ok(true)
    }

    fn build_fast_bels(&mut self) {
        for b in 0..self.arch.ctx().dev.bels.len() {
            let bel = BelId(b as u32);
            if !self.arch.check_bel_avail(bel) {
                continue;
            }
            let l = self.arch.ctx().bel_location(bel);
            self.max_x = self.max_x.max(l.x);
            self.max_y = self.max_y.max(l.y);
        }
        let mut types: Dict<Id, ()> = Dict::new();
        let mut buckets: Dict<Id, ()> = Dict::new();
        for &c in self.arch.ctx().cells.values() {
            types.insert(self.arch.ctx().cell(c).ty, ());
            buckets.insert(self.bucket[c.0 as usize], ());
        }
        for &t in types.keys() {
            self.fast_bels.add_cell_type(self.arch, t);
        }
        for &b in buckets.keys() {
            self.fast_bels.add_bel_bucket(self.arch, b);
        }
        self.region_bounds = region_bounds(self.arch.ctx(), self.max_x, self.max_y);
    }

    fn has_connectivity(&self, c: CellIdx) -> bool {
        self.arch.ctx().cell(c).ports.values().any(|p| {
            p.net.is_some_and(|n| {
                let n = self.arch.ctx().net(n);
                n.driver.is_some() && !n.users.is_empty()
            })
        })
    }

    fn seed_placement(&mut self) -> Result<()> {
        let mut cell_types: Dict<Id, ()> = Dict::new();
        for &c in self.arch.ctx().cells.values() {
            cell_types.insert(self.arch.ctx().cell(c).ty, ());
        }
        let mut bels_used = vec![false; self.arch.ctx().dev.bels.len()];
        let mut available: Dict<Id, VecDeque<BelId>> = Dict::new();
        for b in 0..self.arch.ctx().dev.bels.len() {
            let bel = BelId(b as u32);
            if !self.arch.check_bel_avail(bel) {
                continue;
            }
            for &t in cell_types.keys() {
                if self.arch.is_valid_bel_for_cell_type(t, bel) {
                    available.entry_or_default(t).push_back(bel);
                }
            }
        }
        for (_, q) in available.iter_mut() {
            self.arch.ctx_mut().rng.shuffle(q.make_contiguous());
        }
        for c in self.arch.ctx().cell_list() {
            let cell = self.arch.ctx().cell(c);
            let (bel, ty, cluster) = (cell.bel, cell.ty, cell.cluster);
            if bel.is_some() {
                let l = self.arch.ctx().bel_location(bel);
                let global = self.arch.ctx().dev.bel(bel).gb;
                *self.loc_mut(c) = CellLocation {
                    x: l.x,
                    y: l.y,
                    locked: true,
                    global,
                    ..*self.loc_mut(c)
                };
                continue;
            }
            if cluster.is_some_and(|r| r != c) {
                continue;
            }
            let mut attempts = 0;
            loop {
                attempts += 1;
                if attempts > 25000 {
                    bail!(
                        "Unable to find a placement location for cell '{}'",
                        self.arch.ctx().cell_name(c)
                    );
                }
                let Some(q) = available.get_mut(&ty) else {
                    return Err(crate::pnr::FailureKind::NoBels.error(format_args!(
                        "Unable to place cell '{}', no BELs remaining to implement cell type '{}'",
                        self.arch.ctx().cell_name(c),
                        self.arch.ctx().s(ty)
                    )));
                };
                let bel = loop {
                    let Some(b) = q.pop_back() else {
                        return Err(crate::pnr::FailureKind::NoBels.error(format_args!(
                            "Unable to place cell '{}', no BELs remaining to implement cell type '{}'",
                            self.arch.ctx().cell_name(c),
                            self.arch.ctx().s(ty)
                        )));
                    };
                    if !bels_used[b.index()] {
                        break b;
                    }
                };
                let l = self.arch.ctx().bel_location(bel);
                let global = self.arch.ctx().dev.bel(bel).gb;
                *self.loc_mut(c) = CellLocation {
                    x: l.x,
                    y: l.y,
                    locked: false,
                    global,
                    ..*self.loc_mut(c)
                };
                if self.has_connectivity(c) && !self.cfg.io_buf_types.contains(&ty) {
                    bels_used[bel.index()] = true;
                    self.place_cells.push(c);
                    break;
                }
                self.arch.bind_bel(bel, c, Strength::Strong);
                if self.arch.is_bel_location_valid(bel, false) {
                    self.loc_mut(c).locked = true;
                    bels_used[bel.index()] = true;
                    break;
                }
                self.arch.unbind_bel(bel);
                available.get_mut(&ty).unwrap().push_front(bel);
            }
        }
        Ok(())
    }

    fn setup_solve_cells(&mut self, buckets: Option<&[Id]>) {
        self.solve_cells.clear();
        self.row.fill(DONT_SOLVE);
        for &c in &self.place_cells {
            if buckets.is_some_and(|b| !b.contains(&self.bucket[c.0 as usize])) {
                continue;
            }
            self.row[c.0 as usize] = self.solve_cells.len() as u32;
            self.solve_cells.push(c);
        }
        for (&root, cells) in self.cluster2cells.iter() {
            for &child in cells {
                self.row[child.0 as usize] = self.row[root.0 as usize];
            }
        }
    }

    fn update_all_chains(&mut self) {
        for i in 0..self.place_cells.len() {
            let c = self.place_cells[i];
            self.chain_size[c.0 as usize] = 1;
            let Some(root) = self.arch.ctx().cell(c).cluster else {
                continue;
            };
            let base = *self.loc_mut(root);
            let children = self.cluster2cells.get(&root).unwrap().clone();
            for child in children {
                if child != c {
                    self.chain_size[c.0 as usize] += 1;
                }
                let off = self.offset[child.0 as usize];
                let (mx, my) = (self.max_x, self.max_y);
                let l = self.loc_mut(child);
                l.x = (base.x + off.x).min(mx).max(0);
                l.y = (base.y + off.y).min(my).max(0);
            }
        }
    }

    fn build_solve(&mut self, iter: i32, threaded: bool) {
        let input = AxisInput {
            ctx: self.arch.ctx(),
            cfg: &self.cfg,
            locs: &self.cell_locs,
            row: &self.row,
            solve_cells: &self.solve_cells,
            offset: &self.offset,
            crit: &self.crit,
            region_bounds: &self.region_bounds,
            routing_heat: &self.routing_heat,
            max: 0,
        };
        let xin = AxisInput {
            max: self.max_x,
            ..input
        };
        let yin = AxisInput {
            max: self.max_y,
            ..xin
        };
        let ((xp, xr), (yp, yr)) = if threaded {
            std::thread::scope(|s| {
                let xh = crate::parallel::spawn(s, || xin.solve(false, iter));
                let y = yin.solve(true, iter);
                (xh.join().unwrap(), y)
            })
        } else {
            (xin.solve(false, iter), yin.solve(true, iter))
        };
        for (i, &c) in self.solve_cells.iter().enumerate() {
            let l = self.cell_locs[c.0 as usize].as_mut().unwrap();
            l.x = xp[i];
            l.rawx = xr[i];
            l.y = yp[i];
            l.rawy = yr[i];
        }
    }

    fn total_hpwl(&self) -> i64 {
        let mut hpwl = 0i64;
        for &n in self.arch.ctx().nets.values() {
            let ni = self.arch.ctx().net(n);
            let Some(drv) = ni.driver else { continue };
            let d = self.loc(drv.cell);
            if d.global {
                continue;
            }
            let (mut xmin, mut xmax, mut ymin, mut ymax) = (d.x, d.x, d.y, d.y);
            for (_, u) in ni.users.iter() {
                let l = self.loc(u.cell);
                xmin = xmin.min(l.x);
                xmax = xmax.max(l.x);
                ymin = ymin.min(l.y);
                ymax = ymax.max(l.y);
            }
            hpwl += (self.cfg.hpwl_scale_x * (xmax - xmin) + self.cfg.hpwl_scale_y * (ymax - ymin))
                as i64;
        }
        hpwl
    }

    fn limit_to_reg(&self, c: CellIdx, val: f64, yaxis: bool) -> f64 {
        let Some(r) = self.arch.ctx().cell(c).region else {
            return val;
        };
        let bb = self.region_bounds[r.0 as usize];
        let (lo, hi) = if yaxis {
            (bb.y0, bb.y1)
        } else {
            (bb.x0, bb.x1)
        };
        val.min(hi as f64).max(lo as f64)
    }

    fn chain_size_or_1(&self, c: CellIdx) -> i32 {
        match self.chain_size[c.0 as usize] {
            0 => 1,
            n => n,
        }
    }
}

/// Greedy largest-cluster-first legalisation onto real bels.
struct StrictLegaliser {
    ripup_radius: i32,
    chain_ripup_radius: i32,
    total_iters: i32,
    total_iters_noreset: i32,
    fb: Arc<FastBelsData>,
    radius: i32,
    iter: i32,
    iter_at_radius: i32,
    total_iters_for_cell: i32,
    need_to_explore: i32,
    placed: bool,
    best_bel: BelId,
    best_inp_len: i32,
    remaining: BinaryHeap<(i32, Id, CellIdx)>,
    targets: Vec<(CellIdx, BelId)>,
    priorities: Vec<i32>,
}

impl StrictLegaliser {
    fn run<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(p: &mut Heap<'_, A, T>) -> Result<()> {
        let startt = Instant::now();
        for c in p.arch.ctx().cell_list() {
            let cell = p.arch.ctx().cell(c);
            if cell.bel.is_some()
                && (p.row[c.0 as usize] != DONT_SOLVE
                    || cell
                        .cluster
                        .is_some_and(|r| p.row[r.0 as usize] != DONT_SOLVE))
            {
                let b = cell.bel;
                p.arch.unbind_bel(b);
            }
        }
        let mut lg = StrictLegaliser {
            ripup_radius: 2,
            chain_ripup_radius: p.max_x.max(p.max_y),
            total_iters: 0,
            total_iters_noreset: 0,
            fb: Arc::new(Vec::new()),
            radius: 0,
            iter: 0,
            iter_at_radius: 0,
            total_iters_for_cell: 0,
            need_to_explore: 0,
            placed: false,
            best_bel: BelId::NONE,
            best_inp_len: i32::MAX,
            remaining: BinaryHeap::new(),
            targets: Vec::new(),
            priorities: p.chain_size.clone(),
        };
        if p.arch.ctx().env.is_set("AGRV2K_HEAP_SCARCITY") {
            for &c in &p.solve_cells {
                if p.arch.ctx().cell(c).cluster != Some(c) {
                    continue;
                }
                let mut choices = 0;
                let mut targets = Vec::new();
                for b in 0..p.arch.ctx().dev.bels.len() {
                    targets.clear();
                    if p.arch.cluster_placement(c, BelId(b as u32), &mut targets)
                        && targets
                            .iter()
                            .all(|&(cell, bel)| p.arch.ctx().test_region(cell, bel))
                    {
                        choices += 1;
                    }
                }
                if choices > 0 {
                    lg.priorities[c.0 as usize] += 1_000_000 / choices;
                }
            }
        }
        for &c in &p.solve_cells {
            lg.remaining
                .push((lg.priorities[c.0 as usize], p.arch.ctx().cell(c).name, c));
        }
        while let Some((_, _, c)) = lg.remaining.pop() {
            p.arch.ctx().check_deadline()?;
            if p.arch.ctx().cell(c).bel.is_some() {
                continue;
            }
            lg.legalise_cell(p, c)?;
        }
        p.sl_time += startt.elapsed().as_secs_f64();
        Ok(())
    }

    fn requeue<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
        &mut self,
        p: &Heap<'_, A, T>,
        c: CellIdx,
    ) {
        self.remaining
            .push((self.priorities[c.0 as usize], p.arch.ctx().cell(c).name, c));
    }

    fn legalise_cell<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
        &mut self,
        p: &mut Heap<'_, A, T>,
        ci: CellIdx,
    ) -> Result<()> {
        let ty = p.arch.ctx().cell(ci).ty;
        self.fb = p.fast_bels.for_cell_type(p.arch, ty).0;
        self.radius = 0;
        self.iter = 0;
        self.iter_at_radius = 0;
        self.total_iters_for_cell = 0;
        self.placed = false;
        self.best_bel = BelId::NONE;
        self.best_inp_len = i32::MAX;
        self.total_iters += 1;
        self.total_iters_noreset += 1;
        let maxr = p.max_x.max(p.max_y);
        if self.total_iters > p.solve_cells.len() as i32 {
            self.total_iters = 0;
            self.ripup_radius = maxr.min(self.ripup_radius * 2);
        }
        if self.total_iters_noreset > 5000.max(8 * p.arch.ctx().cells.len() as i32) {
            return Err(crate::pnr::FailureKind::PlacementLimit.error(format_args!(
                "Unable to find legal placement for all cells, design is probably at utilisation limit."
            )));
        }
        let is_cluster = p.arch.ctx().cell(ci).cluster.is_some();
        while !self.placed {
            p.arch.ctx().check_deadline()?;
            if p.cfg.cell_placement_timeout > 0
                && self.total_iters_for_cell > p.cfg.cell_placement_timeout
            {
                let failure = if p.arch.ctx().cell_name(ci).starts_with("$CARRY_SEED") {
                    crate::pnr::FailureKind::CarrySeed
                } else {
                    crate::pnr::FailureKind::Placement
                };
                return Err(failure.error(format_args!(
                    "Unable to find legal placement for cell '{}' of type '{}' after {} attempts, check constraints and utilisation.",
                    p.arch.ctx().cell_name(ci),
                    p.arch.ctx().s(ty),
                    self.total_iters_for_cell
                )));
            }
            let (nx, ny) = self.pick_random_loc(p, ci);
            self.iter += 1;
            self.iter_at_radius += 1;
            if self.iter >= 10 * (self.radius + 1) {
                self.radius = maxr.min(self.radius + 1);
                let cl = *p.loc(ci);
                'grow: while self.radius < maxr {
                    for x in 0.max(cl.x - self.radius)..=p.max_x.min(cl.x + self.radius) {
                        if x as usize >= self.fb.len() {
                            break;
                        }
                        for y in 0.max(cl.y - self.radius)..=p.max_y.min(cl.y + self.radius) {
                            if y as usize >= self.fb[x as usize].len() {
                                break;
                            }
                            if !self.fb[x as usize][y as usize].is_empty() {
                                break 'grow;
                            }
                        }
                    }
                    self.radius = maxr.min(self.radius + 1);
                }
                self.iter_at_radius = 0;
                self.iter = 0;
            }
            if nx < 0 || nx > p.max_x || ny < 0 || ny > p.max_y {
                continue;
            }
            if nx as usize >= self.fb.len()
                || ny as usize >= self.fb[nx as usize].len()
                || self.fb[nx as usize][ny as usize].is_empty()
            {
                continue;
            }
            self.need_to_explore = 2 * self.radius;
            if self.iter_at_radius >= self.need_to_explore && self.best_bel.is_some() {
                let best = self.best_bel;
                if let Some(bound) = p.arch.ctx().bound_bel_cell(best) {
                    p.arch.unbind_bel(best);
                    self.requeue(p, bound);
                }
                p.arch.bind_bel(best, ci, Strength::Weak);
                self.placed = true;
                let l = p.arch.ctx().bel_location(best);
                let cl = p.loc_mut(ci);
                cl.x = l.x;
                cl.y = l.y;
                break;
            }
            if is_cluster {
                self.try_place_cluster(p, ci, nx, ny);
            } else {
                self.try_place_cell(p, ci, nx, ny);
            }
            self.total_iters_for_cell += 1;
        }
        Ok(())
    }

    fn pick_random_loc<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
        &self,
        p: &mut Heap<'_, A, T>,
        ci: CellIdx,
    ) -> (i32, i32) {
        let cl = *p.loc(ci);
        let mut x0 = (cl.x - self.radius).max(0);
        let mut y0 = (cl.y - self.radius).max(0);
        let mut x1 = cl.x + self.radius;
        let mut y1 = cl.y + self.radius;
        if let Some(r) = p.arch.ctx().cell(ci).region {
            let bb = p.region_bounds[r.0 as usize];
            x0 = x0.max(bb.x0);
            y0 = y0.max(bb.y0);
            x1 = x1.min(bb.x1);
            y1 = y1.min(bb.y1);
            if x0 > x1 {
                std::mem::swap(&mut x0, &mut x1);
            }
            if y0 > y1 {
                std::mem::swap(&mut y0, &mut y1);
            }
        }
        let nx = p.arch.ctx_mut().rng.rng_n(x1 - x0 + 1) + x0;
        let ny = p.arch.ctx_mut().rng.rng_n(y1 - y0 + 1) + y0;
        (nx, ny)
    }

    fn try_place_cell<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
        &mut self,
        p: &mut Heap<'_, A, T>,
        ci: CellIdx,
        nx: i32,
        ny: i32,
    ) {
        let fb = self.fb.clone();
        for &sz in &fb[nx as usize][ny as usize] {
            if !p.arch.ctx().test_region(ci, sz) {
                continue;
            }
            if !(p.arch.check_bel_avail(sz)
                || self.radius > self.ripup_radius
                || p.arch.ctx_mut().rng.rng_n(20000) < 10)
            {
                continue;
            }
            let bound = p.arch.ctx().bound_bel_cell(sz);
            if let Some(b) = bound {
                let bc = p.arch.ctx().cell(b);
                if bc.cluster.is_some() || bc.bel_strength > Strength::Weak {
                    continue;
                }
                p.arch.unbind_bel(sz);
            }
            p.arch.bind_bel(sz, ci, Strength::Weak);
            if !p.arch.is_bel_location_valid(sz, false) {
                p.arch.unbind_bel(sz);
                if let Some(b) = bound {
                    p.arch.bind_bel(sz, b, Strength::Weak);
                }
            } else if self.iter_at_radius < self.need_to_explore {
                p.arch.unbind_bel(sz);
                if let Some(b) = bound {
                    p.arch.bind_bel(sz, b, Strength::Weak);
                }
                let mut input_len = 0;
                for port in p.arch.ctx().cell(ci).ports.values() {
                    if port.dir != PortType::In {
                        continue;
                    }
                    let Some(drv) = port.net.and_then(|n| p.arch.ctx().net(n).driver) else {
                        continue;
                    };
                    let Some(dl) = &p.cell_locs[drv.cell.0 as usize] else {
                        continue;
                    };
                    if dl.global {
                        continue;
                    }
                    input_len += (dl.x - nx).abs() + (dl.y - ny).abs();
                }
                if input_len < self.best_inp_len {
                    self.best_inp_len = input_len;
                    self.best_bel = sz;
                }
                break;
            } else {
                if let Some(b) = bound {
                    self.requeue(p, b);
                }
                let l = p.arch.ctx().bel_location(sz);
                let cl = p.loc_mut(ci);
                cl.x = l.x;
                cl.y = l.y;
                self.placed = true;
                break;
            }
        }
    }

    fn try_place_cluster<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
        &mut self,
        p: &mut Heap<'_, A, T>,
        ci: CellIdx,
        nx: i32,
        ny: i32,
    ) {
        let fb = self.fb.clone();
        let root = p.arch.ctx().cell(ci).cluster.unwrap();
        for &sz in &fb[nx as usize][ny as usize] {
            let mut targets = std::mem::take(&mut self.targets);
            let ok = p.arch.cluster_placement(root, sz, &mut targets);
            self.targets = targets;
            if !ok {
                continue;
            }
            let targets = self.targets.clone();
            let mut moves_made: Dict<BelId, Option<CellIdx>> = Dict::new();
            let mut fail = false;
            for &(tc, tb) in &targets {
                if !p.arch.ctx().test_region(tc, tb) {
                    fail = true;
                    break;
                }
                if let Some(b) = p.arch.ctx().bound_bel_cell(tb) {
                    let bc = p.arch.ctx().cell(b);
                    let max_strength = if p.cfg.chain_ripup {
                        Strength::Strong
                    } else {
                        Strength::Weak
                    };
                    if bc.bel_strength > max_strength
                        || (bc.cluster.is_some()
                            && (!p.cfg.chain_ripup || self.radius < self.chain_ripup_radius))
                    {
                        fail = true;
                        break;
                    }
                }
            }
            if !fail {
                for &(tc, tb) in &targets {
                    let bound = p.arch.ctx().bound_bel_cell(tb);
                    if let Some(b) = bound {
                        if let Some(broot) = p.arch.ctx().cell(b).cluster {
                            for cell in p.cluster2cells.get(&broot).unwrap().clone() {
                                let cb = p.arch.ctx().cell(cell).bel;
                                if cb.is_some() {
                                    moves_made.insert(cb, Some(cell));
                                    p.arch.unbind_bel(cb);
                                }
                            }
                        } else {
                            p.arch.unbind_bel(tb);
                        }
                    }
                    p.arch.bind_bel(tb, tc, Strength::Strong);
                    moves_made.insert(tb, bound);
                }
                fail = moves_made
                    .keys()
                    .any(|&b| !p.arch.is_bel_location_valid(b, false));
            }
            if fail {
                for (&b, &prev) in moves_made.iter() {
                    if p.arch.ctx().bound_bel_cell(b).is_some() {
                        p.arch.unbind_bel(b);
                    }
                    if let Some(prev) = prev {
                        p.arch.bind_bel(b, prev, Strength::Weak);
                    }
                }
                continue;
            }
            for &(tc, tb) in &targets {
                let l = p.arch.ctx().bel_location(tb);
                let cl = p.loc_mut(tc);
                cl.x = l.x;
                cl.y = l.y;
            }
            for (_, &prev) in moves_made.iter() {
                if let Some(prev) = prev
                    && p.arch.ctx().cell(prev).cluster.is_none_or(|r| r == prev)
                {
                    self.requeue(p, prev);
                }
            }
            self.placed = true;
            break;
        }
    }
}

#[derive(Clone, Copy)]
struct ChainExtent {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

#[derive(Clone)]
struct SpreaderRegion {
    id: i32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    cells: Vec<i32>,
    bels: Vec<i32>,
}

impl SpreaderRegion {
    fn overused(&self, beta: f32) -> bool {
        self.cells.iter().zip(&self.bels).any(|(&c, &b)| {
            if b < 4 {
                c > b
            } else {
                c as f32 > beta * b as f32
            }
        })
    }
}

/// Recursive cut-based spreading (HeAP/SimPL) over one set of buckets.
struct CutSpreader<'p, 'a, A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized> {
    p: &'p mut Heap<'a, A, T>,
    buckets: Vec<Id>,
    fb: Vec<Arc<FastBelsData>>,
    /// `[x][y][bucket]`, flattened.
    occupancy: Vec<i32>,
    fixed_occupancy: Vec<i32>,
    routing_reservations: Vec<i32>,
    groups: Vec<i32>,
    chaines: Vec<ChainExtent>,
    cell_extents: Vec<Option<ChainExtent>>,
    regions: Vec<SpreaderRegion>,
    merged_regions: Vec<bool>,
    cells_at_location: Vec<Vec<CellIdx>>,
    cut_cells: Vec<CellIdx>,
    ny: usize,
}

impl<'p, 'a, A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized> CutSpreader<'p, 'a, A, T> {
    fn new(p: &'p mut Heap<'a, A, T>, buckets: Vec<Id>) -> Self {
        let fb = buckets
            .iter()
            .map(|&b| p.fast_bels.for_bel_bucket(p.arch, b).0)
            .collect();
        let (nx, ny) = (p.max_x as usize + 1, p.max_y as usize + 1);
        let nb = buckets.len();
        let n = p.arch.ctx().cell_capacity();
        CutSpreader {
            p,
            buckets,
            fb,
            occupancy: vec![0; nx * ny * nb],
            fixed_occupancy: vec![0; nx * ny * nb],
            routing_reservations: vec![0; nx * ny * nb],
            groups: vec![-1; nx * ny],
            chaines: Vec::with_capacity(nx * ny),
            cell_extents: vec![None; n],
            regions: Vec::new(),
            merged_regions: Vec::new(),
            cells_at_location: vec![Vec::new(); nx * ny],
            cut_cells: Vec::new(),
            ny,
        }
    }

    fn xy(&self, x: i32, y: i32) -> usize {
        x as usize * self.ny + y as usize
    }

    fn occ_at(&self, x: i32, y: i32, t: usize) -> i32 {
        self.occupancy[self.xy(x, y) * self.buckets.len() + t]
    }

    fn bels_at(&self, x: i32, y: i32, t: usize) -> i32 {
        self.physical_bels_at(x, y, t)
            - self.routing_reservations[self.xy(x, y) * self.buckets.len() + t]
    }

    fn physical_bels_at(&self, x: i32, y: i32, t: usize) -> i32 {
        let fb = &self.fb[t];
        if x as usize >= fb.len() || y as usize >= fb[x as usize].len() {
            return 0;
        }
        0.max(
            fb[x as usize][y as usize].len() as i32
                - self.fixed_occupancy[self.xy(x, y) * self.buckets.len() + t],
        )
    }

    fn type_index(&self, c: CellIdx) -> Option<usize> {
        let b = self.p.bucket[c.0 as usize];
        self.buckets.iter().position(|&x| x == b)
    }

    fn is_merged(&self, id: i32) -> bool {
        self.merged_regions
            .get(id as usize)
            .copied()
            .unwrap_or(false)
    }

    fn run(mut self) -> Result<()> {
        let startt = Instant::now();
        self.init();
        self.find_overused_regions();
        self.expand_regions()?;
        let mut workqueue: VecDeque<(i32, bool)> = VecDeque::new();
        for r in &self.regions {
            if !self.is_merged(r.id) {
                workqueue.push_back((r.id, false));
            }
        }
        while let Some((rid, dir)) = workqueue.pop_front() {
            if self.regions[rid as usize].cells.iter().all(|&x| x == 0) {
                continue;
            }
            if let Some((a, b)) = self.cut_region(rid as usize, dir) {
                workqueue.push_back((a, !dir));
                workqueue.push_back((b, !dir));
            } else if let Some((a, b)) = self.cut_region(rid as usize, !dir) {
                workqueue.push_back((a, dir));
                workqueue.push_back((b, dir));
            }
        }
        self.p.cl_time += startt.elapsed().as_secs_f64();
        Ok(())
    }

    fn init(&mut self) {
        let (mx, my) = (self.p.max_x, self.p.max_y);
        for x in 0..=mx {
            for y in 0..=my {
                self.chaines.push(ChainExtent {
                    x0: x,
                    y0: y,
                    x1: x,
                    y1: y,
                });
            }
        }
        let nb = self.buckets.len();
        for i in 0..self.p.cell_locs.len() {
            let Some(loc) = self.p.cell_locs[i] else {
                continue;
            };
            let c = CellIdx(i as u32);
            let Some(t) = self.type_index(c) else {
                continue;
            };
            let cell = self.p.arch.ctx().cell(c);
            if cell.bel_strength > Strength::Strong {
                continue;
            }
            let idx = self.xy(loc.x, loc.y) * nb + t;
            if let Some(root) = cell.cluster {
                if self.type_index(root).is_none() {
                    self.fixed_occupancy[idx] += 1;
                } else {
                    self.occupancy[idx] += 1;
                }
                let e = self.cell_extents[root.0 as usize].get_or_insert(ChainExtent {
                    x0: loc.x,
                    y0: loc.y,
                    x1: loc.x,
                    y1: loc.y,
                });
                e.x0 = e.x0.min(loc.x);
                e.y0 = e.y0.min(loc.y);
                e.x1 = e.x1.max(loc.x);
                e.y1 = e.y1.max(loc.y);
            } else {
                self.occupancy[idx] += 1;
            }
        }
        for i in 0..self.p.cell_locs.len() {
            let Some(loc) = self.p.cell_locs[i] else {
                continue;
            };
            let c = CellIdx(i as u32);
            if self.type_index(c).is_none() {
                continue;
            }
            let cell = self.p.arch.ctx().cell(c);
            if cell.bel_strength > Strength::Strong {
                continue;
            }
            if let Some(root) = cell.cluster {
                let ce = self.cell_extents[root.0 as usize].unwrap();
                let i = self.xy(loc.x, loc.y);
                let lce = &mut self.chaines[i];
                lce.x0 = lce.x0.min(ce.x0);
                lce.y0 = lce.y0.min(ce.y0);
                lce.x1 = lce.x1.max(ce.x1);
                lce.y1 = lce.y1.max(ce.y1);
            }
        }
        for i in 0..self.p.solve_cells.len() {
            let c = self.p.solve_cells[i];
            if self.type_index(c).is_none() {
                continue;
            }
            let l = *self.p.loc(c);
            let i = self.xy(l.x, l.y);
            self.cells_at_location[i].push(c);
        }
        for t in 0..nb {
            let mut capacities = Vec::new();
            let mut demand = 0;
            for x in 0..=mx {
                for y in 0..=my {
                    capacities.push((x, y, self.physical_bels_at(x, y, t)));
                    demand += self.occ_at(x, y, t);
                }
            }
            let reservations = self
                .p
                .routing_heat
                .spreading_reservations(&capacities, demand);
            for (&(x, y), &count) in &reservations {
                let idx = self.xy(x, y) * nb + t;
                self.routing_reservations[idx] = count;
            }
            if self.p.iter == 0 && !reservations.is_empty() {
                info(
                    self.p.arch.ctx(),
                    format_args!(
                        "HeAP: congestion spreading reserves {} advisory slots across {} tiles for {}",
                        reservations.values().sum::<i32>(),
                        reservations.len(),
                        self.p.arch.ctx().s(self.buckets[t])
                    ),
                );
            }
        }
    }

    fn merge_regions(&mut self, merged: usize, mergee: usize) {
        let m = self.regions[mergee].clone();
        let mid = self.regions[merged].id;
        for x in m.x0..=m.x1 {
            for y in m.y0..=m.y1 {
                let i = self.xy(x, y);
                assert_eq!(self.groups[i], m.id);
                self.groups[i] = mid;
                for t in 0..self.buckets.len() {
                    let (o, b) = (self.occ_at(x, y, t), self.bels_at(x, y, t));
                    self.regions[merged].cells[t] += o;
                    self.regions[merged].bels[t] += b;
                }
            }
        }
        self.mark_merged(m.id);
        self.grow_region(merged, m.x0, m.y0, m.x1, m.y1, false);
    }

    fn mark_merged(&mut self, id: i32) {
        let id = id as usize;
        if self.merged_regions.len() <= id {
            self.merged_regions.resize(id + 1, false);
        }
        self.merged_regions[id] = true;
    }

    fn grow_region(&mut self, r: usize, x0: i32, y0: i32, x1: i32, y1: i32, init: bool) {
        {
            let reg = &self.regions[r];
            if (x0 >= reg.x0 && y0 >= reg.y0 && x1 <= reg.x1 && y1 <= reg.y1) || init {
                return;
            }
        }
        let reg = &mut self.regions[r];
        let (old_x0, old_y0, old_x1, old_y1) = (reg.x0 + init as i32, reg.y0, reg.x1, reg.y1);
        reg.x0 = reg.x0.min(x0);
        reg.y0 = reg.y0.min(y0);
        reg.x1 = reg.x1.max(x1);
        reg.y1 = reg.y1.max(y1);
        // Bounds are re-read after each location as nextpnr's loops do.
        let mut x = self.regions[r].x0;
        while x < old_x0 {
            let mut y = self.regions[r].y0;
            while y <= self.regions[r].y1 {
                self.process_location(r, x, y);
                y += 1;
            }
            x += 1;
        }
        let mut x = old_x1 + 1;
        while x <= x1 {
            let mut y = self.regions[r].y0;
            while y <= self.regions[r].y1 {
                self.process_location(r, x, y);
                y += 1;
            }
            x += 1;
        }
        let mut y = self.regions[r].y0;
        while y < old_y0 {
            let mut x = self.regions[r].x0;
            while x <= self.regions[r].x1 {
                self.process_location(r, x, y);
                x += 1;
            }
            y += 1;
        }
        let mut y = old_y1 + 1;
        while y <= self.regions[r].y1 {
            let mut x = self.regions[r].x0;
            while x <= self.regions[r].x1 {
                self.process_location(r, x, y);
                x += 1;
            }
            y += 1;
        }
    }

    fn process_location(&mut self, r: usize, x: i32, y: i32) {
        let i = self.xy(x, y);
        let rid = self.regions[r].id;
        if self.groups[i] == -1 {
            for t in 0..self.buckets.len() {
                let (b, o) = (self.bels_at(x, y, t), self.occ_at(x, y, t));
                self.regions[r].bels[t] += b;
                self.regions[r].cells[t] += o;
            }
        }
        if self.groups[i] != -1 && self.groups[i] != rid {
            let g = self.groups[i] as usize;
            self.merge_regions(r, g);
        }
        self.groups[i] = rid;
        let ce = self.chaines[i];
        self.grow_region(r, ce.x0, ce.y0, ce.x1, ce.y1, false);
    }

    fn overutilised(&self, x: i32, y: i32) -> bool {
        (0..self.buckets.len()).any(|t| self.occ_at(x, y, t) > self.bels_at(x, y, t))
    }

    fn find_overused_regions(&mut self) {
        let (mx, my) = (self.p.max_x, self.p.max_y);
        for x in 0..=mx {
            for y in 0..=my {
                let i = self.xy(x, y);
                if self.groups[i] != -1 || !self.overutilised(x, y) {
                    continue;
                }
                let id = self.regions.len() as i32;
                self.groups[i] = id;
                let nb = self.buckets.len();
                let reg = SpreaderRegion {
                    id,
                    x0: x,
                    y0: y,
                    x1: x,
                    y1: y,
                    bels: (0..nb).map(|t| self.bels_at(x, y, t)).collect(),
                    cells: (0..nb).map(|t| self.occ_at(x, y, t)).collect(),
                };
                self.regions.push(reg);
                let r = id as usize;
                self.grow_region(r, x, y, x, y, true);
                let mut expanded = true;
                while expanded {
                    expanded = false;
                    let g = self.regions[r].clone();
                    if g.x1 < mx && (g.y0..=g.y1).any(|y1| self.overutilised(g.x1 + 1, y1)) {
                        expanded = true;
                        self.grow_region(r, g.x0, g.y0, g.x1 + 1, g.y1, false);
                    }
                    let g = self.regions[r].clone();
                    if g.y1 < my && (g.x0..=g.x1).any(|x1| self.overutilised(x1, g.y1 + 1)) {
                        expanded = true;
                        self.grow_region(r, g.x0, g.y0, g.x1, g.y1 + 1, false);
                    }
                }
            }
        }
    }

    fn expand_regions(&mut self) -> Result<()> {
        let beta = self.p.cfg.beta;
        let mut overu: VecDeque<usize> = VecDeque::new();
        for r in &self.regions {
            if !self.is_merged(r.id) && r.overused(beta) {
                overu.push_back(r.id as usize);
            }
        }
        let (mx, my) = (self.p.max_x, self.p.max_y);
        while let Some(rid) = overu.pop_front() {
            if self.is_merged(rid as i32) {
                continue;
            }
            while self.regions[rid].overused(beta) {
                let mut changed = false;
                for _ in 0..self.p.cfg.spread_scale_x {
                    let g = self.regions[rid].clone();
                    if g.x0 > 0 {
                        self.grow_region(rid, g.x0 - 1, g.y0, g.x1, g.y1, false);
                        changed = true;
                        if !self.regions[rid].overused(beta) {
                            break;
                        }
                    }
                    let g = self.regions[rid].clone();
                    if g.x1 < mx {
                        self.grow_region(rid, g.x0, g.y0, g.x1 + 1, g.y1, false);
                        changed = true;
                        if !self.regions[rid].overused(beta) {
                            break;
                        }
                    }
                }
                for _ in 0..self.p.cfg.spread_scale_y {
                    let g = self.regions[rid].clone();
                    if g.y0 > 0 {
                        self.grow_region(rid, g.x0, g.y0 - 1, g.x1, g.y1, false);
                        changed = true;
                        if !self.regions[rid].overused(beta) {
                            break;
                        }
                    }
                    let g = self.regions[rid].clone();
                    if g.y1 < my {
                        self.grow_region(rid, g.x0, g.y0, g.x1, g.y1 + 1, false);
                        changed = true;
                        if !self.regions[rid].overused(beta) {
                            break;
                        }
                    }
                }
                if !changed {
                    let g = &self.regions[rid];
                    // nextpnr compares the whole vectors lexicographically here.
                    if g.cells > g.bels
                        && let Some((t, &b)) = self.buckets.iter().enumerate().next()
                    {
                        bail!(
                            "Failed to expand region ({}, {}) |_> ({}, {}) of {} {}s",
                            g.x0,
                            g.y0,
                            g.x1,
                            g.y1,
                            g.cells[t],
                            self.p.arch.ctx().s(b)
                        );
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    fn chain_size(&self, c: CellIdx) -> i32 {
        self.p.chain_size_or_1(c)
    }

    fn raw(&self, c: CellIdx, dir: bool) -> f64 {
        let l = self.p.loc(c);
        if dir { l.rawy } else { l.rawx }
    }

    fn set_raw(&mut self, c: CellIdx, dir: bool, v: f64) {
        let l = self.p.loc_mut(c);
        if dir {
            l.rawy = v;
        } else {
            l.rawx = v;
        }
    }

    fn cut_region(&mut self, rid: usize, dir: bool) -> Option<(i32, i32)> {
        let r = self.regions[rid].clone();
        let nb = self.buckets.len();
        let mut cut_cells = std::mem::take(&mut self.cut_cells);
        cut_cells.clear();
        for x in r.x0..=r.x1 {
            for y in r.y0..=r.y1 {
                cut_cells.extend_from_slice(&self.cells_at_location[self.xy(x, y)]);
            }
        }
        let total_cells: i32 = cut_cells.iter().map(|&c| self.chain_size(c)).sum();
        // Many cells tie on position; libc++'s sort decides their order.
        crate::libcxx_sort::sort_by(&mut cut_cells, |&a, &b| self.raw(a, dir) < self.raw(b, dir));
        self.cut_cells = cut_cells;
        let cut = self.cut_cells.clone();
        if cut.len() < 2 {
            return None;
        }
        let mut pivot_cells = 0;
        let mut pivot = 0i32;
        for &c in &cut {
            pivot_cells += self.chain_size(c);
            if pivot_cells >= total_cells / 2 {
                break;
            }
            pivot += 1;
        }
        if pivot >= cut.len() as i32 {
            pivot = cut.len() as i32 - 1;
        }
        let (mut clearance_l, mut clearance_r) = (0, 0);
        for (i, &c) in cut.iter().enumerate() {
            let size = match &self.cell_extents[c.0 as usize] {
                Some(ce) if self.p.arch.ctx().cell(c).cluster == Some(c) => {
                    if dir {
                        ce.y1 - ce.y0 + 1
                    } else {
                        ce.x1 - ce.x0 + 1
                    }
                }
                _ => 1,
            };
            if (i as i32) < pivot {
                clearance_l = clearance_l.max(size);
            } else {
                clearance_r = clearance_r.max(size);
            }
        }
        let (lo, hi) = if dir { (r.y0, r.y1) } else { (r.x0, r.x1) };
        let (olo, ohi) = if dir { (r.x0, r.x1) } else { (r.y0, r.y1) };
        let at = |s: &Self, i: i32, j: i32, t: usize| {
            if dir {
                s.bels_at(j, i, t)
            } else {
                s.bels_at(i, j, t)
            }
        };
        let line_has_bels =
            |s: &Self, i: i32| (olo..=ohi).any(|j| (0..nb).any(|t| at(s, i, j, t) > 0));
        let mut trimmed_l = lo;
        while trimmed_l < hi && !line_has_bels(self, trimmed_l) {
            trimmed_l += 1;
        }
        let mut trimmed_r = hi;
        while trimmed_r > lo && !line_has_bels(self, trimmed_r) {
            trimmed_r -= 1;
        }
        if trimmed_r - trimmed_l < clearance_l.max(clearance_r) {
            return None;
        }
        let mut left_cells = vec![0; nb];
        let mut right_cells = vec![0; nb];
        let mut left_bels = vec![0; nb];
        let mut right_bels = r.bels.clone();
        for (i, &c) in cut.iter().enumerate() {
            let t = self.type_index(c).unwrap();
            if i as i32 <= pivot {
                left_cells[t] += self.chain_size(c);
            } else {
                right_cells[t] += self.chain_size(c);
            }
        }
        let mut best_tgt_cut = -1;
        let mut best_delta_u = f64::MAX;
        for i in trimmed_l..=trimmed_r {
            for t in 0..nb {
                let slither: i32 = (olo..=ohi).map(|j| at(self, i, j, t)).sum();
                left_bels[t] += slither;
                right_bels[t] -= slither;
            }
            if (i - trimmed_l) + 1 >= clearance_l && (trimmed_r - i) + 1 >= clearance_r {
                let mut au = 0.0;
                for t in 0..nb {
                    // nextpnr's build contracts this into a fused multiply-add.
                    au = ((left_cells[t] + right_cells[t]) as f64).mul_add(
                        (left_cells[t] as f64 / left_bels[t].max(1) as f64
                            - right_cells[t] as f64 / right_bels[t].max(1) as f64)
                            .abs(),
                        au,
                    );
                }
                if au < best_delta_u {
                    best_delta_u = au;
                    best_tgt_cut = i;
                }
            }
        }
        if best_tgt_cut == -1 {
            return None;
        }
        left_bels.fill(0);
        right_bels.fill(0);
        for x in r.x0..=(if dir { r.x1 } else { best_tgt_cut }) {
            for y in r.y0..=(if dir { best_tgt_cut } else { r.y1 }) {
                for t in 0..nb {
                    left_bels[t] += self.bels_at(x, y, t);
                }
            }
        }
        for x in (if dir { r.x0 } else { best_tgt_cut + 1 })..=r.x1 {
            for y in (if dir { best_tgt_cut + 1 } else { r.y0 })..=r.y1 {
                for t in 0..nb {
                    right_bels[t] += self.bels_at(x, y, t);
                }
            }
        }
        if left_bels.iter().sum::<i32>() == 0 || right_bels.iter().sum::<i32>() == 0 {
            return None;
        }
        let part_overutil = |lc: &[i32], rc: &[i32], right: bool| {
            let mut delta = 0.0;
            for t in 0..nb {
                delta += lc[t] as f64 / left_bels[t].max(1) as f64
                    - rc[t] as f64 / right_bels[t].max(1) as f64;
            }
            if right { delta < 0.0 } else { delta > 0.0 }
        };
        while pivot > 0 && part_overutil(&left_cells, &right_cells, false) {
            let c = cut[pivot as usize];
            let (t, size) = (self.type_index(c).unwrap(), self.chain_size(c));
            left_cells[t] -= size;
            right_cells[t] += size;
            pivot -= 1;
        }
        while pivot < cut.len() as i32 - 1 && part_overutil(&left_cells, &right_cells, true) {
            // nextpnr sizes by the next cell but books it under the pivot's type.
            let size = self.chain_size(cut[pivot as usize + 1]);
            let t = self.type_index(cut[pivot as usize]).unwrap();
            left_cells[t] += size;
            right_cells[t] -= size;
            pivot += 1;
        }
        self.spread_binlerp(
            &cut,
            0,
            pivot as usize + 1,
            trimmed_l as f64,
            best_tgt_cut as f64,
            dir,
        );
        self.spread_binlerp(
            &cut,
            pivot as usize + 1,
            cut.len(),
            (best_tgt_cut + 1) as f64,
            trimmed_r as f64,
            dir,
        );
        for x in r.x0..=r.x1 {
            for y in r.y0..=r.y1 {
                let i = self.xy(x, y);
                self.cells_at_location[i].clear();
            }
        }
        for &c in &cut {
            let l = self.p.loc_mut(c);
            l.x = (l.rawx as i32).max(r.x0).min(r.x1);
            l.y = (l.rawy as i32).max(r.y0).min(r.y1);
            let (x, y) = (l.x, l.y);
            let i = self.xy(x, y);
            self.cells_at_location[i].push(c);
        }
        let base = self.regions.len() as i32;
        let rl = SpreaderRegion {
            id: base,
            x0: r.x0,
            y0: r.y0,
            x1: if dir { r.x1 } else { best_tgt_cut },
            y1: if dir { best_tgt_cut } else { r.y1 },
            cells: left_cells,
            bels: left_bels,
        };
        let rr = SpreaderRegion {
            id: base + 1,
            x0: if dir { r.x0 } else { best_tgt_cut + 1 },
            y0: if dir { best_tgt_cut + 1 } else { r.y0 },
            x1: r.x1,
            y1: r.y1,
            cells: right_cells,
            bels: right_bels,
        };
        for reg in [&rl, &rr] {
            for x in reg.x0..=reg.x1 {
                for y in reg.y0..=reg.y1 {
                    let i = self.xy(x, y);
                    self.groups[i] = reg.id;
                }
            }
        }
        self.regions.push(rl);
        self.regions.push(rr);
        Some((base, base + 1))
    }

    fn spread_binlerp(
        &mut self,
        cut: &[CellIdx],
        start: usize,
        end: usize,
        area_l: f64,
        area_r: f64,
        dir: bool,
    ) {
        let n = end - start;
        if n <= 2 {
            for i in start..end {
                // nextpnr offsets by the absolute index here.
                // Fused, as nextpnr's build contracts it.
                self.set_raw(
                    cut[i],
                    dir,
                    (i as f64).mul_add((area_r - area_l) / n as f64, area_l),
                );
            }
            return;
        }
        let k = n.min(10);
        let mut bounds: Vec<(usize, f64)> = vec![(start, area_l)];
        for i in 1..k {
            bounds.push((
                start + (n * i) / k,
                area_l + ((area_r - area_l + 0.99) * i as f64) / k as f64,
            ));
        }
        bounds.push((end, area_r + 0.99));
        for i in 0..k {
            let (bl, br) = (bounds[i], bounds[i + 1]);
            let orig_left = self.raw(cut[bl.0], dir);
            let orig_right = self.raw(cut[br.0 - 1], dir);
            let m = (br.1 - bl.1) / 0.00001f64.max(orig_right - orig_left);
            for &c in &cut[bl.0..br.0] {
                let pos = self.raw(c, dir);
                debug_assert!(pos >= orig_left && pos <= orig_right);
                let v = if self.p.arch.ctx().cell(c).region.is_some() {
                    let brsc = self.p.limit_to_reg(c, br.1, dir);
                    let blsc = self.p.limit_to_reg(c, bl.1, dir);
                    let mr = (brsc - blsc) / 0.00001f64.max(orig_right - orig_left);
                    mr.mul_add(pos - orig_left, blsc)
                } else {
                    m.mul_add(pos - orig_left, bl.1)
                };
                self.set_raw(c, dir, v);
            }
        }
    }
}
