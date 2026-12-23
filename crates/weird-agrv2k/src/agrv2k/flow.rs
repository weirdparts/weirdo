//! Slice F3: `AgrvImpl` lines 16529-18603. Fabric AHB control locks, MCU
//! regions, `pack()`, placement feasibility, cluster and control placement,
//! carry preflight, `prePlace`/`postPlace`, tile compaction, required route
//! reservation, LUT pin swap setup and finish.

use super::*;
use crate::ctx::{CellIdx, ClusterId, Ctx, NetIdx, Strength};
use crate::device::{BelId, Loc, PipId, PortType, WireId};
use crate::id::{Id, ids};
use crate::place::{PlacementTimingCost, RefreshPlacementTiming};
use crate::property::Property;
use anyhow::{Result, anyhow, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::io::Write as _;

/// `LUT_INPUTS`.
const LUT_INPUTS: [Id; 4] = [ids::I0, ids::I1, ids::I2, ids::I3];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CompactScore {
    tiles: i32,
    concentration: i64,
    timing: i64,
    wirelength: i64,
}

struct CompactNetCost<'a> {
    nets: &'a [NetIdx],
    wirelength: i64,
    timing: i64,
}

/// One step of a witnessed route table.
#[derive(Clone, Debug)]
struct Edge {
    step: i32,
    src: String,
    dst: String,
}

/// Sort a route table by step (the C++ `std::sort` by `step`).
fn sort_edges(edges: &mut [Edge]) {
    edges.sort_by_key(|e| e.step);
}

/// Whether a sorted table is steps `0..n` with each edge starting where the
/// previous one ended.
fn edges_continuous(edges: &[Edge]) -> bool {
    edges
        .iter()
        .enumerate()
        .all(|(i, e)| e.step == i as i32 && (i == 0 || edges[i - 1].dst == e.src))
}

/// `AgrvImpl::parse_wire`: `"X14Y8_OMUX02"` is tile `"X14Y8"`, resource
/// `"OMUX"`, index 2. `None` without a `_` or without a digit after it.
pub fn parse_wire(w: &str) -> Option<(&str, &str, i32)> {
    let u = w.rfind('_')?;
    let tile = &w[..u];
    let r = &w[u + 1..];
    let i = r.bytes().position(|c| c.is_ascii_digit())?;
    Some((tile, &r[..i], atoi(&r[i..])))
}

/// `std::getline(stream, item, delim)` over a whole string: no item for a
/// trailing delimiter, an empty item for an inner doubled one.
pub(super) fn getline_split(s: &str, delim: char) -> Vec<&str> {
    let mut items: Vec<&str> = s.split(delim).collect();
    if items.last() == Some(&"") {
        items.pop();
    }
    items
}

/// The augmenting-path step of `prepare_control_placements`' slot matching:
/// give member `i` a distinct legal slot, moving earlier members if needed.
fn augment_slot(
    i: usize,
    slots: &[Vec<i32>],
    seen: &mut [bool],
    owner: &mut [i32],
    selected: &mut [i32],
) -> bool {
    for &z in &slots[i] {
        let zu = z as usize;
        if seen[zu] {
            continue;
        }
        seen[zu] = true;
        if owner[zu] == -1 || augment_slot(owner[zu] as usize, slots, seen, owner, selected) {
            owner[zu] = i as i32;
            selected[i] = z;
            return true;
        }
    }
    false
}

/// The tile-move audit's hex spelling of a name.
fn hex_name(s: &str) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(s.len() * 2);
    for c in s.bytes() {
        out.push(DIGITS[(c >> 4) as usize] as char);
        out.push(DIGITS[(c & 15) as usize] as char);
    }
    out
}

/// `ctx->getBels()`.
fn all_bels(ctx: &Ctx) -> impl Iterator<Item = BelId> + use<> {
    (0..ctx.dev.bels.len() as u32).map(BelId)
}

