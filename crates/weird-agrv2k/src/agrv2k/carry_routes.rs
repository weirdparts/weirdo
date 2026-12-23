//! Slice F2: `AgrvImpl` lines 14729-15028 and 15335-16016. Global clock owner,
//! resources, audit and lock; special-route lane ownership and legality; carry
//! identity, carry link legality and the carry and special route audits.
//!
//! `global_clock_pip_legal`, `special_route_pip_legal` and `carry_pip_legal`
//! (and what they call) run per pip on router threads: `&self`, no locks.

use super::state::{CarryIdentity, SpecialRouteLane};
use super::{
    Arch, left_output_source_port_valid, port_is_unconnected, register_input_requirement,
    shared_clock_requirement,
};
use crate::ctx::{CellIdx, NetIdx, Strength};
use crate::device::{PipId, WireId};
use crate::generic_cells::int_or_default;
use crate::id::ids;
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::{BTreeMap, BTreeSet};

impl Arch {
    // ---- typed GCLK0 authority ----

    /// `add_global_clock_net`: one whole-device clock owner.
    pub fn add_global_clock_net(
        &mut self,
        net: Option<NetIdx>,
        phase: &str,
        consumer: &str,
    ) -> Result<()> {
        let Some(net) = net else {
            bail!(
                "agrv2k: {} clock closure rejects unbound {} clock",
                phase,
                consumer
            );
        };
        if let Some(owner) = self.ua.global_clock_owner
            && owner != net
        {
            bail!(
                "agrv2k: {} clock closure rejects multiple whole-device clocks ('{}' and '{}')",
                phase,
                self.ctx.net_name(owner),
                self.ctx.net_name(net)
            );
        }
        self.ua.global_clock_owner = Some(net);
        Ok(())
    }

    /// `refresh_global_clock_owner`: derive the owner from every active slice
    /// and clocked BRAM, classify its source, and (before placement) lock the
    /// source on its catalog BEL.
    pub fn refresh_global_clock_owner(
        &mut self,
        phase: &str,
        require_placement: bool,
    ) -> Result<()> {
        let old_owner = if self.ua.global_clock_owner_prepared {
            self.ua.global_clock_owner
        } else {
            None
        };
        self.ua.global_clock_owner = None;
        self.ua.global_clock_source = None;
        let mut registers = 0;
        let mut constrained = false;
        for cell in self.ctx.cell_list() {
            let requirement = shared_clock_requirement(&self.ctx, Some(cell));
            if requirement.malformed() {
                bail!(
                    "agrv2k: {} clock closure rejects active slice '{}': {}",
                    phase,
                    self.ctx.cell_name(cell),
                    requirement.malformed_reason()
                );
            }
            if requirement.active() {
                registers += 1;
                let ff = self.ctx.cell(cell);
                constrained |= ff.bel.is_some()
                    || ff.attrs.contains_key(&ids::BEL)
                    || ff.attrs.contains_key(&ids::NEXTPNR_BEL);
                if require_placement && self.ctx.cell(cell).bel.is_none() {
                    bail!(
                        "agrv2k: {} clock closure rejects unplaced active slice '{}'",
                        phase,
                        self.ctx.cell_name(cell)
                    );
                }
                self.add_global_clock_net(requirement.clock, phase, "slice")?;
            }
            if self.ctx.cell(cell).ty != ids::ALTA_BRAM9K {
                continue;
            }
            let (mut declared, mut connected, mut unbound) = (0, 0, 0);
            for (port, port_name) in [(ids::CLK0, "Clk0"), (ids::CLK1, "Clk1")] {
                let Some(clock) = self.ctx.cell(cell).ports.get(&port) else {
                    continue; // an unused sibling BRAM port consumes no clock resource
                };
                declared += 1;
                let Some(net) = clock.net else {
                    unbound += 1;
                    continue; // a disconnected sibling beside one live port is inert
                };
                connected += 1;
                self.add_global_clock_net(Some(net), phase, port_name)?;
            }
            if declared == 0 {
                bail!(
                    "agrv2k: {} clock closure rejects BRAM '{}': no declared clock port",
                    phase,
                    self.ctx.cell_name(cell)
                );
            }
            if unbound != 0 && connected == 0 {
                bail!(
                    "agrv2k: {} clock closure rejects BRAM '{}': declared clock ports have no bound clock",
                    phase,
                    self.ctx.cell_name(cell)
                );
            }
            if connected != 0 && require_placement && self.ctx.cell(cell).bel.is_none() {
                bail!(
                    "agrv2k: {} clock closure rejects unplaced clocked BRAM '{}'",
                    phase,
                    self.ctx.cell_name(cell)
                );
            }
        }
        if self.ua.global_clock_owner_prepared && old_owner != self.ua.global_clock_owner {
            bail!(
                "agrv2k: {} clock closure owner changed after initial preparation",
                phase
            );
        }
        self.ua.global_clock_owner_prepared = true;
        let Some(owner) = self.ua.global_clock_owner else {
            self.prepare_pin_clock_entry(phase)?;
            return Ok(());
        };

        let Some(owner_driver) = self.ctx.net(owner).driver else {
            bail!(
                "agrv2k: {} clock closure owner '{}' has no cell driver",
                phase,
                self.ctx.net_name(owner)
            );
        };
        let driver = owner_driver.cell;
        let mut matches: Vec<usize> = Vec::new();
        for (i, source) in self.ua.clock_sources.iter().enumerate() {
            if Some(self.ctx.cell(driver).ty) == self.ctx.find_id(&source.cell_type)
                && Some(owner_driver.port) == self.ctx.find_id(&source.port)
            {
                matches.push(i);
            }
        }
        if matches.len() != 1 {
            bail!(
                "agrv2k: {} clock closure rejects unclassified source '{}'.{}",
                phase,
                self.ctx.cell_name(driver),
                self.ctx.s(owner_driver.port)
            );
        }
        let si = matches[0];
        let source = self.ua.clock_sources[si].clone();
        if !source.admitted {
            bail!(
                "agrv2k: {} clock closure rejects unsupported source class {}",
                phase,
                source.source_class
            );
        }

        if self.ctx.cell(driver).bel.is_none() && !require_placement {
            for (key, key_name) in [(ids::BEL, "BEL"), (ids::NEXTPNR_BEL, "NEXTPNR_BEL")] {
                if let Some(fixed) = self.ctx.cell(driver).attrs.get(&key)
                    && fixed.as_string() != source.bel
                {
                    bail!(
                        "agrv2k: {} clock source '{}' has conflicting {} constraint '{}'",
                        phase,
                        self.ctx.cell_name(driver),
                        key_name,
                        fixed.as_string()
                    );
                }
            }
            if !self.check_bel_avail(source.bel_id) {
                bail!(
                    "agrv2k: {} clock source BEL {} is unavailable",
                    phase,
                    source.bel
                );
            }
            self.bind_bel(source.bel_id, driver, Strength::Locked);
        }
        let dbel = self.ctx.cell(driver).bel;
        if dbel.is_none() {
            bail!(
                "agrv2k: {} clock closure rejects unplaced source '{}'",
                phase,
                self.ctx.cell_name(driver)
            );
        }
        if dbel != source.bel_id
            || self.ctx.bel_pin_wire_checked(dbel, owner_driver.port)? != source.root
        {
            bail!(
                "agrv2k: {} clock closure rejects source '{}' at wrong BEL/port/root",
                phase,
                self.ctx.cell_name(driver)
            );
        }
        self.ua.global_clock_source = Some(si);
        // Preserve the placement and images of the original small counters.
        // An explicit binding or more than one tile of FFs needs the full tree.
        if !require_placement {
            self.ua.local_pin_clock = registers <= 16
                && !constrained
                && self
                    .ctx
                    .env
                    .get(crate::clockbram::enable_entry::CLOCK_OPTION)
                    != Some("1");
        }
        let owner_name = self.ctx.net_name(owner).to_string();
        let attrs = &mut self.ctx.attrs;
        attrs.insert(
            ids::AGRV2K_CLOCK_SOURCE_CLASS,
            Property::string(source.source_class),
        );
        attrs.insert(
            ids::AGRV2K_CLOCK_SOURCE_PROFILE,
            Property::string(source.profile),
        );
        attrs.insert(ids::AGRV2K_CLOCK_OWNER_NET, Property::string(owner_name));
        self.prepare_pin_clock_entry(phase)?;
        Ok(())
    }

