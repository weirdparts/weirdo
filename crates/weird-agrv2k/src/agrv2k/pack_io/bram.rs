use super::*;

// ---- lock_bram_portb_corridors (5311-6399) ----

/// `GenericBramCorridor`.
#[derive(Clone, Debug)]
struct GenericBramCorridor {
    net: NetIdx,
    source: WireId,
    target: WireId,
    port: Id,
    pips: Vec<PipId>,
}

/// The allocator state the C++ lambdas of `lock_bram_portb_corridors` share.
struct PortBState {
    mandatory: HashMap<WireId, NetIdx>,
    corridors: Vec<GenericBramCorridor>,
    wire_owner: HashMap<WireId, usize>,
    history: HashMap<WireId, i32>,
    rips_left: i32,
    locked: i32,
    trace: bool,
    site_read_profile: bool,
}

impl PortBState {
    /// `wire_free_for`.
    fn wire_free_for(arch: &Arch, pip: PipId, net: NetIdx) -> bool {
        let owner = arch.ctx.bound_wire_net(arch.ctx.dev.pip(pip).dst);
        owner.is_none() || owner == Some(net)
    }

    /// `corridor_available`.
    fn corridor_available(&self, arch: &Arch, pip: PipId, net: NetIdx) -> bool {
        let owner = self.mandatory.get(&arch.ctx.dev.pip(pip).dst);
        owner.is_none_or(|&o| o == net)
            && arch.check_pip_avail_for_net(pip, Some(net))
            && Self::wire_free_for(arch, pip, net)
    }

    /// `evictable_generic_net`.
    fn evictable_generic_net(&self, ctx: &Ctx, net: NetIdx) -> bool {
        let mut recorded = false;
        for (wire, pm) in ctx.net(net).wires.iter() {
            if pm.pip.is_none() {
                continue; // Preserve roots.
            }
            match self.wire_owner.get(wire) {
                Some(&o) if self.corridors[o].net == net => {}
                _ => return false, // An exact or otherwise externally owned branch.
            }
            recorded = true;
        }
        recorded
    }

    /// `generic_bfs`.
    fn generic_bfs(
        &self,
        arch: &Arch,
        index: usize,
        bounded: bool,
        permissive: bool,
        route: &mut Vec<PipId>,
        blockers: &mut BTreeSet<usize>,
    ) -> bool {
        let ctx = &arch.ctx;
        let item = &self.corridors[index];
        route.clear();
        blockers.clear();
        // Stable insertion order retains BFS choices before any contention.
        // History penalizes contested wires so negotiated retries make progress.
        let mut queue: BinaryHeap<Reverse<(i32, i32, u32)>> = BinaryHeap::new();
        let mut serial = 0;
        queue.push(Reverse((0, serial, item.source.0)));
        serial += 1;
        let mut distance: HashMap<WireId, i32> = HashMap::from([(item.source, 0)]);
        let mut previous: HashMap<WireId, PipId> = HashMap::from([(item.source, PipId::NONE)]);
        while let Some(Reverse((cost_here, _, w))) = queue.pop() {
            let wire = WireId(w);
            if cost_here != distance[&wire] {
                continue;
            }
            if wire == item.target {
                break;
            }
            for &pip in ctx.dev.pips_downhill(wire) {
                let dst = ctx.dev.pip(pip).dst;
                if let Some(&m) = self.mandatory.get(&dst)
                    && m != item.net
                {
                    continue;
                }
                let owner = ctx.bound_wire_net(dst);
                if let Some(owner) = owner.filter(|&o| o != item.net) {
                    let other = self.wire_owner.get(&dst);
                    if !permissive
                        || other.is_none_or(|&o| self.corridors[o].net != owner)
                        || !self.evictable_generic_net(ctx, owner)
                    {
                        continue;
                    }
                } else if !arch.check_pip_avail_for_net(pip, Some(item.net)) {
                    continue;
                }
                if bounded {
                    let (x, y) = scan_tile_xy(ctx.wire_name(dst)).unwrap_or((-1, -1));
                    if !(12..=16).contains(&x)
                        || y < (if self.site_read_profile { 1 } else { 4 })
                        || y > 12
                    {
                        continue;
                    }
                }
                let cost = cost_here + 1 + self.history.get(&dst).copied().unwrap_or(0);
                if distance.get(&dst).is_none_or(|&old| cost < old) {
                    distance.insert(dst, cost);
                    previous.insert(dst, pip);
                    queue.push(Reverse((cost, serial, dst.0)));
                    serial += 1;
                }
            }
        }
        if !previous.contains_key(&item.target) {
            return false;
        }
        let mut cursor = item.target;
        while cursor != item.source {
            let pip = previous[&cursor];
            route.push(pip);
            let dst = ctx.dev.pip(pip).dst;
            if ctx.bound_wire_net(dst).is_some_and(|o| o != item.net) {
                // `generic_wire_owner.at(...)`: an unrecorded owner throws.
                blockers.insert(*self.wire_owner.get(&dst).expect("generic_wire_owner.at"));
            }
            cursor = ctx.dev.pip(pip).src;
        }
        route.reverse();
        true
    }

