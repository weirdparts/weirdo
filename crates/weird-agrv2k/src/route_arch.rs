//! The architecture queries and hooks that timing analysis and routing need.
//!
//! Every method has nextpnr's generic-arch behaviour as its default, so
//! `impl RouteArch for Ctx {}` is a complete rule-free architecture. An
//! architecture overrides what its uarch overrides in nextpnr.

use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef, Strength};
use crate::delay::{BoundingBox, DelayQuad, TimingClockingInfo, TimingPortClass};
use crate::device::{BelId, Delay, PipId, WireId};
use crate::id::Id;
use anyhow::Result;

/// Architecture hooks for [`crate::timing`] and [`crate::route`].
///
/// Query methods take `&self` and may be called from several router threads
/// at once; binding methods take `&mut self` and are only called from one.
pub trait RouteArch: Sync {
    /// The design.
    fn ctx(&self) -> &Ctx;
    /// The design, mutably.
    fn ctx_mut(&mut self) -> &mut Ctx;

    /// `checkWireAvail`.
    fn check_wire_avail(&self, wire: WireId) -> bool {
        self.ctx().bound_wire_net(wire).is_none()
    }
    /// `checkPipAvail`.
    fn check_pip_avail(&self, pip: PipId) -> bool {
        self.ctx().bound_pip_net(pip).is_none()
    }
    /// Net- and binding-independent legality of a pip. The router evaluates
    /// this once per pip at setup and calls [`Self::check_pip_avail_for_net`]
    /// only for pips where it is true, so those checks can be left out there.
    fn pip_static_avail(&self, _pip: PipId) -> bool {
        true
    }
    /// `checkPipAvailForNet`.
    fn check_pip_avail_for_net(&self, pip: PipId, net: NetIdx) -> bool {
        self.ctx().bound_pip_net(pip).is_none_or(|n| n == net)
    }
    /// `bindWire`, notifying the architecture first. An error is a
    /// notification hook's `log_error`.
    fn bind_wire(&mut self, wire: WireId, net: NetIdx, strength: Strength) -> Result<()> {
        self.ctx_mut().bind_wire(wire, net, strength);
        Ok(())
    }
    /// `bindPip`, notifying the architecture first.
    fn bind_pip(&mut self, pip: PipId, net: NetIdx, strength: Strength) -> Result<()> {
        self.ctx_mut().bind_pip(pip, net, strength);
        Ok(())
    }
    /// `unbindWire` (and the pip driving it), notifying the architecture first.
    fn unbind_wire(&mut self, wire: WireId) -> Result<()> {
        self.ctx_mut().unbind_wire(wire);
        Ok(())
    }
    /// `getWireConstantValue`.
    fn wire_constant_value(&self, _wire: WireId) -> Id {
        Id::NONE
    }

    /// `getWireDelay`.
    fn wire_delay(&self, _wire: WireId) -> DelayQuad {
        DelayQuad::new(0.0)
    }
    /// `getPipDelay`.
    fn pip_delay(&self, pip: PipId) -> DelayQuad {
        DelayQuad::new(self.ctx().dev.pip(pip).delay)
    }
    /// `getDelayEpsilon`.
    fn delay_epsilon(&self) -> Delay {
        0.001
    }
    /// `getRipupDelayPenalty`.
    fn ripup_delay_penalty(&self) -> Delay {
        0.015
    }
    /// `estimateDelay`: generic arch, `0.1 ns` per tile of Manhattan distance.
    fn estimate_delay(&self, src: WireId, dst: WireId) -> Delay {
        let (s, d) = (self.ctx().dev.wire(src), self.ctx().dev.wire(dst));
        ((s.x - d.x).abs() + (s.y - d.y).abs()) as f32 * 0.1
    }
    /// `predictDelay`.
    fn predict_delay(&self, src_bel: BelId, _src_pin: Id, dst_bel: BelId, _dst_pin: Id) -> Delay {
        let (a, b) = (
            self.ctx().bel_location(src_bel),
            self.ctx().bel_location(dst_bel),
        );
        ((b.x - a.x).abs() + (b.y - a.y).abs()) as f32 * 0.1
    }
    /// `getRouteBoundingBox`.
    fn route_bounding_box(&self, src: WireId, dst: WireId) -> BoundingBox {
        let (s, d) = (self.ctx().dev.wire(src), self.ctx().dev.wire(dst));
        BoundingBox::new(s.x.min(d.x), s.y.min(d.y), s.x.max(d.x), s.y.max(d.y))
    }
    /// `expandBoundingBox`.
    fn expand_bounding_box(&self, bb: &mut BoundingBox) {
        let dev = &self.ctx().dev;
        bb.x0 = (bb.x0 - 1).max(0);
        bb.y0 = (bb.y0 - 1).max(0);
        bb.x1 = (bb.x1 + 1).min(dev.grid_x);
        bb.y1 = (bb.y1 + 1).min(dev.grid_y);
    }
    /// `getBelPinsForCellPin`.
    fn bel_pins_for_cell_pin(&self, _cell: CellIdx, pin: Id) -> Vec<Id> {
        vec![pin]
    }

