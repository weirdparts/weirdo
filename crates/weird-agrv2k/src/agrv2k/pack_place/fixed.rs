use super::*;

/// `pack_route_through_bels`: bind explicit complete-footprint route-throughs
/// to their exact characterized BELs.
pub fn pack_route_through_bels(arch: &mut Arch) -> Result<()> {
    let mut bound = 0;
    for ci in arch.ctx.cell_list() {
        let ctx = &arch.ctx;
        let cell = ctx.cell(ci);
        if cell.ty != ids::GENERIC_SLICE || !cell.attrs.contains_key(&ids::AGRV2K_ROUTE_THROUGH) {
            continue;
        }
        let requested = cell.attrs.get(&ids::BEL).map(|p| p.as_string().to_string());
        // A route-through already bound by pack_bram_pin_drivers keeps that
        // binding; an unbound cell still requires an explicit BEL.
        if requested.is_none() && cell.bel.is_none() {
            bail!(
                "agrv2k: explicit route-through '{}' requires an exact BEL",
                ctx.cell_name(ci)
            );
        }
        let wanted = match &requested {
            None => cell.bel,
            Some(r) => ctx.bel_by_name_str(r),
        };
        if wanted.is_none() {
            bail!(
                "agrv2k: route-through cell '{}' names unknown BEL '{}'",
                ctx.cell_name(ci),
                requested.as_deref().unwrap_or("<invalid prebinding>")
            );
        }
        if cell.bel.is_some() {
            if cell.bel != wanted {
                bail!(
                    "agrv2k: route-through BEL for '{}' conflicts with prior hard packing",
                    ctx.cell_name(ci)
                );
            }
        } else {
            if !arch.check_bel_avail(wanted) {
                bail!(
                    "agrv2k: route-through BEL {} for '{}' is occupied by '{}'",
                    ctx.bel_name(wanted),
                    ctx.cell_name(ci),
                    ctx.name_of_cell(ctx.bound_bel_cell(wanted))
                );
            }
            arch.bind_bel(wanted, ci, Strength::Locked);
            bound += 1;
        }
        if requested.is_some() {
            arch.ctx.cell_mut(ci).attrs.remove(&ids::BEL);
        }
    }
    if bound != 0 {
        arch.ctx.log.info(format!(
            "agrv2k: bound {bound} explicit route-through cell(s) to characterized BELs"
        ));
    }
    Ok(())
}

/// `min_input_ingress`: `AGRV2K_MIN_INPUT_INDEG`, default 1, at least 1.
pub fn min_input_ingress(ctx: &Ctx) -> i32 {
    *ctx.env.memo("AGRV2K_MIN_INPUT_INDEG", || {
        match ctx.env.get("AGRV2K_MIN_INPUT_INDEG") {
            None | Some("") => 1,
            Some(v) => 1.max(to_int(v, 1)),
        }
    })
}

/// `slice_data_inputs_have_ingress`: every connected data pin of `cell` at
/// `bel` has enough admitted feeding pips, and a free movable cell's pins a
/// feeder other than a same-tile OMUX wire.
pub fn slice_data_inputs_have_ingress(
    arch: &Arch,
    cell: CellIdx,
    bel: BelId,
    explain_invalid: bool,
) -> bool {
    let ctx = &arch.ctx;
    if !ctx.source_typed_xbar_enabled() {
        return true; // preserve the legacy placement policy
    }
    let ci = ctx.cell(cell);
    // The raised bar is a placement preference for movable cells; hard-packed
    // cells keep the graph fact (>= 1 feed) only.
    let movable = ci.bel_strength < Strength::Locked && !ci.attrs.contains_key(&ids::BEL);
    let feed = &arch.ua.wire_external_feed;
    for (pin, &port) in LUT_INPUTS.iter().enumerate() {
        let Some(net) = ctx.get_port(cell, port) else {
            continue;
        };
        // A fixed local own-Q connection needs its one exact feeder.
        let local_feedback = ci.cluster.is_some()
            && ci.attrs.contains_key(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH)
            && Some(net) == ctx.get_port(cell, ids::Q);
        let need = if movable && !local_feedback {
            min_input_ingress(ctx)
        } else {
            1
        };
        let target = ctx.dev.bel_pin_wire(bel, port);
        let mut ingress = 0;
        if target.is_some() {
            for _pip in ctx.dev.pips_uphill(target) {
                ingress += 1;
                if ingress >= need {
                    break;
                }
            }
        }
        if ingress < need {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: cell '{}' at {} has {ingress} admitted ingress pip(s) for I[{pin}] (AGRV2K_MIN_INPUT_INDEG={need})",
                    ctx.cell_name(cell),
                    ctx.bel_name(bel)
                ));
            }
            return false;
        }
        // A free cell's input may be driven from anywhere: it needs a feeder
        // that is not a same-tile OMUX wire.
        if movable
            && ci.cluster.is_none()
            && target.is_some()
            && target.index() < feed.len()
            && feed[target.index()] == 0
        {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: cell '{}' at {}: I[{pin}] has only same-tile OMUX feeders",
                    ctx.cell_name(cell),
                    ctx.bel_name(bel)
                ));
            }
            return false;
        }
    }
    true
}

