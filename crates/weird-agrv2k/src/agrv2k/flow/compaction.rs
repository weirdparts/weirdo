use super::*;

impl Arch {
    fn tile_of(&self, bel: BelId) -> (i32, i32) {
        let l = self.ctx.bel_location(bel);
        (l.x, l.y)
    }

    /// Placed slices per tile.
    fn compact_counts(&self, slices: &[CellIdx]) -> BTreeMap<(i32, i32), i32> {
        let mut result = BTreeMap::new();
        for &cell in slices {
            *result
                .entry(self.tile_of(self.ctx.cell(cell).bel))
                .or_insert(0) += 1;
        }
        result
    }

    /// Compaction cost: tiles, concentration, optional timing, then HPWL.
    fn compact_score(
        &self,
        slices: &[CellIdx],
        timing: Option<&PlacementTimingCost>,
    ) -> CompactScore {
        let occupied = self.compact_counts(slices);
        let mut concentration: i64 = 0;
        for &count in occupied.values() {
            concentration += i64::from(count) * i64::from(count);
        }
        let wirelength = self
            .ctx
            .net_list()
            .into_iter()
            .map(|net| self.compact_net_hpwl(net))
            .sum();
        let timing = timing.map_or(0, |t| {
            self.ctx
                .net_list()
                .into_iter()
                .map(|n| t.net_cost(self, n))
                .sum()
        });
        CompactScore {
            tiles: occupied.len() as i32,
            concentration: -concentration,
            timing,
            wirelength,
        }
    }

    /// One net's part of the compaction HPWL (clock sinks left out).
    fn compact_net_hpwl(&self, net: NetIdx) -> i64 {
        let n = self.ctx.net(net);
        let Some(driver) = n.driver else { return 0 };
        let dbel = self.ctx.cell(driver.cell).bel;
        if dbel.is_none() {
            return 0;
        }
        let source = self.ctx.bel_location(dbel);
        let (mut x0, mut x1, mut y0, mut y1) = (source.x, source.x, source.y, source.y);
        for (_, user) in n.users.iter() {
            let ubel = self.ctx.cell(user.cell).bel;
            if ubel.is_none() || user.port == ids::CLK {
                continue;
            }
            let sink = self.ctx.bel_location(ubel);
            x0 = x0.min(sink.x);
            x1 = x1.max(sink.x);
            y0 = y0.min(sink.y);
            y1 = y1.max(sink.y);
        }
        i64::from((x1 - x0) + (y1 - y0))
    }

    /// `compact_score` after moving `original` to `candidate`, from the score
    /// `base` and slice counts `occupied` before the move and the HPWL
    /// `before` of `nets`, the nets the moved cells touch.
    fn compact_score_after(
        &self,
        base: CompactScore,
        occupied: &BTreeMap<(i32, i32), i32>,
        original: &ControlPlacement,
        candidate: &ControlPlacement,
        before: &CompactNetCost<'_>,
        timing: Option<&PlacementTimingCost>,
    ) -> CompactScore {
        let mut counts: BTreeMap<(i32, i32), i32> = BTreeMap::new();
        for (placement, step) in [(original, -1), (candidate, 1)] {
            for &(cell, bel) in placement {
                if self.ctx.cell(cell).ty != ids::GENERIC_SLICE {
                    continue;
                }
                let tile = self.tile_of(bel);
                *counts
                    .entry(tile)
                    .or_insert_with(|| occupied.get(&tile).copied().unwrap_or(0)) += step;
            }
        }
        let (mut tiles, mut concentration) = (base.tiles, -base.concentration);
        for (tile, &new) in &counts {
            let old = occupied.get(tile).copied().unwrap_or(0);
            concentration += i64::from(new) * i64::from(new) - i64::from(old) * i64::from(old);
            tiles += i32::from(new > 0) - i32::from(old > 0);
        }
        let after: i64 = before.nets.iter().map(|&n| self.compact_net_hpwl(n)).sum();
        let after_timing = timing.map_or(0, |t| {
            before.nets.iter().map(|&n| t.net_cost(self, n)).sum()
        });
        CompactScore {
            tiles,
            concentration: -concentration,
            timing: base.timing - before.timing + after_timing,
            wirelength: base.wirelength - before.wirelength + after,
        }
    }

