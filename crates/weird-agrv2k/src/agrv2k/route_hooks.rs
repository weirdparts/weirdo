//! Slice F3: `AgrvImpl` lines 18604-19432. `preRoute`, the pip and wire hooks,
//! OMUX presentation bridges, combinational bridge refusal, lane path checks,
//! `postRoute`, `isBelLocationValid`. (The arch factory, `AgrvArch::create`,
//! is `Arch::new` in `load.rs`.)

use super::*;
use crate::ctx::{CellIdx, NetIdx, PortRef};
use crate::delay::TimingPortClass;
use crate::device::{BelId, Delay, Loc, PipId, PortType, WireId};
use crate::generic_cells::int_or_default;
use crate::id::{Id, ids};
use crate::property::Property;
use crate::route_arch::RouteArch;
use anyhow::{Result, bail};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicI8, Ordering};

/// The lane-path arrival at a net: from a lane, and from a lane or
/// system-clock register, with where each came from.
#[derive(Clone, Debug)]
struct Arrival {
    lane: f64,
    any: f64,
    lane_from: String,
    any_from: String,
}

impl Default for Arrival {
    fn default() -> Self {
        Arrival {
            lane: f64::NEG_INFINITY,
            any: f64::NEG_INFINITY,
            lane_from: String::new(),
            any_from: String::new(),
        }
    }
}

/// `is_lane` of `check_lane_paths`: a processor bus lane cell type.
fn is_lane_type(ty: &str) -> bool {
    ty == "MCU_DIN"
        || ty == "MCU_DOUT"
        || ty.starts_with("MCU_AHB_")
        || ty.starts_with("MCU_SLAVE_AHB_")
}

/// `is_master_lane` of `check_lane_paths`.
fn is_master_lane_type(ty: &str) -> bool {
    ty.starts_with("MCU_SLAVE_AHB_")
}

/// Parse `AGRV2K_LANE_NS` (`IN=..,OUT=..,MASTER_IN=..,MASTER_OUT=..`).
fn parse_lane_ns(spec: &str) -> Option<[f64; 4]> {
    let mut s = Scan::new(spec);
    s.lit("IN=")?;
    let lane_in = s.float()?;
    s.lit(",OUT=")?;
    let lane_out = s.float()?;
    s.lit(",MASTER_IN=")?;
    let master_in = s.float()?;
    s.lit(",MASTER_OUT=")?;
    let master_out = s.float()?;
    Some([lane_in, lane_out, master_in, master_out])
}

/// `parse_omux_presentation_bridge` on wire names: the slice `z` when
/// `src -> dst` is the section-4c bridge `OMUX[3z+2] -> OMUX[3z+1]` of one
/// tile, else -1.
fn omux_bridge_slice(src: &str, dst: &str) -> i8 {
    let (Some((stile, sres, sidx)), Some((dtile, dres, didx))) = (parse_wire(src), parse_wire(dst))
    else {
        return -1;
    };
    if stile != dtile || sres != "OMUX" || dres != "OMUX" {
        return -1;
    }
    if sidx % 3 != 2 || didx != sidx - 1 {
        return -1;
    }
    (sidx / 3) as i8
}

/// The `AGRV2K_NO_FBBRIDGE` dead self-feedback bridge test of `checkPipAvail`.
fn is_dead_feedback_bridge(src: &str, dst: &str) -> bool {
    matches!(
        (parse_wire(src), parse_wire(dst)),
        (Some((st, sr, si)), Some((dt, dr, di)))
            if st == dt && sr == "OMUX" && dr == "OMUX" && si % 3 == 2 && di % 3 == 1 && si / 3 == di / 3
    )
}

/// `std::to_string(double)`: six decimals.
fn cpp_to_string(d: f64) -> String {
    format!("{d:.6}")
}

impl Arch {
    /// `preRoute()` hook (line 18604).
    pub fn ua_pre_route(&mut self) -> Result<()> {
        if let Some(extra) = self
            .ctx
            .env
            .get("AGRV2K_ROUTER2_SETTINGS")
            .map(str::to_string)
        {
            for item in getline_split(&extra, ',') {
                let Some(eq) = item.find('=') else {
                    bail!("agrv2k: bad AGRV2K_ROUTER2_SETTINGS item '{item}'");
                };
                let key = self.ctx.id(&item[..eq]);
                self.ctx
                    .settings
                    .insert(key, Property::string(&item[eq + 1..]));
                self.ctx.log.info(format!("agrv2k: setting {item}"));
            }
        }
        // Dense native-enable placements oscillate around a few dozen overused
        // wires at the default history weight; 2.0 converges (8-lane bus core).
        if !self.ctx.settings.contains_key(&ids::ROUTER2_HISTCONGWEIGHT) {
            self.ctx
                .settings
                .insert(ids::ROUTER2_HISTCONGWEIGHT, Property::string("2.0"));
        }
        self.ua.carry_d_default_high_wires.clear();
        for cell in self.ctx.cell_list() {
            let ci = self.ctx.cell(cell);
            let Some(attr) = ci.attrs.get(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH) else {
                continue;
            };
            if attr.as_string() != "IMUX_UNSELECTED_HIGH_V1"
                || !ci.ports.contains_key(&ids::CIN)
                || !ci.ports.contains_key(&ids::COUT)
                || int_or_default(&ci.params, ids::FF_USED, 0) != 1
                || !port_is_unconnected(&self.ctx, cell, "I[3]")
                || ci.bel.is_none()
            {
                bail!(
                    "agrv2k: malformed carry D default on {}",
                    self.ctx.cell_name(cell)
                );
            }
            let wire = self.ctx.bel_pin_wire_checked(ci.bel, ids::I3)?;
            if wire.is_none() || self.ctx.bound_wire_net(wire).is_some() {
                bail!("agrv2k: carry D selector is missing or already driven");
            }
            self.ua.carry_d_default_high_wires.insert(wire);
        }
        self.reserve_required_routes(true)?;
        self.audit_mcu_endpoint_routes("pre-route import", false)?;
        self.refresh_mcu_endpoint_owner("pre-route", true, true)?;
        self.refresh_global_clock_resources("pre-route", true)?;
        self.audit_global_clock_routes("pre-route import", false)?;
        self.lock_global_clock_tree("pre-route")?;
        self.audit_global_clock_routes("pre-route", true)?;
        // Repeat the aggregate import audit after placement, then freeze the
        // four O(1) owner identities used by router2's negotiation predicate.
        self.audit_carry_routes("pre-route", false)?;
        self.audit_special_routes("pre-route", false)?;
        self.refresh_special_route_owners(true)?;
        validate_native_direct_d_pool(&mut self.ctx, true)?;
        self.pre_route_drc()?;
        self.setup_lut_pin_swap()
    }

