//! The AGRV2K microarchitecture of nextpnr's generic "viaduct" architecture
//! (`agrv2k.cc`), ported to Rust.
//!
//! [`Arch`] is nextpnr's generic `Arch` with its `uarch`: `ctx` is the
//! `BaseCtx` (design, device, bindings), `ua` holds `AgrvImpl`'s members.
//! Methods named like the generic arch (`bind_pip`, `check_pip_avail`, ...)
//! run the uarch hook and then the generic behaviour; the hooks themselves
//! (`AgrvImpl`'s `ViaductAPI` overrides) are the `ua_*` methods.

mod arch_api;
mod bridges;
mod carry_routes;
mod cell_timing;
pub mod csv;
mod delay;
mod entry_lock;
mod flow;
mod load;
mod pack_io;
mod pack_logic;
mod pack_mcu;
mod pack_place;
mod pin_clock;
mod reach;
mod requirements;
mod route_hooks;
mod state;
mod switches;

#[allow(unused_imports)]
pub use self::{
    bridges::*, carry_routes::*, cell_timing::*, csv::*, delay::*, entry_lock::*, flow::*, load::*,
    pack_io::*, pack_logic::*, pack_mcu::*, pack_place::*, reach::*, requirements::*,
    route_hooks::*, state::*, switches::*,
};

use crate::ctx::{CellIdx, ClusterId, Ctx, NetIdx, Strength};
use crate::delay::DelayPair;
use crate::device::{BelId, PipId, WireId};
use crate::env::Env;
use crate::id::ids;
use anyhow::{Context, Result};

/// The architecture: the design context and the AGRV2K uarch state.
#[derive(Debug)]
pub struct Arch {
    /// nextpnr's `BaseCtx`: device, design, bindings, log, environment.
    pub ctx: Ctx,
    /// `AgrvImpl`'s member variables.
    pub ua: Ua,
}

// The router checks pips from several threads.
const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<Arch>();
};

/// `AgrvImpl::tkey`: a tile key, `x << 8 | y`.
pub fn tkey(x: i32, y: i32) -> i32 {
    (x << 8) | (y & 0xff)
}

/// Environment switches read on placer and router hot paths, captured once
/// (the C++ function-local `static`s of `checkPipAvail`, `checkPipAvailForNet`,
/// `isBelLocationValid` and the reach caches).
#[derive(Clone, Debug, Default)]
pub struct HotSwitches {
    /// `AGRV2K_NO_FBBRIDGE` set.
    pub no_fbbridge: bool,
    /// `AGRV2K_ALLOW_COMB_BRIDGE` set.
    pub allow_comb_bridge: bool,
    /// `AGRV2K_PLACE_TRACE_CELL`.
    pub place_trace_cell: Option<String>,
    /// `AGRV2K_BRAM_SITE_READ_PATHS` set.
    pub bram_site_read_paths: bool,
    /// `AGRV2K_STRICT_ALLOW_ODD` set.
    pub strict_allow_odd: bool,
    /// `AGRV2K_CONDPAIR` set.
    pub condpair: bool,
    /// `AGRV2K_REACH_EXACT=1`.
    pub reach_exact: bool,
    /// `source_typed_xbar_enabled()` (`AGRV2K_SOURCE_TYPED_XBAR`, default on).
    pub source_typed_xbar: bool,
    /// `carry_segments_enabled()` (`AGRV2K_CARRY_SEGMENTS=1`).
    pub carry_segments: bool,
}

impl HotSwitches {
    /// Read the switches from `env`.
    pub fn from_env(env: &Env) -> Self {
        HotSwitches {
            no_fbbridge: env.is_set("AGRV2K_NO_FBBRIDGE"),
            allow_comb_bridge: env.is_set("AGRV2K_ALLOW_COMB_BRIDGE"),
            place_trace_cell: env.get("AGRV2K_PLACE_TRACE_CELL").map(str::to_string),
            bram_site_read_paths: env.is_set("AGRV2K_BRAM_SITE_READ_PATHS"),
            strict_allow_odd: env.is_set("AGRV2K_STRICT_ALLOW_ODD"),
            condpair: env.is_set("AGRV2K_CONDPAIR"),
            reach_exact: env.get("AGRV2K_REACH_EXACT") == Some("1"),
            source_typed_xbar: env.get("AGRV2K_SOURCE_TYPED_XBAR") != Some("0"),
            carry_segments: env.get("AGRV2K_CARRY_SEGMENTS") == Some("1"),
        }
    }
}