    /// `append_expected_clock_pip`.
    pub fn append_expected_clock_pip(&mut self, pip: PipId) {
        if pip.is_none() || !self.ua.global_clock_expected_pips.insert(pip.0 as i32) {
            return;
        }
        self.ua.global_clock_expected_order.push(pip);
        let p = self.ctx.dev.pip(pip);
        self.ua.global_clock_expected_wires.insert(p.src.0 as i32);
        self.ua.global_clock_expected_wires.insert(p.dst.0 as i32);
    }

    /// `refresh_global_clock_resources`: the owner, then the exact expected
    /// tree: source entry, BRAM root and branches, sorted slice leaves.
    pub fn refresh_global_clock_resources(
        &mut self,
        phase: &str,
        require_placement: bool,
    ) -> Result<()> {
        self.refresh_global_clock_owner(phase, require_placement)?;
        self.ua.global_clock_expected_pips.clear();
        self.ua.global_clock_expected_wires.clear();
        self.ua.global_clock_expected_order.clear();
        if self.ua.global_clock_owner.is_none() {
            self.ua.global_clock_resources_frozen = true;
            return Ok(());
        }
        let spine = self.ua.global_clock_spine;
        self.ua.global_clock_expected_wires.insert(spine.0 as i32);
        let entry = self.ua.clock_sources
            [self.ua.global_clock_source.expect("source set with owner")]
        .entry;
        if entry.is_some() {
            self.append_expected_clock_pip(entry);
        }

        let mut bram_sites = BTreeSet::new();
        let mut leaves: Vec<PipId> = Vec::new();
        for cell in self.ctx.cell_list() {
            let ctx = &self.ctx;
            let ci = ctx.cell(cell);
            let requirement = shared_clock_requirement(ctx, Some(cell));
            if requirement.active() {
                if ci.bel.is_none() {
                    bail!(
                        "agrv2k: {} clock topology cannot resolve unplaced active slice '{}'",
                        phase,
                        ctx.cell_name(cell)
                    );
                }
                let leaf = self
                    .ua
                    .global_clock_leaf_by_bel
                    .get(&(ci.bel.0 as i32))
                    .copied();
                let leaf = match leaf {
                    Some(l)
                        if ctx.bel_pin_wire_checked(ci.bel, ids::CLK)? == ctx.dev.pip(l).dst =>
                    {
                        l
                    }
                    _ => bail!(
                        "agrv2k: {} clock topology lacks exact typed leaf for '{}' at {}",
                        phase,
                        ctx.cell_name(cell),
                        ctx.bel_name(ci.bel)
                    ),
                };
                leaves.push(leaf);
            }
            if ci.ty != ids::ALTA_BRAM9K {
                continue;
            }
            let mut cell_clocked = false;
            for port in [ids::CLK0, ids::CLK1] {
                if ctx.get_port(cell, port).is_some() {
                    cell_clocked = true;
                }
            }
            if !cell_clocked {
                continue;
            }
            let site = if ci.bel.is_some() {
                crate::validate::clock_resources::bram_site(
                    ctx.bel_name(ci.bel),
                    crate::validate::clock_resources::BramSites::env(&ctx.env),
                )
            } else {
                None
            };
            let Some(site) = site else {
                bail!(
                    "agrv2k: {} BRAM site is outside the selected clock topology",
                    phase
                );
            };
            bram_sites.insert(site);
            let leaf_wire = ctx.wire_by_name_str(&format!("X13Y{site}_TileClkMUX01"));
            for (port, port_name) in [(ids::CLK0, "Clk0"), (ids::CLK1, "Clk1")] {
                if ctx.bel_pin_wire_checked(ci.bel, port)? != leaf_wire {
                    bail!(
                        "agrv2k: {} BRAM {} endpoint does not match its typed clock leaf",
                        phase,
                        port_name
                    );
                }
            }
        }
        if !bram_sites.is_empty() {
            self.append_expected_clock_pip(self.ua.global_clock_bram_root);
            for pip in self.ua.global_clock_bram_branches.clone() {
                let ctx = &self.ctx;
                let edge = ctx.dev.pip(pip);
                if crate::validate::clock_resources::bram_branch_site(
                    ctx.wire_name(edge.src),
                    ctx.wire_name(edge.dst),
                    crate::validate::clock_resources::BramSites::env(&ctx.env),
                )
                .is_some_and(|y| bram_sites.contains(&y))
                {
                    self.append_expected_clock_pip(pip);
                }
            }
        }
        leaves.sort_by_key(|p| p.0);
        for pip in leaves {
            self.append_expected_clock_pip(pip);
        }
        self.ua.global_clock_resources_frozen = true;
        Ok(())
    }

    /// `global_clock_consumers_placed`.
    pub fn global_clock_consumers_placed(&self) -> bool {
        let ctx = &self.ctx;
        for &cell in ctx.cells.values() {
            let ci = ctx.cell(cell);
            let requirement = shared_clock_requirement(ctx, Some(cell));
            if requirement.active() && ci.bel.is_none() {
                return false;
            }
            if ci.ty != ids::ALTA_BRAM9K || ci.bel.is_some() {
                continue;
            }
            for port in [ids::CLK0, ids::CLK1] {
                if ctx.get_port(cell, port).is_some() {
                    return false;
                }
            }
        }
        true
    }

    /// `global_clock_pip_legal`: a protected GCLK0 pip belongs only to the
    /// owner's exact tree, once resources are frozen. Router hot path.
    pub fn global_clock_pip_legal(&self, pip: PipId, net: Option<NetIdx>) -> bool {
        let ua = &self.ua;
        if !ua.global_clock_protected_pips.contains(&(pip.0 as i32)) {
            return true;
        }
        // JSON import notifications precede pack's owner reconstruction; the
        // end-pack aggregate audit closes that boundary.
        if !ua.global_clock_resources_frozen {
            return true;
        }
        net.is_some()
            && net == ua.global_clock_owner
            && ua.global_clock_expected_pips.contains(&(pip.0 as i32))
    }

