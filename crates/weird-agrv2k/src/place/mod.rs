//! Placement: nextpnr's analytic HeAP placer and simulated-annealing placer1,
//! written against [`PlaceArch`] so the architecture rules plug in separately.
//!
//! Conventions: a clustered cell's `cluster` names its root, and the root's
//! includes itself. The architecture owns the [`Ctx`] (`ctx()`/`ctx_mut()`,
//! as [`RouteArch`]); legality checks take `&self`.

pub mod common;
pub mod congestion;
pub mod fast_bels;
pub mod heap;
pub mod sa;
pub mod solver;
#[cfg(test)]
mod tests;

use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef, Strength};
use crate::delay::TimingPortClass;
use crate::device::{BelId, Delay, Loc};
use crate::id::{Id, ids};
use crate::property::Property;
use crate::route_arch::RouteArch;
use crate::timing::{CellPortKey, TimingAnalyser, TimingCfg};
use anyhow::{Result, bail};

pub use heap::{HeapCfg, place_heap};
pub use sa::{Placer1Cfg, placer1, placer1_refine};

/// The architecture queries and hooks the placers need, on top of the
/// [`RouteArch`] queries (design access, delay prediction, bel pins).
/// Defaults are nextpnr's generic architecture without a micro-architecture.
pub trait PlaceArch: RouteArch {
    /// The bucket (resource class) a cell type is spread and legalised in.
    fn bel_bucket_for_cell_type(&self, cell_type: Id) -> Id {
        cell_type
    }
    /// The bucket a bel belongs to.
    fn bel_bucket_for_bel(&self, bel: BelId) -> Id {
        self.ctx().dev.bel(bel).ty
    }
    /// Whether `bel` can ever hold a cell of `cell_type`.
    fn is_valid_bel_for_cell_type(&self, cell_type: Id, bel: BelId) -> bool {
        self.ctx().dev.bel(bel).ty == cell_type
    }
    /// Whether `bel` is free; an override must also require it unbound.
    fn check_bel_avail(&self, bel: BelId) -> bool {
        self.ctx().bound_bel_cell(bel).is_none()
    }
    /// Whether the cells bound at and around `bel` form a legal arrangement.
    /// The expensive check: placers call it only right after a tentative bind.
    fn is_bel_location_valid(&self, _bel: BelId, _explain: bool) -> bool {
        true
    }
    /// Called before a bel's binding changes (`cell` is `None` on unbind).
    fn notify_bel_change(&mut self, _bel: BelId, _cell: Option<CellIdx>) {}
    /// Bind with notification, as nextpnr's `bindBel`.
    fn bind_bel(&mut self, bel: BelId, cell: CellIdx, strength: Strength) {
        self.notify_bel_change(bel, Some(cell));
        self.ctx_mut().bind_bel(bel, cell, strength);
    }
    /// Unbind with notification, as nextpnr's `unbindBel`.
    fn unbind_bel(&mut self, bel: BelId) {
        self.notify_bel_change(bel, None);
        self.ctx_mut().unbind_bel(bel);
    }
    /// The bels each cell of the cluster rooted at `root` takes when the root
    /// is at `root_bel`, root first; `false` if impossible there.
    fn cluster_placement(
        &self,
        root: CellIdx,
        root_bel: BelId,
        out: &mut Vec<(CellIdx, BelId)>,
    ) -> bool {
        default_cluster_placement(self, root, root_bel, out)
    }
    /// A clustered cell's offset from its root, for analytic placement.
    fn cluster_offset(&self, cell: CellIdx) -> Loc {
        let c = self.ctx().cell(cell);
        Loc::new(c.constr_x, c.constr_y, 0)
    }
    /// Whether HeAP needs an IO buffer or a constrained cell as an anchor
    /// (nextpnr's generic arch without a uarch falls back to SA otherwise).
    fn heap_needs_anchor(&self) -> bool {
        true
    }
    /// Called before placement.
    fn pre_place(&mut self) -> Result<()> {
        Ok(())
    }
    /// Called after placement.
    fn post_place(&mut self) -> Result<()> {
        Ok(())
    }
    /// Whether the post-placement refinement needs fresh timing weights.
    fn post_place_needs_timing(&self) -> bool {
        false
    }
    /// Refine using a snapshot of the placer's current timing analysis.
    fn post_place_with_timing(&mut self, _timing: &PlacementTimingCost) -> Result<()> {
        self.post_place()
    }
    /// Architectures that keep moving cells can request another snapshot after a move.
    fn post_place_with_refresh(
        &mut self,
        initial: &PlacementTimingCost,
        _refresh: &mut RefreshPlacementTiming<'_>,
    ) -> Result<()> {
        self.post_place_with_timing(initial)
    }
}

