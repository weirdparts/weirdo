use super::*;

/// `pack_net_cluster`: bind the unplaced slices of net `netname` (its driver
/// and users, plus the driver's input drivers with `expand_driver_cone`) to
/// even slots of one tile.
pub fn pack_net_cluster(arch: &mut Arch, netname: &str, expand_driver_cone: bool) {
    let ctx = &arch.ctx;
    let Some(ni) = ctx.find_id(netname).and_then(|id| ctx.net_by_name(id)) else {
        return;
    };
    let Some(driver) = ctx.net(ni).driver else {
        return;
    };
    let mut cells: Vec<CellIdx> = Vec::new();
    let add = |cells: &mut Vec<CellIdx>, ci: Option<CellIdx>| {
        if let Some(ci) = ci {
            let c = ctx.cell(ci);
            if c.ty == ids::GENERIC_SLICE
                && c.bel.is_none()
                && !native_direct_d_pool_cell(ctx, Some(ci))
                && !cells.contains(&ci)
            {
                cells.push(ci);
            }
        }
    };
    add(&mut cells, Some(driver.cell));
    for (_, u) in ctx.net(ni).users.iter() {
        add(&mut cells, Some(u.cell));
    }
    if expand_driver_cone {
        let root = driver.cell;
        for (_, p) in ctx.cell(root).ports.iter() {
            if p.dir == PortType::In
                && let Some(n) = p.net
            {
                add(&mut cells, ctx.net(n).driver.map(|d| d.cell));
            }
        }
    }
    if cells.is_empty() || cells.len() > 8 {
        ctx.log.warning(format!(
            "agrv2k: '{netname}' cluster has unsupported size {}",
            cells.len()
        ));
        return;
    }
    let mut tiles: Vec<i32> = arch.ua.slice_tiles.iter().copied().collect();
    tiles.sort_by(|&a, &b| {
        let da = ((a >> 8) - 14).abs() + ((a & 0xff) - 4).abs();
        let db = ((b >> 8) - 14).abs() + ((b & 0xff) - 4).abs();
        da.cmp(&db).then(a.cmp(&b))
    });
    for t in tiles {
        let mut free = Vec::new();
        for z in (0..16).step_by(2) {
            let b = bel_by_name_asserted(&arch.ctx, &slice_bel_name(t, z));
            if arch.check_bel_avail(b) {
                free.push(b);
            }
        }
        if free.len() < cells.len() {
            continue;
        }
        for (i, &c) in cells.iter().enumerate() {
            arch.bind_bel(free[i], c, Strength::Locked);
        }
        arch.ctx.log.info(format!(
            "agrv2k: clustered '{netname}' producer/consumers ({} cells) at X{}Y{} even slots",
            cells.len(),
            t >> 8,
            t & 0xff
        ));
        return;
    }
    arch.ctx.log.warning(format!(
        "agrv2k: no tile has {} free even slots for '{netname}' cluster",
        cells.len()
    ));
}

/// One soft-ripple stage: two same-input combinational slices.
struct RippleStage {
    first: CellIdx,
    second: CellIdx,
    registered_inputs: BTreeSet<CellIdx>,
}