    /// `reserve_generic`.
    fn reserve_generic(&mut self, arch: &mut Arch, first: usize) -> Result<()> {
        let mut pending: VecDeque<usize> = VecDeque::from([first]);
        while let Some(index) = pending.pop_front() {
            let (net, source, port) = {
                let item = &self.corridors[index];
                (item.net, item.source, item.port)
            };
            let mut route = Vec::new();
            let mut blockers = BTreeSet::new();
            let bounded = self.generic_bfs(arch, index, true, false, &mut route, &mut blockers);
            if bounded || self.generic_bfs(arch, index, false, false, &mut route, &mut blockers) {
                // Generic trees can have consumers outside the BRAM packer.
                // Reserve their wires for this owner while allowing router2
                // to extend the tree to those remaining consumers.
                if arch.ctx.bound_wire_net(source).is_none() {
                    arch.bind_wire(source, net, Strength::Placer)?;
                }
                for &pip in &route {
                    let dst = arch.ctx.dev.pip(pip).dst;
                    if arch.ctx.bound_wire_net(dst) == Some(net) {
                        continue;
                    }
                    arch.bind_pip(pip, net, Strength::Placer)?;
                    self.wire_owner.entry(dst).or_insert(index);
                    self.corridors[index].pips.push(pip);
                    self.locked += 1;
                }
                arch.ctx.log.info(format!(
                    "agrv2k: jointly pre-routed {} over {} strict pip(s) ({} search)",
                    arch.ctx.s(port),
                    route.len(),
                    if bounded { "bounded" } else { "expanded" }
                ));
                if self.trace {
                    for &pip in &route {
                        arch.ctx.log.info(format!(
                            "agrv2k: BRAM trace {} net={} pip={}",
                            arch.ctx.s(port),
                            arch.ctx.net_name(net),
                            arch.ctx.pip_name(pip)
                        ));
                    }
                }
                continue;
            }
            if !self.generic_bfs(arch, index, false, true, &mut route, &mut blockers)
                || blockers.is_empty()
            {
                if self.trace {
                    let ctx = &arch.ctx;
                    let target = self.corridors[index].target;
                    ctx.log.info(format!(
                        "agrv2k: BRAM trace failed source={} target={}",
                        ctx.wire_name(source),
                        ctx.wire_name(target)
                    ));
                    for w in 0..ctx.dev.wires.len() as u32 {
                        let wire = WireId(w);
                        let owner = ctx.bound_wire_net(wire);
                        let mandatory = self.mandatory.get(&wire);
                        if owner.is_some() || mandatory.is_some() {
                            ctx.log.info(format!(
                                "agrv2k: BRAM trace occupied wire={} owner={} mandatory={}",
                                ctx.wire_name(wire),
                                owner.map_or("-", |o| ctx.net_name(o)),
                                mandatory.map_or("-", |&m| ctx.net_name(m))
                            ));
                        }
                    }
                }
                bail!(
                    "agrv2k: no simultaneous strict-graph BRAM corridor for {}",
                    arch.ctx.s(port)
                );
            }
            // Shared prefixes belong to the entire net. Remove all recorded
            // branches in reverse allocation order, then requeue every sink.
            // Removing only the colliding branch could strand another user.
            let mut victims = BTreeSet::new();
            for &other in &blockers {
                let vnet = self.corridors[other].net;
                for (i, c) in self.corridors.iter().enumerate() {
                    if c.net == vnet {
                        victims.insert(i);
                    }
                }
            }
            self.rips_left -= victims.len() as i32;
            if self.rips_left < 0 {
                bail!(
                    "agrv2k: joint BRAM corridor rip-up budget exhausted at {}",
                    arch.ctx.s(port)
                );
            }
            for &pip in &route {
                let dst = arch.ctx.dev.pip(pip).dst;
                if self
                    .wire_owner
                    .get(&dst)
                    .is_some_and(|o| blockers.contains(o))
                {
                    *self.history.entry(dst).or_insert(0) += 8;
                }
            }
            for &other in victims.iter().rev() {
                let pips = std::mem::take(&mut self.corridors[other].pips);
                for &p in pips.iter().rev() {
                    self.wire_owner.remove(&arch.ctx.dev.pip(p).dst);
                    arch.unbind_pip(p)?;
                    self.locked -= 1;
                }
                arch.ctx.log.info(format!(
                    "agrv2k: evicted generic BRAM {} to free {}",
                    arch.ctx.s(self.corridors[other].port),
                    arch.ctx.s(port)
                ));
            }
            for &other in &victims {
                if !pending.contains(&other) {
                    pending.push_back(other);
                }
            }
            pending.push_front(index);
        }
        Ok(())
    }
}

/// The BRAM's bel for corridor purposes: assigned or requested, else the
/// fixed `X13Y4_BRAM` (absent: `NONE`).
fn bram_bel_or_default(ctx: &Ctx, bram: CellIdx) -> Result<BelId> {
    let bel = assigned_or_requested_bram_bel(ctx, bram)?;
    Ok(if bel.is_none() {
        ctx.bel_by_name_str("X13Y4_BRAM")
    } else {
        bel
    })
}

