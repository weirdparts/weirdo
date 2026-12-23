//! The design being placed and routed, bound onto the device, with nextpnr's
//! `Context` semantics.

use crate::collections::{Dict, IndexedStore};
use crate::delay::{
    CellTiming, ClockEdge, DelayPair, DelayQuad, TimingClockingInfo, TimingPortClass,
};
use crate::device::{BelId, Delay, Device, Loc, PipId, PortType, WireId};
use crate::env::Env;
use crate::id::{Id, Interner};
use crate::log::Log;
use crate::property::Property;
use crate::rng::DeterministicRng;
use anyhow::{Result, anyhow};
use std::collections::HashSet;

/// A cluster, named by its root cell as in nextpnr (`ClusterId` is the root's `IdString`).
pub type ClusterId = CellIdx;

/// A cell, by arena index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CellIdx(pub u32);

/// A net, by arena index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NetIdx(pub u32);

/// A region, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RegionIdx(pub u32);

/// How firmly something is placed or routed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum Strength {
    #[default]
    #[allow(missing_docs)]
    None = 0,
    #[allow(missing_docs)]
    Weak = 1,
    #[allow(missing_docs)]
    Strong = 2,
    #[allow(missing_docs)]
    Placer = 3,
    #[allow(missing_docs)]
    Fixed = 4,
    #[allow(missing_docs)]
    Locked = 5,
    #[allow(missing_docs)]
    User = 6,
}

impl Strength {
    /// From nextpnr's integer.
    pub fn from_i64(v: i64) -> Self {
        match v {
            1 => Strength::Weak,
            2 => Strength::Strong,
            3 => Strength::Placer,
            4 => Strength::Fixed,
            5 => Strength::Locked,
            6 => Strength::User,
            _ => Strength::None,
        }
    }
}

/// A cell port.
#[derive(Clone, Debug)]
pub struct Port {
    #[allow(missing_docs)]
    pub name: Id,
    #[allow(missing_docs)]
    pub dir: PortType,
    #[allow(missing_docs)]
    pub net: Option<NetIdx>,
    /// Slot in the net's users, for inputs.
    pub user_idx: Option<usize>,
}

/// A cell and port.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PortRef {
    #[allow(missing_docs)]
    pub cell: CellIdx,
    #[allow(missing_docs)]
    pub port: Id,
}

/// A wire's binding within a net.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipMap {
    /// The pip driving the wire, `NONE` at the source.
    pub pip: PipId,
    #[allow(missing_docs)]
    pub strength: Strength,
}

/// A cell.
#[derive(Clone, Debug)]
pub struct Cell {
    #[allow(missing_docs)]
    pub name: Id,
    #[allow(missing_docs)]
    pub ty: Id,
    #[allow(missing_docs)]
    pub hierpath: Id,
    #[allow(missing_docs)]
    pub ports: Dict<Id, Port>,
    #[allow(missing_docs)]
    pub attrs: Dict<Id, Property>,
    #[allow(missing_docs)]
    pub params: Dict<Id, Property>,
    #[allow(missing_docs)]
    pub bel: BelId,
    #[allow(missing_docs)]
    pub bel_strength: Strength,
    /// The cluster root, if clustered (a root names itself).
    pub cluster: Option<CellIdx>,
    /// On a cluster root: the other cells of the cluster (nextpnr's `BaseClusterInfo`).
    pub constr_children: Vec<CellIdx>,
    /// Offset from the root: this.x - root.x.
    pub constr_x: i32,
    /// Offset from the root: this.y - root.y.
    pub constr_y: i32,
    /// Offset from the root in z, or the absolute z with `constr_abs_z`.
    pub constr_z: i32,
    /// Whether `constr_z` is absolute.
    pub constr_abs_z: bool,
    #[allow(missing_docs)]
    pub region: Option<RegionIdx>,
    /// Free for algorithms.
    pub udata: i32,
    /// nextpnr's `bel_pins`: the bel pins a cell port maps to. A port absent
    /// here maps to the bel pin of its own name (`assignArchInfo`'s default).
    pub bel_pins: Dict<Id, Vec<Id>>,
}

impl Cell {
    /// The net on `port`.
    pub fn port_net(&self, port: Id) -> Option<NetIdx> {
        self.ports.get(&port).and_then(|p| p.net)
    }
}

/// A net.
#[derive(Clone, Debug)]
pub struct Net {
    #[allow(missing_docs)]
    pub name: Id,
    #[allow(missing_docs)]
    pub hierpath: Id,
    #[allow(missing_docs)]
    pub driver: Option<PortRef>,
    #[allow(missing_docs)]
    pub users: IndexedStore<PortRef>,
    #[allow(missing_docs)]
    pub attrs: Dict<Id, Property>,
    /// Routed wires and the pip driving each.
    pub wires: Dict<WireId, PipMap>,
    /// Clock period, if constrained.
    pub clock_period: Option<Delay>,
    #[allow(missing_docs)]
    pub region: Option<RegionIdx>,
    /// Free for algorithms.
    pub udata: i32,
    /// Names this net was imported under.
    pub aliases: Vec<Id>,
    /// The constant this net carries (`GND`/`VCC`-like), or `Id::NONE`.
    pub constant_value: Id,
}