/// `pack_distribution_root_bels`: bind distribution roots to X17Y12_SLICE0.
pub fn pack_distribution_root_bels(arch: &mut Arch) -> Result<()> {
    let mut bound = 0;
    for ci in arch.ctx.cell_list() {
        let ctx = &arch.ctx;
        let cell = ctx.cell(ci);
        if cell.ty != ids::GENERIC_SLICE || !cell.attrs.contains_key(&ids::AGRV2K_DISTRIBUTION_ROOT)
        {
            continue;
        }
        if cell
            .attrs
            .get(&ids::BEL)
            .is_none_or(|r| r.as_string() != "X17Y12_SLICE0")
        {
            bail!(
                "agrv2k: distribution root '{}' is outside X17Y12_SLICE0",
                ctx.cell_name(ci)
            );
        }
        let wanted = ctx.bel_by_name_checked("X17Y12_SLICE0")?;
        if cell.bel.is_none() {
            if !arch.check_bel_avail(wanted) {
                bail!("agrv2k: distribution-root BEL is occupied");
            }
            arch.bind_bel(wanted, ci, Strength::Locked);
            bound += 1;
        } else if cell.bel != wanted {
            bail!("agrv2k: distribution-root BEL conflicts with prior hard packing");
        }
        arch.ctx.cell_mut(ci).attrs.remove(&ids::BEL);
    }
    if bound != 0 {
        arch.ctx
            .log
            .info(format!("agrv2k: bound {bound} distribution root(s)"));
    }
    Ok(())
}

/// `validate_native_direct_d_pool`: the whole native direct-D allocation is
/// one admitted 1..3-cell composition; before placement its members get the
/// one-tile Region, after placement they must sit on distinct pool sites.
pub fn validate_native_direct_d_pool(ctx: &mut Ctx, require_bound: bool) -> Result<()> {
    let mut native_members = Vec::new();
    let mut direct_members = Vec::new();
    let mut expected = -1;
    for cell in ctx.cell_list() {
        if ctx.cell(cell).ty != ids::GENERIC_SLICE {
            continue;
        }
        let input = register_input_requirement(ctx, Some(cell));
        if input.mode == RegisterInputMode::DirectDI3 {
            direct_members.push(cell);
        }
        if !native_direct_d_pool_cell(ctx, Some(cell)) {
            continue;
        }
        native_members.push(cell);
        if input.malformed() || input.mode != RegisterInputMode::DirectDI3 {
            bail!(
                "agrv2k: native direct-D pool member '{}' is not a valid DIRECT_D_I3 cell: {}",
                ctx.cell_name(cell),
                if input.malformed() {
                    input.error.as_str()
                } else {
                    "wrong register-input mode"
                }
            );
        }
        let count = match native_direct_d_pool_count(ctx, cell) {
            Ok(count) => count,
            Err(error) => bail!(
                "agrv2k: malformed native direct-D pool member '{}': {error}",
                ctx.cell_name(cell)
            ),
        };
        if expected < 0 {
            expected = count;
        } else if expected != count {
            bail!(
                "agrv2k: native direct-D pool members disagree on composition count ({expected} versus {count} at '{}')",
                ctx.cell_name(cell)
            );
        }
        let c = ctx.cell(cell);
        if c.attrs
            .get(&ids::AGRV2K_DIRECT_D_ORIGIN)
            .is_none_or(|o| !o.is_string || o.as_string() != "qin-pack-inferred-own-q")
        {
            bail!(
                "agrv2k: native direct-D pool member '{}' lacks exact inferred own-Q provenance",
                ctx.cell_name(cell)
            );
        }
        if !require_bound && (c.bel.is_some() || c.attrs.contains_key(&ids::BEL)) {
            bail!(
                "agrv2k: native direct-D pool member '{}' carries a fixed BEL; native allocation must remain unbound for HeAP",
                ctx.cell_name(cell)
            );
        }
        if !require_bound && (c.cluster.is_some() || c.region.is_some()) {
            bail!(
                "agrv2k: native direct-D pool member '{}' already owns an incompatible cluster or Region constraint",
                ctx.cell_name(cell)
            );
        }
    }
    if native_members.is_empty() {
        return Ok(()); // retained explicit and legacy direct-D footprints are unchanged
    }
    if !(1..=3).contains(&expected) || direct_members.len() as i32 != expected {
        bail!(
            "agrv2k: native direct-D composition declares {expected} cell(s), but the design contains {} DIRECT_D_I3 cell(s); only exact 1..3-cell compositions are qualified",
            direct_members.len()
        );
    }

    if !require_bound {
        // A coarse one-tile Region: placement convergence metadata, not site
        // admission (isBelLocationValid remains the hard gate).
        let region = ids::AGRV2K_NATIVE_DIRECT_D_REGION;
        if ctx.region_by_name.contains_key(&region) {
            bail!(
                "agrv2k: native direct-D Region name already exists; refusing to overwrite AGRV2K_NATIVE_DIRECT_D_REGION"
            );
        }
        let r = ctx.create_rectangular_region(region, 14, 11, 14, 11);
        for &cell in &native_members {
            ctx.cell_mut(cell).region = Some(r);
        }
        ctx.log.info(format!(
            "agrv2k: admitted {expected}-cell native direct-D composition for HeAP allocation over X14Y11_SLICE4..7"
        ));
        return Ok(());
    }

    let mut occupied = BTreeSet::new();
    for &cell in &direct_members {
        let bel = ctx.cell(cell).bel;
        if bel.is_none() {
            bail!(
                "agrv2k: pre-route DRC rejects native direct-D composition: '{}' has no bound BEL",
                ctx.cell_name(cell)
            );
        }
        if !native_direct_d_pool_site(ctx, bel) {
            bail!(
                "agrv2k: pre-route DRC rejects native direct-D cell '{}' at {}: the whole composition must use X14Y11_SLICE4..7",
                ctx.cell_name(cell),
                ctx.bel_name(bel)
            );
        }
        if !occupied.insert(bel.index()) {
            bail!(
                "agrv2k: pre-route DRC rejects duplicate native direct-D site {}",
                ctx.bel_name(bel)
            );
        }
    }
    ctx.log.info(format!(
        "agrv2k: pre-route DRC matched {expected} native direct-D cell(s) to distinct X14Y11_SLICE4..7 sites"
    ));
    Ok(())
}