    /// The typed design-rule checks of `preRoute()` on the placed design.
    fn pre_route_drc(&self) -> Result<()> {
        let ctx = &self.ctx;
        let mut per_tile: BTreeMap<i32, SharedClockRequirement> = BTreeMap::new();
        let (mut active, mut register_inputs, mut native_endpoints, mut typed_mcu_endpoints) =
            (0, 0, 0, 0);
        for cell in ctx.cell_list() {
            let endpoint = native_endpoint_requirement(ctx, Some(cell));
            let mcu_endpoint = mcu_endpoint_requirement(ctx, Some(cell));
            if mcu_endpoint.malformed() {
                bail!(
                    "agrv2k: pre-route DRC rejects malformed typed MCU endpoint consumer '{}': {}",
                    ctx.cell_name(cell),
                    mcu_endpoint.error
                );
            }
            let bel = ctx.cell(cell).bel;
            if endpoint.malformed() {
                if bel.is_none() {
                    bail!(
                        "agrv2k: pre-route DRC rejects malformed native endpoint on unbound '{}': {}",
                        ctx.cell_name(cell),
                        endpoint.error
                    );
                }
                bail!(
                    "agrv2k: pre-route DRC rejects malformed native endpoint on '{}' at {}: {}",
                    ctx.cell_name(cell),
                    ctx.bel_name(bel),
                    endpoint.error
                );
            }
            // Typed endpoint intent is active hard legality: routing may begin
            // only after a BEL has been supplied.
            if bel.is_none() {
                if endpoint.active() {
                    bail!(
                        "agrv2k: pre-route DRC rejects active native endpoint on '{}': no BEL is bound before routing",
                        ctx.cell_name(cell)
                    );
                }
                if mcu_endpoint.active {
                    bail!(
                        "agrv2k: pre-route DRC rejects typed HWDATA25 consumer '{}': no BEL is bound before routing",
                        ctx.cell_name(cell)
                    );
                }
                continue;
            }
            if !native_endpoint_cell_admitted(ctx, cell, bel, true) {
                bail!(
                    "agrv2k: pre-route DRC rejects native endpoint on '{}' at {}: the bound BEL fails its typed physical admission",
                    ctx.cell_name(cell),
                    ctx.bel_name(bel)
                );
            }
            if !self.mcu_endpoint_cell_admitted(cell, bel, true) {
                bail!(
                    "agrv2k: pre-route DRC rejects typed HWDATA25 consumer '{}' at {}: the bound BEL/input fails exact first-hop reachability",
                    ctx.cell_name(cell),
                    ctx.bel_name(bel)
                );
            }
            let requirement = shared_clock_requirement(ctx, Some(cell));
            if requirement.malformed() {
                bail!(
                    "agrv2k: pre-route DRC rejects malformed active registered slice '{}' at {}: {}",
                    ctx.cell_name(cell),
                    ctx.bel_name(bel),
                    requirement.malformed_reason()
                );
            }
            if ctx.cell(cell).ty == ids::GENERIC_SLICE {
                let control = shared_control_requirement(ctx, Some(cell));
                if control.malformed() {
                    bail!(
                        "agrv2k: pre-route DRC rejects malformed shared control on '{}' at {}: {}",
                        ctx.cell_name(cell),
                        ctx.bel_name(bel),
                        control.error
                    );
                }
                if control.active() {
                    bail!(
                        "agrv2k: pre-route DRC rejects shared control on '{}' at {}: {}",
                        ctx.cell_name(cell),
                        ctx.bel_name(bel),
                        unsupported_shared_control_diagnostic()
                    );
                }
                let input = register_input_requirement(ctx, Some(cell));
                if input.malformed() {
                    bail!(
                        "agrv2k: pre-route DRC rejects malformed register input on '{}' at {}: {}",
                        ctx.cell_name(cell),
                        ctx.bel_name(bel),
                        input.error
                    );
                }
                if !register_input_bel_valid(ctx, cell, bel, true) {
                    bail!(
                        "agrv2k: pre-route DRC rejects {} register input on '{}' at {}: the bound BEL fails its physical resource/site admission",
                        register_input_mode_name(input.mode),
                        ctx.cell_name(cell),
                        ctx.bel_name(bel)
                    );
                }
                // A user-supplied fixed placement must not bypass the fixed
                // endpoint and carry-topology checks of placer admission.
                if !self.fixed_endpoint_pins_reachable(cell, bel, true) {
                    if endpoint.active() {
                        bail!(
                            "agrv2k: pre-route DRC rejects native endpoint on '{}' at {}: fixed endpoint pins are unreachable",
                            ctx.cell_name(cell),
                            ctx.bel_name(bel)
                        );
                    }
                    bail!(
                        "agrv2k: pre-route DRC rejects register input on '{}' at {}: fixed endpoint pins are unreachable",
                        ctx.cell_name(cell),
                        ctx.bel_name(bel)
                    );
                }
                if input.mode == RegisterInputMode::CarrySumToFf
                    && !self.dedicated_carry_pins_reachable(cell, bel, true)
                {
                    bail!(
                        "agrv2k: pre-route DRC rejects carry register input on '{}' at {}: dedicated carry pins are unreachable",
                        ctx.cell_name(cell),
                        ctx.bel_name(bel)
                    );
                }
                if input.mode != RegisterInputMode::None {
                    register_inputs += 1;
                }
                if endpoint.active() {
                    native_endpoints += 1;
                }
                if mcu_endpoint.active {
                    typed_mcu_endpoints += 1;
                }
            }
            if !requirement.active() {
                continue;
            }
            active += 1;
            let loc = ctx.bel_location(bel);
            let tile = tkey(loc.x, loc.y);
            let Some(prior) = per_tile.get(&tile) else {
                per_tile.insert(tile, requirement);
                continue;
            };
            if !shared_clock_requirements_compatible(prior, &requirement) {
                bail!(
                    "agrv2k: pre-route DRC rejects tile X{}Y{}: registered slice '{}' requires shared CLOCK net '{}', while '{}' requires net '{}'",
                    loc.x,
                    loc.y,
                    ctx.name_of_cell(prior.cell),
                    ctx.name_of_net(prior.clock),
                    ctx.name_of_cell(requirement.cell),
                    ctx.name_of_net(requirement.clock)
                );
            }
        }
        if active != 0 {
            ctx.log.info(format!(
                "agrv2k: pre-route DRC verified {active} active shared CLOCK requirement(s) across {} tile(s)",
                per_tile.len() as i32
            ));
        }
        if register_inputs != 0 {
            ctx.log.info(format!(
                "agrv2k: pre-route DRC verified {register_inputs} typed register-input requirement(s)"
            ));
        }
        if native_endpoints != 0 {
            ctx.log.info(format!(
                "agrv2k: pre-route DRC verified {native_endpoints} typed native endpoint(s)"
            ));
        }
        if typed_mcu_endpoints != 0 {
            ctx.log.info(format!(
                "agrv2k: pre-route DRC verified {typed_mcu_endpoints} typed HWDATA25 consumer(s)"
            ));
        }
        Ok(())
    }