/// A module instance flattened into the design, as nextpnr's `HierarchicalCell`.
#[derive(Clone, Debug, Default)]
pub struct HierarchicalCell {
    #[allow(missing_docs)]
    pub name: Id,
    #[allow(missing_docs)]
    pub ty: Id,
    #[allow(missing_docs)]
    pub parent: Id,
    #[allow(missing_docs)]
    pub fullpath: Id,
    /// Name inside the instance to global name.
    pub leaf_cells: Dict<Id, Id>,
    /// Global name to name inside the instance.
    pub leaf_cells_by_gname: Dict<Id, Id>,
    /// Submodule instance name to its path.
    pub hier_cells: Dict<Id, Id>,
    /// Attributes of the instantiating cell.
    pub attrs: Dict<Id, Property>,
}

/// A placement region.
#[derive(Clone, Debug, Default)]
pub struct Region {
    #[allow(missing_docs)]
    pub name: Id,
    #[allow(missing_docs)]
    pub constr_bels: bool,
    #[allow(missing_docs)]
    pub bels: HashSet<BelId>,
}

/// The design on the device.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    #[allow(missing_docs)]
    pub ids: Interner,
    #[allow(missing_docs)]
    pub dev: Device,
    cell_arena: Vec<Option<Cell>>,
    net_arena: Vec<Option<Net>>,
    /// Cells by name, in nextpnr's order.
    pub cells: Dict<Id, CellIdx>,
    /// Nets by name, in nextpnr's order.
    pub nets: Dict<Id, NetIdx>,
    #[allow(missing_docs)]
    pub bel_cell: Vec<Option<CellIdx>>,
    #[allow(missing_docs)]
    pub wire_net: Vec<Option<NetIdx>>,
    #[allow(missing_docs)]
    pub pip_net: Vec<Option<NetIdx>>,
    #[allow(missing_docs)]
    pub regions: Vec<Region>,
    #[allow(missing_docs)]
    pub region_by_name: Dict<Id, RegionIdx>,
    #[allow(missing_docs)]
    pub settings: Dict<Id, Property>,
    #[allow(missing_docs)]
    pub attrs: Dict<Id, Property>,
    /// Target frequency in MHz.
    pub target_freq_mhz: f64,
    /// Top-level ports by (bit) name.
    pub ports: Dict<Id, Port>,
    /// The IO buffer cell created for each top-level port.
    pub port_cells: Dict<Id, CellIdx>,
    /// Every name a net was known by, to its current name.
    pub net_aliases: Dict<Id, Id>,
    /// Flattened module instances by path.
    pub hierarchy: Dict<Id, HierarchicalCell>,
    #[allow(missing_docs)]
    pub top_module: Id,
    /// The shared random number generator, as nextpnr's context holds it.
    pub rng: DeterministicRng,
    /// Cell timing tables by cell name (the generic arch's `cellTiming`).
    pub cell_timing: Dict<Id, CellTiming>,
    /// Messages, nextpnr's `log_info`/`log_warning`.
    pub log: Log,
    /// The environment the build passed, nextpnr's `getenv`.
    pub env: Env,
    /// Counter for unnamed generic cells, `create_generic_cell`'s `auto_idx`.
    pub generic_cell_auto_idx: usize,
    /// nextpnr's `ctx->verbose` (`-v`).
    pub verbose: bool,
    /// nextpnr's `ctx->debug` (`--debug`).
    pub debug: bool,
    /// Give up once this instant passes (the build's attempt timeout); the
    /// placers and the router poll it through [`Ctx::check_deadline`].
    pub deadline: Option<std::time::Instant>,
    /// Set by another thread to stop the run, polled with the deadline.
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

/// The error a run returns when it passed its [`Ctx::deadline`].
#[derive(Clone, Copy, Debug)]
pub struct TimeLimitExceeded;

impl std::fmt::Display for TimeLimitExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("place and route time limit exceeded")
    }
}

impl std::error::Error for TimeLimitExceeded {}

/// The error a run returns when its [`Ctx::cancel`] flag was set.
#[derive(Clone, Copy, Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

impl Ctx {
    /// A context on `dev` with `ids` (the interner that named the device).
    pub fn new(ids: Interner, dev: Device) -> Self {
        let mut ctx = Ctx {
            ids,
            dev,
            ..Default::default()
        };
        ctx.resize_bindings();
        ctx
    }