    /// `audit_global_clock_routes`: every bound protected pip/wire is the
    /// owner's and expected; the tree is whole (or, before routing, empty or
    /// whole).
    pub fn audit_global_clock_routes(&self, phase: &str, require_complete: bool) -> Result<()> {
        self.audit_pin_clock_entry()?;
        let ctx = &self.ctx;
        let ua = &self.ua;
        let (mut bound_expected, mut bound_any) = (0, 0);
        for i in 0..ctx.dev.pips.len() as u32 {
            let pip = PipId(i);
            if !ua.global_clock_protected_pips.contains(&(i as i32)) {
                continue;
            }
            let Some(bound) = ctx.bound_pip_net(pip) else {
                continue;
            };
            bound_any += 1;
            if Some(bound) != ua.global_clock_owner
                || !ua.global_clock_expected_pips.contains(&(i as i32))
            {
                bail!(
                    "agrv2k: {} clock audit rejects extra/foreign/wrong-class PIP {} on net '{}'",
                    phase,
                    ctx.pip_name(pip),
                    ctx.net_name(bound)
                );
            }
            bound_expected += 1;
        }
        // libc++ walks the `unordered_set` in its own order; any offender
        // fails the build, here the lowest-indexed one is named.
        let mut protected_wires: Vec<i32> =
            ua.global_clock_protected_wires.iter().copied().collect();
        protected_wires.sort_unstable();
        for wire_index in protected_wires {
            let wire = WireId(wire_index as u32);
            let Some(bound) = ctx.bound_wire_net(wire) else {
                continue;
            };
            if Some(bound) != ua.global_clock_owner
                || !ua.global_clock_expected_wires.contains(&wire_index)
            {
                bail!(
                    "agrv2k: {} clock audit rejects protected wire {} on foreign/extra net",
                    phase,
                    ctx.wire_name(wire)
                );
            }
        }
        let expected = ua.global_clock_expected_pips.len() as i32;
        if ua.global_clock_owner.is_none() {
            if bound_any != 0 {
                bail!(
                    "agrv2k: {} clock audit finds protected resources without an owner",
                    phase
                );
            }
            return Ok(());
        }
        if (!require_complete && bound_expected != 0 && bound_expected != expected)
            || (require_complete && bound_expected != expected)
        {
            bail!(
                "agrv2k: {} clock audit requires {} exact tree PIPs, found {}{}",
                phase,
                expected,
                bound_expected,
                if require_complete {
                    ""
                } else {
                    " (partial imported tree)"
                }
            );
        }
        Ok(())
    }

    /// `lock_global_clock_tree`: bind the expected tree atomically.
    pub fn lock_global_clock_tree(&mut self, phase: &str) -> Result<()> {
        let Some(owner) = self.ua.global_clock_owner else {
            return Ok(());
        };
        let mut locked = 0;
        for pip in self.ua.global_clock_expected_order.clone() {
            let bound = self.ctx.bound_pip_net(pip);
            if bound == Some(owner) {
                continue;
            }
            if bound.is_some() || !self.check_pip_avail_for_net(pip, Some(owner)) {
                bail!(
                    "agrv2k: {} clock tree cannot bind exact PIP {}",
                    phase,
                    self.ctx.pip_name(pip)
                );
            }
            let source_owner = self.ctx.bound_wire_net(self.ctx.dev.pip(pip).src);
            if source_owner.is_some_and(|o| o != owner) {
                bail!(
                    "agrv2k: {} clock tree source wire for {} has a foreign owner",
                    phase,
                    self.ctx.pip_name(pip)
                );
            }
            self.bind_pip(pip, owner, Strength::Locked)?;
            locked += 1;
        }
        if locked != 0 {
            self.ctx.log.info(format!(
                "agrv2k: {} atomically bound {} typed GCLK0 tree PIP(s)",
                phase, locked
            ));
        }
        Ok(())
    }

    /// `global_clock_cell_compatible`: an active registered slice must use the
    /// prepared whole-device owner. Placer callback; may run in parallel.
    pub fn global_clock_cell_compatible(&self, cell: CellIdx, explain_invalid: bool) -> bool {
        let ctx = &self.ctx;
        let requirement = shared_clock_requirement(ctx, Some(cell));
        if !requirement.active() {
            return !requirement.malformed();
        }
        // Internal pack helpers may query before pack's owner preparation;
        // the final pack audit closes that boundary.
        if !self.ua.global_clock_owner_prepared {
            return true;
        }
        if self.ua.global_clock_owner_prepared && requirement.clock == self.ua.global_clock_owner {
            return true;
        }
        if explain_invalid {
            if self.ua.global_clock_owner_prepared && self.ua.global_clock_owner.is_some() {
                ctx.log.info(format!(
                    "agrv2k validity: registered slice '{}' uses net '{}', not whole-device GCLK0 owner '{}'",
                    ctx.cell_name(cell),
                    ctx.name_of_net(requirement.clock),
                    ctx.name_of_net(self.ua.global_clock_owner)
                ));
            } else {
                ctx.log.info(format!(
                    "agrv2k validity: registered slice '{}' uses net '{}' before a whole-device GCLK0 owner is prepared",
                    ctx.cell_name(cell),
                    ctx.name_of_net(requirement.clock)
                ));
            }
        }
        false
    }

    // ---- typed L48 left-output special routes ----

    /// `special_lane_start`: the catalog step the net's source presents at, or
    /// -1. Router hot path.
    pub fn special_lane_start(&self, net: Option<NetIdx>, lane: &SpecialRouteLane) -> i32 {
        let ctx = &self.ctx;
        let Some(net) = net else { return -1 };
        let Some(drv) = ctx.net(net).driver else {
            return -1;
        };
        let dbel = ctx.cell(drv.cell).bel;
        if dbel.is_none() {
            return -1;
        }
        let source = ctx.dev.bel_pin_wire(dbel, drv.port);
        if source == lane.wires[0] {
            return 0;
        }
        // A combinational LUT starts after a same-slice registered-output
        // co-presentation; it must not traverse that FF-only bridge.
        if drv.port == ids::F
            && lane.wires.len() > 1
            && source == lane.wires[1]
            && ctx.wire_name(lane.wires[0]).contains("_OMUX")
            && ctx.wire_name(lane.wires[1]).contains("_OMUX")
        {
            return 1;
        }
        -1
    }

    fn special_lane_sink(
        &self,
        cell: CellIdx,
        port: crate::id::Id,
        lane: &SpecialRouteLane,
    ) -> bool {
        let ctx = &self.ctx;
        let uc = ctx.cell(cell);
        uc.ty == ids::GENERIC_IOB
            && Some(port) == ctx.find_id(&lane.sink_port)
            && uc.bel.is_some()
            && ctx.bel_name(uc.bel) == lane.sink_bel
    }

    /// `net_targets_special_lane`: the net runs from the lane's source BEL to
    /// its pad sink. Router hot path.
    pub fn net_targets_special_lane(&self, net: Option<NetIdx>, lane: &SpecialRouteLane) -> bool {
        let ctx = &self.ctx;
        let Some(n) = net else { return false };
        let drv = ctx.net(n).driver;
        if !left_output_source_port_valid(
            ctx,
            drv.map(|d| d.cell),
            drv.map_or(crate::id::Id::NONE, |d| d.port),
        ) {
            return false;
        }
        let drv = drv.expect("validated driver");
        let dc = ctx.cell(drv.cell);
        if dc.ty != ids::GENERIC_SLICE
            || dc.bel.is_none()
            || ctx.bel_name(dc.bel) != lane.source_bel
            || self.special_lane_start(net, lane) < 0
        {
            return false;
        }
        for (_, user) in ctx.net(n).users.iter() {
            if self.special_lane_sink(user.cell, user.port, lane) {
                return true;
            }
        }
        false
    }

    /// `net_matches_special_lane`: an available lane's exact qualified
    /// composition, with one physical-pad consumer. Router hot path.
    pub fn net_matches_special_lane(&self, net: Option<NetIdx>, lane: &SpecialRouteLane) -> bool {
        if !lane.available || !self.net_targets_special_lane(net, lane) {
            return false;
        }
        // A functional Q with any internal fanout is a different, unqualified
        // electrical composition.
        let n = net.expect("targets a lane");
        let users = &self.ctx.net(n).users;
        if users.len() != 1 {
            return false;
        }
        if let Some((_, user)) = users.iter().next() {
            return self.special_lane_sink(user.cell, user.port, lane);
        }
        false
    }