/// `pack_shared_fanin_clusters`: recognize a decomposed soft-ripple vector
/// from packed connectivity alone and pair adjacent stages into movable
/// even-slot clusters inside the witnessed region.
pub fn pack_shared_fanin_clusters(ctx: &mut Ctx, witness: &SoftRippleRegionWitness) -> Result<()> {
    if ctx.env.is_set("AGRV2K_SOFT_RIPPLE_LEGACY") {
        ctx.log
            .info("agrv2k: soft-ripple clustering disabled for legacy A/B control");
        return Ok(());
    }
    if !witness.loaded {
        bail!("agrv2k: soft-ripple clustering requires witnessed placement bounds");
    }

    let c: &Ctx = ctx;
    let eligible = |cell: CellIdx| {
        let ci = c.cell(cell);
        ci.ty == ids::GENERIC_SLICE
            && ci.bel.is_none()
            && ci.cluster.is_none()
            && !ci.attrs.contains_key(&ids::BEL)
            && !native_direct_d_pool_cell(c, Some(cell))
            && !ci.ports.contains_key(&ids::CIN)
            && !ci.ports.contains_key(&ids::COUT)
    };
    let registered =
        |cell: Option<CellIdx>| cell.is_some_and(|cell| eligible(cell) && ff_used(c, cell) != 0);
    let combinational = |cell: CellIdx| eligible(cell) && ff_used(c, cell) == 0;
    let constant_slice = |cell: CellIdx| {
        if !combinational(cell) {
            return false;
        }
        let value = int_or_default(&c.cell(cell).params, ids::INIT, 0);
        value == 0 || value == 0xffff
    };
    let fabric_users = |net: Option<NetIdx>| {
        let mut users = BTreeSet::new();
        if let Some(net) = net {
            let n = c.net(net);
            for (_, user) in n.users.iter() {
                if Some(user.cell) != n.driver.map(|d| d.cell)
                    && c.cell(user.cell).ty == ids::GENERIC_SLICE
                {
                    users.insert(user.cell);
                }
            }
        }
        users
    };
    let fabric_fanout = |net: Option<NetIdx>| fabric_users(net).len() as i32;
    let input_nets = |cell: CellIdx| {
        let mut nets = BTreeSet::new();
        for (name, port) in c.cell(cell).ports.iter() {
            if port.dir == PortType::In
                && let Some(net) = port.net
                && *name != ids::CLK
            {
                nets.insert(net);
            }
        }
        nets
    };

    let mut identical_inputs: BTreeMap<BTreeSet<NetIdx>, Vec<CellIdx>> = BTreeMap::new();
    for cell in c.cell_list() {
        if !combinational(cell) || constant_slice(cell) {
            continue;
        }
        let nets = input_nets(cell);
        if !nets.is_empty() {
            identical_inputs.entry(nets).or_default().push(cell);
        }
    }

    let mut stages: Vec<RippleStage> = Vec::new();
    for (nets, group) in &identical_inputs {
        if group.len() != 2 {
            continue;
        }
        let mut drivers = BTreeSet::new();
        for &net in nets {
            let driver = c.net(net).driver.map(|d| d.cell);
            if registered(driver) && fabric_fanout(Some(net)) >= 2 && fabric_fanout(Some(net)) <= 3
            {
                drivers.insert(driver.unwrap());
            }
        }
        if drivers.len() < 2 || drivers.len() > 3 {
            continue;
        }
        stages.push(RippleStage {
            first: group[0],
            second: group[1],
            registered_inputs: drivers,
        });
    }
    if stages.is_empty() {
        return Ok(());
    }

    let mut stage_by_cell: HashMap<CellIdx, usize> = HashMap::new();
    for (i, stage) in stages.iter().enumerate() {
        stage_by_cell.insert(stage.first, i);
        stage_by_cell.insert(stage.second, i);
    }
    let mut successors = vec![BTreeSet::<usize>::new(); stages.len()];
    let mut predecessors = vec![BTreeSet::<usize>::new(); stages.len()];
    for source in 0..stages.len() {
        for cell in [stages[source].first, stages[source].second] {
            let mut outputs = BTreeSet::new();
            for (_, port) in c.cell(cell).ports.iter() {
                let Some(net) = port.net else { continue };
                if port.dir != PortType::Out || !outputs.insert(net) {
                    continue;
                }
                let mut reached: BTreeMap<usize, BTreeSet<CellIdx>> = BTreeMap::new();
                for (_, user) in c.net(net).users.iter() {
                    if let Some(&target) = stage_by_cell.get(&user.cell)
                        && target != source
                    {
                        reached.entry(target).or_default().insert(user.cell);
                    }
                }
                for (target, users) in reached {
                    if users.len() == 2 {
                        successors[source].insert(target);
                        predecessors[target].insert(source);
                    }
                }
            }
        }
    }

    let mut capture: Vec<usize> = Vec::new();
    let mut visited: BTreeSet<usize> = BTreeSet::new();
    for origin in 0..stages.len() {
        if !visited.insert(origin) {
            continue;
        }
        let mut component = Vec::new();
        let mut queue = VecDeque::from([origin]);
        while let Some(current) = queue.pop_front() {
            component.push(current);
            let mut neighbors = successors[current].clone();
            neighbors.extend(predecessors[current].iter().copied());
            for neighbor in neighbors {
                if visited.insert(neighbor) {
                    queue.push_back(neighbor);
                }
            }
        }

        let (mut edges, mut source, mut sources, mut sinks) = (0i32, -1i64, 0, 0);
        let mut simple = true;
        let component_set: BTreeSet<usize> = component.iter().copied().collect();
        for &current in &component {
            let outgoing = successors[current]
                .iter()
                .filter(|t| component_set.contains(t))
                .count() as i32;
            let incoming = predecessors[current]
                .iter()
                .filter(|p| component_set.contains(p))
                .count() as i32;
            edges += outgoing;
            if incoming == 0 {
                source = current as i64;
                sources += 1;
            }
            sinks += i32::from(outgoing == 0);
            simple = simple && incoming <= 1 && outgoing <= 1;
        }
        simple = simple && edges == component.len() as i32 - 1 && sources == 1 && sinks == 1;
        if !simple || component.len() as i32 != witness.chain_stages {
            continue;
        }

        let mut ordered = Vec::new();
        let mut current = source;
        while current >= 0 {
            ordered.push(current as usize);
            let next = successors[current as usize]
                .iter()
                .find(|t| component_set.contains(t))
                .map_or(-1, |&t| t as i64);
            current = next;
        }
        if ordered.len() as i32 != witness.chain_stages || !capture.is_empty() {
            c.log
                .info("agrv2k: ambiguous soft-ripple topology; leaving placement unchanged");
            return Ok(());
        }
        capture = ordered;
    }
    if capture.is_empty() {
        return Ok(());
    }

    // Orient the two same-input cells by a rename-invariant structural key;
    // a true tie fails closed.
    let cell_key = |cell: CellIdx| {
        let (mut fanout, mut registered_users) = (0, 0);
        let mut outputs = BTreeSet::new();
        for (_, port) in c.cell(cell).ports.iter() {
            let Some(net) = port.net else { continue };
            if port.dir != PortType::Out || !outputs.insert(net) {
                continue;
            }
            fanout += fabric_fanout(Some(net));
            for user in fabric_users(Some(net)) {
                registered_users += i32::from(registered(Some(user)));
            }
        }
        (
            fanout,
            registered_users,
            int_or_default(&c.cell(cell).params, ids::INIT, 0),
        )
    };
    let mut oriented: Vec<(CellIdx, CellIdx)> = Vec::new();
    for &stage_index in &capture {
        let (mut first, mut second) = (stages[stage_index].first, stages[stage_index].second);
        let (first_key, second_key) = (cell_key(first), cell_key(second));
        if first_key == second_key {
            c.log
                .info("agrv2k: symmetric soft-ripple stage; leaving placement unchanged");
            return Ok(());
        }
        if first_key < second_key {
            std::mem::swap(&mut first, &mut second);
        }
        oriented.push((first, second));
    }

    // The decoded envelope covers the ripple consumers and their direct
    // registered producers only.
    let region_eligible =
        |cell: CellIdx| eligible(cell) && !constant_slice(cell) && c.cell(cell).region.is_none();
    let mut region_cells: BTreeSet<CellIdx> = BTreeSet::new();
    let mut add_region_cell = |cell: CellIdx| {
        if !region_eligible(cell) {
            return false;
        }
        region_cells.insert(cell);
        true
    };
    for &stage_index in &capture {
        if !add_region_cell(stages[stage_index].first)
            || !add_region_cell(stages[stage_index].second)
        {
            c.log.info(
                "agrv2k: soft-ripple consumer already constrained; leaving placement unchanged",
            );
            return Ok(());
        }
        for &driver in &stages[stage_index].registered_inputs {
            if !add_region_cell(driver) {
                c.log
                    .info("agrv2k: soft-ripple direct producer already constrained; leaving placement unchanged");
                return Ok(());
            }
        }
    }
    let capacity = (witness.max_x - witness.min_x + 1)
        * (witness.max_y - witness.min_y + 1)
        * witness.max_slices_per_tile;
    if region_cells.len() as i32 > capacity {
        c.log.info("agrv2k: soft-ripple semantic target exceeds witnessed capacity; leaving placement unchanged");
        return Ok(());
    }

    let region = ctx.create_rectangular_region(
        ids::AGRV2K_SOFT_RIPPLE_REGION,
        witness.min_x,
        witness.min_y,
        witness.max_x,
        witness.max_y,
    );
    let mut clusters = 0;
    let mut first_stage = 0usize;
    while (first_stage as i32) < witness.chain_stages {
        let shape = [
            (oriented[first_stage].0, Loc::new(0, 0, 0)),
            (oriented[first_stage].1, Loc::new(0, 0, 2)),
            (oriented[first_stage + 1].0, Loc::new(0, 0, 4)),
            (oriented[first_stage + 1].1, Loc::new(0, 0, 6)),
        ];
        make_relative_cluster(ctx, &shape, false)?;
        clusters += 1;
        first_stage += 2;
    }
    for &cell in &region_cells {
        ctx.cell_mut(cell).region = Some(region);
    }
    let consumers = witness.chain_stages * 2;
    ctx.log.info(format!(
        "agrv2k: captured {}-stage soft-ripple topology as {} paired-stage cluster(s) in witnessed Region X{}..{} Y{}..{} ({} semantic cells: {} consumers, {} direct registered producers)",
        witness.chain_stages,
        clusters,
        witness.min_x,
        witness.max_x,
        witness.min_y,
        witness.max_y,
        region_cells.len(),
        consumers,
        region_cells.len() as i32 - consumers
    ));
    Ok(())
}