/// The generic arch's binding and query surface, each calling the uarch hook
/// first exactly where `generic/arch.cc` does.
impl Arch {
    /// `bindBel` (`notifyBelChange` is the viaduct default no-op for AGRV2K).
    pub fn bind_bel(&mut self, bel: BelId, cell: CellIdx, strength: Strength) {
        self.ctx.bind_bel(bel, cell, strength);
    }

    /// `unbindBel`.
    pub fn unbind_bel(&mut self, bel: BelId) {
        self.ctx.unbind_bel(bel);
    }

    /// `checkBelAvail` (no uarch override).
    pub fn check_bel_avail(&self, bel: BelId) -> bool {
        self.ctx.bound_bel_cell(bel).is_none()
    }

    /// `bindWire`: `notifyWireChange`, then bind as a source wire.
    pub fn bind_wire(&mut self, wire: WireId, net: NetIdx, strength: Strength) -> Result<()> {
        self.ua_notify_wire_change(wire, Some(net))?;
        self.ctx.bind_wire(wire, net, strength);
        Ok(())
    }

    /// `unbindWire`: the driving pip is notified and released before the wire.
    pub fn unbind_wire(&mut self, wire: WireId) -> Result<()> {
        let net = self
            .ctx
            .bound_wire_net(wire)
            .expect("unbinding a free wire");
        let pip = self
            .ctx
            .net(net)
            .wires
            .get(&wire)
            .expect("wire missing from net")
            .pip;
        if pip.is_some() {
            self.ua_notify_pip_change(pip, None)?;
            self.ctx.pip_net[pip.index()] = None;
        }
        self.ua_notify_wire_change(wire, None)?;
        self.ctx.net_mut(net).wires.remove(&wire);
        self.ctx.wire_net[wire.index()] = None;
        Ok(())
    }

    /// `checkWireAvail` (no uarch override).
    pub fn check_wire_avail(&self, wire: WireId) -> bool {
        self.ctx.bound_wire_net(wire).is_none()
    }

    /// `bindPip`: `notifyPipChange` and `notifyWireChange`, then bind.
    pub fn bind_pip(&mut self, pip: PipId, net: NetIdx, strength: Strength) -> Result<()> {
        let wire = self.ctx.dev.pip(pip).dst;
        self.ua_notify_pip_change(pip, Some(net))?;
        self.ua_notify_wire_change(wire, Some(net))?;
        self.ctx.bind_pip(pip, net, strength);
        Ok(())
    }

    /// `unbindPip`.
    pub fn unbind_pip(&mut self, pip: PipId) -> Result<()> {
        let wire = self.ctx.dev.pip(pip).dst;
        self.ua_notify_pip_change(pip, None)?;
        self.ua_notify_wire_change(wire, None)?;
        self.ctx.unbind_pip(pip);
        Ok(())
    }

    /// Bind imported `ROUTING` through the hooks, as nextpnr's
    /// `attributesToArchInfo` does: `json::read_json` binds it on `Ctx`
    /// alone, so the uarch has not seen it yet. Call once, straight after
    /// the import.
    pub fn bind_imported_routing(&mut self) -> Result<()> {
        let mut plan = Vec::new();
        for n in self.ctx.net_list() {
            let Some(routing) = self.ctx.net(n).attrs.get(&ids::ROUTING) else {
                continue;
            };
            let strs: Vec<String> = routing.str.split(';').map(str::to_string).collect();
            let wires: Vec<WireId> = self.ctx.net(n).wires.keys().copied().collect();
            for w in wires {
                self.ctx.unbind_wire(w);
            }
            plan.push((n, strs));
        }
        for (n, strs) in plan {
            for e in strs.chunks_exact(3) {
                let strength = Strength::from_i64(
                    e[2].trim()
                        .parse()
                        .with_context(|| format!("bad routing strength '{}'", e[2]))?,
                );
                if e[1].is_empty() {
                    let w = self
                        .ctx
                        .ids
                        .lookup(&e[0])
                        .and_then(|id| self.ctx.dev.wire_by_name.get(&id).copied())
                        .with_context(|| format!("no wire named {}", e[0]))?;
                    self.bind_wire(w, n, strength)?;
                } else {
                    let p = self
                        .ctx
                        .ids
                        .lookup(&e[1])
                        .and_then(|id| self.ctx.dev.pip_by_name.get(&id).copied())
                        .with_context(|| format!("no pip named {}", e[1]))?;
                    self.bind_pip(p, n, strength)?;
                }
            }
        }
        Ok(())
    }