    /// `derive_special_lane_owner`: the net on the lane's bound pad sink, which
    /// must be the lane's exact composition.
    pub fn derive_special_lane_owner(&self, lane: &SpecialRouteLane) -> Result<Option<NetIdx>> {
        let ctx = &self.ctx;
        let sink = ctx.bel_by_name_str(&lane.sink_bel);
        if sink.is_none() {
            bail!(
                "agrv2k: typed special-route sink BEL absent: {}",
                lane.sink_bel
            );
        }
        let Some(iob) = ctx.bound_bel_cell(sink) else {
            return Ok(None);
        };
        if ctx.cell(iob).ty != ids::GENERIC_IOB {
            bail!(
                "agrv2k: typed special-route sink {} is not GENERIC_IOB",
                lane.sink_bel
            );
        }
        let net = ctx
            .find_id(&lane.sink_port)
            .and_then(|p| ctx.get_port(iob, p));
        let Some(net) = net else {
            return Ok(None);
        };
        if !lane.available {
            bail!(
                "agrv2k: {} lane is incompatible with the selected direct-D graph profile",
                lane.pin
            );
        }
        if !self.net_matches_special_lane(Some(net), lane) {
            if self.net_targets_special_lane(Some(net), lane) {
                bail!(
                    "agrv2k: {} exact owner has unsupported internal fanout; only one pad sink is qualified",
                    lane.pin
                );
            }
            bail!(
                "agrv2k: {} requires exact {}.{} -> {}.{} ownership",
                lane.pin,
                lane.source_bel,
                lane.source_port,
                lane.sink_bel,
                lane.sink_port
            );
        }
        Ok(Some(net))
    }

    /// `refresh_special_route_owners`: re-derive every lane owner and stamp
    /// the owner's driver; after `freeze` an owner may not change.
    pub fn refresh_special_route_owners(&mut self, freeze: bool) -> Result<()> {
        if !self.ua.special_routes_enabled {
            return Ok(());
        }
        for li in 0..self.ua.special_route_lanes.len() {
            let owner = self.derive_special_lane_owner(&self.ua.special_route_lanes[li])?;
            let lane = &mut self.ua.special_route_lanes[li];
            if self.ua.special_route_owners_frozen && lane.owner != owner {
                bail!(
                    "agrv2k: typed special-route lane {} owner changed after pre-route freeze",
                    lane.index
                );
            }
            lane.owner = owner;
            let index = lane.index;
            if let Some(owner) = owner {
                let driver = self
                    .ctx
                    .net(owner)
                    .driver
                    .expect("lane owner has a driver")
                    .cell;
                let digest = self.ua.special_route_digest.clone();
                let attrs = &mut self.ctx.cell_mut(driver).attrs;
                attrs.insert(
                    ids::AGRV2K_SPECIAL_ROUTE_CLASS,
                    Property::string("L48_LEFT_OUTPUT"),
                );
                attrs.insert(ids::AGRV2K_SPECIAL_ROUTE_VERSION, Property::string("v1"));
                attrs.insert(
                    ids::AGRV2K_SPECIAL_ROUTE_LANE,
                    Property::from(i64::from(index)),
                );
                attrs.insert(
                    ids::AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256,
                    Property::string(digest),
                );
            }
        }
        if freeze {
            self.ua.special_route_owners_frozen = true;
        }
        Ok(())
    }

    /// `special_route_pip_legal`: an active lane owner stays on its exact
    /// catalog corridor; nobody else enters an active lane. Router hot path.
    pub fn special_route_pip_legal(&self, pip: PipId, net: Option<NetIdx>) -> bool {
        let ua = &self.ua;
        if !ua.special_routes_enabled {
            return true;
        }
        let p = self.ctx.dev.pip(pip);
        let (src, dst) = (p.src, p.dst);
        let src_lane = ua.special_route_wire_lane.get(&(src.0 as i32)).copied();
        let dst_lane = ua.special_route_wire_lane.get(&(dst.0 as i32)).copied();
        let pip_lane = ua.special_route_pip_lane.get(&(pip.0 as i32)).copied();
        let lanes = &ua.special_route_lanes;
        let active_owner = |lane_index: i32| -> Option<NetIdx> {
            let lane = &lanes[lane_index as usize];
            if lane.owner.is_some() {
                return lane.owner;
            }
            if self.net_matches_special_lane(net, lane) {
                net
            } else {
                None
            }
        };
        for lane in lanes {
            if self.net_targets_special_lane(net, lane) && !self.net_matches_special_lane(net, lane)
            {
                return false;
            }
        }
        let mut net_owner_lane = -1;
        for lane in lanes {
            if lane.owner == net
                || (lane.owner.is_none() && self.net_matches_special_lane(net, lane))
            {
                if net_owner_lane != -1 {
                    return false;
                }
                net_owner_lane = lane.index;
            }
        }
        // An active L48 pad owner may not depart to the ordinary fabric.
        if net_owner_lane != -1 {
            let lane = &lanes[net_owner_lane as usize];
            if self.special_lane_start(net, lane) == 1 && pip == lane.pips[0] {
                return false;
            }
            return pip_lane == Some(net_owner_lane);
        }
        // Inactive lanes remain ordinary resources.
        if let Some(pl) = pip_lane {
            let owner = active_owner(pl);
            return owner.is_none() || owner == net;
        }
        if let Some(sl) = src_lane {
            let owner = active_owner(sl);
            if owner.is_some() {
                if owner != net {
                    return false;
                }
                if dst_lane == Some(sl) {
                    return false; // non-catalog internal edge
                }
            }
        }
        if let Some(lane_index) = dst_lane {
            let owner = active_owner(lane_index);
            if owner.is_some() {
                if owner != net {
                    return false;
                }
                let pred = &lanes[lane_index as usize].predecessor_by_dst;
                if pred.get(&(dst.0 as i32)) != Some(&(src.0 as i32)) {
                    return false; // wrong predecessor/re-entry
                }
            }
        }
        true
    }

    // ---- carry ----

    /// `carry_identity`: the typed carry attributes of a cell and whether they
    /// form a valid profile/role. Router hot path (via the carry link).
    pub fn carry_identity(&self, cell: Option<CellIdx>) -> CarryIdentity {
        let mut result = CarryIdentity::default();
        let Some(cell) = cell else { return result };
        let attrs = &self.ctx.cell(cell).attrs;
        let keys = [
            ids::AGRV2K_CARRY_SCHEMA,
            ids::AGRV2K_CARRY_PROFILE,
            ids::AGRV2K_CARRY_CHAIN,
            ids::AGRV2K_CARRY_POSITION,
            ids::AGRV2K_CARRY_LENGTH,
            ids::AGRV2K_CARRY_ROLE,
        ];
        let present = keys.iter().filter(|k| attrs.contains_key(k)).count();
        if present == 0 {
            return result;
        }
        result.active = true;
        if present != keys.len() {
            return result;
        }
        let at = |i: usize| attrs.get(&keys[i]).expect("present");
        if at(0).as_int64() != 1 {
            return result;
        }
        result.profile = at(1).as_string().to_string();
        result.chain = at(2).as_int64() as i32;
        result.position = at(3).as_int64() as i32;
        result.length = at(4).as_int64() as i32;
        result.role = at(5).as_string().to_string();
        let profile_valid = (result.profile == "SHORT_LOCAL"
            && result.length >= 2
            && result.length as usize <= self.ctx.carry_native_short_cap())
            || (result.profile == "LEGACY_25" && result.length >= 10 && result.length <= 25)
            || (result.profile == "X20_DOWNWARD_33" && result.length >= 26 && result.length <= 33);
        let expected_role = if result.position == 0 {
            "SEED"
        } else if result.length == 2 {
            "FIRST_TAIL"
        } else if result.position == 1 {
            "FIRST"
        } else if result.position + 1 == result.length {
            "TAIL"
        } else {
            "INTERIOR"
        };
        result.valid = profile_valid
            && result.chain >= 0
            && result.position >= 0
            && result.position < result.length
            && result.role == expected_role;
        result
    }

    /// `carry_local_input_profile`: the retained profiles whose members take
    /// local inputs.
    pub fn carry_local_input_profile(&self, identity: &CarryIdentity) -> bool {
        identity.valid && (identity.profile == "LEGACY_25" || identity.profile == "X20_DOWNWARD_33")
    }

