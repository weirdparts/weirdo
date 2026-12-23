use super::*;

impl Arch {
    /// Whether `cell` may take `bel` under its explicit `BEL` attribute
    /// (`getBelByNameStr(attr) != bel` excludes it).
    fn explicit_bel_allows(&self, cell: CellIdx, bel: BelId) -> Result<bool> {
        match self.ctx.cell(cell).attrs.get(&ids::BEL) {
            None => Ok(true),
            Some(attr) => Ok(self.ctx.bel_by_name_checked(attr.as_string())? == bel),
        }
    }

    /// `prepare_control_placements` (line 17611): every legal same-tile slot
    /// assignment of each flexible enable cluster, keyed by root BEL index.
    pub fn prepare_control_placements(&mut self) -> Result<()> {
        self.ua.control_placements.clear();
        if !self.ctx.shared_control_enable_admitted() {
            return Ok(());
        }
        // Diagnostic-only endpoint sets for failed group matching.
        let mut slot_audit: Option<std::io::BufWriter<std::fs::File>> = None;
        if let Some(path) = self.ctx.env.get("AGRV2K_CONTROL_SLOT_AUDIT") {
            let Ok(file) = std::fs::File::create(path) else {
                bail!("agrv2k: cannot open control-slot audit");
            };
            let mut out = std::io::BufWriter::new(file);
            let _ = out.write_all(b"root\ttile\tmember\tlegal_slots\n");
            slot_audit = Some(out);
        }
        struct InfeasibleGroup {
            key: String,
            count: i32,
            candidate_tiles: i32,
        }
        let mut infeasible_groups: Vec<InfeasibleGroup> = Vec::new();
        let mut repartition = false;
        if let Some(value) = self.ctx.env.get("AGRV2K_CONTROL_REPARTITION") {
            if value != "0" && value != "1" {
                bail!("agrv2k: AGRV2K_CONTROL_REPARTITION must be 0 or 1");
            }
            repartition = value == "1";
        }
        let mut split_groups: Vec<(CellIdx, Vec<CellIdx>)> = Vec::new();
        let mut unpair_groups: Vec<(CellIdx, CellIdx)> = Vec::new();
        let mut first_infeasible = String::new();
        let all: Vec<BelId> = all_bels(&self.ctx).collect();
        for root in self.ctx.cell_list() {
            {
                let rc = self.ctx.cell(root);
                if rc.ty != ids::AGRV2K_TILE_CONTROL
                    || rc.cluster != Some(root)
                    || rc.constr_children.is_empty()
                {
                    continue;
                }
            }
            let root_ty = self.ctx.cell(root).ty;
            let mut candidates: BTreeMap<i32, ControlPlacement> = BTreeMap::new();
            let members: Vec<CellIdx> = self.ctx.cell(root).constr_children.clone();
            let enable = self.ctx.get_port(root, ids::I);
            let driver = enable.and_then(|n| self.ctx.net(n).driver).map(|d| d.cell);
            let mut driver_sites: Vec<BelId> = Vec::new();
            if let Some(d) = driver
                && self.ctx.cell(d).ty == ids::GENERIC_SLICE
                && self.ctx.cell(d).bel.is_none()
            {
                let dty = self.ctx.cell(d).ty;
                for &bel in &all {
                    if self.ctx.dev.bel(bel).ty != dty || !self.check_bel_avail(bel) {
                        continue;
                    }
                    if region_excludes(&self.ctx, d, bel) {
                        continue;
                    }
                    if !self.explicit_bel_allows(d, bel)? {
                        continue;
                    }
                    self.bind_bel(bel, d, Strength::Weak);
                    let valid = self.is_bel_location_valid(bel, false);
                    self.unbind_bel(bel);
                    if valid {
                        driver_sites.push(bel);
                    }
                }
            }
            let mut rejected_enable_source = 0;
            let mut best_subset: Vec<CellIdx> = Vec::new();
            for &sink in &all {
                if self.ctx.dev.bel(sink).ty != root_ty
                    || self.ctx.bel_location(sink).z != 16
                    || !self.check_bel_avail(sink)
                {
                    continue;
                }
                if region_excludes(&self.ctx, root, sink) {
                    continue;
                }
                let loc = self.ctx.bel_location(sink);
                let mut slots: Vec<Vec<i32>> = vec![Vec::new(); members.len()];
                let bels: Vec<BelId> = (0..18)
                    .map(|z| self.ctx.dev.bel_by_location(Loc::new(loc.x, loc.y, z)))
                    .collect();
                for (i, &member) in members.iter().enumerate() {
                    // Endpoint passes may bind a member after the cluster was
                    // packed. Preserve that binding as its sole candidate.
                    let member_bel = self.ctx.cell(member).bel;
                    if member_bel.is_some() {
                        let fixed = self.ctx.bel_location(member_bel);
                        if fixed.x == loc.x
                            && fixed.y == loc.y
                            && fixed.z >= 0
                            && fixed.z < 16
                            && !region_excludes(&self.ctx, member, member_bel)
                            && self.is_bel_location_valid(member_bel, false)
                        {
                            slots[i].push(fixed.z);
                        }
                        continue;
                    }
                    let mc = self.ctx.cell(member);
                    let (mut z_begin, mut z_end) = (0, 16);
                    if mc.ty == root_ty && mc.constr_abs_z {
                        z_begin = mc.constr_z;
                        z_end = mc.constr_z + 1;
                    }
                    let member_ty = mc.ty;
                    for z in z_begin..z_end {
                        // (The C++ reads bels[z] before this range check.)
                        if z < 0 || z >= bels.len() as i32 {
                            continue;
                        }
                        let bel = bels[z as usize];
                        if bel.is_none()
                            || self.ctx.dev.bel(bel).ty != member_ty
                            || !self.check_bel_avail(bel)
                        {
                            continue;
                        }
                        if region_excludes(&self.ctx, member, bel) {
                            continue;
                        }
                        if !self.explicit_bel_allows(member, bel)? {
                            continue;
                        }
                        self.bind_bel(bel, member, Strength::Weak);
                        let valid = self.is_bel_location_valid(bel, false);
                        self.unbind_bel(bel);
                        if valid {
                            slots[i].push(z);
                        }
                    }
                }
                if let Some(out) = slot_audit.as_mut() {
                    for (i, &member) in members.iter().enumerate() {
                        let list: Vec<String> = slots[i].iter().map(i32::to_string).collect();
                        let _ = writeln!(
                            out,
                            "{}\t{},{}\t{}\t{}",
                            self.ctx.cell_name(root),
                            loc.x,
                            loc.y,
                            self.ctx.cell_name(member),
                            list.join(",")
                        );
                    }
                    // An error below may return before the writer is dropped.
                    let _ = out.flush();
                }
                // Find distinct legal slots, not merely enough existing BELs.
                // Try the legacy assignment first to preserve it wherever valid.
                let mut selected: Vec<i32> = vec![-1; members.len()];
                let mut owner: Vec<i32> = vec![-1; 18];
                let mut legacy = true;
                for (i, &member) in members.iter().enumerate() {
                    let z = self.ctx.cell(member).constr_z;
                    if !(0..16).contains(&z) || owner[z as usize] != -1 || !slots[i].contains(&z) {
                        legacy = false;
                        break;
                    }
                    selected[i] = z;
                    owner[z as usize] = i as i32;
                }
                if !legacy {
                    owner.fill(-1);
                    selected.fill(-1);
                    let mut matched = true;
                    for i in 0..members.len() {
                        let mut seen = vec![false; 18];
                        if !augment_slot(i, &slots, &mut seen, &mut owner, &mut selected) {
                            matched = false;
                        }
                    }
                    if !matched && repartition {
                        let subset: Vec<CellIdx> = members
                            .iter()
                            .enumerate()
                            .filter(|&(i, _)| selected[i] >= 0)
                            .map(|(_, &m)| m)
                            .collect();
                        if subset.len() > best_subset.len() {
                            best_subset = subset;
                        }
                    }
                    if !matched {
                        continue;
                    }
                }
                let mut candidate: ControlPlacement = vec![(root, sink)];
                for (i, &member) in members.iter().enumerate() {
                    candidate.push((member, bels[selected[i] as usize]));
                }
                let mut candidate_bels: HashSet<BelId> = HashSet::new();
                if !candidate.iter().all(|item| candidate_bels.insert(item.1)) {
                    continue;
                }
                let mut temporary: Vec<(BelId, CellIdx)> = Vec::new();
                for &(cell, bel) in &candidate {
                    if self.ctx.cell(cell).bel.is_some() {
                        continue;
                    }
                    self.bind_bel(bel, cell, Strength::Weak);
                    temporary.push((bel, cell));
                }
                let mut valid = true;
                for &(_, bel) in &candidate {
                    valid &= self.is_bel_location_valid(bel, false);
                }
                // A tile control is a routing endpoint: its placement must
                // leave at least one legal site for the LUT driving its enable.
                if valid
                    && let Some(d) = driver
                    && self.ctx.cell(d).ty == ids::GENERIC_SLICE
                {
                    let mut source_valid = false;
                    let dbel = self.ctx.cell(d).bel;
                    if dbel.is_some() {
                        source_valid = self.is_bel_location_valid(dbel, false);
                    } else {
                        for &bel in &driver_sites {
                            if !self.check_bel_avail(bel) {
                                continue;
                            }
                            self.bind_bel(bel, d, Strength::Weak);
                            source_valid = self.is_bel_location_valid(bel, false);
                            self.unbind_bel(bel);
                            if source_valid {
                                break;
                            }
                        }
                    }
                    if !source_valid {
                        valid = false;
                        rejected_enable_source += 1;
                    }
                }
                // A paired root has a second independent enable driver, which
                // must retain a legal source site under the same binding.
                if valid && self.ctx.dual_native_control_enabled() {
                    for &member in &members {
                        if self.ctx.cell(member).ty != root_ty {
                            continue;
                        }
                        let child_enable = self.ctx.get_port(member, ids::I);
                        let child_driver = child_enable
                            .and_then(|n| self.ctx.net(n).driver)
                            .map(|d| d.cell);
                        let Some(cd) =
                            child_driver.filter(|&cd| self.ctx.cell(cd).ty == ids::GENERIC_SLICE)
                        else {
                            continue;
                        };
                        let cd_bel = self.ctx.cell(cd).bel;
                        let mut source_valid = if cd_bel.is_some() {
                            self.is_bel_location_valid(cd_bel, false)
                        } else {
                            false
                        };
                        if cd_bel.is_none() {
                            let cd_ty = self.ctx.cell(cd).ty;
                            for &dbel in &all {
                                if self.ctx.dev.bel(dbel).ty != cd_ty || !self.check_bel_avail(dbel)
                                {
                                    continue;
                                }
                                if region_excludes(&self.ctx, cd, dbel) {
                                    continue;
                                }
                                if !self.explicit_bel_allows(cd, dbel)? {
                                    continue;
                                }
                                self.bind_bel(dbel, cd, Strength::Weak);
                                source_valid = self.is_bel_location_valid(dbel, false);
                                self.unbind_bel(dbel);
                                if source_valid {
                                    break;
                                }
                            }
                        }
                        if !source_valid {
                            valid = false;
                            rejected_enable_source += 1;
                            break;
                        }
                    }
                }
                for &(bel, cell) in temporary.iter().rev() {
                    if self.ctx.bound_bel_cell(bel) == Some(cell) {
                        self.unbind_bel(bel);
                    }
                }
                if valid {
                    candidates.entry(sink.0 as i32).or_insert(candidate);
                }
            }
            let n_candidates = candidates.len();
            self.ua.control_placements.insert(root, candidates);
            self.ctx.log.info(format!(
                "agrv2k: flexible enable cluster '{}': {} register(s), {} legal tile assignment(s)",
                self.ctx.cell_name(root),
                members.len() as i32,
                n_candidates as i32
            ));
            self.ctx.log.info(format!(
                "agrv2k:   {rejected_enable_source} tile assignment(s) excluded by enable-driver reachability"
            ));
            if n_candidates == 0 {
                let unplaced = |c: CellIdx| {
                    let ci = self.ctx.cell(c);
                    ci.bel.is_none() && !ci.attrs.contains_key(&ids::BEL)
                };
                let mut movable = unplaced(root);
                for &member in &members {
                    movable &= unplaced(member);
                }
                let mut secondary: Option<CellIdx> = None;
                for &member in &members {
                    if self.ctx.cell(member).ty != ids::AGRV2K_TILE_CONTROL {
                        continue;
                    }
                    if secondary.is_some() {
                        bail!("agrv2k: paired cluster has multiple secondary controls");
                    }
                    secondary = Some(member);
                }
                // A heterogeneous pair must first fall back to its two real
                // enable groups.
                if let Some(second) = secondary.filter(|_| movable) {
                    unpair_groups.push((root, second));
                } else if secondary.is_none()
                    && repartition
                    && movable
                    && !best_subset.is_empty()
                    && best_subset.len() < members.len()
                {
                    split_groups.push((root, best_subset.clone()));
                }
                if first_infeasible.is_empty() {
                    first_infeasible = self.ctx.cell_name(root).to_string();
                }
                // Only the explicit driver-reachability contradiction is a
                // selective-lowering certificate.
                let mut key = String::new();
                let mut identified = rejected_enable_source > 0;
                for &member in &members {
                    let Some(id) = self
                        .ctx
                        .cell(member)
                        .attrs
                        .get(&ids::AGRV2K_ENABLE_GROUP_ID)
                    else {
                        identified = false;
                        break;
                    };
                    let value = id.as_string();
                    if value.len() != 16
                        || !value.bytes().all(|c| b"0123456789abcdef".contains(&c))
                        || (!key.is_empty() && value != key)
                    {
                        identified = false;
                        break;
                    }
                    key = value.to_string();
                }
                if identified && !key.is_empty() {
                    infeasible_groups.push(InfeasibleGroup {
                        key,
                        count: members.len() as i32,
                        candidate_tiles: rejected_enable_source,
                    });
                }
            }
        }
        drop(slot_audit);
        let enable_attr = clock_enable_net_attr();
        if !unpair_groups.is_empty() {
            for &(first_root, second_root) in &unpair_groups {
                let members = self.ctx.cell(first_root).constr_children.clone();
                let enable_of = |ctx: &Ctx, c: CellIdx| -> Result<String> {
                    Ok(ctx
                        .cell(c)
                        .attrs
                        .get(&enable_attr)
                        .ok_or_else(|| anyhow!("map::at"))?
                        .as_string()
                        .to_string())
                };
                let first_enable = enable_of(&self.ctx, first_root)?;
                let second_enable = enable_of(&self.ctx, second_root)?;
                let mut first: Vec<(CellIdx, Loc)> = vec![(first_root, Loc::new(0, 0, 16))];
                let mut second: Vec<(CellIdx, Loc)> = vec![(second_root, Loc::new(0, 0, 16))];
                self.ctx.cell_mut(first_root).constr_children.clear();
                self.ctx.cell_mut(second_root).constr_children.clear();
                self.ctx.cell_mut(first_root).cluster = None;
                self.ctx.cell_mut(second_root).cluster = None;
                for &member in &members {
                    if member == second_root {
                        continue;
                    }
                    let mc = self.ctx.cell(member);
                    let Some(attr) = mc
                        .attrs
                        .get(&enable_attr)
                        .filter(|_| mc.ty == ids::GENERIC_SLICE)
                    else {
                        bail!("agrv2k: malformed member in paired native group");
                    };
                    let enable = attr.as_string().to_string();
                    if enable != first_enable && enable != second_enable {
                        bail!("agrv2k: paired member has an unrelated enable");
                    }
                    self.ctx.cell_mut(member).cluster = None;
                    let shape = if enable == first_enable {
                        &mut first
                    } else {
                        &mut second
                    };
                    let z = shape.len() as i32 - 1;
                    shape.push((member, Loc::new(0, 0, z)));
                }
                make_relative_cluster(&mut self.ctx, &first, true)?;
                make_relative_cluster(&mut self.ctx, &second, true)?;
                self.ctx.log.info(format!(
                    "agrv2k: unpair infeasible native groups '{}' and '{}'; preserve both enables",
                    self.ctx.cell_name(first_root),
                    self.ctx.cell_name(second_root)
                ));
            }
            // `ctx->assignArchInfo()`: a port without `bel_pins` already maps
            // to its own bel pin here, so there is nothing to refresh.
            return self.prepare_control_placements();
        }
        if !split_groups.is_empty() {
            // Partition only an impossible group; each recursive pass must
            // reduce its size. A partial matching is a grouping proposal, not
            // admission: complete simultaneous and driver checks rerun below.
            for (root, keep_members) in &split_groups {
                let root = *root;
                let old_members = self.ctx.cell(root).constr_children.clone();
                let keep: HashSet<CellIdx> = keep_members.iter().copied().collect();
                let root_name = self.ctx.cell_name(root).to_string();
                let mut name = format!("{root_name}$split");
                let mut index = 0;
                while self
                    .ctx
                    .find_id(&name)
                    .is_some_and(|id| self.ctx.cells.contains_key(&id))
                {
                    name = format!("{root_name}$split{index}");
                    index += 1;
                }
                let name_id = self.ctx.id(&name);
                let root_ty = self.ctx.cell(root).ty;
                let added = self.ctx.new_detached_cell(name_id, root_ty);
                let attrs = self.ctx.cell(root).attrs.clone();
                let region = self.ctx.cell(root).region;
                self.ctx.cell_mut(added).attrs = attrs;
                self.ctx.cell_mut(added).region = region;
                self.ctx.add_input(added, ids::I);
                if let Some(n) = self.ctx.get_port(root, ids::I) {
                    self.ctx.connect_port(added, ids::I, n);
                }
                let mut first: Vec<(CellIdx, Loc)> = vec![(root, Loc::new(0, 0, 16))];
                let mut second: Vec<(CellIdx, Loc)> = vec![(added, Loc::new(0, 0, 16))];
                self.ctx.cell_mut(root).constr_children.clear();
                self.ctx.cell_mut(root).cluster = None;
                for &member in &old_members {
                    self.ctx.cell_mut(member).cluster = None;
                    let shape = if keep.contains(&member) {
                        &mut first
                    } else {
                        &mut second
                    };
                    let z = shape.len() as i32 - 1;
                    shape.push((member, Loc::new(0, 0, z)));
                }
                make_relative_cluster(&mut self.ctx, &first, true)?;
                make_relative_cluster(&mut self.ctx, &second, true)?;
                self.ctx.log.info(format!(
                    "agrv2k: repartition impossible enable group '{root_name}': {} -> {} + {} registers",
                    old_members.len() as i32,
                    first.len() as i32 - 1,
                    second.len() as i32 - 1
                ));
                self.ctx.attach_cell(added);
            }
            // `ctx->assignArchInfo()`: nothing to refresh (see above).
            return self.prepare_control_placements();
        }
        if let Some(report) = self.ctx.env.get("AGRV2K_NATIVE_ENABLE_INFEASIBLE_REPORT")
            && !infeasible_groups.is_empty()
        {
            // The CLI supplies a fresh path per invocation and archives it.
            // Only validated hexadecimal IDs and numeric values are written.
            let temporary = format!("{report}.tmp");
            let mut out = String::from(
                "{\"schema\":\"agrv2k.native-enable-infeasible.v1\",\"stage\":\"prepare_control_placements\",\"groups\":[",
            );
            for (i, g) in infeasible_groups.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                out.push_str(&format!(
                    "{{\"key\":\"{}\",\"native_ff_count\":{},\"candidate_tiles\":{},\"legal_tiles\":0,\"rejected_enable_driver\":{}}}",
                    g.key, g.count, g.candidate_tiles, g.candidate_tiles
                ));
            }
            out.push_str("]}\n");
            let Ok(mut file) = std::fs::File::create(&temporary) else {
                bail!("agrv2k: cannot write native-enable infeasibility report");
            };
            if file.write_all(out.as_bytes()).is_err()
                || std::fs::rename(&temporary, report).is_err()
            {
                bail!("agrv2k: cannot finalize native-enable infeasibility report");
            }
        }
        if !first_infeasible.is_empty() {
            return Err(crate::pnr::FailureKind::EnableCluster.error(format_args!(
                "agrv2k: clock-enable cluster '{first_infeasible}' has no legal same-tile slot assignment"
            )));
        }
        Ok(())
    }

    /// `preflight_carry_graph` (line 17955): `AGRV2K_CARRY_GRAPH_PREFLIGHT=1`
    /// requires every carry cluster to have a typed footprint with ingress for
    /// all connected inputs (occupancy ignored).
    pub fn preflight_carry_graph(&self) -> Result<()> {
        let ctx = &self.ctx;
        let Some(option) = ctx.env.get("AGRV2K_CARRY_GRAPH_PREFLIGHT") else {
            return Ok(());
        };
        if option == "0" {
            return Ok(());
        }
        if option != "1" {
            bail!("agrv2k: AGRV2K_CARRY_GRAPH_PREFLIGHT must be 0 or 1");
        }
        for root in ctx.cell_list() {
            let rc = ctx.cell(root);
            if rc.cluster != Some(root)
                || rc.constr_children.is_empty()
                || ctx.get_port(root, ids::COUT).is_none()
            {
                continue;
            }
            let (mut footprints, mut with_ingress) = (0, 0);
            for candidate in all_bels(ctx) {
                if ctx.dev.bel(candidate).ty != rc.ty
                    || !self.carry_cluster_footprint_valid(root, candidate, false, true)
                {
                    continue;
                }
                footprints += 1;
                let origin = ctx.bel_location(candidate);
                let mut valid = slice_data_inputs_have_ingress(self, root, candidate, false);
                for &member in &rc.constr_children {
                    let m = ctx.cell(member);
                    let loc = Loc::new(
                        origin.x + m.constr_x,
                        origin.y + m.constr_y,
                        if m.constr_abs_z {
                            m.constr_z
                        } else {
                            origin.z + m.constr_z
                        },
                    );
                    let bel = ctx.dev.bel_by_location(loc);
                    valid &=
                        bel.is_some() && slice_data_inputs_have_ingress(self, member, bel, false);
                }
                if valid {
                    with_ingress += 1;
                }
            }
            ctx.log.info(format!(
                "agrv2k: carry graph preflight '{}': {footprints} typed footprints, {with_ingress} with all connected input ingress",
                ctx.cell_name(root)
            ));
            if with_ingress == 0 {
                return Err(crate::pnr::FailureKind::CarryGraph.error(format_args!(
                    "agrv2k: CARRY_GRAPH_INFEASIBLE: cluster '{}' has no typed footprint with all connected input ingress (occupancy ignored)",
                    ctx.cell_name(root)
                )));
            }
        }
        Ok(())
    }
}