    /// `checkPipAvail` hook (line 18784): LUT swap pseudo pips, carry D
    /// default-high wires, and (with `AGRV2K_NO_FBBRIDGE`) the dead OMUX
    /// self-feedback bridge `OMUX[3z+2] -> OMUX[3z+1]`, which forces a
    /// registered cell's own-Q feedback onto the conducting RMUX mesh.
    /// Called from router threads.
    pub fn ua_check_pip_avail(&self, pip: PipId) -> bool {
        if self.is_lut_swap_pip(pip) {
            return self.lut_swap_pip_ok(pip);
        }
        let p = self.ctx.dev.pip(pip);
        let carry_d = &self.ua.carry_d_default_high_wires;
        if !carry_d.is_empty() && (carry_d.contains(&p.src) || carry_d.contains(&p.dst)) {
            return false;
        }
        if !self.ua.hot.no_fbbridge {
            return true;
        }
        // dead self-feedback bridge -> force feedback via the mesh
        !is_dead_feedback_bridge(self.ctx.wire_name(p.src), self.ctx.wire_name(p.dst))
    }

    /// `checkPipAvailForNet` hook (line 18804): the static gate first (a typed
    /// owner never resurrects a pip the hard graph policy rejects), then the
    /// typed owners (local Qin, carry, GCLK0, MCU endpoint, combinational
    /// co-presentation, special routes). Called from router threads.
    pub fn ua_check_pip_avail_for_net(&self, pip: PipId, net: Option<NetIdx>) -> bool {
        if !self.ua_check_pip_avail(pip) {
            return false;
        }
        if self.is_lut_swap_pip(pip) {
            return true;
        }
        let ctx = &self.ctx;
        if ctx.dev.pip(pip).ty == ids::LOCAL_QIN {
            let Some(driver) = net.and_then(|n| ctx.net(n).driver) else {
                return false;
            };
            if driver.port != ids::Q {
                return false;
            }
            let owner = driver.cell;
            let requirement = register_input_requirement(ctx, Some(owner));
            let owner_bel = ctx.cell(owner).bel;
            if requirement.malformed()
                || requirement.mode != RegisterInputMode::LocalQinI2
                || owner_bel.is_none()
                || ctx.dev.bel_pin_wire(owner_bel, ids::Q) != ctx.dev.pip(pip).src
                || ctx.dev.bel_pin_wire(owner_bel, ids::I2) != ctx.dev.pip(pip).dst
            {
                return false;
            }
        }
        if !self.carry_pip_legal(pip, net) {
            return false;
        }
        if !self.pin_clock_entry_pip_legal(pip, net) {
            return false;
        }
        if !self.global_clock_pip_legal(pip, net) {
            return false;
        }
        if !self.mcu_endpoint_pip_legal(pip, net) {
            return false;
        }
        // af.exe never co-presents a combinational slice on two OMUX wires
        // (514/514 vendor co-presentations are registered).
        if !self.ua.hot.allow_comb_bridge && self.combinational_copresentation(pip, net) {
            return false;
        }
        self.special_route_pip_legal(pip, net)
    }

    /// `notifyPipChange` hook (line 18839): refuses a prospective binding
    /// `checkPipAvailForNet` rejects (the C++ `log_error`). Generic calls this
    /// before installing the binding, including JSON imports before pack().
    pub fn ua_notify_pip_change(&self, pip: PipId, net: Option<NetIdx>) -> Result<()> {
        if let Some(n) = net
            && !self.ua_check_pip_avail_for_net(pip, net)
        {
            bail!(
                "agrv2k: typed resource notification rejects PIP {} for net '{}'",
                self.ctx.pip_name(pip),
                self.ctx.net_name(n)
            );
        }
        Ok(())
    }