/// Reserve the simultaneously vendor-routed mixed SERV AddressB bus before
/// router2 handles unrelated nets.  Merely locking source BELs is insufficient:
/// a dense control net can consume one of the narrow approach RMUXes first and
/// strand a later BRAM arc.  Pre-routed locked pips are a normal nextpnr
/// mechanism and make the vendor oracle's conflict-free bus atomic.
///
/// `entry_sinks` is `bram_entry_possible_inputs` (wire indices per net).
pub fn lock_bram_portb_corridors(
    arch: &mut Arch,
    entry_sinks: &HashMap<NetIdx, HashSet<i32>>,
) -> Result<()> {
    if !arch.ctx.env.is_set("AGRV2K_BRAM_PINPACK") {
        return Ok(());
    }
    // The native x9 MCU-address oracle has a retained, simultaneous path for
    // every active AddressA lane (bram_x9_haddr_paths.csv). Replaying those
    // rows is stricter than a fresh BFS. The C++ map is unordered; its one
    // order-dependent use (the split prefix below) takes lanes ascending.
    let mut x9_exact: BTreeMap<i32, EdgePath> = BTreeMap::new();
    // Ordered vendor-routed Port-B address entry trees.
    let mut portb_exact: HashMap<i32, EdgePath> = HashMap::new();
    let mut x9_data4_pair_exact: EdgePath = Vec::new();
    let mut site_read_exact: HashMap<String, EdgePath> = HashMap::new();
    // Complete Port-A write-ingress branches from the dependent SERV store
    // that is already qualified on silicon.
    let mut serv_write_exact: HashMap<String, EdgePath> = HashMap::new();
    // The bounded x18 source-build profile exposes only its measured routing
    // graph; router2 owns the initial route.
    let tmux9_source = arch.ctx.env.is_set("AGRV2K_BRAM_TMUX9_SOURCE_PROFILE");
    let site_read_profile = arch.ctx.env.is_set("AGRV2K_BRAM_SITE_READ_PATHS");
    if let Some(data_dir) = arch.ctx.env.get("AGRV2K_DATA").map(str::to_string) {
        for line in data_lines(&data_dir, "bram_serv_write_paths.csv").unwrap_or_default() {
            let f = split_fields(&line);
            if f.len() >= 4 {
                serv_write_exact
                    .entry(f[0].clone())
                    .or_default()
                    .push((f[2].clone(), f[3].clone()));
            }
        }
        for line in data_lines(&data_dir, "bram_x9_haddr_paths.csv").unwrap_or_default() {
            let f = split_fields(&line);
            if f.len() >= 7 && f[1] == "AddressA" {
                x9_exact
                    .entry(to_int(&f[2], -1))
                    .or_default()
                    .push((f[4].clone(), f[5].clone()));
            }
        }
        for line in data_lines(&data_dir, "bram_portb_entry_corridors.csv").unwrap_or_default() {
            let f = split_fields(&line);
            if f.len() < 10 {
                continue;
            }
            let lane = to_int(&f[0], -1);
            if lane < 0 {
                continue;
            }
            let node = |x: &str, y: &str, res: &str| format!("X{x}Y{y}_{res}");
            portb_exact
                .entry(lane)
                .or_default()
                .push((node(&f[3], &f[4], &f[5]), node(&f[7], &f[8], &f[9])));
        }
        for line in
            data_lines(&data_dir, "bram_x9_data4_simultaneous_paths.csv").unwrap_or_default()
        {
            let f = split_fields(&line);
            if f.len() >= 3 && f[0] == "4" {
                x9_data4_pair_exact.push((f[1].clone(), f[2].clone()));
            }
        }
        if site_read_profile {
            for line in data_lines(&data_dir, "bram_site_read_paths.csv").unwrap_or_default() {
                let f = split_fields(&line);
                if f.len() >= 6 {
                    site_read_exact
                        .entry(f[1].clone())
                        .or_default()
                        .push((f[4].clone(), f[5].clone()));
                }
            }
        }
    }
    // Saved paths can contain resources absent from a gated graph. The C++
    // resolves exactly the requested saved names against the loaded pips;
    // every `saved_pip` query is one of those names, so a direct lookup is
    // the same map: `NONE` for an absent edge.
    let saved_pip =
        |ctx: &Ctx, source: &str, target: &str| ctx.pip_by_name_str(&format!("{source}.{target}"));

    // A flexible early branch must not consume another terminal's sole
    // ingress. Walk backwards through single-predecessor wires for every
    // live BRAM input before reserving any corridor.
    let mut mandatory: HashMap<WireId, NetIdx> = HashMap::new();
    // Reserve fixed MCU escape chains only along paths to an actual consumer
    // or a superset of feasible bridge-entry pins.
    {
        let ctx = &arch.ctx;
        for net in ctx.net_list() {
            let n = ctx.net(net);
            let Some(drv) = n.driver else { continue };
            let dcell = ctx.cell(drv.cell);
            if dcell.ty != ids::MCU_DIN || dcell.bel.is_none() || n.users.len() != 1 {
                continue;
            }
            let source = ctx.bel_pin_wire_checked(dcell.bel, drv.port)?;
            let mut sinks: HashSet<WireId> = HashSet::new();
            if let Some(possible) = entry_sinks.get(&net) {
                sinks = possible.iter().map(|&i| WireId(i as u32)).collect();
            } else {
                let user = first_user(ctx, net).expect("one user");
                let ubel = ctx.cell(user.cell).bel;
                if ubel.is_none() {
                    continue;
                }
                let sink = ctx.bel_pin_wire_checked(ubel, user.port)?;
                if sink.is_some() {
                    sinks.insert(sink);
                }
            }
            if source.is_none() || sinks.is_empty() {
                continue;
            }
            let mut reaches = sinks.clone();
            let mut queue: Vec<WireId> = sinks.iter().copied().collect();
            let mut head = 0;
            while head < queue.len() {
                let w = queue[head];
                head += 1;
                if w == source {
                    continue;
                }
                for &pip in ctx.dev.pips_uphill(w) {
                    let upstream = ctx.dev.pip(pip).src;
                    if reaches.insert(upstream) {
                        queue.push(upstream);
                    }
                }
            }
            let mut cursor = source;
            let mut visited = HashSet::new();
            while visited.insert(cursor) {
                if let Some(prior) = claim_wire(&mut mandatory, cursor, net) {
                    bail!(
                        "agrv2k: mandatory MCU ingress {} is required by both '{}' and '{}'",
                        ctx.wire_name(cursor),
                        ctx.net_name(prior),
                        ctx.net_name(net)
                    );
                }
                if sinks.contains(&cursor) {
                    break;
                }
                let mut sole = PipId::NONE;
                let mut count = 0;
                for &pip in ctx.dev.pips_downhill(cursor) {
                    let dst = ctx.dev.pip(pip).dst;
                    if !reaches.contains(&dst) || dst == source {
                        continue;
                    }
                    sole = pip;
                    count += 1;
                    if count > 1 {
                        break;
                    }
                }
                if count != 1 {
                    break;
                }
                cursor = ctx.dev.pip(sole).dst;
            }
        }
        for bram in ctx.cell_list() {
            if ctx.cell(bram).ty != ids::ALTA_BRAM9K {
                continue;
            }
            let bel = bram_bel_or_default(ctx, bram)?;
            if bel.is_none() {
                continue;
            }
            let ports: Vec<(Id, PortType, Option<NetIdx>)> = ctx
                .cell(bram)
                .ports
                .iter()
                .map(|(&k, p)| (k, p.dir, p.net))
                .collect();
            for (pname, dir, net) in ports {
                let Some(net) = net else { continue };
                let Some(drv) = ctx.net(net).driver else {
                    continue;
                };
                if dir != PortType::In {
                    continue;
                }
                let dbel = ctx.cell(drv.cell).bel;
                let source = if dbel.is_some() {
                    ctx.bel_pin_wire_checked(dbel, drv.port)?
                } else {
                    WireId::NONE
                };
                let mut cursor = ctx.bel_pin_wire_checked(bel, pname)?;
                let mut visited = HashSet::new();
                while cursor.is_some() && visited.insert(cursor) {
                    if let Some(prior) = claim_wire(&mut mandatory, cursor, net) {
                        bail!(
                            "agrv2k: mandatory BRAM ingress {} is required by both '{}' and '{}'",
                            ctx.wire_name(cursor),
                            ctx.net_name(prior),
                            ctx.net_name(net)
                        );
                    }
                    if cursor == source {
                        break;
                    }
                    let uphill = ctx.dev.pips_uphill(cursor);
                    if uphill.len() != 1 {
                        break;
                    }
                    cursor = ctx.dev.pip(uphill[0]).src;
                }
            }
        }
        // An exact SERV write witness is locked later in port order, AFTER the
        // flexible Port-B searches. Register its wires up front so every
        // generic search routes around them; a genuine double claim is refused
        // here by name, exactly like the chains above.
        for bram in ctx.cell_list() {
            if ctx.cell(bram).ty != ids::ALTA_BRAM9K {
                continue;
            }
            let bel = bram_bel_or_default(ctx, bram)?;
            if bel.is_none() {
                continue;
            }
            let ports: Vec<(Id, PortType, Option<NetIdx>)> = ctx
                .cell(bram)
                .ports
                .iter()
                .map(|(&k, p)| (k, p.dir, p.net))
                .collect();
            for (pname, dir, net) in ports {
                let Some(net) = net else { continue };
                let Some(drv) = ctx.net(net).driver else {
                    continue;
                };
                let dbel = ctx.cell(drv.cell).bel;
                if dir != PortType::In || dbel.is_none() {
                    continue;
                }
                // Mirror the lock below: a scoped x18 profile owns WeA, and a
                // site-read profile prefers its own four-site witness for We/Re.
                if tmux9_source && pname == ids::WEA {
                    continue;
                }
                if site_read_profile
                    && (pname == ids::WEA || pname == ids::REA)
                    && site_read_exact.contains_key("mem_ahb_hwrite")
                {
                    continue;
                }
                let Some(serv_path) = serv_write_exact.get(ctx.s(pname)).filter(|p| !p.is_empty())
                else {
                    continue;
                };
                let source = ctx.bel_pin_wire_checked(dbel, drv.port)?;
                let target = ctx.bel_pin_wire_checked(bel, pname)?;
                if source.is_none()
                    || target.is_none()
                    || serv_path[0].0 != ctx.wire_name(source)
                    || serv_path.last().unwrap().1 != ctx.wire_name(target)
                {
                    continue;
                }
                for (a, b) in serv_path {
                    let pip = saved_pip(ctx, a, b);
                    if pip.is_none() {
                        break; // the lock below reports the missing edge
                    }
                    let dst = ctx.dev.pip(pip).dst;
                    if let Some(prior) = claim_wire(&mut mandatory, dst, net) {
                        bail!(
                            "agrv2k: exact SERV {} witness wire {} is required by both '{}' and '{}'",
                            ctx.s(pname),
                            ctx.wire_name(dst),
                            ctx.net_name(prior),
                            ctx.net_name(net)
                        );
                    }
                }
            }
        }
    }
    // Output single-successor chains are equally necessary resources. Address
    // and constant paths must not occupy a live output's only escape. Stop at
    // a consumer: wires beyond an already reached sink are not mandatory.
    let mut output_prefixes: Vec<(NetIdx, Vec<PipId>)> = Vec::new();
    {
        let ctx = &arch.ctx;
        for bram in ctx.cell_list() {
            if ctx.cell(bram).ty != ids::ALTA_BRAM9K {
                continue;
            }
            let bel = assigned_or_requested_bram_bel(ctx, bram)?;
            if bel.is_none() {
                continue;
            }
            let ports: Vec<(Id, PortType, Option<NetIdx>)> = ctx
                .cell(bram)
                .ports
                .iter()
                .map(|(&k, p)| (k, p.dir, p.net))
                .collect();
            for (pname, dir, net) in ports {
                let Some(net) = net else { continue };
                if dir != PortType::Out || ctx.net(net).users.is_empty() {
                    continue;
                }
                let mut sinks: HashSet<WireId> = HashSet::new();
                let mut resolved = true;
                for (_, user) in ctx.net(net).users.iter() {
                    let ubel = ctx.cell(user.cell).bel;
                    if ubel.is_none() {
                        resolved = false;
                        break;
                    }
                    let sink = ctx.bel_pin_wire_checked(ubel, user.port)?;
                    if sink.is_none() {
                        resolved = false;
                        break;
                    }
                    sinks.insert(sink);
                }
                // A live output whose consumers are not placed yet, or which fans
                // out, still has a sink-INDEPENDENT necessary prefix: every wire
                // with exactly one downhill pip must carry this net no matter
                // where its consumers land (X13Y4_BufMUX01 / X14Y4_RMUX20).
                // Claim the chain up to (not including) the first slice input.
                if !resolved || sinks.len() != 1 {
                    let mut cursor = ctx.bel_pin_wire_checked(bel, pname)?;
                    let mut prefix = Vec::new();
                    let mut visited = HashSet::new();
                    while cursor.is_some() && visited.insert(cursor) {
                        if let Some(prior) = claim_wire(&mut mandatory, cursor, net) {
                            bail!(
                                "agrv2k: mandatory BRAM output {} is required by both '{}' and '{}'",
                                ctx.wire_name(cursor),
                                ctx.net_name(prior),
                                ctx.net_name(net)
                            );
                        }
                        if sinks.contains(&cursor) {
                            break;
                        }
                        let downhill = ctx.dev.pips_downhill(cursor);
                        if downhill.len() != 1 {
                            break;
                        }
                        let sole = downhill[0];
                        let next = ctx.dev.pip(sole).dst;
                        if ctx.wire_name(next).contains("_IMUX") {
                            break;
                        }
                        prefix.push(sole);
                        cursor = next;
                    }
                    if !prefix.is_empty() {
                        output_prefixes.push((net, prefix));
                    }
                    continue;
                }
                let mut reaches_sink: HashSet<WireId> = HashSet::new();
                let mut backwards: Vec<WireId> = Vec::new();
                for &sink in &sinks {
                    reaches_sink.insert(sink);
                    backwards.push(sink);
                }
                let mut head = 0;
                while head < backwards.len() {
                    let w = backwards[head];
                    head += 1;
                    for &pip in ctx.dev.pips_uphill(w) {
                        let upstream = ctx.dev.pip(pip).src;
                        if reaches_sink.insert(upstream) {
                            backwards.push(upstream);
                        }
                    }
                }
                let mut cursor = ctx.bel_pin_wire_checked(bel, pname)?;
                let mut prefix = Vec::new();
                let mut visited = HashSet::new();
                while cursor.is_some() && visited.insert(cursor) {
                    if let Some(prior) = claim_wire(&mut mandatory, cursor, net) {
                        bail!(
                            "agrv2k: mandatory BRAM output {} is required by both '{}' and '{}'",
                            ctx.wire_name(cursor),
                            ctx.net_name(prior),
                            ctx.net_name(net)
                        );
                    }
                    if sinks.contains(&cursor) {
                        break;
                    }
                    let mut sole = PipId::NONE;
                    let mut count = 0;
                    for &pip in ctx.dev.pips_downhill(cursor) {
                        if !reaches_sink.contains(&ctx.dev.pip(pip).dst) {
                            continue;
                        }
                        sole = pip;
                        count += 1;
                        if count > 1 {
                            break;
                        }
                    }
                    if count != 1 {
                        break;
                    }
                    prefix.push(sole);
                    cursor = ctx.dev.pip(sole).dst;
                }
                if !prefix.is_empty() {
                    output_prefixes.push((net, prefix));
                }
            }
        }
    }
    // The local mandatory map protects only this allocator. Bind proven
    // output prefixes as well so ordinary router2 cannot give those wires to
    // another net after packing. Validate all owners before changing bindings.
    for (net, prefix) in &output_prefixes {
        let net = *net;
        let ctx = &arch.ctx;
        let root = ctx.dev.pip(prefix[0]).src;
        if let Some(root_owner) = ctx.bound_wire_net(root).filter(|&o| o != net) {
            bail!(
                "agrv2k: mandatory BRAM output source {} is already owned by '{}'",
                ctx.wire_name(root),
                ctx.net_name(root_owner)
            );
        }
        for &pip in prefix {
            let dst = ctx.dev.pip(pip).dst;
            let owner = ctx.bound_wire_net(dst);
            if owner.is_some_and(|o| o != net)
                || (owner == Some(net) && ctx.bound_pip_net(pip) != Some(net))
                || !arch.check_pip_avail_for_net(pip, Some(net))
            {
                bail!(
                    "agrv2k: mandatory BRAM output prefix conflicts at {} for '{}'",
                    ctx.wire_name(dst),
                    ctx.net_name(net)
                );
            }
        }
    }
    let mut output_prefix_pips = 0;
    for (net, prefix) in &output_prefixes {
        let net = *net;
        let root = arch.ctx.dev.pip(prefix[0]).src;
        // router2 imports PLACER bindings as owner reservations. Stronger
        // bindings are unavailable obstacles, even to this unfinished arc.
        if arch.ctx.bound_wire_net(root).is_none() {
            arch.bind_wire(root, net, Strength::Placer)?;
        }
        for &pip in prefix {
            if arch.ctx.bound_wire_net(arch.ctx.dev.pip(pip).dst) == Some(net) {
                continue;
            }
            arch.bind_pip(pip, net, Strength::Placer)?;
            output_prefix_pips += 1;
        }
    }
    if output_prefix_pips != 0 {
        arch.ctx.log.info(format!(
            "agrv2k: bound {output_prefix_pips} mandatory BRAM output-prefix pip(s) for ordinary routing"
        ));
    }
    // checkPipAvailForNet() inspects the PIP binding only; the generic arch
    // installs the binding over whatever net still holds the destination WIRE.
    // An exact witness may only be locked onto wires that are free or already
    // its own (`wire_free_for`, `corridor_available`).
    let mut st = PortBState {
        mandatory,
        corridors: Vec::new(),
        wire_owner: HashMap::new(),
        history: HashMap::new(),
        rips_left: 128,
        locked: 0,
        trace: arch.ctx.env.is_set("AGRV2K_TRACE_BRAM_CORRIDORS"),
        site_read_profile,
    };
    // Negotiate complete recorded generic trees. Exact paths, other owners
    // and source roots are never evicted.
    let joint_bram = !arch.ctx.env.is_set("AGRV2K_NO_BRAM_JOINT");
    let generic_lock = arch.ctx.env.is_set("AGRV2K_BRAM_GENERIC_LOCK");
    for bram in arch.ctx.cell_list() {
        if arch.ctx.cell(bram).ty != ids::ALTA_BRAM9K {
            continue;
        }
        // Reserve the complete simultaneously observed dual-port ingress as
        // one atomic routing unit before ordinary fabric nets. Lock the fully
        // characterized Port-B tree first; then A[2] (which shares B[2]'s
        // source in the SERV RF); then the genuinely exact, scarce
        // DataInA[0]/[1]/WeA SERV witness before AddressA[3..12], so a
        // source-mismatched AddressA bit's BFS fallback routes around it
        // (fresh serv_blinky: "SERV DataInA[0] corridor conflict at
        // X14Y4_RMUX15 -> X15Y4_RMUX63" when AddressA[4] went first).
        let mut ports: Vec<Id> = Vec::new();
        for b in 0..=12 {
            ports.push(arch.ctx.id(&format!("AddressB[{b}]")));
        }
        ports.push(ids::ADDRESSA2);
        ports.push(ids::DATAINA0);
        ports.push(ids::DATAINA1);
        ports.push(ids::WEA);
        for b in 3..=12 {
            ports.push(arch.ctx.id(&format!("AddressA[{b}]")));
        }
        ports.push(ids::DATAINA2);
        if site_read_profile {
            ports.push(ids::REA);
            ports.push(ids::CLKEN0);
        }
        ports.push(ids::CLKEN1);
        for port in ports {
            let Some(net) = arch.ctx.get_port(bram, port) else {
                continue;
            };
            let Some(drv) = arch.ctx.net(net).driver else {
                continue;
            };
            if tmux9_source && port == ids::WEA {
                continue; // scoped graph plus post-route tree owns qualified WeA
            }
            let dbel = arch.ctx.cell(drv.cell).bel;
            if dbel.is_none() {
                continue; // driver unplaced (deferred cluster): router2 negotiates it, not a crash
            }
            let source = arch.ctx.bel_pin_wire_checked(dbel, drv.port)?;
            // The newly qualified RMUX82 ingress is source-dependent: only the
            // OMUX29 presentation of DataInA[2] takes it.
            if port == ids::DATAINA2 && arch.ctx.wire_name(source) != "X14Y4_OMUX29" {
                continue;
            }
            let mut bram_bel = assigned_or_requested_bram_bel(&arch.ctx, bram)?;
            if bram_bel.is_none() {
                bram_bel = arch.ctx.bel_by_name_checked("X13Y4_BRAM")?;
            }
            let target = arch.ctx.bel_pin_wire_checked(bram_bel, port)?;
            let port_name = arch.ctx.s(port).to_string();
            let mut exact_done = false;
            let mut route_net = String::new();
            if let Some(bit) = scan_int_after(&port_name, "AddressA[")
                && (4..=12).contains(&bit)
            {
                route_net = format!("mem_ahb_haddr[{}]", bit - 2);
            } else if site_read_profile && port == ids::CLKEN0 {
                route_net = "mem_ahb_hready".into();
            } else if site_read_profile && (port == ids::WEA || port == ids::REA) {
                route_net = "mem_ahb_hwrite".into();
            }
            if !route_net.is_empty()
                && let Some(exact) = site_read_exact.get(&route_net)
            {
                let source_name = arch.ctx.wire_name(source).to_string();
                let target_name = arch.ctx.wire_name(target).to_string();
                let mut adjacency: HashMap<String, Vec<(String, PipId)>> = HashMap::new();
                for (a, b) in exact {
                    let pip = saved_pip(&arch.ctx, a, b);
                    if pip.is_some() {
                        adjacency
                            .entry(a.clone())
                            .or_default()
                            .push((b.clone(), pip));
                    }
                }
                let found = exact_tree_route(&adjacency, &source_name, &target_name, |pip| {
                    st.corridor_available(arch, pip, net)
                });
                if let Some(route) = found {
                    for &pip in &route {
                        arch.bind_pip(pip, net, Strength::Locked)?;
                        st.locked += 1;
                    }
                    exact_done = true;
                    arch.ctx.log.info(format!(
                        "agrv2k: pre-routed {port_name} over {} exact four-site pip(s)",
                        route.len()
                    ));
                }
            }
            if exact_done {
                continue;
            }
            // Saved ingress is an exact endpoint-dependent solution, not a
            // requirement that every BRAM source occupy the SERV source BEL.
            // Keep all continuity/availability checks for a matching witness.
            if let Some(serv_path) = serv_write_exact.get(&port_name)
                && !serv_path.is_empty()
                && serv_path[0].0 == arch.ctx.wire_name(source)
                && serv_path.last().unwrap().1 == arch.ctx.wire_name(target)
            {
                let mut cursor = arch.ctx.wire_name(source).to_string();
                let target_name = arch.ctx.wire_name(target).to_string();
                let mut exact_locked = 0;
                for (a, b) in serv_path {
                    if *a != cursor {
                        bail!("agrv2k: SERV {port_name} source/path mismatch at {cursor} -> {a}");
                    }
                    let pip = saved_pip(&arch.ctx, a, b);
                    if pip.is_none() {
                        bail!("agrv2k: SERV {port_name} pip absent: {a} -> {b}");
                    }
                    if !st.corridor_available(arch, pip, net) {
                        bail!("agrv2k: SERV {port_name} corridor conflict at {a} -> {b}");
                    }
                    arch.bind_pip(pip, net, Strength::Locked)?;
                    st.locked += 1;
                    exact_locked += 1;
                    cursor = b.clone();
                }
                if cursor != target_name {
                    bail!("agrv2k: SERV {port_name} path ends at {cursor}, expected {target_name}");
                }
                exact_done = true;
                arch.ctx.log.info(format!(
                    "agrv2k: pre-routed {port_name} over {exact_locked} exact SERV pip(s)"
                ));
            }
            if let Some(address_a_bit) = scan_int_after(&port_name, "AddressA[")
                && let Some(x9_path) = x9_exact.get(&address_a_bit)
            {
                let mut cursor = arch.ctx.wire_name(source).to_string();
                let target_name = arch.ctx.wire_name(target).to_string();
                let mut started = false;
                let mut candidate_path = Vec::new();
                for (a, b) in x9_path {
                    if !started && *a == cursor {
                        started = true;
                    }
                    if !started {
                        continue;
                    }
                    if *a != cursor {
                        arch.ctx.log.info(format!(
                            "agrv2k: discontinuous saved AddressA[{address_a_bit}] path at {cursor} -> {a}; trying graph allocation"
                        ));
                        break;
                    }
                    let pip = saved_pip(&arch.ctx, a, b);
                    if pip.is_none() {
                        arch.ctx.log.info(format!(
                            "agrv2k: saved AddressA[{address_a_bit}] pip absent: {a} -> {b}; trying graph allocation"
                        ));
                        break;
                    }
                    let owner = arch.ctx.bound_wire_net(arch.ctx.dev.pip(pip).dst);
                    if !st.corridor_available(arch, pip, net) || owner.is_some_and(|o| o != net) {
                        arch.ctx.log.info(format!(
                            "agrv2k: saved AddressA[{address_a_bit}] corridor unavailable; trying graph allocation without partial bindings"
                        ));
                        break;
                    }
                    candidate_path.push(pip);
                    cursor = b.clone();
                    if cursor == target_name {
                        exact_done = true;
                        break;
                    }
                }
                // As in the C++, `exact_done` may already hold from a SERV
                // witness on this port; the candidate prefix is then bound too.
                if exact_done {
                    for &pip in &candidate_path {
                        arch.bind_pip(pip, net, Strength::Locked)?;
                        st.locked += 1;
                    }
                    arch.ctx.log.info(format!(
                        "agrv2k: pre-routed AddressA[{address_a_bit}] over {} exact x9 pip(s)",
                        candidate_path.len()
                    ));
                }
            }
            if exact_done {
                continue;
            }
            if let Some(address_b_exact) = scan_int_after(&port_name, "AddressB[")
                && let Some(pb_path) = portb_exact.get(&address_b_exact)
            {
                let mut cursor = arch.ctx.wire_name(source).to_string();
                let target_name = arch.ctx.wire_name(target).to_string();
                let mut candidate_path = Vec::new();
                let mut matched = true;
                for (a, b) in pb_path {
                    if *a != cursor {
                        matched = false;
                        break;
                    }
                    let pip = saved_pip(&arch.ctx, a, b);
                    if pip.is_none() || !st.corridor_available(arch, pip, net) {
                        matched = false;
                        break;
                    }
                    candidate_path.push(pip);
                    cursor = b.clone();
                }
                if matched && cursor == target_name {
                    for &pip in &candidate_path {
                        arch.bind_pip(pip, net, Strength::Locked)?;
                        st.locked += 1;
                    }
                    exact_done = true;
                    arch.ctx.log.info(format!(
                        "agrv2k: pre-routed AddressB[{address_b_exact}] over {} exact vendor Port-B pip(s)",
                        candidate_path.len()
                    ));
                }
            }
            if exact_done {
                continue;
            }
            // Generic (non-exact) BRAM ingress corridors are left to router2 by
            // default (2026-09-19): the greedy locks boxed bram_rom_kat's x9
            // read lanes in (40/40 failures; routed and passed its board oracle
            // without them). AGRV2K_BRAM_GENERIC_LOCK=1 restores them.
            if !generic_lock {
                continue;
            }
            // Shared trees negotiate as whole recorded nets. Existing same-net
            // prefixes remain bound and are not owned twice.
            if joint_bram && !arch.ctx.net(net).users.is_empty() {
                st.corridors.push(GenericBramCorridor {
                    net,
                    source,
                    target,
                    port,
                    pips: Vec::new(),
                });
                let first = st.corridors.len() - 1;
                st.reserve_generic(arch, first)?;
                continue;
            }
            let mut queue = vec![source];
            let mut previous: HashMap<WireId, PipId> = HashMap::from([(source, PipId::NONE)]);
            let mut head = 0;
            while head < queue.len() && !previous.contains_key(&target) {
                let w = queue[head];
                head += 1;
                for &pip in arch.ctx.dev.pips_downhill(w) {
                    if !st.corridor_available(arch, pip, net) {
                        continue;
                    }
                    let dst = arch.ctx.dev.pip(pip).dst;
                    if arch.ctx.bound_wire_net(dst).is_some_and(|o| o != net) {
                        continue;
                    }
                    // External-AHB MCU_DIN sources sit on y=12.  Retain that
                    // top entry row; the native x9 control then descends through
                    // the same bounded x=12..16 corridor to the BRAM at y=4.
                    let (x, y) = scan_tile_xy(arch.ctx.wire_name(dst)).unwrap_or((-1, -1));
                    if !(12..=16).contains(&x)
                        || y < (if site_read_profile { 1 } else { 4 })
                        || y > 12
                    {
                        continue;
                    }
                    if let Entry::Vacant(v) = previous.entry(dst) {
                        v.insert(pip);
                        queue.push(dst);
                    }
                }
            }
            if !previous.contains_key(&target) {
                bail!("agrv2k: no simultaneous strict-graph corridor for {port_name}");
            }
            let mut route = Vec::new();
            let mut cursor = target;
            while cursor != source {
                let pip = previous[&cursor];
                route.push(pip);
                cursor = arch.ctx.dev.pip(pip).src;
            }
            route.reverse();
            for &pip in &route {
                arch.bind_pip(pip, net, Strength::Locked)?;
                st.locked += 1;
            }
            arch.ctx.log.info(format!(
                "agrv2k: pre-routed {port_name} over {} strict pip(s)",
                route.len()
            ));
        }

        // The arbitrary-site qualification tops observe DataOutA[b] on the
        // per-site HRDATA lanes of the four-array silicon oracle: eight
        // wire-disjoint DataOutA[b] -> hrdata[base+b] corridors per site
        // (base = {y4:0,y1:8,y2:16,y3:24}). Lock each complete measured exit
        // tree; leaving only the first hop constrained let router2 pick an
        // unsensitized middle row (constant-zero readback).
        for rb in 0..=7 {
            let rport = arch.ctx.id(&format!("DataOutA[{rb}]"));
            let read_data = arch.ctx.get_port(bram, rport);
            let Some(read_data) =
                read_data.filter(|&n| site_read_profile && !arch.ctx.net(n).users.is_empty())
            else {
                continue;
            };
            let bram_bel = assigned_or_requested_bram_bel(&arch.ctx, bram)?;
            if bram_bel.is_none() {
                bail!(
                    "agrv2k: site-read output requires an assigned or valid requested BRAM BEL on '{}'",
                    arch.ctx.cell_name(bram)
                );
            }
            let bram_loc = arch.ctx.bel_location(bram_bel);
            let mut base_bit = -1;
            if bram_loc.x == 13 {
                if bram_loc.y == 4 {
                    base_bit = 0;
                }
                if bram_loc.y == 1 {
                    base_bit = 8;
                }
                if bram_loc.y == 2 {
                    base_bit = 16;
                }
                if bram_loc.y == 3 {
                    base_bit = 24;
                }
            }
            if base_bit < 0 {
                continue;
            }
            let route_net = format!("mem_ahb_hrdata[{}]", base_bit + rb);
            let Some(exact) = site_read_exact.get(&route_net) else {
                continue;
            };
            // Require the lane to egress to an MCU_DOUT sink, but not that the
            // sink is placed (pack() runs before placement). Lock from the
            // BRAM pin to the corridor's own terminal sink wire.
            let egresses = arch
                .ctx
                .net(read_data)
                .users
                .iter()
                .any(|(_, u)| arch.ctx.cell(u.cell).ty == ids::MCU_DOUT);
            if !egresses {
                continue;
            }
            let mut adjacency: HashMap<String, Vec<(String, PipId)>> = HashMap::new();
            let mut srcs: HashSet<&str> = HashSet::new();
            // Insertion-ordered; the C++ `unordered_set` picks an unspecified
            // terminal if a table has several.
            let mut dsts: Vec<&str> = Vec::new();
            for (a, b) in exact {
                let pip = saved_pip(&arch.ctx, a, b);
                if pip.is_some() {
                    adjacency
                        .entry(a.clone())
                        .or_default()
                        .push((b.clone(), pip));
                }
                srcs.insert(a);
                if !dsts.contains(&b.as_str()) {
                    dsts.push(b);
                }
            }
            let source_name = arch
                .ctx
                .wire_name(arch.ctx.bel_pin_wire_checked(bram_bel, rport)?)
                .to_string();
            let target_name = dsts
                .iter()
                .find(|d| !srcs.contains(*d))
                .map(|d| d.to_string());
            let Some(target_name) = target_name else {
                bail!("agrv2k: site-read DataOutA[{rb}] corridor has no terminal sink");
            };
            let found = exact_tree_route(&adjacency, &source_name, &target_name, |pip| {
                arch.check_pip_avail_for_net(pip, Some(read_data))
                    && PortBState::wire_free_for(arch, pip, read_data)
            });
            let Some(route) = found else {
                bail!(
                    "agrv2k: no exact four-site DataOutA[{rb}] path from {source_name} to {target_name}"
                );
            };
            for &pip in &route {
                arch.bind_pip(pip, read_data, Strength::Locked)?;
                st.locked += 1;
            }
            arch.ctx.log.info(format!(
                "agrv2k: pre-routed DataOutA[{rb}] over {} exact four-site pip(s)",
                route.len()
            ));
        }
    }
    // One x9 address lane is split by the vendor-observed identity slice.
    // Lock the MCU_DIN-to-slice prefix from the same path table; the suffix
    // above starts at the slice OMUX and ends at the BRAM terminal.
    for slice in arch.ctx.cell_list() {
        let sbel = arch.ctx.cell(slice).bel;
        if arch.ctx.cell(slice).ty != ids::GENERIC_SLICE || sbel.is_none() {
            continue;
        }
        let ports: Vec<(Id, PortType, Option<NetIdx>)> = arch
            .ctx
            .cell(slice)
            .ports
            .iter()
            .map(|(&k, p)| (k, p.dir, p.net))
            .collect();
        for (pname, dir, net) in ports {
            let Some(net) = net else { continue };
            let Some(drv) = arch.ctx.net(net).driver else {
                continue;
            };
            let dcell = arch.ctx.cell(drv.cell);
            if dir != PortType::In || dcell.ty != ids::MCU_DIN || dcell.bel.is_none() {
                continue;
            }
            let source = arch.ctx.bel_pin_wire_checked(dcell.bel, drv.port)?;
            let target = arch.ctx.bel_pin_wire_checked(sbel, pname)?;
            let cursor = arch.ctx.wire_name(source).to_string();
            let target_name = arch.ctx.wire_name(target).to_string();
            for (&lane, edges) in &x9_exact {
                let mut route = Vec::new();
                let mut trial = cursor.clone();
                let (mut started, mut found) = (false, false);
                for (a, b) in edges {
                    if !started && *a == trial {
                        started = true;
                    }
                    if !started {
                        continue;
                    }
                    if *a != trial {
                        break;
                    }
                    let pip = saved_pip(&arch.ctx, a, b);
                    if pip.is_none() {
                        break;
                    }
                    route.push(pip);
                    trial = b.clone();
                    if trial == target_name {
                        found = true;
                        break;
                    }
                }
                if !found {
                    continue;
                }
                for &pip in &route {
                    if !arch.check_pip_avail_for_net(pip, Some(net))
                        || !PortBState::wire_free_for(arch, pip, net)
                    {
                        bail!(
                            "agrv2k: exact split x9 AddressA[{lane}] prefix conflict at {}",
                            arch.ctx.pip_name(pip)
                        );
                    }
                    arch.bind_pip(pip, net, Strength::Locked)?;
                    st.locked += 1;
                }
                arch.ctx.log.info(format!(
                    "agrv2k: pre-routed split AddressA[{lane}] prefix over {} exact x9 pip(s)",
                    route.len()
                ));
                break;
            }
        }
    }
    // The per-lane q4 and q5 paths both use RMUX92, so a simultaneous design
    // needs the separately qualified q4/BufMUX12 -> RMUX75 corridor.  Reserve
    // that exact path only when both physical x9 outputs are live.
    for bram in arch.ctx.cell_list() {
        if arch.ctx.cell(bram).ty != ids::ALTA_BRAM9K {
            continue;
        }
        let q4 = arch.ctx.get_port(bram, ids::DATAOUTA13);
        let q5 = arch.ctx.get_port(bram, ids::DATAOUTA14);
        let (Some(q4), Some(q5)) = (q4, q5) else {
            continue;
        };
        if arch.ctx.net(q4).users.is_empty() || arch.ctx.net(q5).users.is_empty() {
            continue;
        }
        // The saved path includes a complete MCU endpoint; keep multi-sink
        // trees with the general router rather than imposing this
        // individually qualified single-consumer footprint on them.
        let bram_bel = assigned_or_requested_bram_bel(&arch.ctx, bram)?;
        if bram_bel.is_none() || arch.ctx.net(q4).users.len() != 1 {
            continue;
        }
        let consumer = first_user(&arch.ctx, q4).expect("one user");
        let cbel = arch.ctx.cell(consumer.cell).bel;
        if cbel.is_none() {
            continue;
        }
        let mut cursor = arch
            .ctx
            .wire_name(arch.ctx.bel_pin_wire_checked(bram_bel, ids::DATAOUTA13)?)
            .to_string();
        let destination = arch
            .ctx
            .wire_name(arch.ctx.bel_pin_wire_checked(cbel, consumer.port)?)
            .to_string();
        if x9_data4_pair_exact.is_empty() {
            bail!("agrv2k: simultaneous x9 q4/q5 requires a qualified q4 corridor");
        }
        if cursor != x9_data4_pair_exact[0].0
            || destination != x9_data4_pair_exact.last().unwrap().1
        {
            continue;
        }
        let mut pair_locked = 0;
        for (a, b) in &x9_data4_pair_exact {
            if *a != cursor {
                bail!("agrv2k: discontinuous simultaneous x9 q4 path at {cursor} -> {a}");
            }
            let pip = saved_pip(&arch.ctx, a, b);
            if pip.is_none() {
                bail!("agrv2k: simultaneous x9 q4 pip absent: {a} -> {b}");
            }
            if !arch.check_pip_avail_for_net(pip, Some(q4))
                || !PortBState::wire_free_for(arch, pip, q4)
            {
                bail!("agrv2k: simultaneous x9 q4 corridor conflict at {a} -> {b}");
            }
            arch.bind_pip(pip, q4, Strength::Locked)?;
            st.locked += 1;
            pair_locked += 1;
            cursor = b.clone();
        }
        arch.ctx.log.info(format!(
            "agrv2k: pre-routed simultaneous x9 q4 over {pair_locked} exact pip(s)"
        ));
    }
    // Audit physical bindings, not just recorded route vectors: an incorrectly
    // removed shared prefix must not leave a nominally packed disconnected sink.
    let ctx = &arch.ctx;
    for item in &st.corridors {
        let mut reached: HashSet<WireId> = HashSet::from([item.source]);
        let mut queue = vec![item.source];
        let mut head = 0;
        while head < queue.len() {
            let w = queue[head];
            head += 1;
            for &pip in ctx.dev.pips_downhill(w) {
                let dst = ctx.dev.pip(pip).dst;
                match ctx.net(item.net).wires.get(&dst) {
                    Some(b) if b.pip == pip => {}
                    _ => continue,
                }
                if reached.insert(dst) {
                    queue.push(dst);
                }
            }
        }
        if ctx.bound_wire_net(item.source) != Some(item.net) || !reached.contains(&item.target) {
            bail!(
                "agrv2k: disconnected generic BRAM corridor after negotiation for {}",
                ctx.s(item.port)
            );
        }
        if st.trace {
            ctx.log.info(format!(
                "agrv2k: BRAM trace verified {} net={} source={} target={}",
                ctx.s(item.port),
                ctx.net_name(item.net),
                ctx.wire_name(item.source),
                ctx.wire_name(item.target)
            ));
        }
    }
    ctx.log.info(format!(
        "agrv2k: pre-routed {} mixed-source Port-B corridor pip(s)",
        st.locked
    ));
    Ok(())
}