    /// Fail with [`TimeLimitExceeded`] once the deadline has passed, or with
    /// [`Cancelled`] once the cancel flag is set.
    pub fn check_deadline(&self) -> Result<()> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(Cancelled.into());
        }
        match self.deadline {
            Some(d) if std::time::Instant::now() >= d => Err(TimeLimitExceeded.into()),
            _ => Ok(()),
        }
    }

    /// Grow the binding tables after the device gained objects.
    pub fn resize_bindings(&mut self) {
        self.bel_cell.resize(self.dev.bels.len(), None);
        self.wire_net.resize(self.dev.wires.len(), None);
        self.pip_net.resize(self.dev.pips.len(), None);
    }

    /// Intern a name.
    pub fn id(&mut self, name: &str) -> Id {
        self.ids.intern(name)
    }

    /// The string of a name.
    pub fn s(&self, id: Id) -> &str {
        self.ids.str(id)
    }

    #[allow(missing_docs)]
    pub fn cell(&self, c: CellIdx) -> &Cell {
        self.cell_arena[c.0 as usize].as_ref().expect("dead cell")
    }
    #[allow(missing_docs)]
    pub fn cell_mut(&mut self, c: CellIdx) -> &mut Cell {
        self.cell_arena[c.0 as usize].as_mut().expect("dead cell")
    }
    #[allow(missing_docs)]
    pub fn net(&self, n: NetIdx) -> &Net {
        self.net_arena[n.0 as usize].as_ref().expect("dead net")
    }
    #[allow(missing_docs)]
    pub fn net_mut(&mut self, n: NetIdx) -> &mut Net {
        self.net_arena[n.0 as usize].as_mut().expect("dead net")
    }

    /// The cell named `name`.
    pub fn cell_by_name(&self, name: Id) -> Option<CellIdx> {
        self.cells.get(&name).copied()
    }
    /// The net named `name`.
    pub fn net_by_name(&self, name: Id) -> Option<NetIdx> {
        self.nets.get(&name).copied()
    }

    /// Cells in nextpnr's order.
    pub fn cell_list(&self) -> Vec<CellIdx> {
        self.cells.values().copied().collect()
    }
    /// Nets in nextpnr's order.
    pub fn net_list(&self) -> Vec<NetIdx> {
        self.nets.values().copied().collect()
    }

    /// One more than the highest cell index, for side tables.
    pub fn cell_capacity(&self) -> usize {
        self.cell_arena.len()
    }
    /// One more than the highest net index, for side tables.
    pub fn net_capacity(&self) -> usize {
        self.net_arena.len()
    }

    /// Create a cell; its name must be new (`BaseCtx::createCell`).
    pub fn create_cell(&mut self, name: Id, ty: Id) -> CellIdx {
        assert!(
            !self.cells.contains_key(&name),
            "duplicate cell {}",
            self.s(name)
        );
        let idx = self.new_detached_cell(name, ty);
        self.cells.insert(name, idx);
        idx
    }

    /// A cell that is not yet in `cells`, like nextpnr's
    /// `std::make_unique<CellInfo>`; it can be connected before
    /// [`Ctx::attach_cell`] puts it in the design.
    pub fn new_detached_cell(&mut self, name: Id, ty: Id) -> CellIdx {
        let idx = CellIdx(self.cell_arena.len() as u32);
        self.cell_arena.push(Some(Cell {
            name,
            ty,
            hierpath: Id::NONE,
            ports: Dict::new(),
            attrs: Dict::new(),
            params: Dict::new(),
            bel: BelId::NONE,
            bel_strength: Strength::None,
            cluster: None,
            constr_children: Vec::new(),
            constr_x: 0,
            constr_y: 0,
            constr_z: 0,
            constr_abs_z: false,
            region: None,
            udata: 0,
            bel_pins: Dict::new(),
        }));
        idx
    }

    /// `ctx->cells[cell->name] = std::move(cell)`: put a detached cell in the
    /// design under its name. A cell already of that name is destroyed and the
    /// new one takes its place in iteration order.
    pub fn attach_cell(&mut self, c: CellIdx) {
        let name = self.cell(c).name;
        if let Some(old) = self.cells.insert(name, c)
            && old != c
        {
            self.cell_arena[old.0 as usize] = None;
        }
    }

    /// `ctx->cells.erase(name)`: destroy a cell without nextpnr's or this
    /// crate's connection checks (any net still naming it now dangles, as in C++).
    pub fn erase_cell(&mut self, name: Id) {
        if let Some(c) = self.cells.remove(&name) {
            self.cell_arena[c.0 as usize] = None;
        }
    }

    /// Whether `c` names a live cell (attached or detached).
    pub fn cell_alive(&self, c: CellIdx) -> bool {
        self.cell_arena
            .get(c.0 as usize)
            .is_some_and(Option::is_some)
    }

    /// Create a net; its name must be new (`BaseCtx::createNet`).
    pub fn create_net(&mut self, name: Id) -> NetIdx {
        assert!(
            !self.nets.contains_key(&name),
            "duplicate net {}",
            self.s(name)
        );
        assert!(
            !self.net_aliases.contains_key(&name),
            "net name {} is an alias",
            self.s(name)
        );
        self.net_aliases.insert(name, name);
        let idx = self.new_detached_net(name);
        self.nets.insert(name, idx);
        idx
    }

    /// A net that is not yet in `nets` (`std::make_unique<NetInfo>`).
    pub fn new_detached_net(&mut self, name: Id) -> NetIdx {
        let idx = NetIdx(self.net_arena.len() as u32);
        self.net_arena.push(Some(Net {
            name,
            hierpath: Id::NONE,
            driver: None,
            users: IndexedStore::default(),
            attrs: Dict::new(),
            wires: Dict::new(),
            clock_period: None,
            region: None,
            udata: 0,
            aliases: Vec::new(),
            constant_value: Id::NONE,
        }));
        idx
    }

    /// `ctx->nets[net->name] = std::move(net)`, as [`Ctx::attach_cell`].
    pub fn attach_net(&mut self, n: NetIdx) {
        let name = self.net(n).name;
        if let Some(old) = self.nets.insert(name, n)
            && old != n
        {
            self.net_arena[old.0 as usize] = None;
        }
    }

    /// `ctx->nets.erase(name)`, without checks, as [`Ctx::erase_cell`].
    pub fn erase_net(&mut self, name: Id) {
        if let Some(n) = self.nets.remove(&name) {
            self.net_arena[n.0 as usize] = None;
        }
    }

    /// Whether `n` names a live net (attached or detached).
    pub fn net_alive(&self, n: NetIdx) -> bool {
        self.net_arena
            .get(n.0 as usize)
            .is_some_and(Option::is_some)
    }

    /// Remove a cell; it must have no connections or placement.
    pub fn remove_cell(&mut self, c: CellIdx) {
        let cell = self.cell(c);
        assert!(cell.bel.is_none(), "removing a placed cell");
        assert!(
            cell.ports.values().all(|p| p.net.is_none()),
            "removing a connected cell"
        );
        let name = cell.name;
        self.cells.remove(&name);
        self.cell_arena[c.0 as usize] = None;
    }

    /// Remove a net; it must have no connections or routing.
    pub fn remove_net(&mut self, n: NetIdx) {
        let net = self.net(n);
        assert!(
            net.driver.is_none() && net.users.is_empty(),
            "removing a connected net"
        );
        assert!(net.wires.is_empty(), "removing a routed net");
        let name = net.name;
        self.nets.remove(&name);
        self.net_arena[n.0 as usize] = None;
    }

    /// Drop a net from the design without touching its connections, for
    /// merging nets whose ports have already been moved.
    pub(crate) fn forget_net(&mut self, n: NetIdx) {
        let name = self.net(n).name;
        self.nets.remove(&name);
        self.net_arena[n.0 as usize] = None;
    }

    /// Rename a net.
    pub fn rename_net(&mut self, n: NetIdx, new_name: Id) {
        assert!(!self.nets.contains_key(&new_name));
        let old = self.net(n).name;
        self.nets.insert(new_name, n);
        self.nets.remove(&old);
        self.net_mut(n).name = new_name;
    }

    /// Add a port to a cell.
    pub fn add_port(&mut self, c: CellIdx, name: Id, dir: PortType) {
        let port = self.cell_mut(c).ports.entry_or_default_with(name, dir);
        port.dir = dir;
    }

    /// Connect `port` of `c` to `net`.
    pub fn connect_port(&mut self, c: CellIdx, port: Id, net: NetIdx) {
        let dir = {
            let p = self
                .cell(c)
                .ports
                .get(&port)
                .expect("connecting a missing port");
            assert!(p.net.is_none(), "port already connected");
            p.dir
        };
        let user_idx = match dir {
            PortType::Out => {
                let n = self.net_mut(net);
                assert!(n.driver.is_none(), "net already driven");
                n.driver = Some(PortRef { cell: c, port });
                None
            }
            PortType::In | PortType::Inout => {
                Some(self.net_mut(net).users.add(PortRef { cell: c, port }))
            }
        };
        let p = self.cell_mut(c).ports.get_mut(&port).unwrap();
        p.net = Some(net);
        p.user_idx = user_idx;
    }

    /// Disconnect `port` of `c`.
    pub fn disconnect_port(&mut self, c: CellIdx, port: Id) {
        let Some(p) = self.cell(c).ports.get(&port) else {
            return;
        };
        let (Some(net), user_idx) = (p.net, p.user_idx) else {
            return;
        };
        let n = self.net_mut(net);
        if let Some(u) = user_idx {
            n.users.remove(u);
        }
        if n.driver == Some(PortRef { cell: c, port }) {
            n.driver = None;
        }
        let p = self.cell_mut(c).ports.get_mut(&port).unwrap();
        p.net = None;
        p.user_idx = None;
    }

    /// Move a connection from `port` of `c` to `other_port` of `other`.
    pub fn move_port_to(&mut self, c: CellIdx, port: Id, other: CellIdx, other_port: Id) {
        let Some(old) = self.cell(c).ports.get(&port).cloned() else {
            return;
        };
        if !self.cell(other).ports.contains_key(&other_port) {
            self.add_port(other, other_port, old.dir);
        }
        assert_eq!(
            self.cell(other).ports.get(&other_port).unwrap().dir,
            old.dir
        );
        {
            let rep = self.cell_mut(other).ports.get_mut(&other_port).unwrap();
            rep.net = old.net;
            rep.user_idx = old.user_idx;
        }
        {
            let p = self.cell_mut(c).ports.get_mut(&port).unwrap();
            p.net = None;
            p.user_idx = None;
        }
        if let Some(net) = old.net {
            match old.dir {
                PortType::Out => {
                    self.net_mut(net).driver = Some(PortRef {
                        cell: other,
                        port: other_port,
                    })
                }
                PortType::In => {
                    let u = self
                        .net_mut(net)
                        .users
                        .get_mut(old.user_idx.unwrap())
                        .unwrap();
                    *u = PortRef {
                        cell: other,
                        port: other_port,
                    };
                }
                PortType::Inout => panic!("moving an inout port"),
            }
        }
    }

    /// Rename a port of `c`.
    pub fn rename_port(&mut self, c: CellIdx, old: Id, new: Id) {
        let Some(mut p) = self.cell(c).ports.get(&old).cloned() else {
            return;
        };
        if let Some(net) = p.net {
            let n = self.net_mut(net);
            if n.driver == Some(PortRef { cell: c, port: old }) {
                n.driver = Some(PortRef { cell: c, port: new });
            }
            if let Some(u) = p.user_idx {
                n.users.get_mut(u).unwrap().port = new;
            }
        }
        let cell = self.cell_mut(c);
        cell.ports.remove(&old);
        p.name = new;
        cell.ports.insert(new, p);
    }

    /// The net on `port` of `c`.
    pub fn port_net(&self, c: CellIdx, port: Id) -> Option<NetIdx> {
        self.cell(c).port_net(port)
    }

    /// Place `c` on `bel`.
    pub fn bind_bel(&mut self, bel: BelId, c: CellIdx, strength: Strength) {
        self.bel_cell[bel.index()] = Some(c);
        let cell = self.cell_mut(c);
        cell.bel = bel;
        cell.bel_strength = strength;
    }

    /// Unplace the cell on `bel`.
    pub fn unbind_bel(&mut self, bel: BelId) {
        let c = self.bel_cell[bel.index()]
            .take()
            .expect("unbinding an empty bel");
        let cell = self.cell_mut(c);
        cell.bel = BelId::NONE;
        cell.bel_strength = Strength::None;
    }

    /// The cell on `bel`.
    pub fn bound_bel_cell(&self, bel: BelId) -> Option<CellIdx> {
        self.bel_cell[bel.index()]
    }

    /// Bind `wire` to `net` as a source.
    pub fn bind_wire(&mut self, wire: WireId, net: NetIdx, strength: Strength) {
        self.wire_net[wire.index()] = Some(net);
        self.net_mut(net).wires.insert(
            wire,
            PipMap {
                pip: PipId::NONE,
                strength,
            },
        );
    }

    /// Unbind `wire` and the pip driving it.
    pub fn unbind_wire(&mut self, wire: WireId) {
        let net = self.wire_net[wire.index()].expect("unbinding a free wire");
        let pip = self
            .net(net)
            .wires
            .get(&wire)
            .expect("wire missing from net")
            .pip;
        if pip.is_some() {
            self.pip_net[pip.index()] = None;
        }
        self.net_mut(net).wires.remove(&wire);
        self.wire_net[wire.index()] = None;
    }

    /// Bind `pip` and its destination wire to `net`.
    pub fn bind_pip(&mut self, pip: PipId, net: NetIdx, strength: Strength) {
        let wire = self.dev.pip(pip).dst;
        self.pip_net[pip.index()] = Some(net);
        self.wire_net[wire.index()] = Some(net);
        self.net_mut(net)
            .wires
            .insert(wire, PipMap { pip, strength });
    }

    /// Unbind `pip` and its destination wire.
    pub fn unbind_pip(&mut self, pip: PipId) {
        let wire = self.dev.pip(pip).dst;
        let net = self.wire_net[wire.index()].expect("unbinding a free pip");
        self.net_mut(net).wires.remove(&wire);
        self.pip_net[pip.index()] = None;
        self.wire_net[wire.index()] = None;
    }

    /// Unbind every wire of `net`.
    pub fn ripup_net(&mut self, net: NetIdx) {
        let wires: Vec<WireId> = self.net(net).wires.keys().copied().collect();
        for w in wires {
            self.unbind_wire(w);
        }
    }

    /// The net on `wire`.
    pub fn bound_wire_net(&self, wire: WireId) -> Option<NetIdx> {
        self.wire_net[wire.index()]
    }
    /// The net on `pip`.
    pub fn bound_pip_net(&self, pip: PipId) -> Option<NetIdx> {
        self.pip_net[pip.index()]
    }

    /// The location of `bel`.
    pub fn bel_location(&self, bel: BelId) -> Loc {
        self.dev.bel(bel).loc
    }

    /// Name of a bel, wire or pip, or of a cell or net, for messages.
    pub fn bel_name(&self, bel: BelId) -> &str {
        self.s(self.dev.bel(bel).name)
    }
    #[allow(missing_docs)]
    pub fn wire_name(&self, wire: WireId) -> &str {
        self.s(self.dev.wire(wire).name)
    }
    #[allow(missing_docs)]
    pub fn pip_name(&self, pip: PipId) -> &str {
        self.s(self.dev.pip(pip).name)
    }
    #[allow(missing_docs)]
    pub fn cell_name(&self, c: CellIdx) -> &str {
        self.s(self.cell(c).name)
    }
    #[allow(missing_docs)]
    pub fn net_name(&self, n: NetIdx) -> &str {
        self.s(self.net(n).name)
    }

    /// The source wire of `net`: its driver's bel pin.
    pub fn net_source_wire(&self, net: NetIdx) -> WireId {
        match self.net(net).driver {
            Some(d) if self.cell(d.cell).bel.is_some() => {
                self.dev.bel_pin_wire(self.cell(d.cell).bel, d.port)
            }
            _ => WireId::NONE,
        }
    }

    /// The sink wire of a user port (`getNetinfoSinkWire(net, user, 0)`):
    /// the wire of the first bel pin the port maps to.
    pub fn net_sink_wire(&self, user: PortRef) -> WireId {
        let bel = self.cell(user.cell).bel;
        if bel.is_none() {
            return WireId::NONE;
        }
        match self.cell(user.cell).bel_pins.get(&user.port) {
            Some(pins) => pins
                .first()
                .map_or(WireId::NONE, |&pin| self.dev.bel_pin_wire(bel, pin)),
            None => self.dev.bel_pin_wire(bel, user.port),
        }
    }

    /// A rectangular region over whole tiles.
    pub fn create_rectangular_region(
        &mut self,
        name: Id,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
    ) -> RegionIdx {
        let mut region = Region {
            name,
            constr_bels: true,
            bels: HashSet::new(),
        };
        for x in x0..=x1 {
            for y in y0..=y1 {
                region
                    .bels
                    .extend(self.dev.bels_by_tile(x, y).iter().copied());
            }
        }
        match self.region_by_name.get(&name) {
            Some(&r) => {
                self.regions[r.0 as usize] = region;
                r
            }
            None => {
                let r = RegionIdx(self.regions.len() as u32);
                self.regions.push(region);
                self.region_by_name.insert(name, r);
                r
            }
        }
    }

    /// Whether `bel` satisfies the cell's region.
    pub fn test_region(&self, c: CellIdx, bel: BelId) -> bool {
        match self.cell(c).region {
            None => true,
            Some(r) => {
                let region = &self.regions[r.0 as usize];
                !region.constr_bels || region.bels.contains(&bel)
            }
        }
    }

    /// Mark `port` of cell `cell` as a clock input.
    pub fn add_cell_timing_clock(&mut self, cell: Id, port: Id) {
        let t = self.cell_timing.entry_or_default(cell);
        t.port_classes.insert(port, TimingPortClass::ClockInput);
    }

    /// A combinational arc of `cell`.
    pub fn add_cell_timing_delay(&mut self, cell: Id, from: Id, to: Id, delay: Delay) {
        self.add_cell_timing_delay_min_max(cell, from, to, delay, delay);
    }

    /// A combinational arc of `cell` with distinct bounds.
    pub fn add_cell_timing_delay_min_max(
        &mut self,
        cell: Id,
        from: Id,
        to: Id,
        min: Delay,
        max: Delay,
    ) {
        let t = self.cell_timing.entry_or_default(cell);
        for (port, class) in [
            (from, TimingPortClass::CombInput),
            (to, TimingPortClass::CombOutput),
        ] {
            if t.port_classes.get(&port).copied().unwrap_or_default() == TimingPortClass::Ignore {
                t.port_classes.insert(port, class);
            }
        }
        t.comb_delays
            .insert((from, to), DelayQuad::min_max(min, max));
    }

    /// Setup and hold of `port` against `clock`.
    pub fn add_cell_timing_setup_hold(
        &mut self,
        cell: Id,
        port: Id,
        clock: Id,
        setup: Delay,
        hold: Delay,
    ) {
        let t = self.cell_timing.entry_or_default(cell);
        t.clocking_info
            .entry_or_default(port)
            .push(TimingClockingInfo {
                clock_port: clock,
                edge: ClockEdge::Rising,
                setup: DelayPair::new(setup),
                hold: DelayPair::new(hold),
                clock_to_q: DelayQuad::default(),
                budget: Default::default(),
            });
        t.port_classes.insert(port, TimingPortClass::RegisterInput);
    }

    /// Clock-to-out of `port` from `clock`.
    pub fn add_cell_timing_clock_to_out(&mut self, cell: Id, port: Id, clock: Id, clktoq: Delay) {
        let t = self.cell_timing.entry_or_default(cell);
        t.clocking_info
            .entry_or_default(port)
            .push(TimingClockingInfo {
                clock_port: clock,
                edge: ClockEdge::Rising,
                clock_to_q: DelayQuad::new(clktoq),
                ..Default::default()
            });
        t.port_classes.insert(port, TimingPortClass::RegisterOutput);
    }

    /// Record placement and routing as `NEXTPNR_BEL`, `BEL_STRENGTH` and `ROUTING` attributes.
    pub fn arch_info_to_attributes(&mut self) {
        let bel_id = self.id("BEL");
        let nextpnr_bel = self.id("NEXTPNR_BEL");
        let bel_strength = self.id("BEL_STRENGTH");
        let routing_id = self.id("ROUTING");
        for c in self.cell_list() {
            let (bel, strength) = (self.cell(c).bel, self.cell(c).bel_strength);
            if bel.is_none() {
                continue;
            }
            let name = self.bel_name(bel).to_string();
            let cell = self.cell_mut(c);
            cell.attrs.remove(&bel_id);
            cell.attrs.insert(nextpnr_bel, Property::string(name));
            cell.attrs
                .insert(bel_strength, Property::int(strength as i64, 32));
        }
        for n in self.net_list() {
            let mut routing = String::new();
            for (i, (wire, pm)) in self.net(n).wires.iter().enumerate() {
                if i > 0 {
                    routing.push(';');
                }
                routing.push_str(self.wire_name(*wire));
                routing.push(';');
                if pm.pip.is_some() {
                    routing.push_str(self.pip_name(pm.pip));
                }
                routing.push(';');
                routing.push_str(&(pm.strength as i32).to_string());
            }
            self.net_mut(n)
                .attrs
                .insert(routing_id, Property::string(routing));
        }
    }
}

