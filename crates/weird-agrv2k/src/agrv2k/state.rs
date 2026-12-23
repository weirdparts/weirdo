//! Every member variable of `struct AgrvImpl` (lines 10382-19432), as the
//! fields of [`Ua`], with the nested types it declares.
//!
//! Type mapping: `CellInfo*`/`NetInfo*` are `CellIdx`/`NetIdx` (`Option` where
//! the C++ may hold `nullptr`); `pool` is [`Pool`], `dict` is [`Dict`],
//! `std::set`/`std::map` are `BTreeSet`/`BTreeMap`, `std::unordered_*` are
//! `HashSet`/`HashMap`. A `mutable` cache is behind a `Mutex` (values `Arc`
//! where the C++ returns a reference into the cache) or a `OnceLock`; never
//! hold one cache's lock while calling something that may take another.
//!
//! Not fields: `wire_by_name`/`bel_by_name` are `ctx.dev.wire_by_name`/
//! `bel_by_name` (the same content); `ViaductHelpers h` is unused by the
//! file beyond `h.init`.

use crate::collections::{Dict, Pool};
use crate::ctx::{BoundingBox, CellIdx, ClusterId, NetIdx};
use crate::device::{BelId, Delay, PipId, WireId};
use crate::id::Id;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::AtomicI8;
use std::sync::{Arc, Mutex, OnceLock};

/// One fixed-source net sharing a hard input's first-hop wire.
#[derive(Clone, Debug)]
pub struct SharedIngressNet {
    #[allow(missing_docs)]
    pub net: NetIdx,
    /// `reachable_from(source)`.
    pub reachable: Arc<HashSet<i32>>,
    /// Wires reachable from the source without passing the shared wire.
    pub avoiding: Pool<i32>,
}

/// A first-hop wire two or more fixed-source nets can reach.
#[derive(Clone, Debug, Default)]
pub struct SharedIngressCheck {
    #[allow(missing_docs)]
    pub wire: WireId,
    #[allow(missing_docs)]
    pub nets: Vec<SharedIngressNet>,
}

/// One row of the typed GCLK0 source catalog (N5.7A).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClockSourceProfile {
    #[allow(missing_docs)]
    pub profile: String,
    #[allow(missing_docs)]
    pub source_class: String,
    #[allow(missing_docs)]
    pub cell_type: String,
    #[allow(missing_docs)]
    pub bel: String,
    #[allow(missing_docs)]
    pub port: String,
    #[allow(missing_docs)]
    pub root_wire: String,
    #[allow(missing_docs)]
    pub entry_src: String,
    #[allow(missing_docs)]
    pub entry_dst: String,
    #[allow(missing_docs)]
    pub rate_policy: String,
    #[allow(missing_docs)]
    pub evidence: String,
    #[allow(missing_docs)]
    pub admitted: bool,
    #[allow(missing_docs)]
    pub bel_id: BelId,
    #[allow(missing_docs)]
    pub root: WireId,
    #[allow(missing_docs)]
    pub entry: PipId,
}

/// The separately owned pad-to-clock-buffer input corridor.
#[derive(Clone, Debug, Default)]
pub struct PinClockEntry {
    pub pips: Vec<PipId>,
    pub wires: HashSet<i32>,
    pub owner: Option<NetIdx>,
    pub prepared: bool,
}

/// One lane of the typed L48 left-output pilot (N5.5).
#[derive(Clone, Debug)]
pub struct SpecialRouteLane {
    #[allow(missing_docs)]
    pub index: i32,
    #[allow(missing_docs)]
    pub available: bool,
    #[allow(missing_docs)]
    pub pin: String,
    #[allow(missing_docs)]
    pub source_bel: String,
    #[allow(missing_docs)]
    pub source_port: String,
    #[allow(missing_docs)]
    pub sink_bel: String,
    #[allow(missing_docs)]
    pub sink_port: String,
    #[allow(missing_docs)]
    pub pips: Vec<PipId>,
    #[allow(missing_docs)]
    pub wires: Vec<WireId>,
    #[allow(missing_docs)]
    pub wire_indices: HashSet<i32>,
    #[allow(missing_docs)]
    pub predecessor_by_dst: HashMap<i32, i32>,
    #[allow(missing_docs)]
    pub owner: Option<NetIdx>,
}

impl Default for SpecialRouteLane {
    fn default() -> Self {
        SpecialRouteLane {
            index: -1,
            available: true,
            pin: String::new(),
            source_bel: String::new(),
            source_port: String::new(),
            sink_bel: String::new(),
            sink_port: String::new(),
            pips: Vec::new(),
            wires: Vec::new(),
            wire_indices: HashSet::new(),
            predecessor_by_dst: HashMap::new(),
            owner: None,
        }
    }
}