    /// `compact_placed_tiles` (line 18062): bounded, opt-in
    /// (`AGRV2K_TILE_COMPACT=1`) placement refinement moving whole clusters
    /// atomically; every move must improve the packing/timing score and keep
    /// every placement predicate. Timing mode also forbids a weighted-delay
    /// increase relative to the placement before each cluster move.
    pub fn compact_placed_tiles(&mut self) -> Result<()> {
        self.compact_placed_tiles_with_timing(None, None)
    }

    pub(super) fn compact_placed_tiles_with_timing(
        &mut self,
        timing: Option<&PlacementTimingCost>,
        mut refresh: Option<&mut RefreshPlacementTiming<'_>>,
    ) -> Result<()> {
        let option = self.ctx.env.get("AGRV2K_TILE_COMPACT_TIMING");
        anyhow::ensure!(
            option.is_none_or(|v| v == "0" || v == "1"),
            "agrv2k: AGRV2K_TILE_COMPACT_TIMING must be 0 or 1"
        );
        let needs_timing =
            option == Some("1") && crate::place::setting_bool(&self.ctx, "timing_driven", true);
        let Some(option) = self.ctx.env.get("AGRV2K_TILE_COMPACT") else {
            return Ok(());
        };
        if option == "0" {
            return Ok(());
        }
        if option != "1" {
            bail!("agrv2k: AGRV2K_TILE_COMPACT must be 0 or 1");
        }
        anyhow::ensure!(
            !needs_timing || timing.is_some(),
            "agrv2k: timing-aware tile compaction needs placement timing weights"
        );
        let mut timing = if needs_timing { timing } else { None };
        let mut refreshed;
        let mut refreshes = 0;
        let mut changed_weights = 0;
        let mut slices: Vec<CellIdx> = Vec::new();
        let mut roots: Vec<CellIdx> = Vec::new();
        for cell in self.ctx.cell_list() {
            let ci = self.ctx.cell(cell);
            if ci.bel.is_none() {
                continue;
            }
            if ci.ty == ids::GENERIC_SLICE {
                slices.push(cell);
            }
            if (ci.ty == ids::GENERIC_SLICE || ci.ty == ids::AGRV2K_TILE_CONTROL)
                && (ci.cluster.is_none() || ci.cluster == Some(cell))
            {
                roots.push(cell);
            }
        }
        for &cell in &slices {
            if !self.is_bel_location_valid(self.ctx.cell(cell).bel, false) {
                return Err(crate::pnr::FailureKind::Placement.error(format_args!(
                    "agrv2k: compaction requires a legal initial placement ({})",
                    self.ctx.cell_name(cell)
                )));
            }
        }
        let initial = self.compact_score(&slices, timing);
        let mut current = initial;
        let mut timing_rejected = 0;
        let (mut trials, mut accepted, mut passes) = (0, 0, 0);
        // Explicit bounded search, not a claim that exhaustion proves no fit.
        const TRIAL_LIMIT: i32 = 20000;
        while passes < 4 && trials < TRIAL_LIMIT {
            let before = accepted;
            let occupied = self.compact_counts(&slices);
            let occ = |tile: (i32, i32)| occupied.get(&tile).copied().unwrap_or(0);
            roots.sort_by(|&a, &b| {
                (
                    occ(self.tile_of(self.ctx.cell(a).bel)),
                    self.ctx.cell_name(a),
                )
                    .cmp(&(
                        occ(self.tile_of(self.ctx.cell(b).bel)),
                        self.ctx.cell_name(b),
                    ))
            });
            for &root in &roots {
                if trials >= TRIAL_LIMIT {
                    break;
                }
                self.ctx.check_deadline()?;
                let root_cluster = self.ctx.cell(root).cluster;
                let mut original: ControlPlacement = Vec::new();
                match root_cluster {
                    None => original.push((root, self.ctx.cell(root).bel)),
                    Some(cluster) => {
                        for cell in self.ctx.cell_list() {
                            if self.ctx.cell(cell).cluster == Some(cluster) {
                                original.push((cell, self.ctx.cell(cell).bel));
                            }
                        }
                    }
                }
                let mut strengths: HashMap<CellIdx, Strength> = HashMap::new();
                let mut movable = true;
                for &(cell, bel) in &original {
                    let ci = self.ctx.cell(cell);
                    if bel.is_none()
                        || ci.bel_strength >= Strength::Fixed
                        || ci.attrs.contains_key(&ids::BEL)
                    {
                        movable = false;
                        break;
                    }
                    strengths.insert(cell, ci.bel_strength);
                    // Do not detach already-routed data/control endpoints.
                    // The global clock tree is refreshed after compaction.
                    for (&port, pi) in ci.ports.iter() {
                        let Some(pnet) = pi.net.filter(|_| port != ids::CLK) else {
                            continue;
                        };
                        let wire = self.ctx.bel_pin_wire_checked(bel, port)?;
                        if wire.is_some() && self.ctx.bound_wire_net(wire) == Some(pnet) {
                            movable = false;
                        }
                    }
                }
                if !movable {
                    continue;
                }
                let base = if timing.is_some() {
                    current
                } else {
                    self.compact_score(&slices, None)
                };
                let mut best_score = base;
                let mut best: ControlPlacement = Vec::new();
                let occupied = self.compact_counts(&slices);
                let mut moved_nets: Vec<NetIdx> = original
                    .iter()
                    .flat_map(|&(cell, _)| self.ctx.cell(cell).ports.values().filter_map(|p| p.net))
                    .collect();
                moved_nets.sort_unstable();
                moved_nets.dedup();
                let moved_cost = CompactNetCost {
                    nets: &moved_nets,
                    wirelength: moved_nets.iter().map(|&n| self.compact_net_hpwl(n)).sum(),
                    timing: timing
                        .map_or(0, |t| moved_nets.iter().map(|&n| t.net_cost(self, n)).sum()),
                };
                let root_ty = self.ctx.cell(root).ty;
                let mut targets: Vec<BelId> = all_bels(&self.ctx)
                    .filter(|&bel| {
                        self.ctx.dev.bel(bel).ty == root_ty
                            && occupied.contains_key(&self.tile_of(bel))
                    })
                    .collect();
                targets.sort_by(|&a, &b| {
                    (-occupied[&self.tile_of(a)], self.ctx.bel_name(a))
                        .cmp(&(-occupied[&self.tile_of(b)], self.ctx.bel_name(b)))
                });
                for &(_, bel) in &original {
                    self.unbind_bel(bel);
                }
                for &target in &targets {
                    if trials >= TRIAL_LIMIT {
                        break;
                    }
                    trials += 1;
                    let candidate: ControlPlacement = match root_cluster {
                        None => vec![(root, target)],
                        Some(cluster) => match self.get_cluster_placement(cluster, target) {
                            Some(c) => c,
                            None => continue,
                        },
                    };
                    if candidate.len() != original.len() {
                        continue;
                    }
                    let mut unique: BTreeSet<u32> = BTreeSet::new();
                    let mut valid = true;
                    for &(cell, bel) in &candidate {
                        let ci = self.ctx.cell(cell);
                        if !strengths.contains_key(&cell)
                            || bel.is_none()
                            || !unique.insert(bel.0)
                            || !self.check_bel_avail(bel)
                            || !self.is_valid_bel_for_cell_type(ci.ty, bel)
                            || region_excludes(&self.ctx, cell, bel)
                        {
                            valid = false;
                        }
                        if !valid {
                            break;
                        }
                        for (&port, pi) in ci.ports.iter() {
                            let Some(pnet) = pi.net.filter(|_| port != ids::CLK) else {
                                continue;
                            };
                            let wire = self.ctx.bel_pin_wire_checked(bel, port)?;
                            let owner = if wire.is_none() {
                                None
                            } else {
                                self.ctx.bound_wire_net(wire)
                            };
                            if owner.is_some() && owner != Some(pnet) {
                                valid = false;
                            }
                        }
                    }
                    if !valid {
                        continue;
                    }
                    for &(cell, bel) in &candidate {
                        self.bind_bel(bel, cell, strengths[&cell]);
                    }
                    let cost = self.compact_score_after(
                        base,
                        &occupied,
                        &original,
                        &candidate,
                        &moved_cost,
                        timing,
                    );
                    if cost < best_score && cost.timing > base.timing {
                        timing_rejected += 1;
                        for &(_, bel) in &candidate {
                            self.unbind_bel(bel);
                        }
                        continue;
                    }
                    if cost < best_score {
                        for &cell in &slices {
                            if !self.is_bel_location_valid(self.ctx.cell(cell).bel, false) {
                                valid = false;
                                break;
                            }
                        }
                        if valid {
                            for &(_, bel) in &candidate {
                                if !self.is_bel_location_valid(bel, false) {
                                    valid = false;
                                    break;
                                }
                            }
                        }
                        if valid {
                            best = candidate.clone();
                            best_score = cost;
                        }
                    }
                    for &(_, bel) in &candidate {
                        self.unbind_bel(bel);
                    }
                }
                let selected = if best.is_empty() { &original } else { &best };
                for &(cell, bel) in selected {
                    self.bind_bel(bel, cell, strengths[&cell]);
                }
                if !best.is_empty() {
                    accepted += 1;
                    current = best_score;
                    if needs_timing && let Some(update) = refresh.as_mut() {
                        // All cells in the chosen cluster are bound. Check the incremental
                        // score under the old weights before computing the next baseline.
                        anyhow::ensure!(
                            current == self.compact_score(&slices, timing),
                            "agrv2k: incremental compaction timing cost mismatch after move"
                        );
                        let next = update(self)?;
                        if timing != Some(&next) {
                            changed_weights += 1;
                            refreshed = next;
                            timing = Some(&refreshed);
                            current = self.compact_score(&slices, timing);
                        }
                        refreshes += 1;
                    }
                }
            }
            if before == accepted {
                break;
            }
            passes += 1;
        }
        let final_score = self.compact_score(&slices, timing);
        if timing.is_some() {
            anyhow::ensure!(
                final_score == current && (refreshes != 0 || final_score.timing <= initial.timing),
                "agrv2k: incremental compaction timing cost mismatch"
            );
            if refreshes == 0 {
                self.ctx.log.info(format!("agrv2k: compaction timing cost {} -> {} weighted ps; {timing_rejected} timing-worsening candidates rejected; fixed criticalities", initial.timing, final_score.timing));
            } else {
                self.ctx.log.info(format!("agrv2k: {refreshes} compaction criticality refreshes ({changed_weights} changed weights); {timing_rejected} timing-worsening candidates rejected; final cost {} weighted ps", final_score.timing));
            }
        }
        self.ctx.log.info(format!(
            "agrv2k: tile compaction {} -> {} tiles, {accepted} accepted cluster moves, {trials} trials, {passes} passes; placement only",
            initial.tiles, final_score.tiles
        ));
        Ok(())
    }