    /// `carry_local_input_site`: an arithmetic member on its exact X20 site.
    pub fn carry_local_input_site(&self, cell: CellIdx, identity: &CarryIdentity) -> bool {
        let bel = self.ctx.cell(cell).bel;
        if !self.carry_local_input_profile(identity) || identity.position <= 0 || bel.is_none() {
            return false;
        }
        let loc = self.ctx.bel_location(bel);
        let position = identity.position;
        loc.x == 20
            && loc.y
                == (if position < 16 {
                    12
                } else if position < 32 {
                    11
                } else {
                    10
                })
            && loc.z == position % 16
    }

    /// `same_carry_chain`.
    pub fn same_carry_chain(&self, a: Option<CellIdx>, b: Option<CellIdx>) -> bool {
        let (left, right) = (self.carry_identity(a), self.carry_identity(b));
        left.valid
            && right.valid
            && left.profile == right.profile
            && left.chain == right.chain
            && left.length == right.length
    }

    /// `carry_cluster_profile`: from the typed identity, else from an untyped
    /// carry cluster's shape.
    pub fn carry_cluster_profile(
        &self,
        member: Option<CellIdx>,
        short_local: &mut bool,
        member_count: &mut i32,
    ) -> bool {
        let identity = self.carry_identity(member);
        if identity.valid {
            *short_local = identity.profile == "SHORT_LOCAL";
            *member_count = identity.length;
            return true;
        }
        let Some(member) = member else { return false };
        let ctx = &self.ctx;
        let mc = ctx.cell(member);
        let Some(cluster) = mc.cluster else {
            return false;
        };
        let mut root: Option<CellIdx> = None;
        *member_count = 0;
        for &candidate in ctx.cells.values() {
            let cc = ctx.cell(candidate);
            if cc.cluster != Some(cluster) {
                continue;
            }
            if cc.ty != ids::GENERIC_SLICE || cc.constr_abs_z != mc.constr_abs_z {
                return false;
            }
            *member_count += 1;
            if candidate == cluster {
                root = Some(candidate);
            }
        }
        let Some(root) = root else { return false };
        *short_local = !ctx.cell(root).constr_abs_z;
        if *short_local {
            *member_count >= 2 && *member_count as usize <= ctx.carry_native_short_cap()
        } else {
            *member_count == 25 || *member_count == 33
        }
    }

    /// `expected_carry_link_pip`: the one protected COUT->CIN pip an internal
    /// carry net owns, or `NONE`. Router hot path.
    pub fn expected_carry_link_pip(&self, net: Option<NetIdx>) -> PipId {
        let ctx = &self.ctx;
        let Some(net) = net else { return PipId::NONE };
        let Some(drv) = ctx.net(net).driver else {
            return PipId::NONE;
        };
        if ctx.cell(drv.cell).ty != ids::GENERIC_SLICE || drv.port != ids::COUT {
            return PipId::NONE;
        }
        let source_cell = drv.cell;
        let mut sink_cell: Option<CellIdx> = None;
        let mut real_users = 0;
        for (_, user) in ctx.net(net).users.iter() {
            real_users += 1;
            if ctx.cell(user.cell).ty == ids::GENERIC_SLICE
                && user.port == ids::CIN
                && sink_cell.is_none()
            {
                sink_cell = Some(user.cell);
            } else {
                return PipId::NONE;
            }
        }
        let source_identity = self.carry_identity(Some(source_cell));
        let sink_identity = self.carry_identity(sink_cell);
        let Some(sink) = sink_cell else {
            return PipId::NONE;
        };
        let (sc, kc) = (ctx.cell(source_cell), ctx.cell(sink));
        if real_users != 1
            || (!self.same_carry_chain(Some(source_cell), Some(sink))
                && (sc.cluster.is_none() || sc.cluster != kc.cluster))
            || (source_identity.valid
                && sink_identity.valid
                && sink_identity.position != source_identity.position + 1)
            || sc.bel.is_none()
            || kc.bel.is_none()
        {
            return PipId::NONE;
        }

        let mut short_local = false;
        let mut member_count = 0;
        if !self.carry_cluster_profile(Some(source_cell), &mut short_local, &mut member_count) {
            return PipId::NONE;
        }
        let source_loc = ctx.bel_location(sc.bel);
        let sink_loc = ctx.bel_location(kc.bel);
        if short_local
            && (source_loc.x != sink_loc.x
                || source_loc.y != sink_loc.y
                || source_loc.z + 1 != sink_loc.z)
        {
            return PipId::NONE;
        }

        let source = ctx.dev.bel_pin_wire(sc.bel, ids::COUT);
        let target = ctx.dev.bel_pin_wire(kc.bel, ids::CIN);
        let mut expected = PipId::NONE;
        for &pip in ctx.dev.pips_downhill(source) {
            let p = ctx.dev.pip(pip);
            if p.dst != target {
                continue;
            }
            let admitted = if short_local {
                p.ty == ids::CARRY
            } else {
                p.ty == ids::CARRY || p.ty == ids::CARRY_SEAM
            };
            if !admitted {
                continue;
            }
            if expected.is_some() {
                return PipId::NONE;
            }
            expected = pip;
        }
        expected
    }

    /// `is_internal_carry_net`: a COUT net with a slice CIN consumer.
    pub fn is_internal_carry_net(&self, net: Option<NetIdx>) -> bool {
        let ctx = &self.ctx;
        let Some(net) = net else { return false };
        let Some(drv) = ctx.net(net).driver else {
            return false;
        };
        if ctx.cell(drv.cell).ty != ids::GENERIC_SLICE || drv.port != ids::COUT {
            return false;
        }
        ctx.net(net)
            .users
            .iter()
            .any(|(_, user)| ctx.cell(user.cell).ty == ids::GENERIC_SLICE && user.port == ids::CIN)
    }

    /// `expected_slice_qfb`: the one (Q-presentation bridge, local QFB) pair a
    /// registered slice's Q net owns into its own B (or carry A) input.
    pub fn expected_slice_qfb(
        &self,
        net: Option<NetIdx>,
        bridge: &mut PipId,
        qfb: &mut PipId,
    ) -> bool {
        *bridge = PipId::NONE;
        *qfb = PipId::NONE;
        let ctx = &self.ctx;
        let Some(n) = net else { return false };
        let Some(drv) = ctx.net(n).driver else {
            return false;
        };
        if ctx.cell(drv.cell).ty != ids::GENERIC_SLICE || drv.port != ids::Q {
            return false;
        }
        let cell = drv.cell;
        let ci = ctx.cell(cell);
        if ci.bel.is_none() || int_or_default(&ci.params, ids::FF_USED, 0) != 1 {
            return false;
        }
        // Removing the D-default marker must not turn an undriven sum
        // selector into an ordinary carry FF.
        if register_input_requirement(ctx, Some(cell)).malformed() {
            return false;
        }
        let (mut self_b, mut self_a) = (false, false);
        for (_, user) in ctx.net(n).users.iter() {
            if user.cell == cell && user.port == ids::I1 {
                self_b = true;
            } else if user.cell == cell && user.port == ids::I0 {
                self_a = true;
            }
        }
        let identity = self.carry_identity(Some(cell));
        let local_d = ci.attrs.contains_key(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH);
        // Prefixes must not inherit a translated root.
        if local_d && !self.carry_local_input_site(cell, &identity) {
            return false;
        }
        let carry_a = self_a
            && !self_b
            && self.carry_local_input_site(cell, &identity)
            && ci
                .attrs
                .get(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH)
                .is_some_and(|p| p.as_string() == "IMUX_UNSELECTED_HIGH_V1")
            && ci
                .attrs
                .get(&ids::AGRV2K_CARRY_A_Q_FEEDBACK)
                .is_some_and(|p| p.as_string() == "LOCAL_PRESENTATION_V1");
        if !self_b && !carry_a {
            return false;
        }
        let q_wire = ctx.dev.bel_pin_wire(ci.bel, ids::Q);
        let b_wire = ctx
            .dev
            .bel_pin_wire(ci.bel, if carry_a { ids::I0 } else { ids::I1 });
        let qfb_type = if carry_a {
            ids::CARRY_QFB_A
        } else {
            ids::SLICE_QFB
        };
        for &candidate_bridge in ctx.dev.pips_downhill(q_wire) {
            if ctx.dev.pip(candidate_bridge).ty != ids::OMUXFB {
                continue;
            }
            let presented_q = ctx.dev.pip(candidate_bridge).dst;
            for &candidate_qfb in ctx.dev.pips_downhill(presented_q) {
                let cq = ctx.dev.pip(candidate_qfb);
                if cq.ty != qfb_type || cq.dst != b_wire {
                    continue;
                }
                if bridge.is_some() || qfb.is_some() {
                    return false;
                }
                *bridge = candidate_bridge;
                *qfb = candidate_qfb;
            }
        }
        bridge.is_some() && qfb.is_some()
    }