/// The one-lane MCU endpoint profile (N5.8A, HWDATA25).
#[derive(Clone, Debug, Default)]
pub struct McuEndpointProfile {
    #[allow(missing_docs)]
    pub loaded: bool,
    #[allow(missing_docs)]
    pub hard_bel: String,
    #[allow(missing_docs)]
    pub source_root: String,
    #[allow(missing_docs)]
    pub first_hop_dst: String,
    #[allow(missing_docs)]
    pub bel: BelId,
    #[allow(missing_docs)]
    pub root: WireId,
    #[allow(missing_docs)]
    pub after_first_hop: WireId,
    #[allow(missing_docs)]
    pub first_hop: PipId,
    #[allow(missing_docs)]
    pub endpoint: Option<CellIdx>,
    #[allow(missing_docs)]
    pub owner: Option<NetIdx>,
}

/// The witnessed wide-MCU placement envelope (`mcu_region_witness.csv`).
#[derive(Clone, Copy, Debug, Default)]
pub struct McuRegionWitness {
    #[allow(missing_docs)]
    pub loaded: bool,
    #[allow(missing_docs)]
    pub min_x: i32,
    #[allow(missing_docs)]
    pub max_x: i32,
    #[allow(missing_docs)]
    pub min_y: i32,
    #[allow(missing_docs)]
    pub max_y: i32,
    #[allow(missing_docs)]
    pub decoded_builds: i32,
    #[allow(missing_docs)]
    pub max_logic_slices: i32,
    #[allow(missing_docs)]
    pub max_occupied_tiles: i32,
    #[allow(missing_docs)]
    pub max_slices_per_tile: i32,
}

/// The witnessed soft-ripple placement envelope (file-scope struct at line
/// 8053, `soft_ripple_region_witness.csv`).
#[derive(Clone, Copy, Debug, Default)]
pub struct SoftRippleRegionWitness {
    #[allow(missing_docs)]
    pub loaded: bool,
    #[allow(missing_docs)]
    pub min_x: i32,
    #[allow(missing_docs)]
    pub max_x: i32,
    #[allow(missing_docs)]
    pub min_y: i32,
    #[allow(missing_docs)]
    pub max_y: i32,
    #[allow(missing_docs)]
    pub decoded_builds: i32,
    #[allow(missing_docs)]
    pub chain_stages: i32,
    #[allow(missing_docs)]
    pub max_slices_per_tile: i32,
}

/// Cached MCU entry corridor of a cell.
#[derive(Clone, Copy, Debug, Default)]
pub struct McuCorridorBounds {
    #[allow(missing_docs)]
    pub constrained: bool,
    #[allow(missing_docs)]
    pub min_x: i32,
    #[allow(missing_docs)]
    pub min_y: i32,
    #[allow(missing_docs)]
    pub max_y: i32,
}

/// Scratch of `bounded_walk` (`walk_stamp`, `walk_epoch`, `walk_queue`).
#[derive(Clone, Debug, Default)]
pub struct WalkScratch {
    #[allow(missing_docs)]
    pub stamp: Vec<u32>,
    #[allow(missing_docs)]
    pub epoch: u32,
    #[allow(missing_docs)]
    pub queue: Vec<WireId>,
}

/// A BRAM terminal given an identity-buffer bridge.
#[derive(Clone, Copy, Debug)]
pub struct BramAutoBridge {
    #[allow(missing_docs)]
    pub terminal: CellIdx,
    #[allow(missing_docs)]
    pub original: NetIdx,
}

/// A carry cell's typed identity attributes (`carry_identity`).
#[derive(Clone, Debug)]
pub struct CarryIdentity {
    #[allow(missing_docs)]
    pub active: bool,
    #[allow(missing_docs)]
    pub valid: bool,
    #[allow(missing_docs)]
    pub profile: String,
    #[allow(missing_docs)]
    pub role: String,
    #[allow(missing_docs)]
    pub chain: i32,
    #[allow(missing_docs)]
    pub position: i32,
    #[allow(missing_docs)]
    pub length: i32,
}

impl Default for CarryIdentity {
    fn default() -> Self {
        CarryIdentity {
            active: false,
            valid: false,
            profile: String::new(),
            role: String::new(),
            chain: -1,
            position: -1,
            length: -1,
        }
    }
}

/// `AgrvImpl::ControlPlacement`.
pub type ControlPlacement = Vec<(CellIdx, BelId)>;

/// A LUT whose input pins the router may permute.
#[derive(Clone, Copy, Debug, Default)]
pub struct LutSwapCell {
    #[allow(missing_docs)]
    pub cell: Option<CellIdx>,
    #[allow(missing_docs)]
    pub imux: [WireId; 4],
    #[allow(missing_docs)]
    pub pseudo: [WireId; 4],
    #[allow(missing_docs)]
    pub pseudo_pin: [Id; 4],
    /// Connected, swappable logical inputs.
    pub logical_mask: u32,
    /// Physical inputs a swappable input may use.
    pub pool_mask: u32,
}