    /// `notifyWireChange` hook (line 18849): refuses rebinding a foreign-owned
    /// wire (which would silently corrupt the victim's wires map) and foreign
    /// use of typed HWDATA25, GCLK0 and special-lane wires.
    pub fn ua_notify_wire_change(&self, wire: WireId, net: Option<NetIdx>) -> Result<()> {
        let ctx = &self.ctx;
        let ua = &self.ua;
        if let Some(n) = net
            && let Some(prior) = ctx.bound_wire_net(wire)
            && prior != n
        {
            bail!(
                "agrv2k: net '{}' would rebind wire {} still owned by '{}' (silent wires-map corruption refused)",
                ctx.net_name(n),
                ctx.wire_name(wire),
                ctx.net_name(prior)
            );
        }
        let profile = &ua.mcu_endpoint_profile;
        if let Some(n) = net
            && profile.owner.is_some()
            && (wire == profile.root || wire == profile.after_first_hop)
            && net != profile.owner
        {
            bail!(
                "agrv2k: foreign net '{}' binds typed HWDATA25 protected wire {}",
                ctx.net_name(n),
                ctx.wire_name(wire)
            );
        }
        let wire_index = wire.0 as i32;
        if ua
            .pin_clock_entry
            .iter()
            .chain(ua.pin_enable_entry.iter())
            .any(|entry| {
                entry.prepared
                    && net.is_some()
                    && entry.wires.contains(&wire_index)
                    && net != entry.owner
            })
        {
            bail!(
                "agrv2k: foreign net binds reserved PIN21 clock-entry wire {}",
                ctx.wire_name(wire)
            );
        }

        if let Some(n) = net
            && ua.global_clock_resources_frozen
            && ua.global_clock_protected_wires.contains(&wire_index)
            && (net != ua.global_clock_owner
                || !ua.global_clock_expected_wires.contains(&wire_index))
        {
            bail!(
                "agrv2k: typed GCLK0 notification rejects wire {} for net '{}'",
                ctx.wire_name(wire),
                ctx.net_name(n)
            );
        }
        let Some(n) = net.filter(|_| ua.special_routes_enabled) else {
            return Ok(());
        };
        let Some(&wire_lane) = ua.special_route_wire_lane.get(&wire_index) else {
            return Ok(());
        };
        let lane = &ua.special_route_lanes[wire_lane as usize];
        if lane.owner.is_some_and(|o| o != n) {
            bail!(
                "agrv2k: foreign net '{}' binds active typed lane {wire_lane} wire {}",
                ctx.net_name(n),
                ctx.wire_name(wire)
            );
        }
        for owner_lane in &ua.special_route_lanes {
            if (owner_lane.owner == Some(n)
                || (owner_lane.owner.is_none()
                    && self.net_matches_special_lane(Some(n), owner_lane)))
                && owner_lane.index != wire_lane
            {
                bail!(
                    "agrv2k: typed lane {} owner enters lane {wire_lane} protected wire {}",
                    owner_lane.index,
                    ctx.wire_name(wire)
                );
            }
        }
        Ok(())
    }

    /// `is_omux_presentation_bridge` (line 18930): whether `pip` is routing.py
    /// section 4c's presentation bridge `OMUX[3z+2] -> OMUX[3z+1]`; `Some`
    /// gives its location with `z` the bridged slice (routing pip locations
    /// use z=0). Classified once per pip in a lock-free memo.
    pub fn is_omux_presentation_bridge(&self, pip: PipId) -> Option<Loc> {
        let memo_slots = self.ua.omux_bridge_memo.get_or_init(|| {
            (0..self.ctx.dev.pips.len())
                .map(|_| AtomicI8::new(-2))
                .collect::<Vec<_>>()
                .into_boxed_slice()
        });
        let slot = memo_slots.get(pip.index());
        let mut memo = slot.map_or(-2, |s| s.load(Ordering::Relaxed));
        if memo == -2 {
            memo = self.parse_omux_presentation_bridge(pip);
            if let Some(s) = slot {
                s.store(memo, Ordering::Relaxed);
            }
        }
        if memo < 0 {
            return None;
        }
        let mut loc = self.ctx.pip_location(pip);
        loc.z = i32::from(memo);
        Some(loc)
    }

    /// `parse_omux_presentation_bridge` (line 18957): the bridged slice, or -1.
    pub fn parse_omux_presentation_bridge(&self, pip: PipId) -> i8 {
        let p = self.ctx.dev.pip(pip);
        omux_bridge_slice(self.ctx.wire_name(p.src), self.ctx.wire_name(p.dst))
    }

    /// `combinational_copresentation` (line 19005): `net` from a
    /// combinational (`FF_USED=0`) slice would take the presentation bridge,
    /// co-presenting on two OMUX wires, which af.exe never emits and which
    /// reads stuck-low at 13 of 14 measured silicon sites. X14Y4 is the one
    /// measured conducting exception; the typed emitter's own source slice is
    /// exempt.
    pub fn combinational_copresentation(&self, pip: PipId, net: Option<NetIdx>) -> bool {
        let ctx = &self.ctx;
        let Some(driver) = net.and_then(|n| ctx.net(n).driver) else {
            return false;
        };
        let dc = ctx.cell(driver.cell);
        if dc.ty != ids::GENERIC_SLICE {
            return false;
        }
        if int_or_default(&dc.params, ids::FF_USED, 0) != 0 {
            return false; // registered: this is the vendor-attested case
        }
        let Some(loc) = self.is_omux_presentation_bridge(pip) else {
            return false;
        };
        // The typed emitter selects F with CFG_OMUX[z][1]=0 instead of
        // selecting an undriven Q. Limit this to the actual source cell.
        if self.ua.hot.source_typed_xbar
            && driver.port == ids::F
            && dc.bel.is_some()
            && dc.attrs.contains_key(&ids::AGRV2K_SOURCE_TYPED_XBAR)
        {
            let driver_loc = ctx.bel_location(dc.bel);
            if driver_loc.x == loc.x && driver_loc.y == loc.y && driver_loc.z == loc.z {
                return false;
            }
        }
        // X14Y4: measured CONDUCTING with a combinational source (two slices,
        // both 3/3) -- a measured exception, not a theory.
        if loc.x == 14 && loc.y == 4 {
            return false;
        }
        true
    }

