//! nextpnr's `TimingAnalyser` (common/kernel/timing.cc) and its log output
//! (timing_log.cc).

use crate::collections::Dict;
use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef};
use crate::delay::{
    ClockEdge, DelayPair, DelayQuad, TimingClockingInfo, TimingPortClass, cmax, cmin,
};
use crate::device::{Delay, Loc, PortType};
use crate::id::Id;
use crate::route_arch::RouteArch;
use anyhow::{Result, bail};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Analyser options that nextpnr takes from settings or the environment.
#[derive(Clone, Debug, Default)]
pub struct TimingCfg {
    /// `NEXTPNR_CRIT_PERIOD_FRACTION`: when positive, criticality is the
    /// slack relative to `max(worst slack, fraction * period)`. Zero is
    /// upstream behaviour.
    pub crit_period_fraction: f32,
    /// `timing/ignoreLoops`.
    pub ignore_loops: bool,
    /// `--force`: combinational loops warn instead of failing.
    pub force: bool,
    /// `timing/allowFail`: failing Fmax is a warning, not an error.
    pub allow_fail: bool,
}

/// A cell port.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellPortKey {
    #[allow(missing_docs)]
    pub cell: CellIdx,
    #[allow(missing_docs)]
    pub port: Id,
}

impl From<PortRef> for CellPortKey {
    fn from(p: PortRef) -> Self {
        CellPortKey {
            cell: p.cell,
            port: p.port,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ClockDomainKey {
    group: usize,
    clock: Id,
    edge: ClockEdge,
}

impl ClockDomainKey {
    fn is_async(self) -> bool {
        self.clock.is_none()
    }
}

/// A clock and edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ClockEvent {
    #[allow(missing_docs)]
    pub clock: Id,
    #[allow(missing_docs)]
    pub edge: ClockEdge,
}

/// Launch and capture events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ClockPair {
    #[allow(missing_docs)]
    pub start: ClockEvent,
    #[allow(missing_docs)]
    pub end: ClockEvent,
}

/// Kind of a critical-path segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentType {
    #[allow(missing_docs)]
    ClkToClk,
    #[allow(missing_docs)]
    ClkSkew,
    #[allow(missing_docs)]
    ClkToQ,
    #[allow(missing_docs)]
    Source,
    #[allow(missing_docs)]
    Logic,
    #[allow(missing_docs)]
    Routing,
    #[allow(missing_docs)]
    Setup,
    #[allow(missing_docs)]
    Hold,
}

impl SegmentType {
    fn as_str(self) -> &'static str {
        match self {
            SegmentType::ClkToClk => "clk-to-clk",
            SegmentType::ClkSkew => "clk-skew",
            SegmentType::ClkToQ => "clk-to-q",
            SegmentType::Source => "source",
            SegmentType::Logic => "logic",
            SegmentType::Routing => "routing",
            SegmentType::Setup => "setup",
            SegmentType::Hold => "hold",
        }
    }
}

/// One step of a critical path.
#[derive(Clone, Debug)]
pub struct Segment {
    #[allow(missing_docs)]
    pub ty: SegmentType,
    /// Net name (routing only).
    pub net: Id,
    /// Cell name and port.
    pub from: (Id, Id),
    /// Cell name and port.
    pub to: (Id, Id),
    #[allow(missing_docs)]
    pub delay: Delay,
}

/// A reported path.
#[derive(Clone, Debug, Default)]
pub struct CriticalPath {
    #[allow(missing_docs)]
    pub clock_pair: ClockPair,
    #[allow(missing_docs)]
    pub max_delay: Delay,
    #[allow(missing_docs)]
    pub segments: Vec<Segment>,
}

/// Achieved and constrained frequency in MHz.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClockFmax {
    #[allow(missing_docs)]
    pub achieved: f32,
    #[allow(missing_docs)]
    pub constraint: f32,
}

/// nextpnr's `TimingResult` (without detailed net timings).
#[derive(Clone, Debug, Default)]
pub struct TimingResult {
    #[allow(missing_docs)]
    pub clock_fmax: Dict<Id, ClockFmax>,
    #[allow(missing_docs)]
    pub clock_paths: Dict<Id, CriticalPath>,
    #[allow(missing_docs)]
    pub xclock_paths: Vec<CriticalPath>,
    #[allow(missing_docs)]
    pub empty_paths: Dict<Id, ()>,
    /// Endpoint count by slack in ps.
    pub slack_histogram: Dict<i32, u32>,
    #[allow(missing_docs)]
    pub min_delay_violations: Vec<CriticalPath>,
}

#[derive(Clone, Copy, Debug, Default)]
struct ArrivReqTime {
    value: DelayPair,
    bwd_min: Option<u32>,
    bwd_max: Option<u32>,
    path_length: i32,
}

#[derive(Clone, Copy, Debug)]
struct PortDomainPairData {
    setup_slack: Delay,
    hold_slack: Delay,
    max_path_length: i32,
    criticality: f32,
}

