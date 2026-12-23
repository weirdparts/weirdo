use super::*;

impl Arch {
    /// `shared_clock_tile_compatible` (line 17414): a registered slice's CLK
    /// net agrees with every other occupant of the tile.
    pub fn shared_clock_tile_compatible(
        &self,
        cell: CellIdx,
        candidate: BelId,
        explain_invalid: bool,
    ) -> bool {
        let ctx = &self.ctx;
        let requirement = shared_clock_requirement(ctx, Some(cell));
        if requirement.malformed() {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: active registered slice '{}' at {} is malformed: {}",
                    ctx.cell_name(cell),
                    ctx.bel_name(candidate),
                    requirement.malformed_reason()
                ));
            }
            return false;
        }
        if !requirement.active() {
            return true;
        }
        let loc = ctx.bel_location(candidate);
        if self
            .ua
            .global_clock_source
            .is_some_and(|i| self.ua.clock_sources[i].source_class == "PIN_BUFFER0")
            && (!crate::clockbram::pin_entry::has_tap(loc.x.into(), loc.y.into())
                || (self.ua.local_pin_clock && (loc.x, loc.y) != (19, 12)))
        {
            return false;
        }
        let w = &self.ua.mcu_region_witness;
        // The lanes' registers need the tiles beside the processor, and a tile
        // holds one clock; the cores' logic reads no lane.
        if requirement.domain == RegisterDomain::Core
            && !ctx
                .cell(cell)
                .attrs
                .contains_key(&ids::AGRV2K_BRAM_PINPACKED)
            && loc.x >= w.min_x
            && loc.x <= w.min_x + 1
            && loc.y >= w.min_y
            && loc.y <= w.max_y
        {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: registered slice '{}' on the cores' line may not take lane tile {}",
                    ctx.cell_name(cell),
                    ctx.bel_name(candidate)
                ));
            }
            return false;
        }
        for &tile_bel in ctx.bels_by_tile(loc.x, loc.y) {
            let Some(occupant) = ctx.bound_bel_cell(tile_bel) else {
                continue;
            };
            if occupant == cell {
                continue;
            }
            let occupied = shared_clock_requirement(ctx, Some(occupant));
            if occupied.malformed() {
                if explain_invalid {
                    ctx.log.info(format!(
                        "agrv2k validity: tile occupant '{}' at {} is a malformed active registered slice: {}",
                        ctx.cell_name(occupant),
                        ctx.bel_name(tile_bel),
                        occupied.malformed_reason()
                    ));
                }
                return false;
            }
            if shared_clock_requirements_compatible(&requirement, &occupied) {
                continue;
            }
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: registered slice '{}' at {} requires shared CLOCK net '{}'{}, but tile occupant '{}' at {} requires net '{}'{}",
                    ctx.cell_name(cell),
                    ctx.bel_name(candidate),
                    ctx.name_of_net(requirement.clock),
                    requirement.domain.label(),
                    ctx.cell_name(occupant),
                    ctx.bel_name(tile_bel),
                    ctx.name_of_net(occupied.clock),
                    occupied.domain.label()
                ));
            }
            return false;
        }
        true
    }

    /// `diagnose_placement_feasibility` (line 17488): `AGRV2K_PLACE_DIAG`,
    /// read-only (every temporary binding is undone).
    pub fn diagnose_placement_feasibility(&mut self) {
        let Some(needle) = self.ctx.env.get("AGRV2K_PLACE_DIAG").map(str::to_string) else {
            return;
        };
        let all: Vec<BelId> = all_bels(&self.ctx).collect();
        for cell in self.ctx.cell_list() {
            let name = self.ctx.cell_name(cell).to_string();
            if !name.contains(&needle) {
                continue;
            }
            if self.ctx.cell(cell).bel.is_some() {
                continue;
            }
            let cell_ty = self.ctx.cell(cell).ty;
            let (mut of_type, mut taken, mut outside_region, mut valid, mut invalid) =
                (0, 0, 0, 0, 0);
            let mut individually_valid: BTreeSet<BelId> = BTreeSet::new();
            let mut first_invalid = BelId::NONE;
            for &bel in &all {
                if self.ctx.dev.bel(bel).ty != cell_ty {
                    continue;
                }
                of_type += 1;
                if !self.check_bel_avail(bel) {
                    taken += 1;
                    continue;
                }
                if region_excludes(&self.ctx, cell, bel) {
                    outside_region += 1;
                    continue;
                }
                self.bind_bel(bel, cell, Strength::Weak);
                let ok = self.is_bel_location_valid(bel, false);
                self.unbind_bel(bel);
                if ok {
                    valid += 1;
                    individually_valid.insert(bel);
                } else {
                    invalid += 1;
                    if first_invalid.is_none() {
                        first_invalid = bel;
                    }
                }
            }
            self.ctx.log.info(format!(
                "place-diag '{name}' type {}: {of_type} bel(s) of type, {taken} taken, {outside_region} outside region, {valid} INDIVIDUALLY VALID, {invalid} invalid",
                self.ctx.s(cell_ty)
            ));
            if valid == 0 && first_invalid.is_some() {
                self.ctx.log.info(format!(
                    "place-diag   explained rejection at {}:",
                    self.ctx.bel_name(first_invalid)
                ));
                self.bind_bel(first_invalid, cell, Strength::Weak);
                self.is_bel_location_valid(first_invalid, true);
                self.unbind_bel(first_invalid);
            }
            if self.ctx.cell(cell).cluster.is_none()
                || self.ctx.cell(cell).constr_children.is_empty()
            {
                continue;
            }
            let children = self.ctx.cell(cell).constr_children.clone();
            let (mut roots_admitting_shape, mut root_ok_member_clash) = (0, 0);
            let (mut rej_no_bel, mut rej_taken, mut rej_invalid) = (0, 0, 0);
            let mut explained = 0;
            let explain_env = self.ctx.env.is_set("AGRV2K_PLACE_DIAG_EXPLAIN");
            for &root in &all {
                if self.ctx.dev.bel(root).ty != cell_ty {
                    continue;
                }
                if !self.check_bel_avail(root) {
                    continue;
                }
                let rl = self.ctx.bel_location(root);
                // Bind the whole shape: a member can be free and still illegal
                // at that site. Everything bound here is unbound again.
                let mut bound: Vec<BelId> = Vec::new();
                let mut shape_ok = true;
                self.bind_bel(root, cell, Strength::Weak);
                bound.push(root);
                for &child in &children {
                    let ch = self.ctx.cell(child);
                    let want_loc = Loc::new(
                        rl.x + ch.constr_x,
                        rl.y + ch.constr_y,
                        if ch.constr_abs_z {
                            ch.constr_z
                        } else {
                            rl.z + ch.constr_z
                        },
                    );
                    let cb = self.ctx.dev.bel_by_location(want_loc);
                    if cb.is_none() || self.ctx.dev.bel(cb).ty != ch.ty {
                        if individually_valid.contains(&root) {
                            self.ctx.log.info(format!(
                                "place-diag individually valid root {} requires missing/wrong-type child {} at X{}Y{}Z{}",
                                self.ctx.bel_name(root),
                                self.ctx.cell_name(child),
                                want_loc.x,
                                want_loc.y,
                                want_loc.z
                            ));
                        }
                        shape_ok = false;
                        rej_no_bel += 1;
                        break;
                    }
                    if !self.check_bel_avail(cb) {
                        if individually_valid.contains(&root) {
                            self.ctx.log.info(format!(
                                "place-diag individually valid root {} child {} competes for {} owned by {}",
                                self.ctx.bel_name(root),
                                self.ctx.cell_name(child),
                                self.ctx.bel_name(cb),
                                self.ctx.name_of_cell(self.ctx.bound_bel_cell(cb))
                            ));
                        }
                        shape_ok = false;
                        rej_taken += 1;
                        break;
                    }
                    self.bind_bel(cb, child, Strength::Weak);
                    bound.push(cb);
                }
                if shape_ok {
                    for &b in &bound {
                        if !self.is_bel_location_valid(b, false) {
                            if explain_env
                                && (individually_valid.contains(&root) || {
                                    let e = explained;
                                    explained += 1;
                                    e < 8
                                })
                            {
                                self.ctx.log.info(format!(
                                    "place-diag root {} member {} at {} rejected:",
                                    self.ctx.bel_name(root),
                                    self.ctx.name_of_cell(self.ctx.bound_bel_cell(b)),
                                    self.ctx.bel_name(b)
                                ));
                                self.is_bel_location_valid(b, true);
                            }
                            shape_ok = false;
                            rej_invalid += 1;
                            break;
                        }
                    }
                }
                for &b in bound.iter().rev() {
                    self.unbind_bel(b);
                }
                if shape_ok {
                    roots_admitting_shape += 1;
                } else {
                    root_ok_member_clash += 1;
                }
            }
            self.ctx.log.info(format!(
                "place-diag   cluster of {} child(ren) at absolute z: {roots_admitting_shape} root position(s) admit the whole shape, {root_ok_member_clash} rejected -- {rej_no_bel} no bel at the required offset, {rej_taken} bel already bound, {rej_invalid} bel invalid there",
                children.len() as i32
            ));
        }
    }
}