    /// `refuse_combinational_bridge_routes` (line 19037): belt and braces;
    /// a surviving combinational bridge bypassed `checkPipAvailForNet`.
    pub fn refuse_combinational_bridge_routes(&self) -> Result<()> {
        if self.ctx.env.is_set("AGRV2K_ALLOW_COMB_BRIDGE") {
            return Ok(());
        }
        for net in self.ctx.net_list() {
            for (_, pm) in self.ctx.net(net).wires.iter() {
                let pip = pm.pip;
                if pip.is_none() || !self.combinational_copresentation(pip, Some(net)) {
                    continue;
                }
                bail!(
                    "agrv2k: net '{}' co-presents a COMBINATIONAL slice on two OMUX wires via {}. af.exe never emits that (514/514 vendor co-presentations are registered) and it reads stuck-low at 13 of 14 measured silicon sites. Set AGRV2K_ALLOW_COMB_BRIDGE=1 to reproduce the historical silent-wrong behaviour.",
                    self.ctx.net_name(net),
                    self.ctx.pip_name(pip)
                );
            }
        }
        Ok(())
    }

    /// The bel pins a cell port maps to (`getBelPinsForCellPin`).
    fn cell_bel_pins(&self, cell: CellIdx, port: Id) -> Vec<Id> {
        match self.ctx.cell(cell).bel_pins.get(&port) {
            Some(pins) => pins.clone(),
            None => vec![port],
        }
    }

    /// `Context::predictArcDelay`.
    fn predict_arc_delay(&self, net: NetIdx, sink: PortRef) -> Delay {
        let Some(driver) = self.ctx.net(net).driver else {
            return 0.0;
        };
        let (dbel, sbel) = (self.ctx.cell(driver.cell).bel, self.ctx.cell(sink.cell).bel);
        if dbel.is_none() || sbel.is_none() {
            return 0.0;
        }
        let (Some(&driver_pin), Some(&sink_pin)) = (
            self.cell_bel_pins(driver.cell, driver.port).first(),
            self.cell_bel_pins(sink.cell, sink.port).first(),
        ) else {
            return 0.0;
        };
        if driver_pin.is_none() || sink_pin.is_none() {
            return 0.0;
        }
        self.predict_delay(dbel, driver_pin, sbel, sink_pin)
    }

    /// `Context::getNetinfoRouteDelay`: the routed delay to `user`, or the
    /// predicted delay where unrouted.
    fn net_route_delay(&self, net: NetIdx, user: PortRef) -> Delay {
        let n = self.ctx.net(net);
        if n.wires.is_empty() {
            return self.predict_arc_delay(net, user);
        }
        let src_wire = self.ctx.net_source_wire(net);
        if src_wire.is_none() {
            return 0.0;
        }
        let ubel = self.ctx.cell(user.cell).bel;
        if ubel.is_none() {
            return 0.0;
        }
        let mut max_delay: Delay = 0.0;
        for pin in self.cell_bel_pins(user.cell, user.port) {
            let mut cursor = self.ctx.dev.bel_pin_wire(ubel, pin);
            let mut delay: Delay = 0.0;
            while cursor.is_some() && cursor != src_wire {
                let Some(pm) = n.wires.get(&cursor) else {
                    break;
                };
                if pm.pip.is_none() {
                    break;
                }
                delay += self.get_pip_delay(pm.pip).max_delay();
                delay += self.get_wire_delay(cursor).max_delay();
                cursor = self.ctx.dev.pip(pm.pip).src;
            }
            if cursor == src_wire {
                max_delay = max_delay.max(delay + self.get_wire_delay(src_wire).max_delay());
            } else {
                max_delay = max_delay.max(self.predict_arc_delay(net, user));
            }
        }
        max_delay
    }

    /// `route_ns` of `check_lane_paths`: the routed delay into `port`.
    fn lane_route_ns(&self, net: NetIdx, cell: CellIdx, port: Id) -> f64 {
        let pi = self.ctx.cell(cell).ports.get(&port).expect("port");
        let Some(user_idx) = pi.user_idx else {
            return 0.0;
        };
        let user = *self.ctx.net(net).users.get(user_idx).expect("user slot");
        f64::from(self.net_route_delay(net, user))
    }

    /// `arrival` of `check_lane_paths`, memoised by net name with a cycle guard.
    #[allow(clippy::too_many_arguments)]
    fn lane_arrival(
        &self,
        net: Option<NetIdx>,
        ns: &[f64; 4],
        memo: &mut HashMap<Id, Arrival>,
        visiting: &mut HashSet<Id>,
    ) -> Arrival {
        let ctx = &self.ctx;
        let Some(net) = net else {
            return Arrival::default();
        };
        let Some(driver) = ctx.net(net).driver else {
            return Arrival::default();
        };
        let name = ctx.net(net).name;
        if let Some(found) = memo.get(&name) {
            return found.clone();
        }
        if visiting.contains(&name) {
            return Arrival::default();
        }
        visiting.insert(name);
        let [lane_in, _, master_in, _] = *ns;
        let cell = driver.cell;
        let port = driver.port;
        let mut result = Arrival::default();
        let (cls, clocks) = ctx.port_timing_class(cell, port);
        let ty = ctx.s(ctx.cell(cell).ty);
        if is_lane_type(ty) {
            if !ctx.cell(cell).attrs.contains_key(&ids::AGRV2K_LANE_HELD) {
                let v = if is_master_lane_type(ty) {
                    master_in
                } else {
                    lane_in
                };
                result.lane = v;
                result.any = v;
                result.lane_from = ctx.cell_name(cell).to_string();
                result.any_from = result.lane_from.clone();
            }
        } else if cls == TimingPortClass::RegisterOutput && clocks > 0 {
            if !cell_on_core_clock(ctx, cell) {
                result.any =
                    f64::from(ctx.port_clocking_info(cell, port, 0).clock_to_q.max_delay());
                result.any_from = ctx.net_name(net).to_string();
            }
        } else if cls == TimingPortClass::CombOutput {
            let inputs: Vec<(Id, NetIdx)> = ctx
                .cell(cell)
                .ports
                .iter()
                .filter_map(|(&p, pi)| match (pi.dir, pi.net) {
                    (PortType::In, Some(n)) => Some((p, n)),
                    _ => None,
                })
                .collect();
            for (input, input_net) in inputs {
                let Some(delay) = ctx.cell_delay(cell, input, port) else {
                    continue;
                };
                let inp = self.lane_arrival(Some(input_net), ns, memo, visiting);
                let add = self.lane_route_ns(input_net, cell, input) + f64::from(delay.max_delay());
                if inp.lane != f64::NEG_INFINITY && inp.lane + add > result.lane {
                    result.lane = inp.lane + add;
                    result.lane_from = inp.lane_from.clone();
                }
                if inp.any != f64::NEG_INFINITY && inp.any + add > result.any {
                    result.any = inp.any + add;
                    result.any_from = inp.any_from;
                }
            }
        }
        visiting.remove(&name);
        memo.insert(name, result.clone());
        result
    }