/// `pack_direct_d_bels`: explicit user direct-D BEL constraints stay hard;
/// inferred pool members are left to HeAP.
pub fn pack_direct_d_bels(arch: &mut Arch) -> Result<()> {
    let mut bound = 0;
    for ci in arch.ctx.cell_list() {
        let ctx = &arch.ctx;
        let cell = ctx.cell(ci);
        if cell.ty != ids::GENERIC_SLICE || !cell.attrs.contains_key(&ids::AGRV2K_DIRECT_D_FEEDBACK)
        {
            continue;
        }
        let requested = cell.attrs.get(&ids::BEL);
        if native_direct_d_pool_cell(ctx, Some(ci)) {
            if requested.is_some() || cell.bel.is_some() {
                bail!(
                    "agrv2k: native direct-D member '{}' reached the explicit direct-D BEL binder; replay and explicit BEL metadata are forbidden",
                    ctx.cell_name(ci)
                );
            }
            continue;
        }
        let Some(requested) = requested else { continue };
        let requested = requested.as_string().to_string();
        let wanted = ctx.bel_by_name_str(&requested);
        if wanted.is_none() {
            bail!(
                "agrv2k: direct-D cell '{}' names unknown BEL '{requested}'",
                ctx.cell_name(ci)
            );
        }
        if cell.bel.is_some() {
            if cell.bel != wanted {
                bail!(
                    "agrv2k: direct-D BEL for '{}' conflicts with prior hard packing",
                    ctx.cell_name(ci)
                );
            }
        } else {
            if !arch.check_bel_avail(wanted) {
                bail!(
                    "agrv2k: direct-D BEL {} for '{}' is occupied by '{}'",
                    ctx.bel_name(wanted),
                    ctx.cell_name(ci),
                    ctx.name_of_cell(ctx.bound_bel_cell(wanted))
                );
            }
            arch.bind_bel(wanted, ci, Strength::Locked);
            bound += 1;
        }
        arch.ctx.cell_mut(ci).attrs.remove(&ids::BEL);
    }
    if bound != 0 {
        arch.ctx.log.info(format!(
            "agrv2k: bound {bound} explicit direct-D cell(s) to qualified BELs"
        ));
    }
    Ok(())
}