/// The `eligible` lambda of `pack_mcu_relative_clusters`.
fn mcu_relative_eligible(ctx: &Ctx, cell: Option<CellIdx>) -> Result<bool> {
    let Some(cell) = cell else { return Ok(false) };
    let ci = ctx.cell(cell);
    if ci.ty != ids::GENERIC_SLICE
        || ci.bel.is_some()
        || ci.cluster.is_some()
        || ci.attrs.contains_key(&ids::BEL)
        || native_direct_d_pool_cell(ctx, Some(cell))
        || ci.ports.contains_key(&ids::CIN)
        || ci.ports.contains_key(&ids::COUT)
    {
        return Ok(false);
    }
    let endpoint = mcu_endpoint_requirement(ctx, Some(cell));
    if endpoint.malformed() {
        bail!(
            "agrv2k: MCU relative clustering rejects malformed typed endpoint consumer '{}': {}",
            ctx.cell_name(cell),
            endpoint.error
        );
    }
    if endpoint.active {
        return Ok(false); // retire only the typed HWDATA25 one-cell sentinel cluster
    }
    let name = ctx.cell_name(cell);
    Ok(!name.contains("PACKER") && !name.contains("CARRY_VCC"))
}

/// `pack_mcu_relative_clusters`: bounded native clusters around fabric cells
/// that touch the fixed MCU boundary.
pub fn pack_mcu_relative_clusters(ctx: &mut Ctx) -> Result<()> {
    let is_boundary_sink = |ctx: &Ctx, cell: CellIdx| {
        let ty = ctx.cell(cell).ty;
        ty == ids::MCU_DOUT || ty == ids::MCU_AHB_HREADYOUT || ty == ids::MCU_AHB_HRESP
    };

    let mut roots: Vec<CellIdx> = Vec::new();
    let mut output_boundary: HashMap<CellIdx, bool> = HashMap::new();
    for cell in ctx.cell_list() {
        if !mcu_relative_eligible(ctx, Some(cell))? {
            continue;
        }
        let (mut boundary, mut boundary_output) = (false, false);
        for (_, port) in ctx.cell(cell).ports.iter() {
            let Some(net) = port.net else { continue };
            let n = ctx.net(net);
            if port.dir == PortType::In
                && n.driver
                    .is_some_and(|d| ctx.cell(d.cell).ty == ids::MCU_DIN)
            {
                boundary = true;
            }
            if port.dir == PortType::Out {
                for (_, user) in n.users.iter() {
                    if is_boundary_sink(ctx, user.cell) {
                        boundary = true;
                        boundary_output = true;
                    }
                }
            }
        }
        if boundary {
            roots.push(cell);
            output_boundary.insert(cell, boundary_output);
        }
    }
    roots.sort_by(|&a, &b| name_cmp(ctx, a, b));

    let (mut clusters, mut members, mut paired_outputs) = (0, 0, 0);
    for root in roots {
        if !mcu_relative_eligible(ctx, Some(root))? {
            continue; // already absorbed by an earlier boundary root
        }
        let mut shape = vec![(root, Loc::new(0, 0, 0))];
        // Keep one private single-user combinational D producer beside a
        // registered output-boundary cell as a same-tile relative pair.
        if output_boundary.get(&root).copied().unwrap_or(false) {
            let mut private_drivers = Vec::new();
            for (name, port) in ctx.cell(root).ports.iter() {
                let Some(net) = port.net else { continue };
                let n = ctx.net(net);
                if *name == ids::CLK || port.dir != PortType::In {
                    continue;
                }
                let Some(driver) = n.driver else { continue };
                let live_users = n.users.len();
                if live_users != 1 {
                    continue;
                }
                if mcu_relative_eligible(ctx, Some(driver.cell))? && ff_used(ctx, driver.cell) == 0
                {
                    private_drivers.push(driver.cell);
                }
            }
            private_drivers.sort_by(|&a, &b| name_cmp(ctx, a, b));
            if let Some(&first) = private_drivers.first() {
                shape.push((first, Loc::new(0, 0, 2)));
                paired_outputs += 1;
            }
        }
        make_relative_cluster(ctx, &shape, false)?;
        clusters += 1;
        members += shape.len();
    }
    if clusters != 0 {
        ctx.log.info(format!(
            "agrv2k: formed {clusters} native MCU relative cluster(s), {members} cells ({paired_outputs} private output producer pair(s))"
        ));
    }
    Ok(())
}