    /// The first placement predicate of `isBelLocationValid` that rejects
    /// `cell` at `bel` (the tile-move audit's `reason`).
    fn tile_move_reason(&self, cell: CellIdx, bel: BelId) -> &'static str {
        let ctx = &self.ctx;
        if !slice_data_inputs_have_ingress(self, cell, bel, false) {
            return "input_ingress";
        }
        if !self.shared_clock_tile_compatible(cell, bel, false) {
            return "tile_clock";
        }
        if !self.global_clock_cell_compatible(cell, false) {
            return "global_clock";
        }
        if !shared_control_cell_admitted(ctx, cell, bel, false) {
            return "control_admission";
        }
        if !native_clock_enable_tile_compatible(ctx, cell, bel, false) {
            return "enable_isolation";
        }
        if !register_input_bel_valid(ctx, cell, bel, false) {
            return "register_input";
        }
        if !native_endpoint_cell_admitted(ctx, cell, bel, false) {
            return "native_endpoint";
        }
        if !self.mcu_endpoint_cell_admitted(cell, bel, false) {
            return "mcu_endpoint";
        }
        if !self.fixed_endpoint_pins_reachable(cell, bel, false) {
            return "fixed_endpoint_reachability";
        }
        if !self.shared_ingress_valid(cell, bel, false) {
            return "shared_ingress_contention";
        }
        if !self.local_slice_output_pairs_valid(cell, bel, false) {
            return "local_output_pair";
        }
        "other_architecture_rule"
    }

    /// `audit_tile_move_feasibility` (line 18197): diagnostic only
    /// (`AGRV2K_TILE_MOVE_AUDIT=<file>`); every binding is restored.
    pub fn audit_tile_move_feasibility(&mut self) -> Result<()> {
        let Some(filename) = self
            .ctx
            .env
            .get("AGRV2K_TILE_MOVE_AUDIT")
            .map(str::to_string)
        else {
            return Ok(());
        };
        struct Saved {
            cell: CellIdx,
            bel: BelId,
            strength: Strength,
        }
        let mut placed: Vec<Saved> = Vec::new();
        let mut tiles: BTreeSet<(i32, i32)> = BTreeSet::new();
        for cell in self.ctx.cell_list() {
            let ci = self.ctx.cell(cell);
            if ci.ty != ids::GENERIC_SLICE || ci.bel.is_none() {
                continue;
            }
            placed.push(Saved {
                cell,
                bel: ci.bel,
                strength: ci.bel_strength,
            });
            tiles.insert(self.tile_of(ci.bel));
        }
        placed.sort_by(|a, b| self.ctx.cell_name(a.cell).cmp(self.ctx.cell_name(b.cell)));
        let mut empty: Vec<BelId> = all_bels(&self.ctx)
            .filter(|&bel| {
                self.ctx.dev.bel(bel).ty == ids::GENERIC_SLICE
                    && tiles.contains(&self.tile_of(bel))
                    && self.check_bel_avail(bel)
            })
            .collect();
        empty.sort_by(|&a, &b| self.ctx.bel_name(a).cmp(self.ctx.bel_name(b)));
        let Ok(file) = std::fs::File::create(&filename) else {
            bail!("agrv2k: cannot open tile move audit");
        };
        let mut out = std::io::BufWriter::new(file);
        let mut write_ok = out
            .write_all(b"cell_hex\tfrom\tto\tverdict\treason\taffected_cell_hex\n")
            .is_ok();
        for saved in &placed {
            let cell = saved.cell;
            for &target in &empty {
                let mut why: &str = "";
                let mut affected = String::new();
                let ci = self.ctx.cell(cell);
                if saved.strength >= Strength::Fixed || ci.attrs.contains_key(&ids::BEL) {
                    why = "fixed_binding";
                } else if ci.cluster.is_some()
                    && (ci.cluster != Some(cell) || !ci.constr_children.is_empty())
                {
                    why = "cluster_requires_joint_move";
                } else if region_excludes(&self.ctx, cell, target) {
                    why = "region";
                } else {
                    self.unbind_bel(saved.bel);
                    self.bind_bel(target, cell, saved.strength);
                    if !self.is_bel_location_valid(target, false) {
                        why = self.tile_move_reason(cell, target);
                    } else {
                        for other in &placed {
                            if other.cell == cell {
                                continue;
                            }
                            if !self.is_bel_location_valid(other.bel, false) {
                                why = self.tile_move_reason(other.cell, other.bel);
                                affected = hex_name(self.ctx.cell_name(other.cell));
                                break;
                            }
                        }
                    }
                    self.unbind_bel(target);
                    self.bind_bel(saved.bel, cell, saved.strength);
                }
                write_ok &= writeln!(
                    out,
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    hex_name(self.ctx.cell_name(cell)),
                    self.ctx.bel_name(saved.bel),
                    self.ctx.bel_name(target),
                    if why.is_empty() {
                        "legal_single_move"
                    } else {
                        "rejected"
                    },
                    why,
                    affected
                )
                .is_ok();
            }
        }
        write_ok &= out.flush().is_ok();
        if !write_ok {
            bail!("agrv2k: tile move audit write failed");
        }
        for saved in &placed {
            let ci = self.ctx.cell(saved.cell);
            if ci.bel != saved.bel
                || ci.bel_strength != saved.strength
                || self.ctx.bound_bel_cell(saved.bel) != Some(saved.cell)
            {
                bail!("agrv2k: tile move audit failed to restore placement");
            }
        }
        self.ctx.log.info(format!(
            "agrv2k: tile move audit completed for {} cells and {} empty occupied-tile slots",
            placed.len() as i32,
            empty.len() as i32
        ));
        Ok(())
    }
}