/// `cell->region && cell->region->constr_bels && !cell->region->bels.count(bel)`.
fn region_excludes(ctx: &Ctx, cell: CellIdx, bel: BelId) -> bool {
    !ctx.test_region(cell, bel)
}

mod ahb;
mod compaction;
mod constraints;
mod feasibility;
mod lut_swap;
mod regions;

impl Arch {
    /// `pack()` hook (line 17248): replaces the generic packer.
    pub fn ua_pack(&mut self) -> Result<()> {
        // Replicate the generic arch's built-in pack, which the Viaduct path
        // bypasses. Order matters: constants first, then IO trimming, then
        // LUT(+DFF) fusing and finally standalone FFs.
        reject_unsupported_shared_control_ingress(&self.ctx)?;
        let generated_constants = pack_constants(&mut self.ctx)?;
        pack_bram_trim(&mut self.ctx); // drop a read-only BRAM's don't-care DataInA
        pack_io(&mut self.ctx)?;
        pack_carries(self)?; // dedicated HW carry: fuse AG32_FA(+DFF) -> GENERIC_SLICE keeping CIN/COUT
        pack_lut_ff_broadcast(&mut self.ctx)?;
        pack_lut_lutffs(self)?;
        pack_nonlut_ffs(self)?;
        // After both FF paths, so every lifted enable is visible at once.
        pack_shared_control(&mut self.ctx)?;
        pack_shared_async_clear(&mut self.ctx)?;
        pack_inactive_constant_slice_clocks(&mut self.ctx);
        prune_unused_generated_constants(&mut self.ctx, &generated_constants);
        validate_native_direct_d_pool(&mut self.ctx, false)?;
        pack_mcu_edge(self)?; // bind MCU_DOUT exit cells AFTER fusion
        self.refresh_mcu_endpoint_owner("pack", false, false)?;
        // Reserve the witnessed request-source sites before any ordinary
        // placement can consume one.
        self.bind_fabric_ahb_independent_control_sources()?;
        lock_uart_tx_corridors(self)?; // exact simultaneous hard-UART0/UART1/UART2 data/OE route to PIN_10
        lock_spi0_tx_corridors(self)?; // exact simultaneous SCK/CSN/MOSI data+OE routes
        lock_spi1_tx_corridors(self)?; // independent hard-SPI1 roots to the same L48 pad triplet
        lock_i2c_corridors(self)?; // exact SCL/SDA data+OE+input open-drain composition
        pack_clk(self); // bind the clock input pad to CLKIN
        self.refresh_global_clock_owner("pack", false)?;
        pack_bram_sites(self)?;
        pack_bram_localize_const(&mut self.ctx)?; // per-pin local constants for BRAM control
        self.pack_bram_bridge_terminals()?; // graph-disconnected MCU roots only
        self.pack_bram_direct_d_terminals()?; // separate register placement from shared hard-block ingress
        pack_bram_pin_drivers(self)?; // slot-exact dynamic BRAM ingress on the loaded gated graph
        self.pack_bram_output_reach_bridges()?; // narrow-egress output lanes get a bound identity LUT
        self.pack_analog_output_bridges()?; // right-edge analog outputs get a bound identity LUT
        self.pack_bram_direct_d_entries()?; // preserve all legal direct-D pool source locations
        self.pack_bram_bridge_entries()?; // choose identity input pins after terminal placement
        self.pack_bram_output_bridges()?; // derive output identities from reachability
        // L64 and L100 share the left data lanes, but use their own
        // independent enable and receiver routes instead of L48 link mode.
        let large = self
            .ctx
            .env
            .get("AGRV2K_DEVICE")
            .is_some_and(crate::emit::device::uses_large_package_pads);
        if !large {
            tie_left_link_data_gnd(&mut self.ctx);
        }
        pack_output_pin_drivers(self)?;
        if !large {
            pack_left_oe_quad(self)?;
            pack_left_link_inputs(self)?;
        }
        pack_distribution_root_bels(self)?; // source must exist before route-through prefixes lock
        pack_route_through_bels(self)?; // reserve exact complete-footprint sites first
        self.pack_entry_buffers()?; // vendor-style identity buffer per lane for multi-entry LUTs
        let witness = self.ua.soft_ripple_region_witness;
        pack_shared_fanin_clusters(&mut self.ctx, &witness)?;
        pack_mcu_relative_clusters(&mut self.ctx)?; // movable MCU boundary producer/consumer units
        reject_unbound_shared_controls_before_placement(&self.ctx)?;
        reject_malformed_native_endpoints_before_placement(&self.ctx)?;
        // The anchors must perform their normal reachability checks and set
        // MCU_PINPACKED, but should choose the checkpoint's exact BELs.
        let placement_csv = self.path("placement.csv");
        hint_replay_bels(&mut self.ctx, &placement_csv)?;
        if self.ctx.env.is_set("AGRV2K_REPLAY_BELS_HARD") {
            pack_replay_bels(self, &placement_csv)?;
        }
        self.pack_entry_anchor()?; // anchor direct MCU_DIN consumers first
        // Explicit direct-D BELs are hard architectural constraints.
        pack_direct_d_bels(self)?;
        self.pack_exit_anchor()?; // anchor remaining MCU_DOUT drivers
        pack_input_pin_consumers(self)?; // slot-exact physical input-pad egress
        self.constrain_mcu_regions()?; // native placer only
        if self.ctx.env.is_set("AGRV2K_CLUSTER_MEM_ACK") {
            pack_net_cluster(self, "mem_ack", false);
        }
        if self.ctx.env.is_set("AGRV2K_CLUSTER_RF_READY") {
            pack_net_cluster(self, "rf_ready_debug", false);
        }
        if self.ctx.env.is_set("AGRV2K_CLUSTER_PC2") {
            pack_net_cluster(self, "cpu.wb_ibus_adr[2]", true);
        }
        // An explicit constructive dense placement must run first; otherwise
        // CONDPLACE consumes every free slice.
        pack_dense(self)?; // AGRV2K_DENSE_TILE
        pack_condplace(self)?; // place anything still unbound
        let end_pack_clock_complete = self.global_clock_consumers_placed();
        if end_pack_clock_complete {
            self.refresh_global_clock_resources("end-pack", true)?;
            self.audit_global_clock_routes("end-pack import", false)?;
            self.lock_global_clock_tree("end-pack")?;
        } else {
            // Relative clusters remain unplaced in --pack-only output; their
            // exact leaves do not exist until placement resolves the root.
            self.refresh_global_clock_owner("end-pack deferred", false)?;
            self.ua.global_clock_expected_pips.clear();
            self.ua.global_clock_expected_wires.clear();
            self.ua.global_clock_expected_order.clear();
            self.ua.global_clock_resources_frozen = false;
            self.audit_global_clock_routes("end-pack deferred import", false)?;
            self.ctx
                .log
                .info("agrv2k: end-pack deferred typed GCLK0 leaf closure for unplaced relative cluster(s)");
        }
        self.lock_fabric_ahb_independent_controls()?; // exact eleven-source request-control composition
        self.lock_fabric_ahb_haddr01_hsize_branches()?; // shared retained backbones, exact suffixes
        self.lock_fabric_ahb_haddr2_dynamic()?; // one exact registered address lane
        self.lock_fabric_ahb_haddr29_sram_base()?; // HSEL also presents the 0x20000000 base bit
        self.lock_route_through_inputs()?; // exact final edges before other corridor reservations
        self.reserve_required_routes(false)?; // protect required trees from BRAM corridor allocation
        let entry_inputs = self.ua.bram_entry_possible_inputs.clone();
        lock_bram_portb_corridors(self, &entry_inputs)?; // reserve coherent ingress before router2
        self.lock_registered_mcu_inputs()?; // registered AHB inputs own their D-pin approaches first
        // Regional placement happens inside pack(), so its hard MCU corridors
        // must be allocated here; the analytic fallback leaves them to router2.
        if self.ctx.env.is_set("AGRV2K_CONDPLACE") {
            self.lock_mcu_dout_corridors()?; // reserve simultaneous fabric-to-MCU read-data lanes
        }
        self.lock_dense_mcu_local_arcs()?; // after both corridor allocators
        // Both corridor lockers may re-anchor a cell; verify the complete
        // checkpoint only after those moves.
        pack_replay_bels(self, &placement_csv)?;
        // Imported bindings bypass the router predicate: audit them now.
        self.audit_carry_routes("end-pack", false)?;
        self.audit_special_routes("end-pack", false)?;
        self.audit_global_clock_routes("end-pack", end_pack_clock_complete)?;
        self.audit_mcu_endpoint_routes("end-pack", false)?;
        // A constant driver whose users packing has since taken away would be
        // dropped by the placer on a random site it never leaves. Only the
        // drivers pack_constants made are packing's to remove; an imported
        // cell of the same name is the design's.
        for name in ["$PACKER_GND", "$PACKER_VCC"] {
            let Some(cell) = self
                .ctx
                .find_id(name)
                .and_then(|id| self.ctx.cell_by_name(id))
            else {
                continue;
            };
            if self.ctx.cell(cell).bel.is_some()
                || !generated_constants.contains(&self.ctx.cell(cell).name)
            {
                continue;
            }
            let net = self.ctx.get_port(cell, ids::F);
            if let Some(n) = net
                && !self.ctx.net(n).users.is_empty()
            {
                continue;
            }
            if let Some(n) = net {
                let net_name = self.ctx.net(n).name;
                self.ctx.erase_net(net_name);
            }
            let cell_name = self.ctx.cell(cell).name;
            self.ctx.erase_cell(cell_name);
            self.ctx
                .log
                .info(format!("agrv2k: removed unused constant driver {name}"));
        }
        add_slice_timing(&mut self.ctx); // cells are final now
        add_lane_timing(&mut self.ctx)?;
        add_io_timing(&mut self.ctx)?;
        Ok(())
    }