impl Ctx {
    /// The id of `name` if interned, for `&self` code that cannot intern. A
    /// name never interned names no cell, net, port or attribute.
    pub fn find_id(&self, name: &str) -> Option<Id> {
        self.ids.lookup(name)
    }

    /// `getDelayFromNS`: generic delays are nanoseconds as `f32`.
    pub fn delay_from_ns(&self, ns: f64) -> Delay {
        ns as Delay
    }

    /// `getGridDimX`.
    pub fn grid_dim_x(&self) -> i32 {
        self.dev.grid_x
    }
    /// `getGridDimY`.
    pub fn grid_dim_y(&self) -> i32 {
        self.dev.grid_y
    }

    /// `getBelsByTile`.
    pub fn bels_by_tile(&self, x: i32, y: i32) -> &[BelId] {
        self.dev.bels_by_tile(x, y)
    }

    /// `getPipLocation`.
    pub fn pip_location(&self, pip: PipId) -> Loc {
        self.dev.pip(pip).loc
    }

    /// `getBelByNameStr`, `NONE` if absent. nextpnr asserts on an absent name
    /// (use [`Ctx::bel_by_name_checked`] where the C++ does not test for
    /// `BelId()` right after); a name with the generic delimiter `/` is a
    /// multi-part list there and never matches the flat names.
    pub fn bel_by_name_str(&self, name: &str) -> BelId {
        self.flat_id(name)
            .and_then(|id| self.dev.bel_by_name.get(&id).copied())
            .unwrap_or(BelId::NONE)
    }
    /// `getBelByNameStr`, failing like nextpnr's assertion on an absent name.
    pub fn bel_by_name_checked(&self, name: &str) -> Result<BelId> {
        let bel = self.bel_by_name_str(name);
        if bel.is_none() {
            return Err(anyhow!("no bel named {name}"));
        }
        Ok(bel)
    }
    /// `getWireByName` from a string, `NONE` if absent (as [`Ctx::bel_by_name_str`]).
    pub fn wire_by_name_str(&self, name: &str) -> WireId {
        self.flat_id(name)
            .and_then(|id| self.dev.wire_by_name.get(&id).copied())
            .unwrap_or(WireId::NONE)
    }
    /// `getPipByNameStr`, `NONE` if absent (as [`Ctx::bel_by_name_str`]).
    pub fn pip_by_name_str(&self, name: &str) -> PipId {
        self.flat_id(name)
            .and_then(|id| self.dev.pip_by_name.get(&id).copied())
            .unwrap_or(PipId::NONE)
    }
    /// `getPipByNameStr`, failing like nextpnr's assertion on an absent name.
    pub fn pip_by_name_checked(&self, name: &str) -> Result<PipId> {
        let pip = self.pip_by_name_str(name);
        if pip.is_none() {
            return Err(anyhow!("no pip named {name}"));
        }
        Ok(pip)
    }