    /// `check_lane_paths` (line 19072): with `AGRV2K_LANE_NS`, every path
    /// from a processor bus lane into a system-clock register, and from a
    /// system-clock register or lane into a lane, must fit the system clock.
    /// `AGRV2K_LANE_CHECK=report` reports without failing.
    pub fn check_lane_paths(&self) -> Result<()> {
        let ctx = &self.ctx;
        let Some(spec) = ctx.env.get("AGRV2K_LANE_NS").filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let Some(ns) = parse_lane_ns(spec) else {
            bail!("AGRV2K_LANE_NS must be IN=<ns>,OUT=<ns>,MASTER_IN=<ns>,MASTER_OUT=<ns>");
        };
        let [_, lane_out, _, master_out] = ns;
        let mut mhz = 0.0;
        if let Some(fast) = ctx.env.get("AGRV2K_FAST_MHZ") {
            mhz = atof(fast);
        }
        if mhz <= 0.0 {
            mhz = f64::from(ctx.setting_f64("target_freq")? as f32) / 1e6;
        }
        if mhz <= 0.0 {
            return Ok(());
        }
        let period = 1000.0 / mhz;
        let report_only = ctx.env.get("AGRV2K_LANE_CHECK") == Some("report")
            || ctx.env.get("AGRV2K_TIMING_ALLOW_FAIL") == Some("1");
        let none = f64::NEG_INFINITY;
        let mut memo: HashMap<Id, Arrival> = HashMap::new();
        let mut visiting: HashSet<Id> = HashSet::new();
        let mut worst_in = f64::INFINITY;
        let mut worst_out = worst_in;
        let (mut in_path, mut out_path) = (String::new(), String::new());
        let mut checked: i64 = 0;
        for ci in ctx.cell_list() {
            let ty = ctx.s(ctx.cell(ci).ty);
            let lane = is_lane_type(ty);
            if !lane && cell_on_core_clock(ctx, ci) {
                continue;
            }
            let inputs: Vec<(Id, NetIdx)> = ctx
                .cell(ci)
                .ports
                .iter()
                .filter_map(|(&p, pi)| match (pi.dir, pi.net) {
                    (PortType::In, Some(n)) => Some((p, n)),
                    _ => None,
                })
                .collect();
            for (port, net) in inputs {
                let inp = self.lane_arrival(Some(net), &ns, &mut memo, &mut visiting);
                let route = self.lane_route_ns(net, ci, port);
                if lane {
                    if inp.any == none {
                        continue;
                    }
                    checked += 1;
                    let slack = period
                        - (if is_master_lane_type(ty) {
                            master_out
                        } else {
                            lane_out
                        })
                        - (inp.any + route);
                    if slack < worst_out {
                        worst_out = slack;
                        out_path = format!("{} -> {}", inp.any_from, ctx.cell_name(ci));
                    }
                    continue;
                }
                let (cls, clocks) = ctx.port_timing_class(ci, port);
                if cls != TimingPortClass::RegisterInput || clocks == 0 || inp.lane == none {
                    continue;
                }
                checked += 1;
                // Leave out the extra setup system-clock registers carry when
                // the design is timed at the cores' rate.
                let setup = f64::from(ctx.port_clocking_info(ci, port, 0).setup.max_delay())
                    - ctx.system_clock_setup_ns();
                let slack = period - (inp.lane + route + setup);
                if slack < worst_in {
                    worst_in = slack;
                    in_path = format!("{} -> {}.{}", inp.lane_from, ctx.cell_name(ci), ctx.s(port));
                }
            }
        }
        if checked == 0 {
            return Ok(());
        }
        // Show the routed hops of every lane net's slowest arc when asked.
        if let Some(hops_env) = ctx.env.get("AGRV2K_LANE_HOPS") {
            // AGRV2K_LANE_HOPS=1, or a comma-separated list of further nets.
            let extra_nets = format!(",{hops_env},");
            for net in ctx.net_list() {
                let n = ctx.net(net);
                let Some(driver) = n.driver else { continue };
                if !is_lane_type(ctx.s(ctx.cell(driver.cell).ty))
                    && !extra_nets.contains(&format!(",{},", ctx.net_name(net)))
                {
                    continue;
                }
                for (_, user) in n.users.iter() {
                    let mut wire = ctx.net_sink_wire(*user);
                    let mut hops = String::new();
                    let mut total = 0.0f64;
                    while wire.is_some() && n.wires.get(&wire).is_some_and(|pm| pm.pip.is_some()) {
                        let pip = n.wires.get(&wire).unwrap().pip;
                        let d = f64::from(self.get_pip_delay(pip).max_delay());
                        total += d;
                        let ds = cpp_to_string(d);
                        hops = format!(
                            "{}({}) {}",
                            ctx.wire_name(wire),
                            &ds[..ds.len().min(5)],
                            hops
                        );
                        wire = ctx.dev.pip(pip).src;
                    }
                    ctx.log.info(format!(
                        "agrv2k lane hops {} -> {}.{} {total:.3} ns: {hops}",
                        ctx.net_name(net),
                        ctx.cell_name(user.cell),
                        ctx.s(user.port)
                    ));
                }
            }
        }
        let worst = worst_in.min(worst_out);
        ctx.log.info(format!(
            "agrv2k: processor lanes at {mhz:.2} MHz: into the fabric slack {worst_in:.3} ns ({in_path}), out of it {worst_out:.3} ns ({out_path})"
        ));
        ctx.log.info(format!(
            "Max frequency for clock 'clk (processor lanes)': {:.2} MHz ({} at {mhz:.2} MHz); in {worst_in:.3} ns {in_path}; out {worst_out:.3} ns {out_path}",
            1000.0 / (period - worst),
            if worst >= 0.0 { "PASS" } else { "FAIL" }
        ));
        if worst < 0.0 && !report_only {
            bail!(
                "paths to and from the processor's bus lanes reach {:.2} MHz, short of {mhz:.2} MHz",
                1000.0 / (period - worst)
            );
        }
        Ok(())
    }