    /// `short_carry_qfb_required`.
    pub fn short_carry_qfb_required(&self, net: Option<NetIdx>) -> bool {
        let ctx = &self.ctx;
        let Some(n) = net else { return false };
        let Some(drv) = ctx.net(n).driver else {
            return false;
        };
        let ci = ctx.cell(drv.cell);
        if !ci.ports.contains_key(&ids::CIN) || !ci.ports.contains_key(&ids::COUT) {
            return false;
        }
        if ci.attrs.contains_key(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH) {
            return true;
        }
        let mut short_local = false;
        let mut member_count = 0;
        self.carry_cluster_profile(Some(drv.cell), &mut short_local, &mut member_count)
            && short_local
    }

    /// `carry_pip_legal`: typed carry and QFB edges belong to their one owner;
    /// an internal carry net uses nothing else. Router hot path.
    pub fn carry_pip_legal(&self, pip: PipId, net: Option<NetIdx>) -> bool {
        let ty = self.ctx.dev.pip(pip).ty;
        if ty == ids::CARRY || ty == ids::CARRY_SEAM {
            return self.expected_carry_link_pip(net) == pip;
        }
        if ty == ids::SLICE_QFB || ty == ids::CARRY_QFB_A {
            let (mut bridge, mut qfb) = (PipId::NONE, PipId::NONE);
            return self.expected_slice_qfb(net, &mut bridge, &mut qfb) && qfb == pip;
        }
        // An interior COUT->CIN link is atomic: no ordinary detour.
        !self.is_internal_carry_net(net)
    }

