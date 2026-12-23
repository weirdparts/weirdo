use super::*;

impl Arch {
    /// Free `GENERIC_SLICE` bels in tiles `x0..=xmax`, `y0..=y1`.
    fn free_slice_bels(&self, x0: i32, xmax: i32, y0: i32, y1: i32) -> i32 {
        let mut count = 0;
        for x in x0..=xmax {
            for y in y0..=y1 {
                for &bel in self.ctx.bels_by_tile(x, y) {
                    if self.ctx.dev.bel(bel).ty == ids::GENERIC_SLICE && self.check_bel_avail(bel) {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    /// `constrain_mcu_regions` (line 16932): native placer only; bounded,
    /// witnessed eastward Regions for MCU-fed cones.
    pub fn constrain_mcu_regions(&mut self) -> Result<()> {
        // CONDPLACE is the already-qualified constructive placer and binds
        // every ordinary slice during pack(). Native Regions are for the
        // untouched nextpnr placement rung.
        if self.ctx.env.is_set("AGRV2K_CONDPLACE") {
            return Ok(());
        }
        let w = self.ua.mcu_region_witness;
        if !w.loaded {
            bail!("agrv2k: native MCU Regions require witnessed placement bounds");
        }

        let slice_type = ids::GENERIC_SLICE;
        // Regions already active encode earlier, stronger placement knowledge:
        // snapshot them before creating any broad MCU Region.
        let mut prior_slice_regions: BTreeSet<u32> = BTreeSet::new();
        for cell in self.ctx.cell_list() {
            let ci = self.ctx.cell(cell);
            if ci.ty != slice_type {
                continue;
            }
            if let Some(r) = ci.region
                && self.ctx.regions[r.0 as usize].constr_bels
            {
                prior_slice_regions.insert(r.0);
            }
        }
        // The C++ orders these sets by `CellInfo*`; cell index order here.
        let mut candidates: BTreeSet<CellIdx> = BTreeSet::new();
        for cell in self.ctx.cell_list() {
            let typed_endpoint = mcu_endpoint_requirement(&self.ctx, Some(cell));
            if typed_endpoint.malformed() {
                bail!(
                    "agrv2k: MCU Region rejects malformed typed endpoint on '{}': {}",
                    self.ctx.cell_name(cell),
                    typed_endpoint.error
                );
            }
            let ci = self.ctx.cell(cell);
            if ci.ty == slice_type
                && ci.bel.is_none()
                && !ci.attrs.contains_key(&ids::BEL)
                && ci.region.is_none()
                && ci.cluster.is_none()
                && !native_direct_d_pool_cell(&self.ctx, Some(cell))
                && !typed_endpoint.active
            {
                candidates.insert(cell);
            }
        }
        if candidates.is_empty() {
            return Ok(());
        }

        let mut downstream: HashMap<CellIdx, BTreeSet<CellIdx>> = HashMap::new();
        let mut upstream: HashMap<CellIdx, BTreeSet<CellIdx>> = HashMap::new();
        for &cell in &candidates {
            let mut outputs: BTreeSet<NetIdx> = BTreeSet::new();
            for port in [ids::Q, ids::F, ids::COUT] {
                let Some(net) = self.ctx.get_port(cell, port) else {
                    continue;
                };
                if !outputs.insert(net) {
                    continue;
                }
                for (_, user) in self.ctx.net(net).users.iter() {
                    if user.cell != cell && candidates.contains(&user.cell) {
                        downstream.entry(cell).or_default().insert(user.cell);
                        upstream.entry(user.cell).or_default().insert(cell);
                    }
                }
            }
        }

        #[derive(Clone, Copy)]
        struct ConeState {
            cell: CellIdx,
            row: i32,
            depth: i32,
        }
        let mut seeds: Vec<ConeState> = Vec::new();
        for anchor in self.ctx.cell_list() {
            let ai = self.ctx.cell(anchor);
            if ai.ty != slice_type || ai.bel.is_none() {
                continue;
            }
            let Some(row_attr) = ai.attrs.get(&ids::AGRV2K_MCU_ENTRY_ROW) else {
                continue;
            };
            let row = row_attr.as_int64() as i32;
            let mut outputs: BTreeSet<NetIdx> = BTreeSet::new();
            for port in [ids::Q, ids::F] {
                let Some(net) = self.ctx.get_port(anchor, port) else {
                    continue;
                };
                if !outputs.insert(net) {
                    continue;
                }
                for (_, user) in self.ctx.net(net).users.iter() {
                    if candidates.contains(&user.cell) {
                        seeds.push(ConeState {
                            cell: user.cell,
                            row,
                            depth: 1,
                        });
                    }
                }
            }
        }
        // Typed AHB inputs such as HSIZE have their own fixed hard BELs and do
        // not pass through pack_entry_anchor(). Discover them from a unique
        // MCU-typed BEL whose DIN/RESETN output is rooted on the witnessed X13
        // boundary.
        let mut typed_seeds = 0;
        let resetn = self.ctx.find_id("RESETN");
        for source in self.ctx.cell_list() {
            let source_ty = self.ctx.cell(source).ty;
            if !self.ctx.s(source_ty).starts_with("MCU") {
                continue;
            }
            let mut source_bel = self.ctx.cell(source).bel;
            if source_bel.is_none() {
                let mut matches = 0;
                for bel in all_bels(&self.ctx) {
                    if self.ctx.dev.bel(bel).ty == source_ty {
                        source_bel = bel;
                        matches += 1;
                    }
                }
                if matches != 1 {
                    continue;
                }
            }
            for port in [Some(ids::DIN), resetn] {
                let Some(port) = port else { continue };
                let Some(pi) = self.ctx.cell(source).ports.get(&port) else {
                    continue;
                };
                let (PortType::Out, Some(net)) = (pi.dir, pi.net) else {
                    continue;
                };
                let source_wire = self.ctx.bel_pin_wire_checked(source_bel, port)?;
                if source_wire.is_none() {
                    continue;
                }
                let mut scan = Scan::new(self.ctx.wire_name(source_wire));
                let parsed = (|| {
                    scan.lit("X")?;
                    let x = scan.int()?;
                    scan.lit("Y")?;
                    Some((x, scan.int()?))
                })();
                let Some((boundary_x, row)) = parsed else {
                    continue;
                };
                if boundary_x != 13 || row < w.min_y || row > w.max_y {
                    continue;
                }
                let users: Vec<CellIdx> = self
                    .ctx
                    .net(net)
                    .users
                    .iter()
                    .map(|(_, u)| u.cell)
                    .collect();
                for user in users {
                    if candidates.contains(&user) {
                        seeds.push(ConeState {
                            cell: user,
                            row,
                            depth: 1,
                        });
                        typed_seeds += 1;
                        continue;
                    }
                    let typed_endpoint = mcu_endpoint_requirement(&self.ctx, Some(user));
                    if !typed_endpoint.active {
                        continue;
                    }
                    // The exact direct HWDATA25 consumer is native-placed and
                    // receives no broad Region; seed its first fabric successors.
                    let mut outputs: BTreeSet<NetIdx> = BTreeSet::new();
                    for output_name in [ids::Q, ids::F] {
                        let Some(output) = self.ctx.get_port(user, output_name) else {
                            continue;
                        };
                        if !outputs.insert(output) {
                            continue;
                        }
                        for (_, successor) in self.ctx.net(output).users.iter() {
                            if candidates.contains(&successor.cell) {
                                seeds.push(ConeState {
                                    cell: successor.cell,
                                    row,
                                    depth: 1,
                                });
                                typed_seeds += 1;
                            }
                        }
                    }
                }
            }
        }
        seeds.sort_by(|a, b| {
            a.row
                .cmp(&b.row)
                .then_with(|| self.ctx.cell_name(a.cell).cmp(self.ctx.cell_name(b.cell)))
        });
        if seeds.is_empty() {
            return Ok(());
        }
        if typed_seeds != 0 {
            self.ctx.log.info(format!(
                "agrv2k: native MCU Regions added {typed_seeds} typed hard-input cone seed(s)"
            ));
        }

        let mut depth_limit = 8;
        if let Some(value) = self.ctx.env.get("AGRV2K_MCU_CONE_DEPTH") {
            depth_limit = 1.max(atoi(value));
        }
        let mut row_depth: HashMap<CellIdx, BTreeMap<i32, i32>> = HashMap::new();
        let mut queue: VecDeque<ConeState> = seeds.iter().copied().collect();
        while let Some(state) = queue.pop_front() {
            if state.depth > depth_limit || cell_on_core_clock(&self.ctx, state.cell) {
                continue;
            }
            let rows = row_depth.entry(state.cell).or_default();
            if let Some(&old) = rows.get(&state.row)
                && old <= state.depth
            {
                continue;
            }
            rows.insert(state.row, state.depth);
            if let Some(next_cells) = downstream.get(&state.cell) {
                for &next in next_cells {
                    // Logic on the cores' clock sits behind the bus handshake.
                    if !cell_on_core_clock(&self.ctx, next) {
                        queue.push_back(ConeState {
                            cell: next,
                            row: state.row,
                            depth: state.depth + 1,
                        });
                    }
                }
            }
        }

        let reachable: BTreeSet<CellIdx> = row_depth.keys().copied().collect();
        let mut stable_cells: Vec<CellIdx> = reachable.iter().copied().collect();
        stable_cells.sort_by(|&a, &b| self.ctx.cell_name(a).cmp(self.ctx.cell_name(b)));

        let (mut region_index, mut constrained_cells) = (0, 0);
        let mut assigned: BTreeSet<CellIdx> = BTreeSet::new();
        let empty = BTreeSet::new();
        for &origin in &stable_cells {
            if assigned.contains(&origin) {
                continue;
            }
            let mut component: Vec<CellIdx> = Vec::new();
            let mut component_queue: VecDeque<CellIdx> = VecDeque::new();
            assigned.insert(origin);
            component_queue.push_back(origin);
            while let Some(cell) = component_queue.pop_front() {
                component.push(cell);
                for &next in downstream.get(&cell).unwrap_or(&empty) {
                    if reachable.contains(&next) && assigned.insert(next) {
                        component_queue.push_back(next);
                    }
                }
                for &next in upstream.get(&cell).unwrap_or(&empty) {
                    if reachable.contains(&next) && assigned.insert(next) {
                        component_queue.push_back(next);
                    }
                }
            }
            component.sort_by(|&a, &b| self.ctx.cell_name(a).cmp(self.ctx.cell_name(b)));

            let mut min_row = w.max_y;
            let mut max_row = w.min_y;
            for cell in &component {
                for &row in row_depth[cell].keys() {
                    min_row = min_row.min(row);
                    max_row = max_row.max(row);
                }
            }
            min_row = w.min_y.max(min_row);
            max_row = w.max_y.min(max_row);
            let mut y0 = w.min_y.max(min_row - 1);
            let mut y1 = y0.max(max_row);
            while y1 - y0 + 1 < 3 {
                if y0 > w.min_y {
                    y0 -= 1;
                } else if y1 < w.max_y {
                    y1 += 1;
                } else {
                    break;
                }
            }

            // Size a broad Region from the real component cell count at the
            // witnessed maximum slices per tile, plus 20% routing slack.
            let n = component.len() as i32;
            let dense_tiles = (n + w.max_slices_per_tile - 1) / w.max_slices_per_tile;
            let desired_tiles = dense_tiles + 1.max((dense_tiles + 4) / 5);
            let height = y1 - y0 + 1;
            let width = 2.max((desired_tiles + height - 1) / height);
            let x0 = w.min_x;
            let mut x1 = w.max_x.min(x0 + width - 1);
            while self.free_slice_bels(x0, x1, y0, y1) < n && x1 < w.max_x {
                x1 += 1;
            }
            while self.free_slice_bels(x0, x1, y0, y1) < n && (y0 > w.min_y || y1 < w.max_y) {
                if y1 < w.max_y {
                    y1 += 1;
                }
                if self.free_slice_bels(x0, x1, y0, y1) < n && y0 > w.min_y {
                    y0 -= 1;
                }
            }
            if self.free_slice_bels(x0, x1, y0, y1) < n {
                return Err(crate::pnr::FailureKind::RegionCapacity.error(format_args!(
                    "agrv2k: witnessed MCU Region X{x0}..{x1} Y{y0}..{y1} has only {} free slice BELs for a {n}-cell cone",
                    self.free_slice_bels(x0, x1, y0, y1)
                )));
            }

            let mut overlapping_prior_regions = 0;
            for &prior in &prior_slice_regions {
                let overlaps = self.ctx.regions[prior as usize].bels.iter().any(|&bel| {
                    if self.ctx.dev.bel(bel).ty != slice_type {
                        return false;
                    }
                    let loc = self.ctx.bel_location(bel);
                    loc.x >= x0 && loc.x <= x1 && loc.y >= y0 && loc.y <= y1
                });
                overlapping_prior_regions += overlaps as i32;
            }
            if overlapping_prior_regions != 0 {
                self.ctx.log.info(format!(
                    "agrv2k: broad heuristic MCU Region yields for {n}-cell cone at X{x0}..{x1} Y{y0}..{y1} overlapping {overlapping_prior_regions} active prior Region(s); hard endpoint/site/pin legality remains active"
                ));
                continue;
            }

            let region_label = format!("AGRV2K_MCU_CONE_{region_index}");
            region_index += 1;
            let region_name = self.ctx.id(&region_label);
            let region = self
                .ctx
                .create_rectangular_region(region_name, x0, y0, x1, y1);
            for &cell in &component {
                self.ctx.cell_mut(cell).region = Some(region);
                constrained_cells += 1;
            }
            self.ctx.log.info(format!(
                "agrv2k: native Region {region_label} constrains {n}-cell MCU-fed cone to X{x0}..{x1} Y{y0}..{y1} ({desired_tiles} dense + routing-slack tiles)"
            ));
        }
        if constrained_cells != 0 {
            self.ctx.log.event(crate::log::Event::McuRegions);
            self.ctx.log.info(format!(
                "agrv2k: native Region-constrained {constrained_cells} MCU-fed cell(s) in {region_index} cone(s)"
            ));
        }
        Ok(())
    }
}