impl Default for PortDomainPairData {
    fn default() -> Self {
        PortDomainPairData {
            setup_slack: Delay::MAX,
            hold_slack: Delay::MAX,
            max_path_length: 0,
            criticality: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArcType {
    Combinational,
    Setup,
    Hold,
    ClkToQ,
    Startpoint,
    Endpoint,
}

#[derive(Clone, Copy, Debug)]
struct CellArc {
    ty: ArcType,
    other_port: Id,
    /// Index of `other_port` (combinational arcs).
    other: u32,
    value: DelayQuad,
    edge: ClockEdge,
}

#[derive(Clone, Debug)]
struct PerPort {
    key: CellPortKey,
    ty: PortType,
    net: Option<NetIdx>,
    /// Ports of the net's users (outputs) in user order.
    fanout: Vec<u32>,
    /// Port of the net's driver (inputs).
    driver: Option<u32>,
    arrival: Dict<i32, ArrivReqTime>,
    required: Dict<i32, ArrivReqTime>,
    domain_pairs: Dict<i32, PortDomainPairData>,
    cell_arcs: Vec<CellArc>,
    route_delay: DelayPair,
    worst_crit: f32,
    worst_setup_slack: Delay,
    worst_hold_slack: Delay,
}

#[derive(Clone, Debug)]
struct PerDomain {
    key: ClockDomainKey,
    startpoints: Vec<(u32, Id)>,
    endpoints: Vec<(u32, Id)>,
}

#[derive(Clone, Debug)]
struct PerDomainPair {
    false_path: bool,
    extra_cycles: f32,
    extra_time: Delay,
    launch: i32,
    capture: i32,
    period: DelayPair,
    worst_setup_slack: Delay,
    worst_hold_slack: Delay,
}

/// Static timing analysis with setup and hold, per clock-domain pair.
#[derive(Clone, Debug)]
pub struct TimingAnalyser {
    /// Analyse clock skew between registers.
    pub with_clock_skew: bool,
    /// Skip min-delay (hold) propagation.
    pub setup_only: bool,
    /// Combinational loops were found.
    pub have_loops: bool,
    #[allow(missing_docs)]
    pub updated_domains: bool,
    #[allow(missing_docs)]
    pub cfg: TimingCfg,
    ports: Vec<PerPort>,
    port_index: HashMap<CellPortKey, u32>,
    path_profile: crate::timing_paths::Profile,
    domain_to_id: HashMap<ClockDomainKey, i32>,
    pair_to_id: HashMap<(i32, i32), i32>,
    domains: Vec<PerDomain>,
    domain_pairs: Vec<PerDomainPair>,
    clock_delays: Dict<(Id, Id), Delay>,
    topological_order: Vec<u32>,
    async_clock_id: i32,
    result: TimingResult,
}

/// The default target period in ns: `1e9 / target_freq`.
fn target_period(ctx: &Ctx) -> Delay {
    (1.0e9 / ((ctx.target_freq_mhz * 1e6) as f32) as f64) as f32
}

fn target_mhz(ctx: &Ctx) -> f32 {
    ((ctx.target_freq_mhz * 1e6) as f32) / 1e6
}

fn effective_clock_mhz(ctx: &Ctx, clock: Id, physical_mhz: f32) -> f32 {
    if physical_mhz > 0.0 {
        return physical_mhz;
    }
    ctx.net_by_name(clock)
        .and_then(|n| ctx.net(n).clock_period)
        .map_or_else(|| target_mhz(ctx), |p| 1000.0 / p)
}

fn frequency_weight(target: f32) -> f32 {
    if target > 0.0 { target } else { 1.0 }
}

impl TimingAnalyser {
    /// An analyser with only the asynchronous domain.
    pub fn new(cfg: TimingCfg) -> Self {
        let key = ClockDomainKey {
            group: 0,
            clock: Id::NONE,
            edge: ClockEdge::Rising,
        };
        TimingAnalyser {
            with_clock_skew: false,
            setup_only: false,
            have_loops: false,
            updated_domains: false,
            cfg,
            ports: Vec::new(),
            port_index: HashMap::new(),
            path_profile: Default::default(),
            domain_to_id: HashMap::from([(key, 0)]),
            pair_to_id: HashMap::new(),
            domains: vec![PerDomain {
                key,
                startpoints: Vec::new(),
                endpoints: Vec::new(),
            }],
            domain_pairs: Vec::new(),
            clock_delays: Dict::new(),
            topological_order: Vec::new(),
            async_clock_id: 0,
            result: TimingResult::default(),
        }
    }

    /// Build the timing graph and run a full analysis.
    pub fn setup<A: RouteArch + ?Sized>(
        &mut self,
        arch: &A,
        update_histogram: bool,
        update_crit_paths: bool,
    ) -> Result<()> {
        self.path_profile = crate::timing_paths::Profile::from_context(arch.ctx())?;
        self.init_ports(arch);
        self.get_cell_delays(arch);
        self.topo_sort(arch)?;
        self.setup_port_domains(arch)?;
        self.identify_related_domains(arch);
        self.run(arch, true, update_histogram, update_crit_paths);
        Ok(())
    }

    /// Re-run the analysis, optionally re-reading route delays from the design.
    pub fn run<A: RouteArch + ?Sized>(
        &mut self,
        arch: &A,
        update_route_delays: bool,
        update_histogram: bool,
        update_crit_paths: bool,
    ) {
        self.reset_times();
        if update_route_delays {
            self.get_route_delays(arch);
        }
        self.walk_forward();
        self.walk_backward();
        self.compute_slack();
        self.compute_criticality();
        if update_histogram || update_crit_paths {
            self.result = TimingResult::default();
        }
        if update_histogram {
            self.build_slack_histogram_report(arch.ctx());
        }
        if update_crit_paths {
            self.build_crit_path_reports(arch);
        }
    }

    /// The index of a port, for the `_at` accessors.
    pub fn port_idx(&self, key: CellPortKey) -> Option<u32> {
        self.port_index.get(&key).copied()
    }
    /// Override the routing delay into an input port.
    pub fn set_route_delay(&mut self, key: CellPortKey, value: DelayPair) {
        let i = self.port_index[&key];
        self.ports[i as usize].route_delay = value;
    }
    /// [`Self::set_route_delay`] by index.
    pub fn set_route_delay_at(&mut self, port: u32, value: DelayPair) {
        self.ports[port as usize].route_delay = value;
    }
    /// Worst criticality of a port across domain pairs.
    pub fn get_criticality(&self, key: CellPortKey) -> f32 {
        self.ports[self.port_index[&key] as usize].worst_crit
    }
    /// [`Self::get_criticality`] by index.
    pub fn criticality_at(&self, port: u32) -> f32 {
        self.ports[port as usize].worst_crit
    }
    /// Worst setup slack of a port (period-relative, same-domain pairs).
    pub fn get_setup_slack(&self, key: CellPortKey) -> Delay {
        self.ports[self.port_index[&key] as usize].worst_setup_slack
    }
    /// [`Self::get_setup_slack`] by index.
    pub fn setup_slack_at(&self, port: u32) -> Delay {
        self.ports[port as usize].worst_setup_slack
    }
    /// Worst setup slack over the domain pairs of a port.
    pub fn get_domain_setup_slack(&self, key: CellPortKey) -> Delay {
        let pd = &self.ports[self.port_index[&key] as usize];
        pd.domain_pairs.keys().fold(Delay::MAX, |s, dp| {
            cmin(s, self.domain_pairs[*dp as usize].worst_setup_slack)
        })
    }
    /// Clock-to-clock delays of related clocks.
    pub fn get_clock_delays(&self) -> &Dict<(Id, Id), Delay> {
        &self.clock_delays
    }
    /// The last report.
    pub fn get_timing_result(&self) -> &TimingResult {
        &self.result
    }

    fn idx(&self, cell: CellIdx, port: Id) -> u32 {
        self.port_index[&CellPortKey { cell, port }]
    }

    fn init_ports<A: RouteArch + ?Sized>(&mut self, arch: &A) {
        let ctx = arch.ctx();
        let mut keys: Vec<(Id, Id, CellIdx, PortType, Option<NetIdx>)> = Vec::new();
        for &c in ctx.cells.values() {
            let cell = ctx.cell(c);
            for (&name, port) in cell.ports.iter() {
                keys.push((cell.name, name, c, port.dir, port.net));
            }
        }
        // nextpnr's TopoSort walks a std::map ordered by (cell name, port).
        keys.sort_by_key(|k| (k.0, k.1));
        self.port_index.clear();
        self.ports = keys
            .iter()
            .enumerate()
            .map(|(i, &(_, port, cell, ty, net))| {
                self.port_index.insert(CellPortKey { cell, port }, i as u32);
                PerPort {
                    key: CellPortKey { cell, port },
                    ty,
                    net,
                    fanout: Vec::new(),
                    driver: None,
                    arrival: Dict::new(),
                    required: Dict::new(),
                    domain_pairs: Dict::new(),
                    cell_arcs: Vec::new(),
                    route_delay: DelayPair::new(0.0),
                    worst_crit: 0.0,
                    worst_setup_slack: Delay::MAX,
                    worst_hold_slack: Delay::MAX,
                }
            })
            .collect();
        for i in 0..self.ports.len() {
            let Some(net) = self.ports[i].net else {
                continue;
            };
            let ni = ctx.net(net);
            match self.ports[i].ty {
                PortType::Out => {
                    let fanout = ni
                        .users
                        .iter()
                        .map(|(_, u)| self.idx(u.cell, u.port))
                        .collect();
                    self.ports[i].fanout = fanout;
                }
                _ => {
                    self.ports[i].driver = ni.driver.map(|d| self.idx(d.cell, d.port));
                }
            }
        }
    }

    fn get_cell_delays<A: RouteArch + ?Sized>(&mut self, arch: &A) {
        let ctx = arch.ctx();
        let async_clk = self.domains[self.async_clock_id as usize].key.clock;
        for i in 0..self.ports.len() {
            let key = self.ports[i].key;
            if self.ports[i].net.is_none() {
                continue;
            }
            let ci = ctx.cell(key.cell);
            let name = key.port;
            let mut arcs = Vec::new();
            let (cls, clk_count) = arch.port_timing_class(key.cell, name);
            if matches!(
                cls,
                TimingPortClass::ClockInput | TimingPortClass::GenClock | TimingPortClass::Ignore
            ) {
                self.ports[i].cell_arcs.clear();
                continue;
            }
            let arc = |ty, other_port, other, value, edge| CellArc {
                ty,
                other_port,
                other,
                value,
                edge,
            };
            if self.ports[i].ty == PortType::In {
                if cls == TimingPortClass::RegisterInput {
                    for k in 0..clk_count {
                        let info = arch.port_clocking_info(key.cell, name, k);
                        if !ci.ports.contains_key(&info.clock_port)
                            || clock_net_of(ctx, key.cell, info.clock_port).is_none()
                        {
                            continue;
                        }
                        let s = info.setup.max_delay;
                        let h = info.hold.max_delay;
                        let setup = DelayQuad::min_max(info.setup.min_delay, s);
                        let hold = DelayQuad::min_max(info.hold.min_delay, h);
                        arcs.push(arc(
                            ArcType::Setup,
                            info.clock_port,
                            u32::MAX,
                            setup,
                            info.edge,
                        ));
                        arcs.push(arc(
                            ArcType::Hold,
                            info.clock_port,
                            u32::MAX,
                            hold,
                            info.edge,
                        ));
                    }
                } else if cls == TimingPortClass::Endpoint {
                    arcs.push(arc(
                        ArcType::Endpoint,
                        async_clk,
                        u32::MAX,
                        DelayQuad::default(),
                        ClockEdge::Rising,
                    ));
                }
                for (&other, op) in ci.ports.iter() {
                    if op.net.is_none() || op.dir != PortType::Out {
                        continue;
                    }
                    if let Some(d) = arch.cell_delay(key.cell, name, other) {
                        arcs.push(arc(
                            ArcType::Combinational,
                            other,
                            self.idx(key.cell, other),
                            d,
                            ClockEdge::Rising,
                        ));
                    }
                }
            } else if self.ports[i].ty == PortType::Out {
                if cls == TimingPortClass::RegisterOutput {
                    for k in 0..clk_count {
                        let info = arch.port_clocking_info(key.cell, name, k);
                        if !ci.ports.contains_key(&info.clock_port)
                            || clock_net_of(ctx, key.cell, info.clock_port).is_none()
                        {
                            continue;
                        }
                        arcs.push(arc(
                            ArcType::ClkToQ,
                            info.clock_port,
                            u32::MAX,
                            info.clock_to_q,
                            info.edge,
                        ));
                    }
                } else if cls == TimingPortClass::Startpoint {
                    arcs.push(arc(
                        ArcType::Startpoint,
                        async_clk,
                        u32::MAX,
                        DelayQuad::default(),
                        ClockEdge::Rising,
                    ));
                }
                for (&other, op) in ci.ports.iter() {
                    if op.net.is_none() || op.dir != PortType::In {
                        continue;
                    }
                    if let Some(d) = arch.cell_delay(key.cell, other, name) {
                        arcs.push(arc(
                            ArcType::Combinational,
                            other,
                            self.idx(key.cell, other),
                            d,
                            ClockEdge::Rising,
                        ));
                    }
                }
            }
            self.ports[i].cell_arcs = arcs;
        }
    }

    fn get_route_delays<A: RouteArch + ?Sized>(&mut self, arch: &A) {
        let ctx = arch.ctx();
        for &n in ctx.nets.values() {
            let ni = ctx.net(n);
            let Some(drv) = ni.driver else { continue };
            if ctx.cell(drv.cell).bel.is_none() {
                continue;
            }
            for (_, &usr) in ni.users.iter() {
                if ctx.cell(usr.cell).bel.is_none() {
                    continue;
                }
                let i = self.idx(usr.cell, usr.port);
                self.ports[i as usize].route_delay = DelayPair::new(arch.net_route_delay(n, usr));
            }
        }
    }

    fn topo_sort<A: RouteArch + ?Sized>(&mut self, arch: &A) -> Result<()> {
        let n = self.ports.len();
        let mut preds: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (i, pd) in self.ports.iter().enumerate() {
            match pd.ty {
                PortType::In => {
                    for a in &pd.cell_arcs {
                        if a.ty == ArcType::Combinational {
                            preds[a.other as usize].push(i as u32);
                        }
                    }
                }
                PortType::Out => {
                    for &u in &pd.fanout {
                        preds[u as usize].push(i as u32);
                    }
                }
                PortType::Inout => {}
            }
        }
        for p in &mut preds {
            p.sort_unstable();
            p.dedup();
        }
        let (sorted, loops) = topo_sort(&preds);
        self.have_loops = !loops.is_empty();
        if self.have_loops && !self.cfg.ignore_loops {
            let ctx = arch.ctx();
            arch.log_info(&format!("Found {} combinational loops:\n", loops.len()));
            for (k, l) in loops.iter().enumerate() {
                arch.log_info(&format!("    loop {}:\n", k + 1));
                for &p in l {
                    let key = self.ports[p as usize].key;
                    let net = self.ports[p as usize].net.map_or("", |n| ctx.net_name(n));
                    arch.log_info(&format!(
                        "        {}.{} ({})\n",
                        ctx.cell_name(key.cell),
                        ctx.s(key.port),
                        net
                    ));
                }
            }
            if self.cfg.force {
                arch.log_warning("Timing analysis failed due to combinational loops.\n");
            } else {
                bail!("Timing analysis failed due to combinational loops.");
            }
        }
        self.topological_order = sorted;
        Ok(())
    }

    fn domain_id_for<A: RouteArch + ?Sized>(
        &mut self,
        arch: &A,
        cell: CellIdx,
        clock_port: Id,
        edge: ClockEdge,
    ) -> i32 {
        let ctx = arch.ctx();
        let net = clock_net_of(ctx, cell, clock_port).expect("clocked arc without a clock net");
        let key = ClockDomainKey {
            group: self.path_profile.group(ctx, cell),
            clock: ctx.net(net).name,
            edge,
        };
        let next = self.domains.len() as i32;
        let id = *self.domain_to_id.entry(key).or_insert(next);
        if id == next {
            self.domains.push(PerDomain {
                key,
                startpoints: Vec::new(),
                endpoints: Vec::new(),
            });
        }
        id
    }

    fn domain_pair_id(&mut self, launch: i32, capture: i32) -> i32 {
        let next = self.domain_pairs.len() as i32;
        let id = *self.pair_to_id.entry((launch, capture)).or_insert(next);
        if id == next {
            self.domain_pairs.push(PerDomainPair {
                false_path: false,
                extra_cycles: 0.0,
                extra_time: 0.0,
                launch,
                capture,
                period: DelayPair::new(0.0),
                worst_setup_slack: 0.0,
                worst_hold_slack: 0.0,
            });
        }
        id
    }

    fn copy_domains(&mut self, from: u32, to: u32, backward: bool) {
        let doms: Vec<i32> = if backward {
            self.ports[from as usize].required.keys().copied().collect()
        } else {
            self.ports[from as usize].arrival.keys().copied().collect()
        };
        let t = &mut self.ports[to as usize];
        let target = if backward {
            &mut t.required
        } else {
            &mut t.arrival
        };
        for d in doms {
            if !target.contains_key(&d) {
                target.insert(d, ArrivReqTime::default());
                self.updated_domains = true;
            }
        }
    }

    fn setup_port_domains<A: RouteArch + ?Sized>(&mut self, arch: &A) -> Result<()> {
        for d in &mut self.domains {
            d.startpoints.clear();
            d.endpoints.clear();
        }
        let order = self.topological_order.clone();
        let mut first_iter = true;
        loop {
            self.updated_domains = false;
            for &port in &order {
                let p = port as usize;
                if self.ports[p].ty == PortType::Out {
                    if first_iter {
                        for k in 0..self.ports[p].cell_arcs.len() {
                            let fanin = self.ports[p].cell_arcs[k];
                            let dom = match fanin.ty {
                                ArcType::ClkToQ => self.domain_id_for(
                                    arch,
                                    self.ports[p].key.cell,
                                    fanin.other_port,
                                    fanin.edge,
                                ),
                                ArcType::Startpoint => self.async_clock_id,
                                _ => continue,
                            };
                            self.ports[p].arrival.entry_or_default(dom);
                            self.domains[dom as usize]
                                .startpoints
                                .push((port, fanin.other_port));
                        }
                    }
                    for k in 0..self.ports[p].fanout.len() {
                        let u = self.ports[p].fanout[k];
                        self.copy_domains(port, u, false);
                    }
                } else {
                    for k in 0..self.ports[p].cell_arcs.len() {
                        let fanout = self.ports[p].cell_arcs[k];
                        if fanout.ty == ArcType::Combinational {
                            self.copy_domains(port, fanout.other, false);
                        }
                    }
                }
            }
            for &port in order.iter().rev() {
                let p = port as usize;
                if self.ports[p].ty == PortType::Out {
                    for k in 0..self.ports[p].cell_arcs.len() {
                        let fanin = self.ports[p].cell_arcs[k];
                        if fanin.ty == ArcType::Combinational {
                            self.copy_domains(port, fanin.other, true);
                        }
                    }
                } else {
                    if first_iter {
                        for k in 0..self.ports[p].cell_arcs.len() {
                            let fanout = self.ports[p].cell_arcs[k];
                            let dom = match fanout.ty {
                                ArcType::Setup => self.domain_id_for(
                                    arch,
                                    self.ports[p].key.cell,
                                    fanout.other_port,
                                    fanout.edge,
                                ),
                                ArcType::Endpoint => self.async_clock_id,
                                _ => continue,
                            };
                            self.ports[p].required.entry_or_default(dom);
                            self.domains[dom as usize]
                                .endpoints
                                .push((port, fanout.other_port));
                        }
                    }
                    if let Some(d) = self.ports[p].driver {
                        self.copy_domains(port, d, true);
                    }
                }
            }
            for &port in &order {
                let p = port as usize;
                let arrs: Vec<i32> = self.ports[p].arrival.keys().copied().collect();
                let reqs: Vec<i32> = self.ports[p].required.keys().copied().collect();
                for &a in &arrs {
                    for &r in &reqs {
                        let dp = self.domain_pair_id(a, r);
                        self.ports[p].domain_pairs.entry_or_default(dp);
                    }
                }
            }
            first_iter = false;
            if !(self.have_loops && self.updated_domains) {
                break;
            }
        }
        let ctx = arch.ctx();
        // A logical clock can represent the separate physical system/core rates.
        // A multicycle rule must refer to one unambiguous physical rate at both
        // ends, even when a destination-wide rule already supplies its credit.
        let rates: Vec<BTreeSet<u32>> = if self.path_profile.active() {
            self.domains
                .iter()
                .map(|domain| {
                    let mut rates = BTreeSet::new();
                    for &(port, clock_port) in domain.startpoints.iter().chain(&domain.endpoints) {
                        let key = self.ports[port as usize].key;
                        let (_, count) = arch.port_timing_class(key.cell, key.port);
                        for i in 0..count {
                            let info = arch.port_clocking_info(key.cell, key.port, i);
                            if info.clock_port == clock_port && info.edge == domain.key.edge {
                                rates.insert(
                                    effective_clock_mhz(
                                        ctx,
                                        domain.key.clock,
                                        info.budget.clock_mhz,
                                    )
                                    .to_bits(),
                                );
                            }
                        }
                    }
                    rates
                })
                .collect()
        } else {
            Vec::new()
        };
        for k in 0..self.domain_pairs.len() {
            let dp = self.domain_pairs[k].clone();
            let (l, c) = (
                self.domains[dp.launch as usize].key,
                self.domains[dp.capture as usize].key,
            );
            let rule = self.path_profile.pair(l.group, c.group);
            let (false_path, extra_cycles) = (rule.false_path, rule.extra_cycles);
            self.domain_pairs[k].false_path = false_path;
            self.domain_pairs[k].extra_cycles = extra_cycles;
            if !false_path
                && rule.multicycle
                && (l.clock != c.clock
                    || rates[dp.launch as usize].len() != 1
                    || rates[dp.launch as usize] != rates[dp.capture as usize])
            {
                bail!(
                    "source-specific multicycle timing requires a shared clock at one physical rate; use false_path for asynchronous crossings"
                );
            }
            if l.clock != c.clock {
                continue;
            }
            let mut capture_period = target_period(ctx);
            for &(ep, clk) in &self.domains[dp.capture as usize].endpoints {
                let key = self.ports[ep as usize].key;
                let (_, count) = arch.port_timing_class(key.cell, key.port);
                for i in 0..count {
                    let info = arch.port_clocking_info(key.cell, key.port, i);
                    if info.clock_port == clk && info.budget.clock_mhz > 0.0 {
                        capture_period = 1000.0 / info.budget.clock_mhz;
                        break;
                    }
                }
            }
            if let Some(p) = ctx
                .net_by_name(c.clock)
                .and_then(|n| ctx.net(n).clock_period)
            {
                capture_period = p;
            }
            if rule.multicycle && !false_path {
                let mhz =
                    f32::from_bits(*rates[dp.capture as usize].first().expect("checked rate"));
                if mhz > 0.0 {
                    capture_period = 1000.0 / mhz;
                }
            }
            self.domain_pairs[k].extra_time = capture_period * extra_cycles;
            let mut period = target_period(ctx);
            if let Some(p) = ctx
                .net_by_name(l.clock)
                .and_then(|n| ctx.net(n).clock_period)
            {
                period = p;
            }
            if l.edge != c.edge {
                period /= 2.0;
            }
            self.domain_pairs[k].period = DelayPair::new(period);
        }
        Ok(())
    }

    fn identify_related_domains<A: RouteArch + ?Sized>(&mut self, arch: &A) {
        let ctx = arch.ctx();
        fn find_net_drivers<A: RouteArch + ?Sized>(
            arch: &A,
            net: NetIdx,
            trace: &mut HashSet<Id>,
            drivers: &mut Dict<Id, Delay>,
            acc: Delay,
        ) {
            let ctx = arch.ctx();
            let ni = ctx.net(net);
            let Some(drv) = ni.driver else { return };
            if !trace.insert(ni.name) {
                drivers.insert(ni.name, acc);
                return;
            }
            let cell = ctx.cell(drv.cell);
            if cell.ports.len() == 1 {
                drivers.insert(ni.name, acc);
                return;
            }
            if arch.port_timing_class(drv.cell, drv.port).0 != TimingPortClass::CombOutput {
                drivers.insert(ni.name, acc);
                return;
            }
            let mut upstream = false;
            for (_, pi) in cell.ports.iter() {
                let Some(in_net) = pi.net else { continue };
                if pi.dir != PortType::In
                    || arch.port_timing_class(drv.cell, pi.name).0 != TimingPortClass::CombInput
                {
                    continue;
                }
                let Some(d) = arch.cell_delay(drv.cell, pi.name, drv.port) else {
                    continue;
                };
                find_net_drivers(arch, in_net, trace, drivers, acc + d.max_delay());
                upstream = true;
            }
            if !upstream {
                drivers.insert(ni.name, acc);
            }
        }
        let mut clock_drivers: Dict<Id, Dict<Id, Delay>> = Dict::new();
        for d in &self.domains {
            if d.key.is_async() {
                continue;
            }
            let net = ctx.net_by_name(d.key.clock).expect("clock net");
            if ctx.net(net).driver.is_none() {
                continue;
            }
            let mut drivers = Dict::new();
            find_net_drivers(arch, net, &mut HashSet::new(), &mut drivers, 0.0);
            clock_drivers.insert(d.key.clock, drivers);
        }
        for (c1, d1) in clock_drivers.iter() {
            for (c2, d2) in clock_drivers.iter() {
                if c1 == c2 {
                    continue;
                }
                let common: Vec<Id> = d1.keys().filter(|k| d2.contains_key(k)).copied().collect();
                if common.len() != 1 {
                    continue;
                }
                let delay = d2.get(&common[0]).unwrap() - d1.get(&common[0]).unwrap();
                self.clock_delays.insert((*c1, *c2), delay);
            }
        }
    }

    fn reset_times(&mut self) {
        let init = DelayPair::min_max(Delay::MAX, Delay::MIN);
        for pd in &mut self.ports {
            for (_, t) in pd.arrival.iter_mut().chain(pd.required.iter_mut()) {
                *t = ArrivReqTime {
                    value: init,
                    bwd_min: None,
                    bwd_max: None,
                    path_length: 0,
                };
            }
            for (_, dp) in pd.domain_pairs.iter_mut() {
                *dp = PortDomainPairData::default();
            }
            pd.worst_crit = 0.0;
            pd.worst_setup_slack = Delay::MAX;
            pd.worst_hold_slack = Delay::MAX;
        }
    }

    fn set_arrival_time(
        &mut self,
        target: u32,
        domain: i32,
        arrival: DelayPair,
        path_length: i32,
        prev: Option<u32>,
    ) {
        let setup_only = self.setup_only;
        let arr = self.ports[target as usize]
            .arrival
            .get_mut(&domain)
            .expect("arrival domain");
        if arrival.max_delay > arr.value.max_delay {
            arr.value.max_delay = arrival.max_delay;
            arr.bwd_max = prev;
        }
        if !setup_only && arrival.min_delay < arr.value.min_delay {
            arr.value.min_delay = arrival.min_delay;
            arr.bwd_min = prev;
        }
        arr.path_length = arr.path_length.max(path_length);
    }

    fn set_required_time(
        &mut self,
        target: u32,
        domain: i32,
        required: DelayPair,
        path_length: i32,
        prev: Option<u32>,
    ) {
        let setup_only = self.setup_only;
        let req = self.ports[target as usize]
            .required
            .get_mut(&domain)
            .expect("required domain");
        if required.min_delay < req.value.min_delay {
            req.value.min_delay = required.min_delay;
            req.bwd_min = prev;
        }
        if !setup_only && required.max_delay > req.value.max_delay {
            req.value.max_delay = required.max_delay;
            req.bwd_max = prev;
        }
        req.path_length = req.path_length.max(path_length);
    }

    fn walk_forward(&mut self) {
        for dom_id in 0..self.domains.len() {
            for k in 0..self.domains[dom_id].startpoints.len() {
                let (sp, clk) = self.domains[dom_id].startpoints[k];
                let pd = &self.ports[sp as usize];
                let mut init = DelayPair::new(0.0);
                let mut clock_key = None;
                if !clk.is_none() {
                    for fanin in &pd.cell_arcs {
                        if fanin.ty == ArcType::ClkToQ && fanin.other_port == clk {
                            init += fanin.value.delay_pair();
                            if self.with_clock_skew {
                                init += self.ports
                                    [self.idx(pd.key.cell, fanin.other_port) as usize]
                                    .route_delay;
                            }
                            break;
                        }
                    }
                    clock_key = Some(self.idx(pd.key.cell, clk));
                }
                self.set_arrival_time(sp, dom_id as i32, init, 1, clock_key);
            }
        }
        let mut scratch: Vec<(i32, ArrivReqTime)> = Vec::new();
        for oi in 0..self.topological_order.len() {
            let p = self.topological_order[oi];
            scratch.clear();
            scratch.extend(self.ports[p as usize].arrival.iter().map(|(&d, &t)| (d, t)));
            for &(dom, arr) in &scratch {
                match self.ports[p as usize].ty {
                    PortType::Out => {
                        for k in 0..self.ports[p as usize].fanout.len() {
                            let u = self.ports[p as usize].fanout[k];
                            let next = arr.value + self.ports[u as usize].route_delay;
                            self.set_arrival_time(u, dom, next, arr.path_length, Some(p));
                        }
                    }
                    PortType::In => {
                        for k in 0..self.ports[p as usize].cell_arcs.len() {
                            let a = self.ports[p as usize].cell_arcs[k];
                            if a.ty != ArcType::Combinational {
                                continue;
                            }
                            let next = arr.value + a.value.delay_pair();
                            self.set_arrival_time(a.other, dom, next, arr.path_length + 1, Some(p));
                        }
                    }
                    PortType::Inout => {}
                }
            }
        }
    }

    fn walk_backward(&mut self) {
        for dom_id in 0..self.domains.len() {
            for k in 0..self.domains[dom_id].endpoints.len() {
                let (ep, clk) = self.domains[dom_id].endpoints[k];
                let pd = &self.ports[ep as usize];
                let mut init = DelayPair::new(0.0);
                let mut clock_key = None;
                if !clk.is_none() {
                    for fanin in &pd.cell_arcs {
                        if fanin.ty == ArcType::Setup && fanin.other_port == clk {
                            if self.with_clock_skew {
                                init += self.ports
                                    [self.idx(pd.key.cell, fanin.other_port) as usize]
                                    .route_delay;
                            }
                            init.min_delay -= fanin.value.max_delay();
                        }
                        if fanin.ty == ArcType::Hold && fanin.other_port == clk {
                            init.max_delay += fanin.value.max_delay();
                        }
                    }
                    clock_key = Some(self.idx(pd.key.cell, clk));
                }
                self.set_required_time(ep, dom_id as i32, init, 1, clock_key);
            }
        }
        let mut scratch: Vec<(i32, ArrivReqTime)> = Vec::new();
        for oi in (0..self.topological_order.len()).rev() {
            let p = self.topological_order[oi];
            scratch.clear();
            scratch.extend(
                self.ports[p as usize]
                    .required
                    .iter()
                    .map(|(&d, &t)| (d, t)),
            );
            for &(dom, req) in &scratch {
                match self.ports[p as usize].ty {
                    PortType::In => {
                        if let Some(d) = self.ports[p as usize].driver {
                            let rd = self.ports[p as usize].route_delay.max_delay;
                            self.set_required_time(
                                d,
                                dom,
                                req.value - DelayPair::new(rd),
                                req.path_length,
                                Some(p),
                            );
                        }
                    }
                    PortType::Out => {
                        for k in 0..self.ports[p as usize].cell_arcs.len() {
                            let a = self.ports[p as usize].cell_arcs[k];
                            if a.ty != ArcType::Combinational {
                                continue;
                            }
                            let next = req.value - DelayPair::new(a.value.max_delay());
                            self.set_required_time(
                                a.other,
                                dom,
                                next,
                                req.path_length + 1,
                                Some(p),
                            );
                        }
                    }
                    PortType::Inout => {}
                }
            }
        }
    }

    fn clock_to_clock(&self, launch: Id, capture: Id) -> Option<Delay> {
        self.clock_delays.get(&(launch, capture)).copied()
    }

    fn max_delay_by_domain_pairs<A: RouteArch + ?Sized>(
        &mut self,
        arch: &A,
    ) -> HashMap<i32, (Delay, u32, f32)> {
        let ctx = arch.ctx();
        let mut domain_delay: HashMap<i32, (Delay, u32, f32)> = HashMap::new();
        for capture_id in 0..self.domains.len() as i32 {
            let capture = self.domains[capture_id as usize].key;
            for k in 0..self.domains[capture_id as usize].endpoints.len() {
                let (ep, clock_port) = self.domains[capture_id as usize].endpoints[k];
                let req = self.ports[ep as usize]
                    .required
                    .get(&capture_id)
                    .copied()
                    .expect("endpoint required time");
                let arrs: Vec<(i32, ArrivReqTime)> = self.ports[ep as usize]
                    .arrival
                    .iter()
                    .map(|(&d, &t)| (d, t))
                    .collect();
                for (launch_id, arr) in arrs {
                    // nextpnr reads the launch key from the capture domain here.
                    let launch = self.domains[capture_id as usize].key;
                    let dp = self.domain_pair_id(launch_id, capture_id);
                    if self.domain_pairs[dp as usize].false_path {
                        continue;
                    }
                    let same_clock = capture_id == launch_id
                        || (self.path_profile.active()
                            && self.domains[launch_id as usize].key.clock == capture.clock);
                    let c2c = self.clock_to_clock(launch.clock, capture.clock);
                    let mut delay = arr.value.max_delay - req.value.min_delay + c2c.unwrap_or(0.0);
                    if self.with_clock_skew && !same_clock && c2c.is_none() {
                        let cell = self.ports[ep as usize].key.cell;
                        for fanin in &self.ports[ep as usize].cell_arcs {
                            if fanin.ty == ArcType::Setup {
                                delay += self.ports[self.idx(cell, fanin.other_port) as usize]
                                    .route_delay
                                    .min_delay;
                            }
                        }
                        let crit_path = self.walk_crit_path(arch, dp, ep, true);
                        if let Some(first) = crit_path.last() {
                            let net = ctx
                                .port_net(first.cell, first.port)
                                .expect("path input has a net");
                            if let Some(sp) = ctx.net(net).driver {
                                let spi = self.idx(sp.cell, sp.port) as usize;
                                for fanin in &self.ports[spi].cell_arcs {
                                    if fanin.ty == ArcType::ClkToQ {
                                        delay -= self.ports
                                            [self.idx(sp.cell, fanin.other_port) as usize]
                                            .route_delay
                                            .max_delay;
                                    }
                                }
                            }
                        }
                    }
                    let mut target = 0.0;
                    let actual_launch = self.domains[launch_id as usize].key;
                    if actual_launch.clock == capture.clock && !capture.is_async() {
                        let key = self.ports[ep as usize].key;
                        let (_, count) = arch.port_timing_class(key.cell, key.port);
                        for i in 0..count {
                            let info = arch.port_clocking_info(key.cell, key.port, i);
                            if info.clock_port != clock_port || info.edge != capture.edge {
                                continue;
                            }
                            let mut budget = info.budget;
                            budget.cycles += self.domain_pairs[dp as usize].extra_cycles;
                            let fraction = if actual_launch.edge == capture.edge {
                                1.0
                            } else {
                                0.5
                            };
                            // Remove period-dependent setup credit before choosing
                            // the limiting endpoint. A multicycle path permits
                            // cycles-1 additional full periods, even across edges.
                            if budget.setup_extra != 0.0 || budget.cycles != 1.0 {
                                let capture_clock = if self.with_clock_skew {
                                    self.ports[self.idx(key.cell, clock_port) as usize]
                                        .route_delay
                                        .min_delay
                                } else {
                                    0.0
                                };
                                let physical_setup =
                                    budget.setup_physical.unwrap_or(info.setup.max_delay);
                                delay = (arr.value.max_delay - capture_clock + physical_setup)
                                    * fraction
                                    / (fraction + budget.cycles - 1.0);
                            }
                            target = budget.clock_mhz;
                            break;
                        }
                    }
                    target = effective_clock_mhz(ctx, capture.clock, target);
                    let candidate = (delay, ep, target);
                    let e = domain_delay.entry(dp).or_insert(candidate);
                    if e.0 * frequency_weight(e.2) < delay * frequency_weight(target) {
                        *e = candidate;
                    }
                }
            }
        }
        domain_delay
    }

    fn compute_slack(&mut self) {
        for dp in &mut self.domain_pairs {
            dp.worst_setup_slack = Delay::MAX;
            dp.worst_hold_slack = Delay::MAX;
        }
        for oi in 0..self.topological_order.len() {
            let p = self.topological_order[oi] as usize;
            let pd = &mut self.ports[p];
            for (&dpi, pdp) in pd.domain_pairs.iter_mut() {
                let dp = &mut self.domain_pairs[dpi as usize];
                if dp.false_path {
                    continue;
                }
                let lc = self.domains[dp.launch as usize].key.clock;
                let cc = self.domains[dp.capture as usize].key.clock;
                let c2c = self.clock_delays.get(&(lc, cc)).copied().unwrap_or(0.0);
                let arr = pd.arrival.get(&dp.launch).expect("arrival");
                let req = pd.required.get(&dp.capture).expect("required");
                pdp.setup_slack = dp.extra_time - (arr.value.max_delay - req.value.min_delay + c2c);
                if !self.setup_only {
                    pdp.hold_slack = arr.value.min_delay - req.value.max_delay + c2c;
                }
                pdp.max_path_length = arr.path_length + req.path_length;
                if dp.launch == dp.capture || (self.path_profile.active() && lc == cc) {
                    pd.worst_setup_slack =
                        cmin(pd.worst_setup_slack, dp.period.min_delay + pdp.setup_slack);
                }
                dp.worst_setup_slack = cmin(dp.worst_setup_slack, pdp.setup_slack);
                if !self.setup_only {
                    pd.worst_hold_slack = cmin(pd.worst_hold_slack, pdp.hold_slack);
                    dp.worst_hold_slack = cmin(dp.worst_hold_slack, pdp.hold_slack);
                }
            }
        }
    }

    fn compute_criticality(&mut self) {
        let fraction = self.cfg.crit_period_fraction;
        for oi in 0..self.topological_order.len() {
            let p = self.topological_order[oi] as usize;
            let pd = &mut self.ports[p];
            for (&dpi, pdp) in pd.domain_pairs.iter_mut() {
                let dp = &self.domain_pairs[dpi as usize];
                if dp.false_path
                    || self.domains[dp.launch as usize].key.is_async()
                    || self.domains[dp.capture as usize].key.is_async()
                {
                    continue;
                }
                let scale = cmax(-dp.worst_setup_slack, fraction * dp.period.min_delay);
                let mut crit = if fraction > 0.0 {
                    -pdp.setup_slack / scale
                } else {
                    1.0 - (pdp.setup_slack - dp.worst_setup_slack) / -dp.worst_setup_slack
                };
                crit = cmin(crit, 1.0);
                crit = cmax(crit, 0.0);
                pdp.criticality = crit;
                pd.worst_crit = cmax(pd.worst_crit, crit);
            }
        }
    }

    fn get_worst_eps(&self, domain_pair: i32, count: usize) -> Vec<u32> {
        let mut worst = Vec::new();
        let mut last_slack = Delay::MIN;
        let cap = &self.domains[self.domain_pairs[domain_pair as usize].capture as usize];
        while worst.len() < count {
            let mut next = None;
            let mut next_slack = Delay::MAX;
            for &(ep, _) in &cap.endpoints {
                let Some(d) = self.ports[ep as usize].domain_pairs.get(&domain_pair) else {
                    continue;
                };
                if d.setup_slack < next_slack && d.setup_slack > last_slack {
                    next = Some(ep);
                    next_slack = d.setup_slack;
                }
            }
            let Some(n) = next else { break };
            worst.push(n);
            last_slack = next_slack;
        }
        worst
    }

    fn walk_crit_path<A: RouteArch + ?Sized>(
        &self,
        arch: &A,
        domain_pair: i32,
        endpoint: u32,
        longest: bool,
    ) -> Vec<PortRef> {
        let launch = self.domain_pairs[domain_pair as usize].launch;
        let mut visited = HashSet::new();
        let mut rev = Vec::new();
        let mut cursor = Some(endpoint);
        while let Some(c) = cursor {
            let pd = &self.ports[c as usize];
            let (class, _) = arch.port_timing_class(pd.key.cell, pd.key.port);
            if !visited.insert(c) {
                break;
            }
            if class != TimingPortClass::ClockInput
                && class != TimingPortClass::Ignore
                && pd.ty == PortType::In
            {
                rev.push(PortRef {
                    cell: pd.key.cell,
                    port: pd.key.port,
                });
            }
            let Some(arr) = pd.arrival.get(&launch) else {
                break;
            };
            cursor = if longest { arr.bwd_max } else { arr.bwd_min };
            if class == TimingPortClass::Startpoint {
                break;
            }
        }
        rev
    }

    fn build_critical_path_report<A: RouteArch + ?Sized>(
        &self,
        arch: &A,
        domain_pair: i32,
        endpoint: u32,
        longest: bool,
    ) -> CriticalPath {
        let ctx = arch.ctx();
        let dp = &self.domain_pairs[domain_pair as usize];
        let launch = self.domains[dp.launch as usize].key;
        let capture = self.domains[dp.capture as usize].key;
        let mut report = CriticalPath {
            clock_pair: ClockPair {
                start: ClockEvent {
                    clock: launch.clock,
                    edge: launch.edge,
                },
                end: ClockEvent {
                    clock: capture.clock,
                    edge: capture.edge,
                },
            },
            max_delay: target_period(ctx),
            segments: Vec::new(),
        };
        if launch.edge != capture.edge {
            report.max_delay /= 2.0;
        }
        if !launch.is_async()
            && let Some(p) = ctx
                .net_by_name(launch.clock)
                .and_then(|n| ctx.net(n).clock_period)
        {
            report.max_delay = if launch.edge == capture.edge {
                p
            } else {
                p / 2.0
            };
        }
        let mut crit_path = self.walk_crit_path(arch, domain_pair, endpoint, longest);
        crit_path.reverse();
        let Some(&first_inp) = crit_path.first() else {
            return report;
        };
        let Some(sp) = ctx
            .port_net(first_inp.cell, first_inp.port)
            .and_then(|n| ctx.net(n).driver)
        else {
            return report;
        };
        let (sp_class, sp_clocks) = arch.port_timing_class(sp.cell, sp.port);
        let mut sp_clk_info = TimingClockingInfo::default();
        let mut sp_clk_net = None;
        let mut register_start = sp_class == TimingPortClass::RegisterOutput;
        if register_start {
            register_start = sp_clocks > 0;
            for i in 0..sp_clocks {
                sp_clk_info = arch.port_clocking_info(sp.cell, sp.port, i);
                let net = clock_net_of(ctx, sp.cell, sp_clk_info.clock_port);
                register_start = net.is_some_and(|n| ctx.net(n).name == launch.clock)
                    && sp_clk_info.edge == launch.edge;
                if register_start {
                    sp_clk_net = net;
                    break;
                }
            }
        }
        let ep = *crit_path.last().unwrap();
        let (ep_class, ep_clocks) = arch.port_timing_class(ep.cell, ep.port);
        let mut ep_clk_info = TimingClockingInfo::default();
        let mut ep_clk_net = None;
        let mut register_end = ep_class == TimingPortClass::RegisterInput;
        if register_end {
            register_end = ep_clocks > 0;
            for i in 0..ep_clocks {
                ep_clk_info = arch.port_clocking_info(ep.cell, ep.port, i);
                let net = clock_net_of(ctx, ep.cell, ep_clk_info.clock_port);
                register_end = net.is_some_and(|n| ctx.net(n).name == capture.clock)
                    && ep_clk_info.edge == capture.edge;
                if register_end {
                    ep_clk_net = net;
                    break;
                }
            }
        }
        let sp_name = ctx.cell(sp.cell).name;
        let ep_name = ctx.cell(ep.cell).name;
        let related = self.clock_to_clock(launch.clock, capture.clock);
        let same_clock = launch.clock == capture.clock;
        if let Some(cd) = related
            && cd != 0.0
        {
            report.segments.push(Segment {
                ty: SegmentType::ClkToClk,
                net: Id::NONE,
                from: (sp_name, sp_clk_info.clock_port),
                to: (ep_name, ep_clk_info.clock_port),
                delay: cd,
            });
        }
        if self.with_clock_skew
            && register_start
            && register_end
            && (same_clock || related.is_some())
        {
            let clk_delay = |cell: CellIdx, net: Option<NetIdx>, port: Id| match (
                ctx.cell(cell).ports.contains_key(&port),
                net,
            ) {
                (true, Some(n)) => arch.net_route_delay(n, PortRef { cell, port }),
                _ => 0.0,
            };
            let skew = clk_delay(sp.cell, sp_clk_net, sp_clk_info.clock_port)
                - clk_delay(ep.cell, ep_clk_net, ep_clk_info.clock_port);
            if skew != 0.0 {
                report.segments.push(Segment {
                    ty: SegmentType::ClkSkew,
                    net: if same_clock { launch.clock } else { Id::NONE },
                    from: (sp_name, sp_clk_info.clock_port),
                    to: (ep_name, ep_clk_info.clock_port),
                    delay: skew,
                });
            }
        }
        let mut prev_cell = sp.cell;
        let mut prev_port = sp.port;
        let mut is_startpoint = true;
        for sink in &crit_path {
            let net = ctx
                .port_net(sink.cell, sink.port)
                .expect("path input has a net");
            let driver = ctx.net(net).driver.expect("path net has a driver");
            let (comb, ty) = if is_startpoint && register_start {
                (sp_clk_info.clock_to_q, SegmentType::ClkToQ)
            } else if is_startpoint {
                (DelayQuad::new(0.0), SegmentType::Source)
            } else {
                (
                    arch.cell_delay(driver.cell, prev_port, driver.port)
                        .unwrap_or_default(),
                    SegmentType::Logic,
                )
            };
            report.segments.push(Segment {
                ty,
                net: Id::NONE,
                from: (ctx.cell(prev_cell).name, prev_port),
                to: (ctx.cell(driver.cell).name, driver.port),
                delay: if longest {
                    comb.max_delay()
                } else {
                    comb.min_delay()
                },
            });
            let nd = arch.net_route_delay(net, *sink);
            report.segments.push(Segment {
                ty: SegmentType::Routing,
                net: ctx.net(net).name,
                from: (ctx.cell(driver.cell).name, driver.port),
                to: (ctx.cell(sink.cell).name, sink.port),
                delay: nd,
            });
            prev_cell = sink.cell;
            prev_port = sink.port;
            is_startpoint = false;
        }
        if register_end {
            let (ty, delay) = if longest {
                (
                    SegmentType::Setup,
                    ep_clk_info.setup.max_delay - dp.extra_time,
                )
            } else {
                (SegmentType::Hold, -ep_clk_info.hold.max_delay)
            };
            let at = (ctx.cell(prev_cell).name, prev_port);
            report.segments.push(Segment {
                ty,
                net: Id::NONE,
                from: at,
                to: at,
                delay,
            });
        }
        report
    }

    fn build_crit_path_reports<A: RouteArch + ?Sized>(&mut self, arch: &A) {
        let ctx = arch.ctx();
        if !self.setup_only {
            self.result.min_delay_violations = self.get_min_delay_violations(arch);
        }
        let delay_by_domain = self.max_delay_by_domain_pairs(arch);
        for d in &self.domains {
            self.result.empty_paths.insert(d.key.clock, ());
        }
        for i in 0..self.domain_pairs.len() {
            let dp = &self.domain_pairs[i];
            if dp.false_path {
                continue;
            }
            let (launch, capture) = (
                self.domains[dp.launch as usize].key,
                self.domains[dp.capture as usize].key,
            );
            if launch.clock != capture.clock || launch.is_async() {
                continue;
            }
            let Some(&(path_delay, endpoint, clock_target)) = delay_by_domain.get(&(i as i32))
            else {
                continue;
            };
            let fmax = (if launch.edge == capture.edge {
                1000.0f32
            } else {
                500.0
            } / path_delay) as f64;
            let target = effective_clock_mhz(ctx, launch.clock, clock_target);
            let margin = fmax / f64::from(frequency_weight(target));
            let known = self
                .result
                .clock_fmax
                .get(&launch.clock)
                .map(|f| f64::from(f.achieved) / f64::from(frequency_weight(f.constraint)));
            if known.is_none_or(|a| margin < a) {
                let w = endpoint;
                self.result.clock_fmax.insert(
                    launch.clock,
                    ClockFmax {
                        achieved: fmax as f32,
                        constraint: target,
                    },
                );
                let report = self.build_critical_path_report(arch, i as i32, w, true);
                self.result.clock_paths.insert(launch.clock, report);
                self.result.empty_paths.remove(&launch.clock);
            }
        }
        for i in 0..self.domain_pairs.len() {
            let dp = &self.domain_pairs[i];
            if dp.false_path {
                continue;
            }
            let (launch, capture) = (
                self.domains[dp.launch as usize].key,
                self.domains[dp.capture as usize].key,
            );
            if launch.clock == capture.clock && !launch.is_async() {
                continue;
            }
            let worst = self.get_worst_eps(i as i32, 1);
            let Some(&w) = worst.first() else { continue };
            let report = self.build_critical_path_report(arch, i as i32, w, true);
            self.result.xclock_paths.push(report);
        }
        let key = |r: &CriticalPath| {
            let p = r.clock_pair;
            (
                ctx.s(p.start.clock).to_string(),
                p.start.edge,
                ctx.s(p.end.clock).to_string(),
                p.end.edge,
            )
        };
        self.result.xclock_paths.sort_by_key(key);
    }

    fn build_slack_histogram_report(&mut self, ctx: &Ctx) {
        for dom in &self.domains {
            for &(ep, _) in &dom.endpoints {
                let pd = &self.ports[ep as usize];
                for (&rd, req) in pd.required.iter() {
                    let capture = self.domains[rd as usize].key;
                    for (&ad, arr) in pd.arrival.iter() {
                        let launch = self.domains[ad as usize].key;
                        if launch.clock != capture.clock || launch.is_async() {
                            continue;
                        }
                        let mut period = target_period(ctx);
                        if let Some(p) = ctx
                            .net_by_name(launch.clock)
                            .and_then(|n| ctx.net(n).clock_period)
                        {
                            period = p;
                        }
                        if launch.edge != capture.edge {
                            period /= 2.0;
                        }
                        let dp = &self.domain_pairs[self.pair_to_id[&(ad, rd)] as usize];
                        if dp.false_path {
                            continue;
                        }
                        let slack =
                            period + dp.extra_time - (arr.value.max_delay - req.value.min_delay);
                        *self
                            .result
                            .slack_histogram
                            .entry_or_default((slack * 1000.0) as i32) += 1;
                    }
                }
            }
        }
    }

    fn get_min_delay_violations<A: RouteArch + ?Sized>(&self, arch: &A) -> Vec<CriticalPath> {
        let mut violations = Vec::new();
        for capture_id in 0..self.domains.len() as i32 {
            let capture = &self.domains[capture_id as usize];
            for &(ep, _) in &capture.endpoints {
                let key = self.ports[ep as usize].key;
                if arch.port_timing_class(key.cell, key.port).0 != TimingPortClass::RegisterInput {
                    continue;
                }
                let port = &self.ports[ep as usize];
                let req = port.required.get(&capture_id).expect("required");
                for (&launch_id, arr) in port.arrival.iter() {
                    let launch_clock = self.domains[launch_id as usize].key.clock;
                    let related = self.clock_to_clock(launch_clock, capture.key.clock);
                    if launch_id == self.async_clock_id
                        || (launch_clock != capture.key.clock && related.is_none())
                    {
                        continue;
                    }
                    let hold_slack =
                        arr.value.min_delay - req.value.max_delay + related.unwrap_or(0.0);
                    if hold_slack <= 0.0 {
                        let Some(&dp) = self.pair_to_id.get(&(launch_id, capture_id)) else {
                            continue;
                        };
                        if !self.domain_pairs[dp as usize].false_path {
                            violations.push(self.build_critical_path_report(arch, dp, ep, false));
                        }
                    }
                }
            }
        }
        let total = |r: &CriticalPath| r.segments.iter().map(|s| s.delay).sum::<Delay>();
        violations.sort_by(|a, b| total(a).total_cmp(&total(b)));
        violations
    }
}

/// The net clocking `clock_port` of `cell`: its connection, or the net named by
/// the cell's `timing_clock_net` attribute when the port is unconnected.
pub fn clock_net_of(ctx: &Ctx, cell: CellIdx, clock_port: Id) -> Option<NetIdx> {
    let ci = ctx.cell(cell);
    if let Some(n) = ci.ports.get(&clock_port).and_then(|p| p.net) {
        return Some(n);
    }
    let attr = ctx.ids.lookup("timing_clock_net")?;
    let name = ci.attrs.get(&attr)?.as_string();
    ctx.net_by_name(ctx.ids.lookup(name)?)
}

/// nextpnr's `TopoSort` over dense nodes whose index order is the key order.
/// `preds[n]` are the sorted, deduplicated predecessors of `n`. Returns the
/// order and the loops found.
fn topo_sort(preds: &[Vec<u32>]) -> (Vec<u32>, BTreeSet<Vec<u32>>) {
    let n = preds.len();
    let mut marked = vec![false; n];
    let mut active = vec![false; n];
    let mut stack: Vec<(u32, usize)> = Vec::new();
    let mut sorted = Vec::with_capacity(n);
    let mut loops = BTreeSet::new();
    let mut enter = |node: u32,
                     stack: &mut Vec<(u32, usize)>,
                     marked: &mut Vec<bool>,
                     active: &mut Vec<bool>,
                     sorted: &mut Vec<u32>| {
        let i = node as usize;
        if active[i] {
            let mut l = Vec::new();
            for &(s, _) in stack.iter().rev() {
                l.push(s);
                if s == node {
                    break;
                }
            }
            l.sort_unstable();
            loops.insert(l);
            return;
        }
        if marked[i] {
            return;
        }
        if preds[i].is_empty() {
            marked[i] = true;
            sorted.push(node);
            return;
        }
        active[i] = true;
        stack.push((node, 0));
    };
    for root in 0..n as u32 {
        enter(root, &mut stack, &mut marked, &mut active, &mut sorted);
        while let Some(top) = stack.last_mut() {
            let (node, next) = *top;
            if next < preds[node as usize].len() {
                top.1 += 1;
                enter(
                    preds[node as usize][next],
                    &mut stack,
                    &mut marked,
                    &mut active,
                    &mut sorted,
                );
            } else {
                stack.pop();
                active[node as usize] = false;
                marked[node as usize] = true;
                sorted.push(node);
            }
        }
    }
    (sorted, loops)
}

/// Accumulates log text with nextpnr's prefixes and `log_break` behaviour.
#[derive(Clone, Debug)]
pub struct LogText {
    /// The text so far.
    pub text: String,
    newlines: usize,
}

impl Default for LogText {
    fn default() -> Self {
        LogText {
            text: String::new(),
            newlines: 1,
        }
    }
}

impl LogText {
    /// `log`.
    pub fn raw(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let trailing = s.len() - s.trim_end_matches('\n').len();
        if trailing == s.len() {
            self.newlines += trailing;
        } else {
            self.newlines = trailing;
        }
        self.text.push_str(s);
    }
    /// `log_info`.
    pub fn info(&mut self, s: &str) {
        self.raw(&format!("Info: {s}"));
    }
    /// `log_warning`.
    pub fn warning(&mut self, s: &str) {
        self.raw(&format!("Warning: {s}"));
    }
    /// `log_nonfatal_error`.
    pub fn error(&mut self, s: &str) {
        self.raw(&format!("ERROR: {s}"));
    }
    /// `log_break`: make sure the text ends in a blank line.
    pub fn brk(&mut self) {
        for _ in 0..2 {
            if self.newlines < 2 {
                self.raw("\n");
            }
        }
    }
}

/// printf `% 5.2f`.
fn sp52(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = if s.starts_with('-') {
        s
    } else {
        format!(" {s}")
    };
    format!("{s:>5}")
}

fn clock_event_name(ctx: &Ctx, e: ClockEvent, width: usize) -> String {
    let v = if e.clock.is_none() || ctx.s(e.clock) == "$async$" {
        "<async>".to_string()
    } else {
        format!(
            "{} {}",
            if e.edge == ClockEdge::Falling {
                "negedge"
            } else {
                "posedge"
            },
            ctx.s(e.clock)
        )
    };
    format!("{v:<width$}")
}

fn edge_name(e: ClockEdge) -> &'static str {
    if e == ClockEdge::Falling {
        "negedge"
    } else {
        "posedge"
    }
}

fn print_path_report(log: &mut LogText, ctx: &Ctx, path: &CriticalPath) {
    let (mut total, mut logic, mut route) = (0.0f32, 0.0f32, 0.0f32);
    log.info("      type curr  total name\n");
    let loc = |cell: Id| {
        ctx.cell_by_name(cell)
            .map(|c| ctx.cell(c).bel)
            .filter(|b| b.is_some())
            .map_or(Loc::default(), |b| ctx.bel_location(b))
    };
    for seg in &path.segments {
        total += seg.delay;
        match seg.ty {
            SegmentType::ClkToQ
            | SegmentType::Source
            | SegmentType::Logic
            | SegmentType::Setup
            | SegmentType::Hold => {
                logic += seg.delay;
                log.info(&format!(
                    "{:>10} {} {} Source {}.{}\n",
                    seg.ty.as_str(),
                    sp52(seg.delay),
                    sp52(total),
                    ctx.s(seg.to.0),
                    ctx.s(seg.to.1)
                ));
            }
            SegmentType::Routing | SegmentType::ClkToClk | SegmentType::ClkSkew => {
                route += seg.delay;
                let (d, s) = (loc(seg.from.0), loc(seg.to.0));
                log.info(&format!(
                    "{:>10} {} {} Net {} ({},{}) -> ({},{})\n",
                    seg.ty.as_str(),
                    sp52(seg.delay),
                    sp52(total),
                    ctx.s(seg.net),
                    d.x,
                    d.y,
                    s.x,
                    s.y
                ));
                log.info(&format!(
                    "                         Sink {}.{}\n",
                    ctx.s(seg.to.0),
                    ctx.s(seg.to.1)
                ));
                let Some(net) = ctx.net_by_name(seg.net).filter(|_| !seg.net.is_none()) else {
                    continue;
                };
                let src = ctx
                    .ids
                    .lookup("src")
                    .and_then(|k| ctx.net(net).attrs.get(&k));
                if let Some(src) = src {
                    log.info("                         Defined in:\n");
                    for e in src.as_string().split('|') {
                        log.info(&format!("                              {e}\n"));
                    }
                }
            }
        }
    }
    log.info(&format!("{logic:.2} ns logic, {route:.2} ns routing\n"));
}

fn log_crit_paths(log: &mut LogText, ctx: &Ctx, cfg: &TimingCfg, result: &TimingResult) {
    for (&clock, report) in result.clock_paths.iter() {
        log.brk();
        let p = report.clock_pair;
        log.info(&format!(
            "Critical path report for clock '{}' ({} -> {}):\n",
            ctx.s(clock),
            edge_name(p.start.edge),
            edge_name(p.end.edge)
        ));
        print_path_report(log, ctx, report);
    }
    for report in &result.xclock_paths {
        log.brk();
        let p = report.clock_pair;
        log.info(&format!(
            "Critical path report for cross-domain path '{}' -> '{}':\n",
            clock_event_name(ctx, p.start, 0),
            clock_event_name(ctx, p.end, 0)
        ));
        print_path_report(log, ctx, report);
    }
    let n = result.min_delay_violations.len();
    if n > 0 {
        log.brk();
        log.info(&format!(
            "{n} Hold/min time violations (showing 10 worst paths):\n"
        ));
        for report in result.min_delay_violations.iter().take(10) {
            log.brk();
            let p = report.clock_pair;
            let (start, end) = (
                clock_event_name(ctx, p.start, 0),
                clock_event_name(ctx, p.end, 0),
            );
            let msg = if p.start == p.end {
                format!("Hold/min time violation for clock '{start}':\n")
            } else {
                format!("Hold/min time violation for path '{start}' -> '{end}':\n")
            };
            if cfg.allow_fail {
                log.warning(&msg);
            } else {
                log.error(&msg);
            }
            print_path_report(log, ctx, report);
        }
    }
}

fn log_fmax(
    log: &mut LogText,
    ctx: &Ctx,
    cfg: &TimingCfg,
    result: &TimingResult,
    warn_on_failure: bool,
) -> bool {
    let mut failed = false;
    log.brk();
    if result.clock_paths.is_empty() {
        log.info("No Fmax available; no interior timing paths found in design.\n");
        return false;
    }
    let max_width = result
        .clock_paths
        .keys()
        .map(|c| ctx.s(*c).len())
        .max()
        .unwrap_or(0);
    for &clock in result.clock_paths.keys() {
        let name = ctx.s(clock);
        let f = result.clock_fmax.get(&clock).copied().unwrap_or_default();
        let passed = f.constraint < f.achieved;
        let line = format!(
            "Max frequency for clock {:w$}'{}': {:.2} MHz ({} at {:.2} MHz)\n",
            "",
            name,
            f.achieved,
            if passed { "PASS" } else { "FAIL" },
            f.constraint,
            w = max_width - name.len()
        );
        if !warn_on_failure || passed {
            log.info(&line);
        } else if cfg.allow_fail {
            log.warning(&line);
        } else {
            log.error(&line);
            failed = true;
        }
    }
    log.brk();
    let mut xclock_delays: Dict<ClockPair, Delay> = Dict::new();
    for r in &result.xclock_paths {
        let c2c: Vec<Delay> = r
            .segments
            .iter()
            .filter(|s| s.ty == SegmentType::ClkToClk)
            .map(|s| s.delay)
            .collect();
        if !c2c.is_empty() {
            xclock_delays.insert(r.clock_pair, c2c.iter().sum());
        }
    }
    let wa = result
        .xclock_paths
        .iter()
        .map(|r| clock_event_name(ctx, r.clock_pair.start, 0).len())
        .max()
        .unwrap_or(0);
    let wb = result
        .xclock_paths
        .iter()
        .map(|r| clock_event_name(ctx, r.clock_pair.end, 0).len())
        .max()
        .unwrap_or(0);
    if !result.xclock_paths.is_empty() {
        for r in &result.xclock_paths {
            let Some(&cd) = xclock_delays.get(&r.clock_pair) else {
                continue;
            };
            let path_delay: Delay = r.segments.iter().map(|s| s.delay).sum();
            let fmax = if path_delay < 0.0 {
                1e3 / cd
            } else if path_delay > 0.0 {
                1e3 / path_delay
            } else {
                f32::INFINITY
            };
            let (a, b) = (r.clock_pair.start.clock, r.clock_pair.end.clock);
            let (fa, fb) = (result.clock_fmax.get(&a), result.clock_fmax.get(&b));
            let target = match (fa, fb) {
                (Some(x), None) => x.constraint,
                (None, Some(y)) => y.constraint,
                (Some(x), Some(y)) => cmin(x.constraint, y.constraint),
                (None, None) => 0.0,
            };
            let passed = target < fmax;
            let line = format!(
                "Max frequency for {} -> {}: {:.2} MHz ({} at {:.2} MHz)\n",
                clock_event_name(ctx, r.clock_pair.start, wa),
                clock_event_name(ctx, r.clock_pair.end, wb),
                fmax,
                if passed { "PASS" } else { "FAIL" },
                target
            );
            if !warn_on_failure || passed {
                log.info(&line);
            } else if cfg.allow_fail {
                log.warning(&line);
            } else {
                log.error(&line);
                failed = true;
            }
        }
        log.brk();
    }
    if !xclock_delays.is_empty() {
        for (pair, &d) in xclock_delays.iter() {
            let d = if pair.start.edge != pair.end.edge {
                d / 2.0
            } else {
                d
            };
            log.info(&format!(
                "Clock to clock delay {} -> {}: {:.2} ns\n",
                clock_event_name(ctx, pair.start, wa),
                clock_event_name(ctx, pair.end, wb),
                d
            ));
        }
        log.brk();
    }
    for &c in result.empty_paths.keys() {
        if !c.is_none() {
            log.info(&format!("Clock '{}' has no interior paths\n", ctx.s(c)));
        }
    }
    log.brk();
    for r in &result.xclock_paths {
        let d: Delay = r.segments.iter().map(|s| s.delay).sum();
        log.info(&format!(
            "Max delay {} -> {}: {:.2} ns\n",
            clock_event_name(ctx, r.clock_pair.start, wa),
            clock_event_name(ctx, r.clock_pair.end, wb),
            d
        ));
    }
    log.brk();
    failed
}

fn log_histogram(log: &mut LogText, result: &TimingResult) {
    let num_bins: u32 = 20;
    let mut bar_width: u32 = 60;
    let min_slack = result
        .slack_histogram
        .keys()
        .copied()
        .min()
        .unwrap_or(i32::MAX);
    let max_slack = result
        .slack_histogram
        .keys()
        .copied()
        .max()
        .unwrap_or(i32::MIN);
    let bin_size = (((max_slack - min_slack + 1) as f32 / num_bins as f32).ceil() as u32).max(1);
    let mut bins = vec![0u32; num_bins as usize];
    let mut max_freq = 0;
    for (&s, &n) in result.slack_histogram.iter() {
        let idx = (((s - min_slack) as u32) / bin_size).min(num_bins - 1) as usize;
        bins[idx] += n;
        max_freq = max_freq.max(bins[idx]);
    }
    bar_width = bar_width.min(max_freq);
    log.brk();
    log.info("Slack histogram:\n");
    log.info(&format!(
        " legend: * represents {} endpoint(s)\n",
        max_freq / bar_width
    ));
    log.info(&format!(
        "         + represents [1,{}) endpoint(s)\n",
        max_freq / bar_width
    ));
    for (i, &b) in bins.iter().enumerate() {
        let lo = min_slack.wrapping_add((bin_size * i as u32) as i32);
        let hi = min_slack.wrapping_add((bin_size * (i as u32 + 1)) as i32);
        log.info(&format!(
            "[{:6}, {:6}) |{}{}\n",
            lo,
            hi,
            "*".repeat((b * bar_width / max_freq) as usize),
            if (b * bar_width).is_multiple_of(max_freq) {
                ' '
            } else {
                '+'
            }
        ));
    }
}

/// `Context::log_timing_results`: the report as nextpnr logs it. Returns the
/// text and whether a hard (non-warning) Fmax failure was reported.
pub fn format_timing_results(
    ctx: &Ctx,
    cfg: &TimingCfg,
    result: &TimingResult,
    print_histogram: bool,
    print_fmax: bool,
    print_path: bool,
    warn_on_failure: bool,
) -> (String, bool) {
    let mut log = LogText::default();
    if print_path {
        log_crit_paths(&mut log, ctx, cfg, result);
    }
    let mut failed = false;
    if print_fmax {
        failed = log_fmax(&mut log, ctx, cfg, result, warn_on_failure);
    }
    if print_histogram && !result.slack_histogram.is_empty() {
        log_histogram(&mut log, result);
    }
    (log.text, failed)
}

/// nextpnr's `timing_analysis`: analyse with clock skew and hold, log the
/// report through the architecture, and return the result.
pub fn timing_analysis<A: RouteArch + ?Sized>(
    arch: &A,
    cfg: &TimingCfg,
    print_histogram: bool,
    print_fmax: bool,
    print_path: bool,
    warn_on_failure: bool,
) -> Result<TimingResult> {
    let mut tmg = TimingAnalyser::new(cfg.clone());
    tmg.setup_only = false;
    tmg.with_clock_skew = true;
    tmg.setup(arch, print_histogram, print_path || print_fmax)?;
    if tmg.path_profile.active() {
        let untimed = tmg.domain_pairs.iter().filter(|p| p.false_path).count();
        let multicycle = tmg
            .domain_pairs
            .iter()
            .filter(|p| !p.false_path && p.extra_cycles > 0.0)
            .count();
        arch.log(&format!("Info: Source-specific timing: {untimed} false and {multicycle} multicycle launch/capture groups\n"));
    }
    let (text, _) = format_timing_results(
        arch.ctx(),
        cfg,
        &tmg.result,
        print_histogram,
        print_fmax,
        print_path,
        warn_on_failure,
    );
    if print_fmax && tmg.result.clock_paths.is_empty() {
        arch.ctx().log.event(crate::log::Event::NoFmax);
    }
    arch.log(&text);
    Ok(tmg.result)
}