    /// `handlesClusterPlacement` hook (line 17592): whether `control_placements`
    /// has the cluster. Immutable after prePlace.
    pub fn ua_handles_cluster_placement(&self, cluster: ClusterId) -> bool {
        self.ua.control_placements.contains_key(&cluster)
    }

    /// `getClusterPlacement` hook (line 17597); `None` is C++ `false`. Never
    /// binds cells: placement callbacks may run in parallel.
    pub fn ua_get_cluster_placement(
        &self,
        cluster: ClusterId,
        root: BelId,
    ) -> Option<ControlPlacement> {
        let group = self.ua.control_placements.get(&cluster)?;
        if root.is_none() {
            return None;
        }
        group.get(&(root.0 as i32)).cloned()
    }

    /// `prePlace()` hook (line 18027).
    pub fn ua_pre_place(&mut self) -> Result<()> {
        self.diagnose_placement_feasibility();
        if self.ctx.source_typed_xbar_enabled() {
            for cell in self.ctx.cell_list() {
                let ci = self.ctx.cell_mut(cell);
                if ci.ty == ids::GENERIC_SLICE && !ci.attrs.contains_key(&ids::AGRV2K_ROUTE_THROUGH)
                {
                    ci.attrs
                        .insert(ids::AGRV2K_SOURCE_TYPED_XBAR, Property::string("1"));
                }
            }
            self.ctx
                .log
                .info("agrv2k: source-typed crossbar output model enabled by default");
        }
        // Essential for --no-pack: establish one exact admitted source and
        // logical owner before any possibly parallel placement callback.
        self.refresh_global_clock_owner("pre-place", false)?;
        self.refresh_mcu_endpoint_owner("pre-place", false, false)?;
        self.prepare_shared_ingress_checks()?;
        self.preflight_carry_graph()?;
        self.prepare_control_placements()?;
        Ok(())
    }