/// The state of the AGRV2K microarchitecture: `AgrvImpl`'s member variables.
#[derive(Debug, Default)]
pub struct Ua {
    // ---- 10384-10408 ----
    #[allow(missing_docs)]
    pub carry_d_default_high_wires: Pool<WireId>,
    /// Silicon-witnessed (x, y) roots of the widened native short-same-tile
    /// carry profile (`carry_qualified_sites.csv`); empty if the table is absent.
    pub carry_qualified_wide_sites: BTreeSet<(i32, i32)>,
    /// The `-o chipdb=<dir>` directory.
    pub chipdb: String,
    /// The bel of each type with exactly one site; `NONE` for several sites.
    pub unique_bel_by_type: Dict<Id, BelId>,
    #[allow(missing_docs)]
    pub shared_ingress_checks: Vec<SharedIngressCheck>,
    #[allow(missing_docs)]
    pub shared_ingress_by_net: HashMap<NetIdx, Vec<i32>>,

    // ---- typed GCLK0 authority, 10517-10539 ----
    #[allow(missing_docs)]
    pub clock_sources: Vec<ClockSourceProfile>,
    #[allow(missing_docs)]
    pub clock_source_catalog_digest: String,
    #[allow(missing_docs)]
    pub clock_topology_digest: String,
    #[allow(missing_docs)]
    pub global_clock_spine: WireId,
    #[allow(missing_docs)]
    pub global_clock_bram_root: PipId,
    #[allow(missing_docs)]
    pub global_clock_bram_branches: Vec<PipId>,
    #[allow(missing_docs)]
    pub global_clock_leaf_by_bel: HashMap<i32, PipId>,
    #[allow(missing_docs)]
    pub global_clock_protected_pips: HashSet<i32>,
    #[allow(missing_docs)]
    pub global_clock_protected_wires: HashSet<i32>,
    #[allow(missing_docs)]
    pub global_clock_expected_pips: HashSet<i32>,
    #[allow(missing_docs)]
    pub global_clock_expected_wires: HashSet<i32>,
    #[allow(missing_docs)]
    pub global_clock_expected_order: Vec<PipId>,
    #[allow(missing_docs)]
    pub global_clock_owner: Option<NetIdx>,
    /// Experimental Q32 external clock input, independent of the GCLK owner.
    pub pin_clock_entry: Option<PinClockEntry>,
    /// Separately owned PIN5 gate-enable corridor.
    pub pin_enable_entry: Option<PinClockEntry>,
    /// Index into `clock_sources` (the C++ holds a pointer into it).
    pub global_clock_source: Option<usize>,
    /// Keep unconstrained single-tile PIN21 designs on their original tile.
    pub local_pin_clock: bool,
    #[allow(missing_docs)]
    pub global_clock_owner_prepared: bool,
    #[allow(missing_docs)]
    pub global_clock_resources_frozen: bool,

    // ---- typed L48 left-output pilot, 10544-10559 ----
    #[allow(missing_docs)]
    pub special_routes_enabled: bool,
    #[allow(missing_docs)]
    pub special_route_owners_frozen: bool,
    #[allow(missing_docs)]
    pub special_route_digest: String,
    #[allow(missing_docs)]
    pub special_route_lanes: Vec<SpecialRouteLane>,
    #[allow(missing_docs)]
    pub special_route_pip_lane: HashMap<i32, i32>,
    #[allow(missing_docs)]
    pub special_route_wire_lane: HashMap<i32, i32>,

    // ---- MCU endpoint, 10564-10573 ----
    #[allow(missing_docs)]
    pub mcu_endpoint_profile: McuEndpointProfile,
    #[allow(missing_docs)]
    pub mcu_endpoint_owner_frozen: bool,

    // ---- interconnect timing, 10581-10596 ----
    /// `pip_delay_by_index`: every pip's routed delay, indexed by pip (the
    /// C++ map has an entry for every pip).
    pub pip_delay_by_index: Vec<Delay>,
    /// Board-confirmed congestion-marginal pips as (source, destination) wire names.
    pub congestion_marginal_wire_pairs: BTreeSet<(String, String)>,
    #[allow(missing_docs)]
    pub congestion_marginal_penalized: i64,
    /// Lookahead node of each wire, by (tile, wire type); -1 for none.
    pub timing_node_by_wire: Vec<i32>,
    /// Cheapest witnessed pip delay into each node, by predecessor node.
    pub timing_uphill: Vec<HashMap<i32, Delay>>,
    /// Shortest admitted-graph delay `[destination][source]`; read without a
    /// lock by placer and router threads.
    pub timing_distance: Vec<Vec<Delay>>,