/// Rerun the same constrained timing analysis against a new legal placement.
pub type RefreshPlacementTiming<'a> = dyn FnMut(&dyn PlaceArch) -> Result<PlacementTimingCost> + 'a;

/// Fixed criticality weights for incremental post-placement refinement.
/// Costs are rounded per arc to criticality-weighted picoseconds. They are
/// optimization costs, not a replacement for final path timing analysis.
#[derive(PartialEq)]
pub struct PlacementTimingCost {
    arcs: Vec<Vec<(PortRef, f64)>>,
}

impl PlacementTimingCost {
    /// Refresh the existing oracle, preserving its constraints and exceptions.
    pub fn new<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
        arch: &A,
        timing: &mut T,
    ) -> Result<Self> {
        timing.update(arch);
        let mut arcs = vec![Vec::new(); arch.ctx().net_capacity()];
        for &net in arch.ctx().nets.values() {
            let info = arch.ctx().net(net);
            let Some(driver) = info.driver else { continue };
            if timing.is_ignored_driver(arch, driver) {
                continue;
            }
            for (_, &user) in info.users.iter() {
                if user.port == ids::CLK {
                    continue;
                }
                let criticality = timing.criticality(user);
                anyhow::ensure!(
                    criticality.is_finite() && (0.0..=1.0).contains(&criticality),
                    "invalid placement criticality"
                );
                if criticality > 0.0 {
                    arcs[net.0 as usize].push((user, f64::from(criticality).powi(2)));
                }
            }
        }
        Ok(Self { arcs })
    }

    /// Predicted weighted routing cost of a net at the current BEL locations.
    pub fn net_cost<A: PlaceArch + ?Sized>(&self, arch: &A, net: NetIdx) -> i64 {
        self.arcs[net.0 as usize]
            .iter()
            .map(|&(user, weight)| {
                (f64::from(arch.predict_arc_delay(net, user)).max(0.0) * weight * 1000.0).round()
                    as i64
            })
            .sum()
    }
}

/// The timing analysis inputs the placers use. [`AnalyserTiming`] runs
/// nextpnr's `TimingAnalyser`; [`NoTiming`] gives zero criticality.
pub trait PlaceTiming {
    /// Re-run analysis on the current placement (nextpnr's `setup()` first,
    /// then `run()`), with the arch's predicted arc delays.
    fn update<A: PlaceArch + ?Sized>(&mut self, arch: &A);
    /// Criticality in `[0, 1]` of the arc ending at input `user`.
    fn criticality(&self, user: PortRef) -> f32;
    /// Whether arcs from `driver` carry no timing (`TMG_IGNORE`).
    fn is_ignored_driver<A: PlaceArch + ?Sized>(&self, _arch: &A, _driver: PortRef) -> bool {
        false
    }
    /// The analyser settings for the report placer1 logs when it finishes
    /// (nextpnr's `timing_analysis(ctx)`); `None` skips it.
    fn report_cfg(&self) -> Option<TimingCfg> {
        None
    }
}

/// No timing information: every criticality is zero.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoTiming;

impl PlaceTiming for NoTiming {
    fn update<A: PlaceArch + ?Sized>(&mut self, _arch: &A) {}
    fn criticality(&self, _user: PortRef) -> f32 {
        0.0
    }
}

/// nextpnr's `TimingAnalyser` as the placers use it: `setup_only`, set up on
/// the first update and re-run on later ones.
#[derive(Clone, Debug)]
pub struct AnalyserTiming {
    /// The analyser.
    pub tmg: TimingAnalyser,
    set_up: bool,
}

impl AnalyserTiming {
    /// A fresh analyser with `cfg`.
    pub fn new(cfg: TimingCfg) -> Self {
        let mut tmg = TimingAnalyser::new(cfg);
        tmg.setup_only = true;
        AnalyserTiming { tmg, set_up: false }
    }
}

impl PlaceTiming for AnalyserTiming {
    fn report_cfg(&self) -> Option<TimingCfg> {
        Some(self.tmg.cfg.clone())
    }
    fn update<A: PlaceArch + ?Sized>(&mut self, arch: &A) {
        if self.set_up {
            self.tmg.run(arch, true, false, false);
        } else {
            // A combinational loop without `timing/ignoreLoops` fails in
            // nextpnr's setup; it is reported again by the final analysis.
            if let Err(e) = self.tmg.setup(arch, false, false) {
                arch.log_warning(&format!("{e}\n"));
            }
            self.set_up = true;
        }
    }
    fn criticality(&self, user: PortRef) -> f32 {
        self.tmg.get_criticality(CellPortKey::from(user))
    }
    fn is_ignored_driver<A: PlaceArch + ?Sized>(&self, arch: &A, driver: PortRef) -> bool {
        arch.port_timing_class(driver.cell, driver.port).0 == TimingPortClass::Ignore
    }
}

