use super::*;

/// The replay BEL map path: `AGRV2K_REPLAY_BELS`, else `map_in_db` when
/// `AGRV2K_REPLAY_BELS_IN_DB` is set, else none.
fn replay_map_path(ctx: &Ctx, map_in_db: &str) -> Option<String> {
    if let Some(p) = ctx.env.get("AGRV2K_REPLAY_BELS") {
        Some(p.to_string())
    } else if ctx.env.is_set("AGRV2K_REPLAY_BELS_IN_DB") {
        Some(map_in_db.to_string())
    } else {
        None
    }
}

/// The `cell,bel` rows of a replay BEL map (split at the last comma).
pub(super) fn read_replay_map(resolved: &str) -> Result<HashMap<String, String>> {
    let Ok(bytes) = std::fs::read(resolved) else {
        bail!("agrv2k: cannot open replay BEL map '{resolved}'");
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut placements = HashMap::new();
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        lines.pop(); // getline yields no empty line after the final newline
    }
    for line in lines {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some(comma) = line.rfind(',') else {
            continue;
        };
        placements.insert(line[..comma].to_string(), line[comma + 1..].to_string());
    }
    Ok(placements)
}

/// `hint_replay_bels`: give the constructive MCU anchors the checkpoint's
/// BEL choices as `BEL` attributes without binding.
pub fn hint_replay_bels(ctx: &mut Ctx, map_in_db: &str) -> Result<()> {
    let Some(resolved) = replay_map_path(ctx, map_in_db) else {
        return Ok(());
    };
    let placements = read_replay_map(&resolved)?;
    let mut hinted = 0;
    for ci in ctx.cell_list() {
        let Some(wanted) = placements.get(ctx.cell_name(ci)) else {
            continue;
        };
        if native_direct_d_pool_cell(ctx, Some(ci)) {
            bail!(
                "agrv2k: replay BEL map names native direct-D member '{}'; native members must be allocated only by HeAP",
                ctx.cell_name(ci)
            );
        }
        if ctx.cell(ci).ty != ids::GENERIC_SLICE || ctx.cell(ci).bel.is_some() {
            continue;
        }
        if let Some(existing) = ctx.cell(ci).attrs.get(&ids::BEL)
            && existing.as_string() != wanted
        {
            bail!(
                "agrv2k: replay BEL hint for '{}' conflicts with source BEL attribute",
                ctx.cell_name(ci)
            );
        }
        ctx.cell_mut(ci)
            .attrs
            .insert(ids::BEL, Property::string(wanted.clone()));
        hinted += 1;
    }
    ctx.log.info(format!(
        "agrv2k: supplied {hinted} checkpoint BEL hint(s) to constructive packers"
    ));
    Ok(())
}

/// `pack_replay_bels`: bind a routed checkpoint's cell->BEL map before the
/// constructive placer runs.
pub fn pack_replay_bels(arch: &mut Arch, map_in_db: &str) -> Result<()> {
    let Some(resolved) = replay_map_path(&arch.ctx, map_in_db) else {
        return Ok(());
    };
    let placements = read_replay_map(&resolved)?;
    let mut bound = 0;
    let hard_boundary_replay = arch.ctx.env.is_set("AGRV2K_REPLAY_BELS_HARD");
    for ci in arch.ctx.cell_list() {
        let ctx = &arch.ctx;
        let Some(name) = placements.get(ctx.cell_name(ci)) else {
            continue;
        };
        if native_direct_d_pool_cell(ctx, Some(ci)) {
            bail!(
                "agrv2k: replay BEL map names native direct-D member '{}'; native members must be allocated only by HeAP",
                ctx.cell_name(ci)
            );
        }
        let wanted = ctx.bel_by_name_str(name);
        if wanted.is_none() {
            bail!(
                "agrv2k: replay constraint for '{}' names an unknown BEL",
                ctx.cell_name(ci)
            );
        }
        let bel = ctx.cell(ci).bel;
        if bel.is_some() {
            if bel != wanted {
                bail!(
                    "agrv2k: replay constraint for '{}' conflicts with hard pin packing",
                    ctx.cell_name(ci)
                );
            }
        } else {
            if !arch.check_bel_avail(wanted) {
                bail!(
                    "agrv2k: replay BEL {} for '{}' is occupied by '{}'",
                    ctx.bel_name(wanted),
                    ctx.cell_name(ci),
                    ctx.name_of_cell(ctx.bound_bel_cell(wanted))
                );
            }
            arch.bind_bel(wanted, ci, Strength::Locked);
            bound += 1;
        }
        // A placement-only boundary replay fixes an already qualified MCU
        // ingress/egress cell; mark the legality exception the anchors would
        // have supplied.
        if hard_boundary_replay && arch.ctx.cell(ci).ty == ids::GENERIC_SLICE {
            arch.ctx
                .cell_mut(ci)
                .attrs
                .insert(ids::AGRV2K_MCU_PINPACKED, Property::from(1));
        }
        if hard_boundary_replay {
            arch.ctx.cell_mut(ci).attrs.remove(&ids::BEL);
        }
    }
    arch.ctx.log.info(format!(
        "agrv2k: replay-bound {bound} checkpoint BEL constraint(s)"
    ));
    Ok(())
}