    /// `getPortTimingClass`: the class and the number of clocking infos.
    fn port_timing_class(&self, cell: CellIdx, port: Id) -> (TimingPortClass, usize) {
        let ctx = self.ctx();
        let Some(t) = ctx.cell_timing.get(&ctx.cell(cell).name) else {
            return (TimingPortClass::Ignore, 0);
        };
        let count = t.clocking_info.get(&port).map_or(0, Vec::len);
        (
            t.port_classes.get(&port).copied().unwrap_or_default(),
            count,
        )
    }
    /// `getPortClockingInfo`.
    fn port_clocking_info(&self, cell: CellIdx, port: Id, index: usize) -> TimingClockingInfo {
        let ctx = self.ctx();
        ctx.cell_timing
            .get(&ctx.cell(cell).name)
            .expect("cell has no timing")
            .clocking_info
            .get(&port)
            .expect("port has no clocking info")[index]
    }
    /// `getCellDelay`.
    fn cell_delay(&self, cell: CellIdx, from: Id, to: Id) -> Option<DelayQuad> {
        let ctx = self.ctx();
        ctx.cell_timing
            .get(&ctx.cell(cell).name)?
            .comb_delays
            .get(&(from, to))
            .copied()
    }
    /// `getArcDelayOverride`.
    fn arc_delay_override(&self, _net: NetIdx, _user: PortRef) -> Option<DelayQuad> {
        None
    }

    /// Write log text as is (nextpnr `log`).
    fn log(&self, text: &str) {
        eprint!("{text}");
    }
    /// `log_info`; `msg` ends in a newline.
    fn log_info(&self, msg: &str) {
        self.log(&format!("Info: {msg}"));
    }
    /// `log_warning`; `msg` ends in a newline.
    fn log_warning(&self, msg: &str) {
        self.log(&format!("Warning: {msg}"));
    }

    /// `getNetinfoSourceWire`.
    fn net_source_wire(&self, net: NetIdx) -> WireId {
        let ctx = self.ctx();
        let Some(drv) = ctx.net(net).driver else {
            return WireId::NONE;
        };
        let bel = ctx.cell(drv.cell).bel;
        if bel.is_none() {
            return WireId::NONE;
        }
        let pins = self.bel_pins_for_cell_pin(drv.cell, drv.port);
        let Some(&first) = pins.first() else {
            return WireId::NONE;
        };
        let wire = ctx.dev.bel_pin_wire(bel, first);
        assert!(
            pins[1..]
                .iter()
                .all(|&p| ctx.dev.bel_pin_wire(bel, p) == wire),
            "driver port maps to several wires"
        );
        wire
    }
    /// `getNetinfoSinkWires`.
    fn net_sink_wires(&self, user: PortRef) -> Vec<WireId> {
        let ctx = self.ctx();
        let bel = ctx.cell(user.cell).bel;
        if bel.is_none() {
            return Vec::new();
        }
        self.bel_pins_for_cell_pin(user.cell, user.port)
            .into_iter()
            .map(|p| ctx.dev.bel_pin_wire(bel, p))
            .collect()
    }
    /// `predictArcDelay`.
    fn predict_arc_delay(&self, net: NetIdx, sink: PortRef) -> Delay {
        let ctx = self.ctx();
        let Some(drv) = ctx.net(net).driver else {
            return 0.0;
        };
        let (db, sb) = (ctx.cell(drv.cell).bel, ctx.cell(sink.cell).bel);
        if db.is_none() || sb.is_none() {
            return 0.0;
        }
        let dp = self
            .bel_pins_for_cell_pin(drv.cell, drv.port)
            .first()
            .copied()
            .unwrap_or(Id::NONE);
        let sp = self
            .bel_pins_for_cell_pin(sink.cell, sink.port)
            .first()
            .copied()
            .unwrap_or(Id::NONE);
        if dp.is_none() || sp.is_none() {
            return 0.0;
        }
        self.predict_delay(db, dp, sb, sp)
    }
    /// `getNetinfoRouteDelay`: the routed delay to `user`, or a prediction.
    fn net_route_delay(&self, net: NetIdx, user: PortRef) -> Delay {
        let ni = self.ctx().net(net);
        if ni.wires.is_empty() {
            return self.predict_arc_delay(net, user);
        }
        let src = self.net_source_wire(net);
        if src.is_none() {
            return 0.0;
        }
        if let Some(q) = self.arc_delay_override(net, user) {
            return q.max_delay();
        }
        let mut max_delay: Delay = 0.0;
        for dst in self.net_sink_wires(user) {
            let mut cursor = dst;
            let mut delay: Delay = 0.0;
            while cursor.is_some() && cursor != src {
                let Some(pm) = ni.wires.get(&cursor) else {
                    break;
                };
                if pm.pip.is_none() {
                    break;
                }
                delay += self.pip_delay(pm.pip).max_delay();
                delay += self.wire_delay(cursor).max_delay();
                cursor = self.ctx().dev.pip(pm.pip).src;
            }
            let d = if cursor == src {
                delay + self.wire_delay(src).max_delay()
            } else {
                self.predict_arc_delay(net, user)
            };
            max_delay = crate::delay::cmax(max_delay, d);
        }
        max_delay
    }
}

impl RouteArch for Ctx {
    fn ctx(&self) -> &Ctx {
        self
    }
    fn ctx_mut(&mut self) -> &mut Ctx {
        self
    }
}