    /// `ripupNet`: unbind every wire of `net` through the hooks.
    pub fn ripup_net(&mut self, net: NetIdx) -> Result<()> {
        let wires: Vec<WireId> = self.ctx.net(net).wires.keys().copied().collect();
        for w in wires {
            self.unbind_wire(w)?;
        }
        Ok(())
    }

    /// `checkPipAvail`: the uarch gate and not bound.
    pub fn check_pip_avail(&self, pip: PipId) -> bool {
        self.ua_check_pip_avail(pip) && self.ctx.bound_pip_net(pip).is_none()
    }

    /// `checkPipAvailForNet`: the uarch gate, and free or already `net`'s.
    pub fn check_pip_avail_for_net(&self, pip: PipId, net: Option<NetIdx>) -> bool {
        if !self.ua_check_pip_avail_for_net(pip, net) {
            return false;
        }
        let bound = self.ctx.bound_pip_net(pip);
        bound.is_none() || bound == net
    }

    /// `getPipDelay`.
    pub fn get_pip_delay(&self, pip: PipId) -> DelayPair {
        self.ua_get_pip_delay(pip)
            .unwrap_or_else(|| DelayPair::new(self.ctx.dev.pip(pip).delay))
    }

    /// `getWireDelay`.
    pub fn get_wire_delay(&self, wire: WireId) -> DelayPair {
        self.ua_get_wire_delay(wire).unwrap_or_default()
    }

    /// `estimateDelay`.
    pub fn estimate_delay(&self, src: WireId, dst: WireId) -> crate::device::Delay {
        self.ua_estimate_delay(src, dst)
    }

    /// `predictDelay`.
    pub fn predict_delay(
        &self,
        src_bel: BelId,
        src_pin: crate::id::Id,
        dst_bel: BelId,
        dst_pin: crate::id::Id,
    ) -> crate::device::Delay {
        self.ua_predict_delay(src_bel, src_pin, dst_bel, dst_pin)
    }

    /// `getRouteBoundingBox`.
    pub fn get_route_bounding_box(&self, src: WireId, dst: WireId) -> crate::ctx::BoundingBox {
        self.ua_get_route_bounding_box(src, dst)
    }

    /// `isBelLocationValid`.
    pub fn is_bel_location_valid(&self, bel: BelId, explain_invalid: bool) -> bool {
        self.ua_is_bel_location_valid(bel, explain_invalid)
    }

    /// `getBelBucketForCellType`.
    pub fn get_bel_bucket_for_cell_type(&self, cell_type: crate::id::Id) -> crate::id::Id {
        self.ua_get_bel_bucket_for_cell_type(cell_type)
    }

    /// `isValidBelForCellType`.
    pub fn is_valid_bel_for_cell_type(&self, cell_type: crate::id::Id, bel: BelId) -> bool {
        self.ua_is_valid_bel_for_cell_type(cell_type, bel)
    }

    /// `getClusterPlacement`: the uarch's when it handles the cluster, else
    /// `BaseArch`'s relative placement. `None` is C++ `false`.
    pub fn get_cluster_placement(
        &self,
        cluster: ClusterId,
        root_bel: BelId,
    ) -> Option<ControlPlacement> {
        if self.ua_handles_cluster_placement(cluster) {
            return self.ua_get_cluster_placement(cluster, root_bel);
        }
        self.base_cluster_placement(cluster, root_bel)
    }

    /// `BaseArch::getClusterPlacement`.
    pub fn base_cluster_placement(
        &self,
        cluster: ClusterId,
        mut root_bel: BelId,
    ) -> Option<ControlPlacement> {
        let ctx = &self.ctx;
        let root = ctx.cluster_root_cell(cluster);
        assert!(root_bel.is_some());
        let mut root_loc = ctx.bel_location(root_bel);
        let rc = ctx.cell(root);
        if rc.constr_abs_z {
            // Coerce the root to its absolute z.
            root_loc.z = rc.constr_z;
            root_bel = ctx.dev.bel_by_location(root_loc);
            if root_bel.is_none() || !self.is_valid_bel_for_cell_type(rc.ty, root_bel) {
                return None;
            }
        }
        let mut placement = vec![(root, root_bel)];
        for &child in &rc.constr_children {
            let c = ctx.cell(child);
            let loc = crate::device::Loc::new(
                root_loc.x + c.constr_x,
                root_loc.y + c.constr_y,
                if c.constr_abs_z {
                    c.constr_z
                } else {
                    root_loc.z + c.constr_z
                },
            );
            let bel = ctx.dev.bel_by_location(loc);
            if bel.is_none() || !self.is_valid_bel_for_cell_type(c.ty, bel) {
                return None;
            }
            placement.push((child, bel));
        }
        Some(placement)
    }
}