    /// `audit_carry_routes`: every carry chain's metadata, geometry, links
    /// and Q-feedback closure, and every bound pip's carry legality.
    pub fn audit_carry_routes(&self, phase: &str, require_complete: bool) -> Result<()> {
        let ctx = &self.ctx;
        let slice = ids::GENERIC_SLICE;
        let require_placement = phase != "end-pack";
        let (mut chains, mut links, mut feedbacks) = (0, 0, 0);
        let mut groups: BTreeMap<String, Vec<Option<CellIdx>>> = BTreeMap::new();
        for member in ctx.cell_list() {
            let mc = ctx.cell(member);
            let has_cin = mc.ports.contains_key(&ids::CIN);
            let has_cout = mc.ports.contains_key(&ids::COUT);
            let identity = self.carry_identity(Some(member));
            if !has_cin && !has_cout {
                if identity.active
                    || mc.attrs.contains_key(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH)
                    || mc.attrs.contains_key(&ids::AGRV2K_CARRY_A_Q_FEEDBACK)
                {
                    bail!(
                        "agrv2k: {} carry closure rejects metadata on non-carry cell '{}'",
                        phase,
                        ctx.cell_name(member)
                    );
                }
                continue;
            }
            if mc.ty != slice || !identity.valid || (require_placement && mc.bel.is_none()) {
                bail!(
                    "agrv2k: {} carry closure rejects unbound or unauthenticated member '{}'",
                    phase,
                    ctx.cell_name(member)
                );
            }
            let key = format!(
                "{}:{}:{}",
                identity.profile, identity.chain, identity.length
            );
            let ordered = groups
                .entry(key)
                .or_insert_with(|| vec![None; identity.length as usize]);
            let slot = &mut ordered[identity.position as usize];
            if slot.is_some() {
                bail!(
                    "agrv2k: {} carry closure rejects duplicate chain position {}",
                    phase,
                    identity.position
                );
            }
            *slot = Some(member);
        }

        for (gkey, ordered) in &groups {
            if ordered.iter().any(Option::is_none) {
                bail!(
                    "agrv2k: {} carry closure rejects incomplete chain metadata '{}'",
                    phase,
                    gkey
                );
            }
            let ordered: Vec<CellIdx> = ordered.iter().map(|c| c.unwrap()).collect();
            let root = ordered[0];
            let root_identity = self.carry_identity(Some(root));
            let short_local = root_identity.profile == "SHORT_LOCAL";
            let local_inputs = ordered.iter().any(|&m| {
                ctx.cell(m)
                    .attrs
                    .contains_key(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH)
            });
            if local_inputs && !self.carry_local_input_profile(&root_identity) {
                bail!("agrv2k: carry local inputs require a fixed X20 downward 10-33-site prefix");
            }
            let local_input_clock = if local_inputs {
                ctx.get_port(ordered[1], ids::CLK)
            } else {
                None
            };
            let root_bel = ctx.cell(root).bel;
            for (index, &current) in ordered.iter().enumerate() {
                let cc = ctx.cell(current);
                let tagged_d = cc.attrs.contains_key(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH);
                let tagged_a = cc.attrs.contains_key(&ids::AGRV2K_CARRY_A_Q_FEEDBACK);
                if tagged_d != (local_inputs && index != 0) {
                    bail!(
                        "agrv2k: carry local-input markers do not cover exactly the arithmetic members"
                    );
                }
                if tagged_d {
                    let q = ctx.get_port(current, ids::Q);
                    let own_a = q.is_some() && ctx.get_port(current, ids::I0) == q;
                    let own_b = q.is_some() && ctx.get_port(current, ids::I1) == q;
                    if cc
                        .attrs
                        .get(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH)
                        .unwrap()
                        .as_string()
                        != "IMUX_UNSELECTED_HIGH_V1"
                        || int_or_default(&cc.params, ids::FF_USED, 0) != 1
                        || !port_is_unconnected(ctx, current, "I[2]")
                        || !port_is_unconnected(ctx, current, "I[3]")
                        || local_input_clock.is_none()
                        || ctx.get_port(current, ids::CLK) != local_input_clock
                        || own_a == own_b
                        || tagged_a != own_a
                    {
                        bail!(
                            "agrv2k: malformed registered carry local-input member '{}'",
                            ctx.cell_name(current)
                        );
                    }
                    if require_complete
                        && cc.bel.is_some()
                        && ctx
                            .bound_wire_net(ctx.bel_pin_wire_checked(cc.bel, ids::I3)?)
                            .is_some()
                    {
                        bail!("agrv2k: routed carry D default selector is driven");
                    }
                }
                if tagged_a
                    && (!tagged_d
                        || cc
                            .attrs
                            .get(&ids::AGRV2K_CARRY_A_Q_FEEDBACK)
                            .unwrap()
                            .as_string()
                            != "LOCAL_PRESENTATION_V1")
                {
                    bail!(
                        "agrv2k: malformed carry A-feedback member '{}'",
                        ctx.cell_name(current)
                    );
                }
                let has_cin = cc.ports.contains_key(&ids::CIN);
                let has_cout = cc.ports.contains_key(&ids::COUT);
                if !has_cout || (index == 0 && has_cin) || (index != 0 && !has_cin) {
                    bail!(
                        "agrv2k: {} carry closure rejects role/port mismatch at position {}",
                        phase,
                        index
                    );
                }
                if short_local && root_bel.is_some() && cc.bel.is_some() {
                    let root_loc = ctx.bel_location(root_bel);
                    let current_loc = ctx.bel_location(cc.bel);
                    if ordered.len() > 9
                        && !self
                            .ua
                            .carry_qualified_wide_sites
                            .contains(&(root_loc.x, root_loc.y))
                    {
                        bail!(
                            "agrv2k: {} wide carry closure rejects unwitnessed tile X{}Y{}",
                            phase,
                            root_loc.x,
                            root_loc.y
                        );
                    }
                    if current_loc.x != root_loc.x
                        || current_loc.y != root_loc.y
                        || current_loc.z != root_loc.z + index as i32
                    {
                        bail!(
                            "agrv2k: {} short carry closure rejects nonconsecutive member '{}'",
                            phase,
                            ctx.cell_name(current)
                        );
                    }
                } else if !short_local && root_bel.is_some() && cc.bel.is_some() {
                    let root_loc = ctx.bel_location(root_bel);
                    let current_loc = ctx.bel_location(cc.bel);
                    let (mut expected_y, mut expected_z) = (root_loc.y, index as i32);
                    if root_identity.profile == "LEGACY_25" && index >= 16 {
                        expected_y = root_loc.y - 1;
                        expected_z = index as i32 - 16;
                    } else if root_identity.profile == "X20_DOWNWARD_33" && index >= 16 {
                        expected_y = if index < 32 {
                            root_loc.y - 1
                        } else {
                            root_loc.y - 2
                        };
                        expected_z = if index < 32 { index as i32 - 16 } else { 0 };
                    }
                    if root_loc.x != 20
                        || root_loc.y != 12
                        || root_loc.z != 0
                        || current_loc.x != root_loc.x
                        || current_loc.y != expected_y
                        || current_loc.z != expected_z
                    {
                        bail!(
                            "agrv2k: {} retained carry closure rejects profile geometry at position {} for member '{}'",
                            phase,
                            index,
                            ctx.cell_name(current)
                        );
                    }
                }
                let cout = ctx.get_port(current, ids::COUT);
                let mut next: Option<CellIdx> = None;
                let mut cin_users = 0;
                if let Some(cout) = cout {
                    for (_, user) in ctx.net(cout).users.iter() {
                        if ctx.cell(user.cell).ty == slice && user.port == ids::CIN {
                            cin_users += 1;
                            if next.is_some_and(|n| n != user.cell) {
                                bail!("agrv2k: {} carry closure rejects branched COUT", phase);
                            }
                            next = Some(user.cell);
                        } else {
                            bail!(
                                "agrv2k: {} carry closure rejects ordinary COUT consumer on '{}'; a CIN-to-F export slice is required",
                                phase,
                                ctx.cell_name(current)
                            );
                        }
                    }
                }
                if index + 1 < ordered.len() {
                    let Some(cout_net) =
                        cout.filter(|_| next == Some(ordered[index + 1]) && cin_users == 1)
                    else {
                        bail!(
                            "agrv2k: {} carry closure rejects a broken linear link",
                            phase
                        );
                    };
                    let imported = !ctx.net(cout_net).wires.is_empty();
                    let expected = self.expected_carry_link_pip(Some(cout_net));
                    if (require_placement || imported) && expected.is_none() {
                        bail!("agrv2k: {} carry closure lacks one exact typed link", phase);
                    }
                    let expected_bound = if expected.is_none() {
                        None
                    } else {
                        ctx.bound_pip_net(expected)
                    };
                    if (imported || require_complete) && expected_bound != Some(cout_net) {
                        bail!(
                            "agrv2k: {} carry closure lacks its exact routed PIP for net '{}'",
                            phase,
                            ctx.net_name(cout_net)
                        );
                    }
                    let mut route_pips = 0;
                    for (_, wire) in ctx.net(cout_net).wires.iter() {
                        if wire.pip.is_some() {
                            route_pips += 1;
                            if !self.carry_pip_legal(wire.pip, Some(cout_net)) {
                                bail!(
                                    "agrv2k: {} carry closure rejects extra/wrong PIP on net '{}'",
                                    phase,
                                    ctx.net_name(cout_net)
                                );
                            }
                        }
                    }
                    if (imported || require_complete) && route_pips != 1 {
                        bail!(
                            "agrv2k: {} carry closure requires exactly one routed PIP on net '{}'",
                            phase,
                            ctx.net_name(cout_net)
                        );
                    }
                    links += 1;
                } else if next.is_some() || cin_users != 0 {
                    bail!(
                        "agrv2k: {} carry closure contains an extra cluster successor",
                        phase
                    );
                }
            }
            chains += 1;
        }

        for net in ctx.net_list() {
            let (mut bridge, mut qfb) = (PipId::NONE, PipId::NONE);
            if !self.expected_slice_qfb(Some(net), &mut bridge, &mut qfb) {
                continue;
            }
            let imported = !ctx.net(net).wires.is_empty();
            let qfb_bound = ctx.bound_pip_net(qfb) == Some(net);
            let bridge_bound = ctx.bound_pip_net(bridge) == Some(net);
            if qfb_bound != bridge_bound {
                bail!(
                    "agrv2k: {} slice Q-feedback closure is partial on net '{}'",
                    phase,
                    ctx.net_name(net)
                );
            }
            if self.short_carry_qfb_required(Some(net))
                && (imported || require_complete)
                && (ctx.bound_pip_net(bridge) != Some(net) || ctx.bound_pip_net(qfb) != Some(net))
            {
                bail!(
                    "agrv2k: {} carry Q-feedback closure is incomplete on net '{}'",
                    phase,
                    ctx.net_name(net)
                );
            }
            if self.short_carry_qfb_required(Some(net)) {
                feedbacks += 1;
            }
        }
        for i in 0..ctx.dev.pips.len() as u32 {
            let pip = PipId(i);
            if let Some(bound) = ctx.bound_pip_net(pip)
                && !self.carry_pip_legal(pip, Some(bound))
            {
                bail!(
                    "agrv2k: {} carry aggregate audit rejects PIP {} for net '{}'",
                    phase,
                    ctx.pip_name(pip),
                    ctx.net_name(bound)
                );
            }
        }
        if chains != 0 {
            ctx.log.info(format!(
                "agrv2k: {} carry audit verified {} chain(s), {} internal link(s), {} Q-feedback net(s){}",
                phase,
                chains,
                links,
                feedbacks,
                if require_complete { " with routed closure" } else { "" }
            ));
        }
        Ok(())
    }