    fn flat_id(&self, name: &str) -> Option<Id> {
        if name.is_empty() || name.contains('/') {
            return None;
        }
        self.find_id(name)
    }

    /// `getBelPinWire`, which is a `log_error` in nextpnr for an absent pin
    /// (`dev.bel_pin_wire` returns `NONE` instead).
    pub fn bel_pin_wire_checked(&self, bel: BelId, pin: Id) -> Result<WireId> {
        let wire = self.dev.bel_pin_wire(bel, pin);
        if wire.is_none() {
            return Err(anyhow!(
                "bel '{}' has no pin '{}'",
                self.bel_name(bel),
                self.s(pin)
            ));
        }
        Ok(wire)
    }

    /// `nameOf(cell)`, `""` for none.
    pub fn name_of_cell(&self, c: Option<CellIdx>) -> &str {
        c.map_or("", |c| self.cell_name(c))
    }
    /// `nameOf(net)`, `""` for none.
    pub fn name_of_net(&self, n: Option<NetIdx>) -> &str {
        n.map_or("", |n| self.net_name(n))
    }

    /// `ctx->setting<double>(name)`: a setting parsed as a number; an absent
    /// setting is an error, as in nextpnr.
    pub fn setting_f64(&self, name: &str) -> Result<f64> {
        let p = self
            .find_id(name)
            .and_then(|id| self.settings.get(&id))
            .ok_or_else(|| anyhow!("settings does not exists"))?;
        if p.is_string {
            p.str
                .trim()
                .parse()
                .map_err(|_| anyhow!("bad lexical cast: setting {name} = '{}'", p.str))
        } else {
            Ok(p.intval as f64)
        }
    }