/// nextpnr's generic architecture without a micro-architecture: bel type
/// equals cell type, every arrangement is legal, base-arch clusters.
impl PlaceArch for Ctx {}

/// nextpnr's `BaseArch::getClusterPlacement` over the `constr_*` fields.
pub fn default_cluster_placement<A: PlaceArch + ?Sized>(
    arch: &A,
    root: CellIdx,
    mut root_bel: BelId,
    out: &mut Vec<(CellIdx, BelId)>,
) -> bool {
    out.clear();
    assert!(root_bel.is_some());
    let ctx = arch.ctx();
    let rc = ctx.cell(root);
    let mut root_loc = ctx.bel_location(root_bel);
    if rc.constr_abs_z {
        root_loc.z = rc.constr_z;
        root_bel = ctx.dev.bel_by_location(root_loc);
        if root_bel.is_none() || !arch.is_valid_bel_for_cell_type(rc.ty, root_bel) {
            return false;
        }
    }
    out.push((root, root_bel));
    for &child in &rc.constr_children {
        let c = ctx.cell(child);
        let loc = Loc::new(
            root_loc.x + c.constr_x,
            root_loc.y + c.constr_y,
            if c.constr_abs_z {
                c.constr_z
            } else {
                root_loc.z + c.constr_z
            },
        );
        let bel = ctx.dev.bel_by_location(loc);
        if bel.is_none() || !arch.is_valid_bel_for_cell_type(c.ty, bel) {
            return false;
        }
        out.push((child, bel));
    }
    true
}

/// nextpnr's `Context::predictArcDelay`: zero unless both ends are placed.
pub fn predict_arc_delay<A: PlaceArch + ?Sized>(arch: &A, net: NetIdx, user: PortRef) -> Delay {
    arch.predict_arc_delay(net, user)
}

/// Run the timing update with the arch's predicted arc delays.
pub(crate) fn update_timing<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(arch: &A, tmg: &mut T) {
    tmg.update(arch);
}

/// An inclusive tile rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundingBox {
    #[allow(missing_docs)]
    pub x0: i32,
    #[allow(missing_docs)]
    pub y0: i32,
    #[allow(missing_docs)]
    pub x1: i32,
    #[allow(missing_docs)]
    pub y1: i32,
}

impl Default for BoundingBox {
    fn default() -> Self {
        BoundingBox {
            x0: -1,
            y0: -1,
            x1: -1,
            y1: -1,
        }
    }
}

/// Bounds of every region's bels (whole grid for unconstrained regions), by region index.
pub(crate) fn region_bounds(ctx: &Ctx, max_x: i32, max_y: i32) -> Vec<BoundingBox> {
    ctx.regions
        .iter()
        .map(|r| {
            if r.constr_bels {
                let mut bb = BoundingBox {
                    x0: i32::MAX,
                    y0: i32::MAX,
                    x1: i32::MIN,
                    y1: i32::MIN,
                };
                for &bel in &r.bels {
                    let l = ctx.bel_location(bel);
                    bb.x0 = bb.x0.min(l.x);
                    bb.x1 = bb.x1.max(l.x);
                    bb.y0 = bb.y0.min(l.y);
                    bb.y1 = bb.y1.max(l.y);
                }
                bb
            } else {
                BoundingBox {
                    x0: 0,
                    y0: 0,
                    x1: max_x,
                    y1: max_y,
                }
            }
        })
        .collect()
}

/// Bind cells carrying a `BEL` attribute with user strength (nextpnr's
/// constraint pre-placement in both placers). Returns the bels bound.
pub(crate) fn place_constraints<A: PlaceArch + ?Sized>(arch: &mut A) -> Result<Vec<BelId>> {
    let mut placed = Vec::new();
    for c in arch.ctx().cell_list() {
        let ctx = arch.ctx();
        let Some(attr) = ctx.cell(c).attrs.get(&ids::BEL) else {
            continue;
        };
        let loc_name = attr.as_string().to_string();
        let ty = ctx.cell(c).ty;
        let bel = ctx
            .ids
            .lookup(&loc_name)
            .and_then(|id| ctx.dev.bel_by_name.get(&id).copied());
        let Some(bel) = bel else {
            bail!(
                "No Bel named '{loc_name}' located for this chip (processing BEL attribute on '{}')",
                ctx.cell_name(c)
            );
        };
        if !arch.is_valid_bel_for_cell_type(ty, bel) {
            bail!(
                "Bel '{loc_name}' of type '{}' does not match cell '{}' of type '{}'",
                ctx.s(ctx.dev.bel(bel).ty),
                ctx.cell_name(c),
                ctx.s(ty)
            );
        }
        if let Some(bound) = ctx.bound_bel_cell(bel) {
            bail!(
                "Cell '{}' cannot be bound to bel '{loc_name}' since it is already bound to cell '{}'",
                ctx.cell_name(c),
                ctx.cell_name(bound)
            );
        }
        arch.bind_bel(bel, c, Strength::User);
        if !arch.is_bel_location_valid(bel, true) {
            let ctx = arch.ctx();
            bail!(
                "Bel '{loc_name}' of type '{}' is not valid for cell '{}' of type '{}'",
                ctx.s(ctx.dev.bel(bel).ty),
                ctx.cell_name(c),
                ctx.s(ty)
            );
        }
        placed.push(bel);
    }
    info(
        arch.ctx(),
        format_args!("Placed {} cells based on constraints.", placed.len()),
    );
    Ok(placed)
}