/// `pack_dense` (`AGRV2K_DENSE_TILE="x,y"`): bind every still-unplaced data
/// slice to an even slot of the tile, spilling up in y.
pub fn pack_dense(arch: &mut Arch) -> Result<()> {
    let Some(e) = arch.ctx.env.get("AGRV2K_DENSE_TILE") else {
        return Ok(());
    };
    let (mut tx, mut ty) = (14, 8);
    if let Some(c) = e.find(',') {
        tx = atoi(&e[..c]);
        ty = atoi(&e[c + 1..]);
    }
    let mut dense_bels: Vec<(Loc, BelId)> = Vec::new();
    for b in (0..arch.ctx.dev.bels.len()).map(|i| BelId(i as u32)) {
        if arch.ctx.dev.bel(b).ty != ids::GENERIC_SLICE {
            continue;
        }
        let loc = arch.ctx.bel_location(b);
        if loc.x == tx && loc.y >= ty && loc.z >= 0 && loc.z <= 14 && (loc.z & 1) == 0 {
            dense_bels.push((loc, b));
        }
    }
    dense_bels.sort_by(|a, b| a.0.y.cmp(&b.0.y).then(a.0.z.cmp(&b.0.z)));
    let mut next_bel = 0;
    let mut bound = 0;
    for ci in arch.ctx.cell_list() {
        let ctx = &arch.ctx;
        if ctx.cell(ci).ty != ids::GENERIC_SLICE || ctx.cell(ci).bel.is_some() {
            continue; // only unplaced slices (carry/MCU already bound)
        }
        let endpoint = native_endpoint_requirement(ctx, Some(ci));
        if endpoint.malformed() {
            bail!(
                "agrv2k: DENSE placement rejects malformed native endpoint on '{}': {}",
                ctx.cell_name(ci),
                endpoint.error
            );
        }
        if endpoint.active() {
            continue; // diagnostic dense packing must not consume native endpoint placement
        }
        let mcu_endpoint = mcu_endpoint_requirement(ctx, Some(ci));
        if mcu_endpoint.malformed() {
            bail!(
                "agrv2k: DENSE placement rejects malformed typed MCU endpoint on '{}': {}",
                ctx.cell_name(ci),
                mcu_endpoint.error
            );
        }
        if mcu_endpoint.active {
            continue; // typed HWDATA25 direct consumer belongs to native placement
        }
        if native_direct_d_pool_cell(ctx, Some(ci)) {
            continue; // native direct-D allocation belongs to HeAP
        }
        let nm = ctx.cell_name(ci);
        if nm.contains("PACKER") || nm.contains("CARRY_VCC") {
            continue; // let constants float
        }
        while next_bel < dense_bels.len() && !arch.check_bel_avail(dense_bels[next_bel].1) {
            next_bel += 1;
        }
        if next_bel == dense_bels.len() {
            break;
        }
        arch.bind_bel(dense_bels[next_bel].1, ci, Strength::Locked);
        next_bel += 1;
        bound += 1;
    }
    if bound != 0 {
        arch.ctx.log.info(format!(
            "agrv2k: DENSE-placed {bound} data slices on even slots from ({tx},{ty})"
        ));
    }
    Ok(())
}