    /// `audit_special_routes`: refresh lane owners, check every bound pip
    /// against the uarch gate and each active lane's exact closure and root.
    pub fn audit_special_routes(&mut self, phase: &str, require_complete: bool) -> Result<()> {
        if !self.ua.special_routes_enabled {
            return Ok(());
        }
        self.refresh_special_route_owners(false)?;
        let ctx = &self.ctx;
        for i in 0..ctx.dev.pips.len() as u32 {
            let pip = PipId(i);
            if let Some(bound) = ctx.bound_pip_net(pip)
                && !self.ua_check_pip_avail_for_net(pip, Some(bound))
            {
                bail!(
                    "agrv2k: {} typed special-route aggregate audit rejects PIP {}",
                    phase,
                    ctx.pip_name(pip)
                );
            }
        }
        let mut active = 0;
        for lane in &self.ua.special_route_lanes {
            let Some(owner) = lane.owner else { continue };
            active += 1;
            let mut present = 0;
            let start = self.special_lane_start(Some(owner), lane);
            if start < 0 {
                bail!("agrv2k: invalid special-route source presentation");
            }
            let required_pips = lane.pips.len() as i32 - start;
            let imported_route_state = !ctx.net(owner).wires.is_empty();
            for &wire in &lane.wires {
                if ctx.bound_wire_net(wire).is_some_and(|b| b != owner) {
                    bail!(
                        "agrv2k: {} typed lane {} contains a foreign wire binding",
                        phase,
                        lane.index
                    );
                }
            }
            for &pip in &lane.pips[start as usize..] {
                match ctx.bound_pip_net(pip) {
                    Some(b) if b == owner => present += 1,
                    Some(_) => bail!(
                        "agrv2k: {} typed lane {} contains a foreign catalog binding",
                        phase,
                        lane.index
                    ),
                    None => {}
                }
            }
            if (imported_route_state && present != required_pips)
                || (require_complete && present != required_pips)
            {
                bail!(
                    "agrv2k: {} typed lane {} closure is {}/{} PIPs",
                    phase,
                    lane.index,
                    present,
                    required_pips
                );
            }
            if require_complete || present == required_pips {
                let source = lane.wires[start as usize];
                if ctx.bound_wire_net(source) != Some(owner) {
                    bail!(
                        "agrv2k: {} typed lane {} lacks its exact source root",
                        phase,
                        lane.index
                    );
                }
                let mut roots = 0;
                for (&wire, pm) in ctx.net(owner).wires.iter() {
                    if pm.pip.is_none() {
                        roots += 1;
                        if wire != source {
                            bail!(
                                "agrv2k: {} typed lane {} has an extra/wrong route root",
                                phase,
                                lane.index
                            );
                        }
                    }
                }
                if roots != 1 {
                    bail!(
                        "agrv2k: {} typed lane {} must have exactly one route root",
                        phase,
                        lane.index
                    );
                }
            }
        }
        ctx.log.info(format!(
            "agrv2k: {} typed L48 left-output audit verified {} active lane(s){}",
            phase,
            active,
            if require_complete {
                " with full closure"
            } else {
                ""
            }
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;

    fn arch() -> Arch {
        Arch::new([("chipdb", "/nonexistent")], Env::default()).unwrap()
    }

    fn carry_cell(
        arch: &mut Arch,
        profile: &str,
        chain: i64,
        position: i64,
        length: i64,
        role: &str,
    ) -> CellIdx {
        let ctx = &mut arch.ctx;
        let name = ctx.id(&format!("c{chain}_{position}_{length}_{role}_{profile}"));
        let c = ctx.create_cell(name, ids::GENERIC_SLICE);
        let attrs = &mut ctx.cell_mut(c).attrs;
        attrs.insert(ids::AGRV2K_CARRY_SCHEMA, Property::from(1));
        attrs.insert(ids::AGRV2K_CARRY_PROFILE, Property::string(profile));
        attrs.insert(ids::AGRV2K_CARRY_CHAIN, Property::from(chain));
        attrs.insert(ids::AGRV2K_CARRY_POSITION, Property::from(position));
        attrs.insert(ids::AGRV2K_CARRY_LENGTH, Property::from(length));
        attrs.insert(ids::AGRV2K_CARRY_ROLE, Property::string(role));
        c
    }

    #[test]
    fn carry_identity_roles_and_profiles() {
        let mut a = arch();
        let cases = [
            ("SHORT_LOCAL", 0, 0, 2, "SEED", true),
            ("SHORT_LOCAL", 0, 1, 2, "FIRST_TAIL", true),
            ("SHORT_LOCAL", 0, 1, 2, "FIRST", false),
            ("SHORT_LOCAL", 0, 1, 16, "FIRST", true),
            ("SHORT_LOCAL", 0, 1, 17, "FIRST", false),
            ("SHORT_LOCAL", 0, 15, 16, "TAIL", true),
            ("SHORT_LOCAL", 0, 7, 16, "INTERIOR", true),
            ("SHORT_LOCAL", -1, 0, 2, "SEED", false),
            ("LEGACY_25", 1, 24, 25, "TAIL", true),
            ("LEGACY_25", 1, 0, 9, "SEED", false),
            ("X20_DOWNWARD_33", 2, 32, 33, "TAIL", true),
            ("X20_DOWNWARD_33", 2, 0, 25, "SEED", false),
            ("X20_DOWNWARD_33", 2, 33, 33, "TAIL", false),
        ];
        for (profile, chain, position, length, role, valid) in cases {
            let c = carry_cell(&mut a, profile, chain, position, length, role);
            let id = a.carry_identity(Some(c));
            assert!(id.active);
            assert_eq!(id.valid, valid, "{profile} {position}/{length} {role}");
        }
        // The narrow corridor caps SHORT_LOCAL at 9.
        let mut narrow = Arch::new(
            [("chipdb", "/nonexistent")],
            Env::from_vars([("AGRV2K_CARRY_WIDE_CORRIDOR".to_string(), "0".to_string())]),
        )
        .unwrap();
        let c = carry_cell(&mut narrow, "SHORT_LOCAL", 0, 1, 10, "FIRST");
        assert!(!narrow.carry_identity(Some(c)).valid);
        // Partial metadata is active but never valid; none is inactive.
        let c = carry_cell(&mut a, "SHORT_LOCAL", 5, 0, 2, "SEED");
        a.ctx.cell_mut(c).attrs.remove(&ids::AGRV2K_CARRY_ROLE);
        let id = a.carry_identity(Some(c));
        assert!(id.active && !id.valid);
        assert!(!a.carry_identity(None).active);
    }

    #[test]
    fn local_input_profiles() {
        let a = arch();
        let mut id = CarryIdentity {
            valid: true,
            profile: "LEGACY_25".into(),
            ..Default::default()
        };
        assert!(a.carry_local_input_profile(&id));
        id.profile = "SHORT_LOCAL".into();
        assert!(!a.carry_local_input_profile(&id));
        id.profile = "X20_DOWNWARD_33".into();
        id.valid = false;
        assert!(!a.carry_local_input_profile(&id));
    }

    #[test]
    fn same_chain_needs_matching_identity() {
        let mut a = arch();
        let x = carry_cell(&mut a, "SHORT_LOCAL", 3, 0, 4, "SEED");
        let y = carry_cell(&mut a, "SHORT_LOCAL", 3, 1, 4, "FIRST");
        let z = carry_cell(&mut a, "SHORT_LOCAL", 4, 1, 4, "FIRST");
        assert!(a.same_carry_chain(Some(x), Some(y)));
        assert!(!a.same_carry_chain(Some(x), Some(z)));
        assert!(!a.same_carry_chain(Some(x), None));
    }

    #[test]
    fn special_routes_disabled_admit_everything() {
        let a = arch();
        assert!(!a.ua.special_routes_enabled);
        assert!(a.special_route_pip_legal(PipId(0), None));
    }

    #[test]
    fn global_clock_pip_ownership() {
        let mut a = arch();
        let (owner, other) = (NetIdx(0), NetIdx(1));
        a.ua.global_clock_protected_pips.insert(5);
        a.ua.global_clock_expected_pips.insert(5);
        a.ua.global_clock_owner = Some(owner);
        // Unprotected pips and the pre-freeze import window are open.
        assert!(a.global_clock_pip_legal(PipId(6), Some(other)));
        assert!(a.global_clock_pip_legal(PipId(5), Some(other)));
        a.ua.global_clock_resources_frozen = true;
        assert!(a.global_clock_pip_legal(PipId(5), Some(owner)));
        assert!(!a.global_clock_pip_legal(PipId(5), Some(other)));
        assert!(!a.global_clock_pip_legal(PipId(5), None));
        a.ua.global_clock_protected_pips.insert(7);
        assert!(!a.global_clock_pip_legal(PipId(7), Some(owner)));
    }
}