    /// `ViaductAPI::getRouteBoundingBox`: the box spanned by two wires.
    pub fn wire_bounding_box(&self, src: WireId, dst: WireId) -> BoundingBox {
        let (s, d) = (self.dev.wire(src), self.dev.wire(dst));
        BoundingBox {
            x0: s.x.min(d.x),
            y0: s.y.min(d.y),
            x1: s.x.max(d.x),
            y1: s.y.max(d.y),
        }
    }

    /// `getClusterRootCell`: the cell named by the cluster.
    pub fn cluster_root_cell(&self, cluster: ClusterId) -> CellIdx {
        cluster
    }

    /// `getClusterBounds`: the extent of the children's offsets, root included.
    pub fn cluster_bounds(&self, cluster: ClusterId) -> BoundingBox {
        let root = self.cluster_root_cell(cluster);
        let mut b = BoundingBox::default();
        for &child in &self.cell(root).constr_children {
            let c = self.cell(child);
            b.x0 = b.x0.min(c.constr_x);
            b.y0 = b.y0.min(c.constr_y);
            b.x1 = b.x1.max(c.constr_x);
            b.y1 = b.y1.max(c.constr_y);
        }
        b
    }

    /// `getClusterOffset`.
    pub fn cluster_offset(&self, c: CellIdx) -> Loc {
        let cell = self.cell(c);
        Loc::new(cell.constr_x, cell.constr_y, 0)
    }