/// Check every bel after placement, as both placers finish.
pub(crate) fn check_all_bels<A: PlaceArch + ?Sized>(arch: &A) -> Vec<String> {
    let ctx = arch.ctx();
    let mut bad = Vec::new();
    for b in 0..ctx.dev.bels.len() {
        let bel = BelId(b as u32);
        if !arch.is_bel_location_valid(bel, true) {
            let cell = match ctx.bound_bel_cell(bel) {
                Some(c) => format!("cell '{}'", ctx.cell_name(c)),
                None => "no cell".into(),
            };
            bad.push(format!(
                "post-placement validity check failed for Bel '{}' ({cell})",
                ctx.bel_name(bel)
            ));
        }
    }
    bad
}

pub(crate) fn info(ctx: &Ctx, args: std::fmt::Arguments) {
    ctx.log.info(args);
}

/// A numeric or boolean setting, as nextpnr's `ctx->setting<T>(name, default)`.
pub(crate) fn setting_f64(ctx: &Ctx, name: &str, default: f64) -> f64 {
    let Some(p) = ctx.ids.lookup(name).and_then(|id| ctx.settings.get(&id)) else {
        return default;
    };
    setting_value(p).unwrap_or(default)
}

fn setting_value(p: &Property) -> Option<f64> {
    if p.is_string {
        match p.str.trim() {
            "true" => Some(1.0),
            "false" => Some(0.0),
            s => s.parse().ok(),
        }
    } else {
        Some(p.intval as f64)
    }
}

/// A boolean setting.
pub(crate) fn setting_bool(ctx: &Ctx, name: &str, default: bool) -> bool {
    setting_f64(ctx, name, default as i32 as f64) != 0.0
}

/// Place the design as nextpnr's generic `Arch::place` does: `pre_place`,
/// the placer named by the `placer` setting (`heap` default, or `sa`),
/// `post_place`, then record the placement in attributes.
pub fn place<A: PlaceArch + ?Sized, T: PlaceTiming + ?Sized>(
    arch: &mut A,
    tmg: &mut T,
) -> Result<()> {
    arch.pre_place()?;
    let ctx = arch.ctx();
    let placer = ctx
        .ids
        .lookup("placer")
        .and_then(|id| ctx.settings.get(&id))
        .map_or("heap".to_string(), |p| p.str.clone());
    let iob = ctx.ids.lookup("GENERIC_IOB");
    let mut legal = true;
    match placer.as_str() {
        "heap" => {
            let anchored = ctx.cells.values().any(|&c| {
                let cell = ctx.cell(c);
                Some(cell.ty) == iob || cell.bel.is_some() || cell.attrs.contains_key(&ids::BEL)
            });
            if !anchored && arch.heap_needs_anchor() {
                arch.ctx().log.warning("Unable to use HeAP due to a lack of IO buffers or constrained cells as anchors; reverting to SA.");
                let cfg = Placer1Cfg::from_ctx(arch.ctx());
                placer1(arch, tmg, cfg)?;
            } else {
                let mut cfg = HeapCfg::from_ctx(arch.ctx());
                let iob = arch.ctx_mut().id("GENERIC_IOB");
                cfg.io_buf_types.push(iob);
                legal = place_heap(arch, tmg, cfg)?;
            }
        }
        "sa" => {
            let cfg = Placer1Cfg::from_ctx(arch.ctx());
            placer1(arch, tmg, cfg)?
        }
        other => bail!("Generic architecture does not support placer '{other}'"),
    }
    if legal && arch.post_place_needs_timing() && setting_bool(arch.ctx(), "timing_driven", true) {
        let timing = PlacementTimingCost::new(arch, tmg)?;
        arch.post_place_with_refresh(&timing, &mut |placed| PlacementTimingCost::new(placed, tmg))?;
    } else {
        arch.post_place()?;
    }
    let ctx = arch.ctx_mut();
    let place = ctx.id("place");
    ctx.settings.insert(place, Property::int(1, 32));
    ctx.arch_info_to_attributes();
    if !legal {
        return Err(
            crate::pnr::FailureKind::Placement.error(format_args!("Placing design failed."))
        );
    }
    Ok(())
}