    /// `postRoute()` hook (line 19235).
    pub fn ua_post_route(&mut self) -> Result<()> {
        remove_lane_timing_ports(&mut self.ctx);
        self.finish_lut_pin_swap()?;
        self.audit_carry_routes("post-route", true)?;
        self.audit_special_routes("post-route", true)?;
        self.audit_global_clock_routes("post-route", true)?;
        self.audit_mcu_endpoint_routes("post-route", true)?;
        self.refuse_combinational_bridge_routes()?;
        self.check_lane_paths()
    }

    /// `isBelLocationValid` hook (line 19251). Called from placer threads.
    pub fn ua_is_bel_location_valid(&self, bel: BelId, mut explain_invalid: bool) -> bool {
        let ctx = &self.ctx;
        let Some(ci) = ctx.bound_bel_cell(bel) else {
            return true;
        };
        if let Some(trace) = &self.ua.hot.place_trace_cell
            && ctx.cell_name(ci).contains(trace.as_str())
        {
            explain_invalid = true;
        }
        let cell = ctx.cell(ci);
        if cell.ty == ids::AGRV2K_TILE_CONTROL {
            return native_clock_enable_tile_compatible(ctx, ci, bel, explain_invalid);
        }
        if cell.ty == ids::ALTA_BRAM9K {
            let clocks: Vec<NetIdx> = [ids::CLK0, ids::CLK1]
                .into_iter()
                .filter_map(|p| ctx.get_port(ci, p))
                .collect();
            if clocks.is_empty() {
                return true;
            }
            if crate::validate::clock_resources::bram_site(
                ctx.bel_name(bel),
                crate::validate::clock_resources::BramSites::env(&ctx.env),
            )
            .is_none()
            {
                if explain_invalid {
                    ctx.log
                        .info("agrv2k validity: BRAM site is outside the selected clock topology");
                }
                return false;
            }
            for clock in clocks {
                if self.ua.global_clock_owner_prepared && Some(clock) != self.ua.global_clock_owner
                {
                    if explain_invalid {
                        ctx.log.info(format!(
                            "agrv2k validity: BRAM '{}' has a port which does not use the one GCLK0 owner",
                            ctx.cell_name(ci)
                        ));
                    }
                    return false;
                }
            }
            return true;
        }
        if cell.ty != ids::GENERIC_SLICE {
            return true; // ordinary IO/MCU hard BELs are not conduction-constrained
        }

        let loc = ctx.bel_location(bel);
        if !slice_data_inputs_have_ingress(self, ci, bel, explain_invalid) {
            return false;
        }
        if !self.shared_clock_tile_compatible(ci, bel, explain_invalid) {
            return false;
        }
        if !self.global_clock_cell_compatible(ci, explain_invalid) {
            return false;
        }
        if !shared_control_cell_admitted(ctx, ci, bel, explain_invalid) {
            return false;
        }
        if !native_clock_enable_tile_compatible(ctx, ci, bel, explain_invalid) {
            return false;
        }
        if !register_input_bel_valid(ctx, ci, bel, explain_invalid) {
            return false;
        }
        let endpoint = native_endpoint_requirement(ctx, Some(ci));
        if !native_endpoint_cell_admitted(ctx, ci, bel, explain_invalid) {
            return false;
        }
        if !self.mcu_endpoint_cell_admitted(ci, bel, explain_invalid) {
            return false;
        }
        // CARRY-CHAIN EXEMPTION: a dedicated hardware-carry slice chains to
        // its neighbour over the internal COUT<z>->CIN<z+1> pip, not the
        // crossbar, so carry slices are exempt from the even-slot rule below.
        let is_carry = cell.ports.contains_key(&ids::CIN) || cell.ports.contains_key(&ids::COUT);
        if is_carry && !self.dedicated_carry_pins_reachable(ci, bel, explain_invalid) {
            return false;
        }
        let carry_segments = self.ua.hot.carry_segments;
        if carry_segments
            && cell.cluster.is_some()
            && cell.region.is_none()
            && self.in_constrained_region(bel)
        {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: cluster cell '{}' at {} would take a Region's slice",
                    ctx.cell_name(ci),
                    ctx.bel_name(bel)
                ));
            }
            return false;
        }
        if is_carry && carry_segments && self.carry_site_reserved(bel) {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: carry segment cell '{}' at {} would take a fixed-input user's site",
                    ctx.cell_name(ci),
                    ctx.bel_name(bel)
                ));
            }
            return false;
        }
        let is_pinpacked = cell.attrs.contains_key(&ids::AGRV2K_BRAM_PINPACKED)
            || cell.attrs.contains_key(&ids::AGRV2K_IO_PINPACKED)
            || cell.attrs.contains_key(&ids::AGRV2K_MCU_PINPACKED)
            || endpoint.allows_odd_slice();
        let direct_d_site = qualified_direct_d_site(ctx, bel);
        if !self.fixed_endpoint_pins_reachable(ci, bel, explain_invalid) {
            return false;
        }
        if !self.shared_ingress_valid(ci, bel, explain_invalid) {
            return false;
        }
        if !self.local_slice_output_pairs_valid(ci, bel, explain_invalid) {
            return false;
        }
        let route_through_cell = cell.attrs.contains_key(&ids::AGRV2K_ROUTE_THROUGH);
        let mut route_through_site = (loc.x == 14 && loc.y == 4 && (loc.z == 0 || loc.z == 5))
            || (loc.x == 14 && loc.y == 8 && loc.z == 8)
            || (loc.x == 14 && loc.y == 7 && loc.z == 3);
        if self.ua.hot.bram_site_read_paths {
            route_through_site = route_through_site
                || (loc.x == 14 && loc.y == 9 && loc.z == 9)
                || (loc.x == 14 && loc.y == 8 && loc.z == 14)
                || (loc.x == 14 && loc.y == 5 && (loc.z == 4 || loc.z == 7))
                || (loc.x == 14 && loc.y == 4 && loc.z == 3);
        }
        if route_through_cell && !route_through_site {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: route-through cell '{}' at {} is outside the characterized site pool",
                    ctx.cell_name(ci),
                    ctx.bel_name(bel)
                ));
            }
            return false;
        }
        // Retained EVEN-SLOT policy; NOT a proven conduction invariant (see
        // docs/XBAR_PAIR_EVIDENCE.md). No measured negative is withdrawn.
        let strict_allows_odd = self.ua.hot.strict_allow_odd
            || self.ua.hot.source_typed_xbar
            || cell.attrs.contains_key(&ids::AGRV2K_DENSE_MCU_ODD_OK)
            || is_exact_fabric_ahb_independent_source_at(ctx, ci, bel)
            || is_exact_fabric_ahb_haddr2_source_at(ctx, ci, bel);
        if !is_carry
            && !is_pinpacked
            && !direct_d_site
            && !(route_through_cell && route_through_site)
            && !strict_allows_odd
            && (loc.z & 1) != 0
        {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: ordinary cell '{}' at {} uses an unqualified odd slice",
                    ctx.cell_name(ci),
                    ctx.bel_name(bel)
                ));
            }
            return false;
        }

        // CONDUCTING-PAIR (AGRV2K_CONDPAIR): every placed data neighbour must
        // sit on a tile that conducts in the net's driver->user direction.
        // Skip the clock, constants and high-fanout nets.
        if self.ua.tile_adj.is_empty() || !self.ua.hot.condpair {
            return true;
        }
        let conducts_from = |driver: Option<CellIdx>| -> bool {
            let Some(d) = driver else { return true };
            let dc = ctx.cell(d);
            if d == ci || dc.ty != ids::GENERIC_SLICE {
                return true;
            }
            if dc.bel.is_none() {
                return true; // neighbour not placed yet
            }
            let driver_loc = ctx.bel_location(dc.bel);
            self.tiles_conduct(driver_loc.x, driver_loc.y, loc.x, loc.y)
        };
        let conducts_to = |user: CellIdx| -> bool {
            let uc = ctx.cell(user);
            if user == ci || uc.ty != ids::GENERIC_SLICE {
                return true;
            }
            if uc.bel.is_none() {
                return true; // neighbour not placed yet
            }
            let user_loc = ctx.bel_location(uc.bel);
            self.tiles_conduct(loc.x, loc.y, user_loc.x, user_loc.y)
        };
        for (&port, pi) in cell.ports.iter() {
            if port == ids::CLK {
                continue; // clock rides the global tree, not the RMUX mesh
            }
            let Some(net) = pi.net else { continue };
            let n = ctx.net(net);
            if n.users.len() > 24 {
                continue; // global/high-fanout: not a point-to-point data hop
            }
            let driver = n.driver.map(|d| d.cell);
            if !conducts_from(driver) {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: cell '{}' at {} cannot conduct net '{}' from placed driver '{}'",
                        ctx.cell_name(ci),
                        ctx.bel_name(bel),
                        ctx.net_name(net),
                        ctx.name_of_cell(driver)
                    ));
                }
                return false;
            }
            for (_, u) in n.users.iter() {
                if !conducts_to(u.cell) {
                    if explain_invalid {
                        ctx.log.info(format!(
                            "agrv2k validity: cell '{}' at {} cannot conduct net '{}' to placed user '{}'",
                            ctx.cell_name(ci),
                            ctx.bel_name(bel),
                            ctx.net_name(net),
                            ctx.cell_name(u.cell)
                        ));
                    }
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omux_presentation_bridge_is_3z2_to_3z1_in_one_tile() {
        assert_eq!(omux_bridge_slice("X14Y6_OMUX05", "X14Y6_OMUX04"), 1);
        assert_eq!(omux_bridge_slice("X14Y6_OMUX02", "X14Y6_OMUX01"), 0);
        assert_eq!(omux_bridge_slice("X14Y6_OMUX05", "X14Y7_OMUX04"), -1);
        assert_eq!(omux_bridge_slice("X14Y6_OMUX04", "X14Y6_OMUX03"), -1);
        assert_eq!(omux_bridge_slice("X14Y6_OMUX05", "X14Y6_IMUX04"), -1);
        assert_eq!(omux_bridge_slice("X14Y6_OMUX05", "X14Y6_OMUX01"), -1);
    }

    #[test]
    fn dead_feedback_bridge_matches_same_slice_only() {
        assert!(is_dead_feedback_bridge("X3Y4_OMUX08", "X3Y4_OMUX07"));
        assert!(!is_dead_feedback_bridge("X3Y4_OMUX08", "X3Y4_OMUX04"));
        assert!(!is_dead_feedback_bridge("X3Y4_OMUX08", "X3Y5_OMUX07"));
        assert!(!is_dead_feedback_bridge("X3Y4_RMUX08", "X3Y4_OMUX07"));
    }

    #[test]
    fn lane_ns_parse() {
        assert_eq!(
            parse_lane_ns("IN=1.5,OUT=2,MASTER_IN=0.5,MASTER_OUT=1e0"),
            Some([1.5, 2.0, 0.5, 1.0])
        );
        assert_eq!(parse_lane_ns("IN=1.5,OUT=2"), None);
        assert!(is_lane_type("MCU_SLAVE_AHB_HSEL") && is_master_lane_type("MCU_SLAVE_AHB_HSEL"));
        assert!(is_lane_type("MCU_DIN") && !is_master_lane_type("MCU_DIN"));
        assert!(!is_lane_type("MCU_DINX"));
    }

    #[test]
    fn hops_delay_text_is_cpp_to_string_prefix() {
        let s = cpp_to_string(0.25);
        assert_eq!(&s[..5], "0.250");
    }
}
