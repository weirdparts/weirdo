//! The placer and router interfaces of [`Arch`]: every hook routed to the
//! uarch exactly where nextpnr's generic `Arch` (`generic/arch.cc`, `arch.h`
//! with its AGRV2K patches) calls `uarch->...`, the generic behaviour
//! everywhere else.

use super::Arch;
use crate::ctx::{CellIdx, Ctx, NetIdx, Strength};
use crate::delay::{BoundingBox, DelayQuad};
use crate::device::{BelId, Delay, PipId, WireId};
use crate::id::Id;
use crate::place::{PlaceArch, PlacementTimingCost, RefreshPlacementTiming};
use crate::route_arch::RouteArch;
use anyhow::Result;

impl RouteArch for Arch {
    fn ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn ctx_mut(&mut self) -> &mut Ctx {
        &mut self.ctx
    }

    /// `checkWireAvail`: the uarch keeps `ViaductAPI`'s `true`.
    fn check_wire_avail(&self, wire: WireId) -> bool {
        Arch::check_wire_avail(self, wire)
    }
    fn check_pip_avail(&self, pip: PipId) -> bool {
        Arch::check_pip_avail(self, pip)
    }
    /// `checkPipAvail` hook's answer is fixed once `preRoute` has set up the
    /// LUT swap pips and the carry D wires.
    fn pip_static_avail(&self, pip: PipId) -> bool {
        self.ua_check_pip_avail(pip)
    }
    fn check_pip_avail_for_net(&self, pip: PipId, net: NetIdx) -> bool {
        Arch::check_pip_avail_for_net(self, pip, Some(net))
    }
    fn bind_wire(&mut self, wire: WireId, net: NetIdx, strength: Strength) -> Result<()> {
        Arch::bind_wire(self, wire, net, strength)
    }
    fn bind_pip(&mut self, pip: PipId, net: NetIdx, strength: Strength) -> Result<()> {
        Arch::bind_pip(self, pip, net, strength)
    }
    fn unbind_wire(&mut self, wire: WireId) -> Result<()> {
        Arch::unbind_wire(self, wire)
    }
    /// `getWireConstantValue`: the uarch keeps `ViaductAPI`'s none.
    fn wire_constant_value(&self, _wire: WireId) -> Id {
        Id::NONE
    }

    fn wire_delay(&self, wire: WireId) -> DelayQuad {
        let d = self.get_wire_delay(wire);
        DelayQuad::min_max(d.min_delay, d.max_delay)
    }
    fn pip_delay(&self, pip: PipId) -> DelayQuad {
        let d = self.get_pip_delay(pip);
        DelayQuad::min_max(d.min_delay, d.max_delay)
    }
    fn estimate_delay(&self, src: WireId, dst: WireId) -> Delay {
        Arch::estimate_delay(self, src, dst)
    }
    fn predict_delay(&self, src_bel: BelId, src_pin: Id, dst_bel: BelId, dst_pin: Id) -> Delay {
        Arch::predict_delay(self, src_bel, src_pin, dst_bel, dst_pin)
    }
    fn route_bounding_box(&self, src: WireId, dst: WireId) -> BoundingBox {
        let b = self.get_route_bounding_box(src, dst);
        BoundingBox::new(b.x0, b.y0, b.x1, b.y1)
    }
    /// Generic `getBelPinsForCellPin`: `cell->bel_pins`, which
    /// `assignArchInfo` defaults to the port's own name.
    fn bel_pins_for_cell_pin(&self, cell: CellIdx, pin: Id) -> Vec<Id> {
        match self.ctx.cell(cell).bel_pins.get(&pin) {
            Some(pins) => pins.clone(),
            None => vec![pin],
        }
    }

    fn log(&self, text: &str) {
        self.ctx.log.raw(text);
    }
}

impl PlaceArch for Arch {
    fn bel_bucket_for_cell_type(&self, cell_type: Id) -> Id {
        self.get_bel_bucket_for_cell_type(cell_type)
    }
    /// `getBelBucketForBel`: the uarch keeps `ViaductAPI`'s bel type.
    fn bel_bucket_for_bel(&self, bel: BelId) -> Id {
        self.ctx.dev.bel(bel).ty
    }
    fn is_valid_bel_for_cell_type(&self, cell_type: Id, bel: BelId) -> bool {
        Arch::is_valid_bel_for_cell_type(self, cell_type, bel)
    }
    fn check_bel_avail(&self, bel: BelId) -> bool {
        Arch::check_bel_avail(self, bel)
    }
    fn is_bel_location_valid(&self, bel: BelId, explain: bool) -> bool {
        Arch::is_bel_location_valid(self, bel, explain)
    }
    fn bind_bel(&mut self, bel: BelId, cell: CellIdx, strength: Strength) {
        Arch::bind_bel(self, bel, cell, strength);
    }
    fn unbind_bel(&mut self, bel: BelId) {
        Arch::unbind_bel(self, bel);
    }
    fn cluster_placement(
        &self,
        root: CellIdx,
        root_bel: BelId,
        out: &mut Vec<(CellIdx, BelId)>,
    ) -> bool {
        out.clear();
        match self.get_cluster_placement(root, root_bel) {
            Some(p) => {
                out.extend(p);
                true
            }
            None => false,
        }
    }
    /// The generic arch with a uarch never falls back to SA for want of anchors.
    fn heap_needs_anchor(&self) -> bool {
        false
    }
    fn pre_place(&mut self) -> Result<()> {
        self.ua_pre_place()
    }
    fn post_place(&mut self) -> Result<()> {
        self.ua_post_place()
    }
    fn post_place_needs_timing(&self) -> bool {
        self.ctx.env.get("AGRV2K_TILE_COMPACT_TIMING") == Some("1")
            && self.ctx.env.get("AGRV2K_TILE_COMPACT") == Some("1")
    }
    fn post_place_with_timing(&mut self, timing: &PlacementTimingCost) -> Result<()> {
        self.ua_post_place_with_timing(Some(timing), None)
    }
    fn post_place_with_refresh(
        &mut self,
        initial: &PlacementTimingCost,
        refresh: &mut RefreshPlacementTiming<'_>,
    ) -> Result<()> {
        self.ua_post_place_with_timing(Some(initial), Some(refresh))
    }
}