    // ---- geometry cache, 10601-10602 ----
    /// `route_escape_boxes` behind `route_escape_mutex`.
    pub route_escape_boxes: Mutex<HashMap<i64, BoundingBox>>,

    // ---- tile graph, 10659-10692 ----
    /// Conducting inter-tile RMUX->RMUX tile graph, by `tkey`.
    pub tile_adj: HashMap<i32, HashSet<i32>>,
    /// Tile keys that carry `GENERIC_SLICE` bels.
    pub slice_tiles: BTreeSet<i32>,
    /// The ALTA_BRAM9K bel's tile key, -1 if none.
    pub bram_xy: i32,
    /// The slice tile beside the BRAM its address/data pips reach through, -1 if none.
    pub bram_approach: i32,
    #[allow(missing_docs)]
    pub mcu_region_witness: McuRegionWitness,
    #[allow(missing_docs)]
    pub soft_ripple_region_witness: SoftRippleRegionWitness,
    /// K-hop directed conducting closure (`AGRV2K_CONDPAIR_HOPS` > 1).
    pub tile_reach: HashMap<i32, HashSet<i32>>,
    #[allow(missing_docs)]
    pub downhill_reach: Mutex<HashMap<i32, Arc<HashSet<i32>>>>,
    #[allow(missing_docs)]
    pub local_output_reach: Mutex<HashMap<i32, Arc<HashSet<i32>>>>,
    #[allow(missing_docs)]
    pub broad_output_roots: Mutex<HashSet<i32>>,
    #[allow(missing_docs)]
    pub local_input_reach: Mutex<HashMap<i32, Arc<HashSet<i32>>>>,
    #[allow(missing_docs)]
    pub broad_input_roots: Mutex<HashSet<i32>>,
    /// `walk_stamp`, `walk_epoch`, `walk_queue`.
    pub walk: Mutex<WalkScratch>,
    #[allow(missing_docs)]
    pub uphill_reach: Mutex<HashMap<i32, Arc<HashSet<i32>>>>,
    #[allow(missing_docs)]
    pub first_slice_tiles: Mutex<HashMap<i32, Arc<BTreeSet<i32>>>>,
    #[allow(missing_docs)]
    pub mcu_corridor_bounds: Mutex<HashMap<CellIdx, McuCorridorBounds>>,
    /// Exact output reach as a bitset per source (`AGRV2K_REACH_EXACT`).
    pub exact_output_reach: Mutex<HashMap<i32, Arc<Vec<bool>>>>,
    /// `carry_reserved_bels`, filled on first use (`carry_reserved_ready`).
    pub carry_reserved_bels: OnceLock<HashSet<i32>>,
    /// `region_bels`, filled on first use (`region_bels_ready`).
    pub region_bels: OnceLock<HashSet<i32>>,

    // ---- BRAM bridges, 11882-12050 ----
    #[allow(missing_docs)]
    pub bram_auto_bridges: Vec<BramAutoBridge>,
    #[allow(missing_docs)]
    pub bram_entry_possible_inputs: HashMap<NetIdx, HashSet<i32>>,
    #[allow(missing_docs)]
    pub bram_direct_d_bridges: Vec<(CellIdx, NetIdx)>,

    // ---- cluster placement, 17589-17590 ----
    /// Immutable after prePlace; placement callbacks may run in parallel.
    pub control_placements: BTreeMap<ClusterId, BTreeMap<i32, ControlPlacement>>,

    // ---- router-chosen LUT input pins, 18366-18378 ----
    #[allow(missing_docs)]
    pub lut_swap_cells: Vec<LutSwapCell>,
    /// Indexed by `pip.index - lut_swap_first_pip`.
    pub lut_swap_pip_allowed: Vec<u8>,
    #[allow(missing_docs)]
    pub lut_swap_first_pip: i32,
    #[allow(missing_docs)]
    pub lut_swap_active: bool,

    // ---- OMUX presentation-bridge memo, 18926-18928 ----
    /// `omux_bridge_memo` sized once (`omux_bridge_memo_once`,
    /// `omux_bridge_memo_size` is the slice length).
    pub omux_bridge_memo: OnceLock<Box<[AtomicI8]>>,

    /// Switches read on placer/router hot paths, captured at `Arch::new`.
    pub hot: super::HotSwitches,

    // ---- file-scope global, 8679 ----
    /// `g_wire_external_feed`: wires fed by some non-OMUX source, filled by load_db.
    pub wire_external_feed: Vec<u8>,
}

impl Ua {
    /// The state `AgrvImpl`'s constructor leaves, before `init`.
    pub fn new(chipdb: String) -> Self {
        Ua {
            chipdb,
            bram_xy: -1,
            bram_approach: -1,
            lut_swap_first_pip: -1,
            ..Default::default()
        }
    }
}