    /// `CellInfo::getPort`: the net on a port, `None` if absent or unconnected.
    pub fn get_port(&self, c: CellIdx, port: Id) -> Option<NetIdx> {
        self.port_net(c, port)
    }

    /// `CellInfo::addInput`.
    pub fn add_input(&mut self, c: CellIdx, name: Id) {
        self.add_port(c, name, PortType::In);
    }
    /// `CellInfo::addOutput`.
    pub fn add_output(&mut self, c: CellIdx, name: Id) {
        self.add_port(c, name, PortType::Out);
    }
    /// `CellInfo::addInout`.
    pub fn add_inout(&mut self, c: CellIdx, name: Id) {
        self.add_port(c, name, PortType::Inout);
    }

    /// `CellInfo::copyPortTo`.
    pub fn copy_port_to(&mut self, c: CellIdx, port: Id, other: CellIdx, other_port: Id) {
        let Some(p) = self.cell(c).ports.get(&port) else {
            return;
        };
        let (dir, net) = (p.dir, p.net);
        self.add_port(other, other_port, dir);
        if let Some(net) = net {
            self.connect_port(other, other_port, net);
        }
    }
}

/// A rectangle of tiles, inclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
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

trait PortsExt {
    fn entry_or_default_with(&mut self, name: Id, dir: PortType) -> &mut Port;
}

impl PortsExt for Dict<Id, Port> {
    fn entry_or_default_with(&mut self, name: Id, dir: PortType) -> &mut Port {
        if !self.contains_key(&name) {
            self.insert(
                name,
                Port {
                    name,
                    dir,
                    net: None,
                    user_idx: None,
                },
            );
        }
        self.get_mut(&name).unwrap()
    }
}