    /// `postPlace()` hook (line 18048).
    pub fn ua_post_place(&mut self) -> Result<()> {
        self.ua_post_place_with_timing(None, None)
    }

    pub(crate) fn ua_post_place_with_timing(
        &mut self,
        timing: Option<&PlacementTimingCost>,
        refresh: Option<&mut RefreshPlacementTiming<'_>>,
    ) -> Result<()> {
        self.audit_tile_move_feasibility()?;
        self.compact_placed_tiles_with_timing(timing, refresh)?;
        self.refresh_mcu_endpoint_owner("post-place", true, false)?;
        self.refresh_global_clock_resources("post-place", true)?;
        self.audit_global_clock_routes("post-place import", false)?;
        self.lock_global_clock_tree("post-place")?;
        self.audit_global_clock_routes("post-place", true)?;
        Ok(())
    }

    /// `reserve_required_routes` (line 18284): import each net's
    /// `AGRV2K_REQUIRED_ROUTE` tree before router2 negotiates unrelated
    /// nets. PLACER strength reserves ownership while letting the owner extend.
    pub fn reserve_required_routes(&mut self, check_placed_driver: bool) -> Result<()> {
        struct RequiredTree {
            net: NetIdx,
            root: WireId,
            pips: Vec<PipId>,
        }
        let attribute = ids::AGRV2K_REQUIRED_ROUTE;
        let any = self
            .ctx
            .net_list()
            .into_iter()
            .any(|n| self.ctx.net(n).attrs.contains_key(&attribute));
        if !any {
            return Ok(());
        }
        // `wires`/`pips` by name are the device's name maps.
        let mut trees: Vec<RequiredTree> = Vec::new();
        let mut owners: BTreeMap<u32, NetIdx> = BTreeMap::new();
        for net in self.ctx.net_list() {
            let Some(attr) = self.ctx.net(net).attrs.get(&attribute) else {
                continue;
            };
            let value = attr.as_string().to_string();
            let fields = getline_split(&value, ';');
            if fields.is_empty() || !fields.len().is_multiple_of(3) {
                bail!(
                    "agrv2k: malformed required route on '{}'",
                    self.ctx.net_name(net)
                );
            }
            let mut tree = RequiredTree {
                net,
                root: WireId::NONE,
                pips: Vec::new(),
            };
            for i in (0..fields.len()).step_by(3) {
                let wire = self.ctx.wire_by_name_str(fields[i]);
                if wire.is_none() {
                    bail!("agrv2k: required route wire '{}' is absent", fields[i]);
                }
                let bound = self.ctx.bound_wire_net(wire);
                let prior = *owners.entry(wire.0).or_insert(net);
                if bound.is_some_and(|b| b != net) || prior != net {
                    bail!(
                        "agrv2k: required route wire '{}' has a foreign owner",
                        fields[i]
                    );
                }
                if fields[i + 1].is_empty() {
                    if tree.root.is_some() {
                        bail!(
                            "agrv2k: required route on '{}' has multiple roots",
                            self.ctx.net_name(net)
                        );
                    }
                    tree.root = wire;
                    continue;
                }
                let pip = self.ctx.pip_by_name_str(fields[i + 1]);
                if pip.is_none()
                    || self.ctx.dev.pip(pip).dst != wire
                    || !self.check_pip_avail_for_net(pip, Some(net))
                {
                    bail!(
                        "agrv2k: required route pip '{}' is absent or unavailable",
                        fields[i + 1]
                    );
                }
                if bound == Some(net) && self.ctx.bound_pip_net(pip) != Some(net) {
                    bail!(
                        "agrv2k: required route changes an existing parent at '{}'",
                        fields[i]
                    );
                }
                tree.pips.push(pip);
            }
            if tree.root.is_none() {
                bail!(
                    "agrv2k: required route on '{}' has no root",
                    self.ctx.net_name(net)
                );
            }
            if check_placed_driver && self.ctx.net_source_wire(net) != tree.root {
                bail!(
                    "agrv2k: required route root on '{}' differs from its placed driver",
                    self.ctx.net_name(net)
                );
            }
            // Order and validate the complete tree before committing any net.
            let mut ordered: Vec<PipId> = Vec::new();
            let mut reached: HashSet<WireId> = HashSet::new();
            reached.insert(tree.root);
            while ordered.len() < tree.pips.len() {
                let mut progress = false;
                for &pip in &tree.pips {
                    let (src, dst) = (self.ctx.dev.pip(pip).src, self.ctx.dev.pip(pip).dst);
                    if !reached.contains(&src) || reached.contains(&dst) {
                        continue;
                    }
                    reached.insert(dst);
                    ordered.push(pip);
                    progress = true;
                }
                if !progress {
                    bail!(
                        "agrv2k: required route on '{}' is disconnected or has multiple parents",
                        self.ctx.net_name(net)
                    );
                }
            }
            tree.pips = ordered;
            trees.push(tree);
        }
        for tree in &trees {
            if self.ctx.bound_wire_net(tree.root).is_none() {
                self.bind_wire(tree.root, tree.net, Strength::Placer)?;
            }
            for &pip in &tree.pips {
                if self.ctx.bound_pip_net(pip) != Some(tree.net) {
                    self.bind_pip(pip, tree.net, Strength::Placer)?;
                }
            }
        }
        self.ctx.log.info(format!(
            "agrv2k: reserved {} required route tree(s) before ordinary routing",
            trees.len()
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_wire_splits_tile_resource_index() {
        assert_eq!(parse_wire("X14Y8_OMUX02"), Some(("X14Y8", "OMUX", 2)));
        assert_eq!(parse_wire("X1Y2_A_RMUX93"), Some(("X1Y2_A", "RMUX", 93)));
        assert_eq!(parse_wire("X14Y8_OMUX"), None);
        assert_eq!(parse_wire("OMUX02"), None);
        assert_eq!(parse_wire("X14Y8_12"), Some(("X14Y8", "", 12)));
    }

    #[test]
    fn getline_split_matches_std_getline() {
        assert_eq!(getline_split("a;;b;", ';'), ["a", "", "b"]);
        assert!(getline_split("", ';').is_empty());
        assert_eq!(getline_split("w;;", ';'), ["w", ""]);
    }

    #[test]
    fn edge_tables_must_be_continuous() {
        let e = |step, src: &str, dst: &str| Edge {
            step,
            src: src.into(),
            dst: dst.into(),
        };
        let mut edges = vec![e(1, "b", "c"), e(0, "a", "b")];
        sort_edges(&mut edges);
        assert!(edges_continuous(&edges));
        assert!(!edges_continuous(&[e(0, "a", "b"), e(1, "x", "c")]));
        assert!(!edges_continuous(&[e(0, "a", "b"), e(2, "b", "c")]));
    }

    #[test]
    fn slot_matching_moves_earlier_members() {
        // Member 0 may use 3 or 5; member 1 only 3: augmenting moves 0 to 5.
        let slots = vec![vec![3, 5], vec![3]];
        let mut owner = vec![-1; 18];
        let mut selected = vec![-1; 2];
        for i in 0..2 {
            let mut seen = vec![false; 18];
            assert!(augment_slot(
                i,
                &slots,
                &mut seen,
                &mut owner,
                &mut selected
            ));
        }
        assert_eq!(selected, [5, 3]);
        // Two members, one slot: the second cannot match.
        let slots = vec![vec![4], vec![4]];
        let mut owner = vec![-1; 18];
        let mut selected = vec![-1; 2];
        let mut seen = vec![false; 18];
        assert!(augment_slot(
            0,
            &slots,
            &mut seen,
            &mut owner,
            &mut selected
        ));
        let mut seen = vec![false; 18];
        assert!(!augment_slot(
            1,
            &slots,
            &mut seen,
            &mut owner,
            &mut selected
        ));
    }

    #[test]
    fn hex_names_are_lowercase_pairs() {
        assert_eq!(hex_name("a/b"), "612f62");
    }
}
