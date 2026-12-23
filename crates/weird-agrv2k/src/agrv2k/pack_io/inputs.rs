use super::*;

// ---- input pin consumers (7625-7995) ----

/// Every wire forward-reachable from `source` in the loaded graph.
fn forward_reach(ctx: &Ctx, source: WireId) -> HashSet<WireId> {
    let mut reach = HashSet::from([source]);
    let mut q = vec![source];
    let mut h = 0;
    while h < q.len() {
        let w = q[h];
        h += 1;
        for &pip in ctx.dev.pips_downhill(w) {
            let dst = ctx.dev.pip(pip).dst;
            if reach.insert(dst) {
                q.push(dst);
            }
        }
    }
    reach
}

/// `find_bel` of `pack_input_pin_consumers`: the cheapest free even-slot
/// slice whose `pin` is reachable from the pad.
#[allow(clippy::too_many_arguments)]
fn find_input_bel(
    arch: &Arch,
    pin: Id,
    reach: &HashSet<WireId>,
    pad_identity: bool,
    direct_native_input: bool,
    iloc: Loc,
    forced_z: Option<&str>,
    forced_tile: Option<&str>,
) -> Result<BelId> {
    let ctx = &arch.ctx;
    let mut result = BelId::NONE;
    let mut bestd = 1_000_000;
    for b in all_bels(ctx) {
        if ctx.dev.bel(b).ty != ids::GENERIC_SLICE || !arch.check_bel_avail(b) {
            continue;
        }
        if let Some(z) = forced_z
            && !ctx.bel_name(b).ends_with(&format!("_SLICE{z}"))
        {
            continue;
        }
        if let Some(tile) = forced_tile
            && !starts(ctx.bel_name(b), &format!("X{tile}_"))
        {
            continue;
        }
        let iw = ctx.bel_pin_wire_checked(b, pin)?;
        if iw.is_none() || !reach.contains(&iw) {
            continue;
        }
        let bloc = ctx.bel_location(b);
        // X1Y4 slice4 accepts every HSE input pin, but its default F output
        // component is bounded locally: not a presentation site for an
        // inserted pad identity.
        if pad_identity && bloc.x == 1 && bloc.y == 4 && bloc.z == 4 {
            continue;
        }
        // Odd sites remain outside the xbar-conduction-even-slot-shape claim;
        // the registered/identity residual also excludes slot 0 (isolated
        // Qin-feedback failure), a direct combinational consumer does not.
        if (bloc.z & 1) != 0 || (!direct_native_input && bloc.z == 0) {
            continue;
        }
        // Slot 0 beside the qualified top-row inputs has dead Qin feedback:
        // prefer slot 1, then the other nonzero slots.
        let zcost = if bloc.z == 0 { 31 } else { bloc.z };
        let distance = (bloc.x - iloc.x).abs() + (bloc.y - iloc.y).abs();
        // X19Y12 is the hardware-qualified common ingress anchor (PIN_10/11/15
        // reach it and pad-controlled Qin works there).
        let d = (if bloc.x == 19 && bloc.y == 12 { 0 } else { 128 }) + 32 * distance + zcost;
        if d < bestd {
            bestd = d;
            result = b;
        }
    }
    Ok(result)
}

/// The qualified synchronizer handoff corridor from a stage-1 root at `root`
/// to its stage-2 slice at `target`, copied from the single-lane L48 builds
/// that returned the exact byte on hardware; empty when none applies.
pub fn input_sync_corridor(root: Loc, target: Loc) -> &'static [&'static str] {
    if root.x == 19 && root.y == 12 && target.x == 19 && target.y == 12 {
        if root.z == 2 && target.z == 4 {
            return &[
                "X19Y12_OMUX08",
                "X19Y12_RMUX20",
                "X18Y12_RMUX81",
                "X19Y12_RMUX29",
                "X19Y12_IMUX19",
            ];
        } else if root.z == 6 && target.z == 8 {
            return &[
                "X19Y12_OMUX20",
                "X19Y12_RMUX33",
                "X18Y12_RMUX45",
                "X19Y12_RMUX77",
                "X19Y12_IMUX35",
            ];
        } else if root.z == 10 && target.z == 12 {
            return &["X19Y12_OMUX32", "X19Y12_RMUX59", "X19Y12_IMUX51"];
        }
    }
    &[]
}

/// Symmetric input-pad case: bind each direct fabric consumer to a BEL whose
/// requested input pin is forward-reachable from the physical IPAD output in
/// the gated graph (or record it as a native `IOB_INPUT` endpoint).
pub fn pack_input_pin_consumers(arch: &mut Arch) -> Result<()> {
    if !arch.ctx.env.is_set("AGRV2K_IO_PINPACK") {
        return Ok(());
    }
    let k = arch.ctx.dev.lut_k;
    // ABC can fold several unrelated physical inputs into one LUT, whose BEL
    // must then lie in the intersection of all pad-egress components. Split
    // only that multi-pad boundary with transparent one-input LUTs. (The C++
    // keys this map by `CellInfo*`; cells are taken in arena order here.)
    let mut shared_sinks: BTreeMap<CellIdx, Vec<(NetIdx, PortRef)>> = BTreeMap::new();
    for io in arch.ctx.cell_list() {
        let ctx = &arch.ctx;
        if ctx.cell(io).ty != ids::GENERIC_IOB || ctx.cell(io).bel.is_none() {
            continue;
        }
        let Some(net) = ctx.get_port(io, ids::O) else {
            continue;
        };
        for (_, u) in ctx.net(net).users.iter() {
            let uc = ctx.cell(u.cell);
            if uc.ty == ids::GENERIC_SLICE
                && uc.bel.is_none()
                && u.port != ids::CLK
                && u.port != ids::CLK0
                && u.port != ids::CLK1
                && !native_direct_d_pool_cell(ctx, Some(u.cell))
            {
                shared_sinks.entry(u.cell).or_default().push((net, *u));
            }
        }
    }
    let mut isolated = 0;
    for (sink, uses) in &shared_sinks {
        if uses.len() < 2 {
            continue;
        }
        for &(use_net, user) in uses {
            let name = format!("$pad_input_identity{isolated}");
            isolated += 1;
            let cell = create_generic_cell(&mut arch.ctx, ids::GENERIC_SLICE, &name)?;
            arch.ctx
                .cell_mut(cell)
                .params
                .insert(ids::INIT, Property::int(0xaaaa, 1 << k));
            arch.ctx
                .cell_mut(cell)
                .attrs
                .insert(ids::AGRV2K_PAD_INPUT_IDENTITY, Property::from(1));
            let buffered = new_net(&mut arch.ctx, &format!("{name}_NET"));
            arch.ctx.connect_port(cell, ids::I0, use_net);
            arch.ctx.connect_port(cell, ids::F, buffered);
            arch.ctx.disconnect_port(*sink, user.port);
            arch.ctx.connect_port(*sink, user.port, buffered);
            arch.ctx.attach_cell(cell);
            arch.ctx.attach_net(buffered);
        }
        arch.ctx.log.info(format!(
            "agrv2k: isolated {} physical-pad inputs from shared LUT '{}'",
            uses.len(),
            arch.ctx.cell_name(*sink)
        ));
    }
    let forced_z = arch.ctx.env.get("AGRV2K_INPUT_SLICE").map(str::to_string);
    let forced_tile = arch.ctx.env.get("AGRV2K_INPUT_TILE").map(str::to_string);
    let mut bound = 0;
    let mut native_consumers: BTreeSet<CellIdx> = BTreeSet::new();
    for io in arch.ctx.cell_list() {
        let io_bel = arch.ctx.cell(io).bel;
        if arch.ctx.cell(io).ty != ids::GENERIC_IOB || io_bel.is_none() {
            continue;
        }
        let Some(net) = arch.ctx.get_port(io, ids::O) else {
            continue;
        };
        let is_clock = arch
            .ctx
            .net(net)
            .users
            .iter()
            .any(|(_, u)| u.port == ids::CLK || u.port == ids::CLK0 || u.port == ids::CLK1);
        if is_clock {
            continue;
        }
        let source = arch.ctx.bel_pin_wire_checked(io_bel, ids::O)?;
        if source.is_none() {
            continue;
        }
        let reach = forward_reach(&arch.ctx, source);
        let iloc = arch.ctx.bel_location(io_bel);
        // Input permutation below rewires user lists, so iterate a stable copy.
        let pad_users: Vec<PortRef> = arch.ctx.net(net).users.iter().map(|(_, u)| *u).collect();
        for u in pad_users {
            let sink = u.cell;
            if arch.ctx.cell(sink).ty != ids::GENERIC_SLICE {
                continue;
            }
            if native_direct_d_pool_cell(&arch.ctx, Some(sink)) {
                continue; // HeAP owns native direct-D placement; router2 owns this ingress
            }
            let (direct_native_input, native_pad_identity) = {
                let sc = arch.ctx.cell(sink);
                let mode_attr = native_endpoint_mode_attr();
                let direct = int_or_default(&sc.params, ids::FF_USED, 0) == 0
                    && !sc.attrs.contains_key(&ids::AGRV2K_PAD_INPUT_IDENTITY)
                    && !sc.attrs.contains_key(&ids::AGRV2K_PAD_SYNC_STAGE)
                    && !sc.attrs.contains_key(&ids::AGRV2K_PAD_SYNC_GROUP)
                    && !sc.attrs.contains_key(&ids::AGRV2K_IO_PINPACKED)
                    && !sc.attrs.contains_key(&mode_attr);
                let identity = sc.attrs.contains_key(&ids::AGRV2K_PAD_INPUT_IDENTITY)
                    && forced_z.is_none()
                    && forced_tile.is_none()
                    && !sc.attrs.contains_key(&mode_attr)
                    && pad_input_identity_shape_error(&arch.ctx, sink).is_empty();
                (direct, identity)
            };
            if arch.ctx.cell(sink).bel.is_some() {
                if direct_native_input {
                    set_native_endpoint_mode(&mut arch.ctx, sink, NativeEndpointMode::IobInput);
                    native_consumers.insert(sink);
                    arch.ctx.log.info(format!(
                        "agrv2k: native IOB_INPUT endpoint records consumer '{}'.{} for pad '{}' for user-fixed legality",
                        arch.ctx.cell_name(sink),
                        arch.ctx.s(u.port),
                        arch.ctx.cell_name(io)
                    ));
                }
                continue; // retain every legacy preplaced special-input behavior
            }
            let find_bel = |arch: &Arch, pin: Id| {
                let pad_identity = arch
                    .ctx
                    .cell(sink)
                    .attrs
                    .contains_key(&ids::AGRV2K_PAD_INPUT_IDENTITY);
                find_input_bel(
                    arch,
                    pin,
                    &reach,
                    pad_identity,
                    direct_native_input,
                    iloc,
                    forced_z.as_deref(),
                    forced_tile.as_deref(),
                )
            };
            let mut chosen = find_bel(arch, u.port)?;
            let mut bound_port = u.port;

            // The existing input pin already reaches an admissible
            // combinational slice: record that fixed IOB.O relation and let
            // the ordinary placer choose among every reachable even-slot BEL.
            if chosen.is_some() && (direct_native_input || native_pad_identity) {
                set_native_endpoint_mode(&mut arch.ctx, sink, NativeEndpointMode::IobInput);
                native_consumers.insert(sink);
                let ctx = &arch.ctx;
                if native_pad_identity {
                    ctx.log.info(format!(
                        "agrv2k: native IOB_INPUT endpoint records pad-isolation consumer '{}'.{} for pad '{}' for placement legality",
                        ctx.cell_name(sink),
                        ctx.s(u.port),
                        ctx.cell_name(io)
                    ));
                } else {
                    ctx.log.info(format!(
                        "agrv2k: native IOB_INPUT endpoint records consumer '{}'.{} for pad '{}' for ordinary-placement legality",
                        ctx.cell_name(sink),
                        ctx.s(u.port),
                        ctx.cell_name(io)
                    ));
                }
                continue;
            }

            // ABC may put a physical input on an IMUX pin this pad cannot
            // reach. LUT inputs are symmetric if both nets and INIT axes are
            // swapped; try the other pins. Never move a registered slice's
            // own-Q feedback (qin_pack placed it on I[3], the direct-D branch).
            if chosen.is_none() {
                let original = lut_pin_index(arch.ctx.s(u.port));
                let out = arch
                    .ctx
                    .get_port(sink, ids::Q)
                    .or_else(|| arch.ctx.get_port(sink, ids::F));
                let original_net = arch.ctx.get_port(sink, u.port);
                if (0..4).contains(&original) && original_net != out {
                    let mut alt = 0;
                    while alt < 4 && chosen.is_none() {
                        if alt == original {
                            alt += 1;
                            continue;
                        }
                        let alt_port = arch.ctx.id(&format!("I[{alt}]"));
                        let alt_net = arch.ctx.get_port(sink, alt_port);
                        if alt_net == out {
                            alt += 1;
                            continue;
                        }
                        let candidate = find_bel(arch, alt_port)?;
                        if candidate.is_none() {
                            alt += 1;
                            continue;
                        }
                        let Some(init) = arch.ctx.cell(sink).params.get(&ids::INIT) else {
                            alt += 1;
                            continue;
                        };
                        let new_init = swap_lut_inputs(init.as_int64() as u64, original, alt);
                        arch.ctx.disconnect_port(sink, u.port);
                        arch.ctx.disconnect_port(sink, alt_port);
                        if let Some(n) = alt_net {
                            arch.ctx.connect_port(sink, u.port, n);
                        }
                        if let Some(n) = original_net {
                            arch.ctx.connect_port(sink, alt_port, n);
                        }
                        arch.ctx
                            .cell_mut(sink)
                            .params
                            .insert(ids::INIT, Property::int(new_init as i64, 16));
                        chosen = candidate;
                        bound_port = alt_port;
                        arch.ctx.log.info(format!(
                            "agrv2k: input-pin permuted '{}'.{} -> {} for pad '{}'",
                            arch.ctx.cell_name(sink),
                            arch.ctx.s(u.port),
                            arch.ctx.s(alt_port),
                            arch.ctx.cell_name(io)
                        ));
                        alt += 1;
                    }
                }
            }
            if chosen.is_none() {
                arch.ctx.log.warning(format!(
                    "agrv2k: no gated-graph slice input reaches '{}'.{} from pad '{}'",
                    arch.ctx.cell_name(sink),
                    arch.ctx.s(u.port),
                    arch.ctx.cell_name(io)
                ));
                continue;
            }
            arch.ctx
                .cell_mut(sink)
                .attrs
                .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
            arch.bind_bel(chosen, sink, Strength::Locked);
            bound += 1;
            arch.ctx.log.info(format!(
                "agrv2k: input-pin packed pad '{}' consumer '{}'.{} -> {}",
                arch.ctx.cell_name(io),
                arch.ctx.cell_name(sink),
                arch.ctx.s(bound_port),
                arch.ctx.bel_name(chosen)
            ));
            pack_input_sync_stage2(arch, sink, chosen)?;
        }
    }
    arch.ctx.log.info(format!(
        "agrv2k: input endpoints retained {bound} exact consumer(s) and deferred {} native consumer(s)",
        native_consumers.len()
    ));
    Ok(())
}

/// The stage-2 tail of `pack_input_pin_consumers` for a freshly bound
/// stage-1 synchronizer `sink` on `chosen`: place its stage-2 partner in the
/// same reachable cone and pre-route the qualified handoff.
fn pack_input_sync_stage2(arch: &mut Arch, sink: CellIdx, chosen: BelId) -> Result<()> {
    let (stage, group) = {
        let attrs = &arch.ctx.cell(sink).attrs;
        (
            attrs.get(&ids::AGRV2K_PAD_SYNC_STAGE).cloned(),
            attrs.get(&ids::AGRV2K_PAD_SYNC_GROUP).cloned(),
        )
    };
    let (Some(stage), Some(group_attr)) = (stage, group) else {
        return Ok(());
    };
    if stage.as_string() != "stage1" {
        return Ok(());
    }
    let group = group_attr.as_string().to_string();
    let mut follow = None;
    for ci in arch.ctx.cell_list() {
        let c = arch.ctx.cell(ci);
        let cs = c.attrs.get(&ids::AGRV2K_PAD_SYNC_STAGE);
        let cg = c.attrs.get(&ids::AGRV2K_PAD_SYNC_GROUP);
        if c.ty == ids::GENERIC_SLICE
            && c.bel.is_none()
            && let (Some(cs), Some(cg)) = (cs, cg)
            && cs.as_string() == "stage2"
            && cg.as_string() == group
        {
            follow = Some(ci);
            break;
        }
    }
    let qnet = arch.ctx.get_port(sink, ids::Q);
    let mut follow_port = None;
    if let (Some(follow), Some(qnet)) = (follow, qnet) {
        for (_, user) in arch.ctx.net(qnet).users.iter() {
            if user.cell == follow {
                follow_port = Some(user.port);
                break;
            }
        }
    }
    let qwire = arch.ctx.bel_pin_wire_checked(chosen, ids::Q)?;
    let (Some(follow), Some(follow_port)) = (follow, follow_port) else {
        return Ok(());
    };
    if qwire.is_none() {
        return Ok(());
    }
    let qnet = qnet.expect("follow port found on Q net");
    let reach = forward_reach(&arch.ctx, qwire);
    let root = arch.ctx.bel_location(chosen);
    let mut best = BelId::NONE;
    let mut best_cost = 1_000_000;
    for bel in all_bels(&arch.ctx) {
        if arch.ctx.dev.bel(bel).ty != ids::GENERIC_SLICE || !arch.check_bel_avail(bel) {
            continue;
        }
        let iw = arch.ctx.bel_pin_wire_checked(bel, follow_port)?;
        if iw.is_none() || !reach.contains(&iw) {
            continue;
        }
        let loc = arch.ctx.bel_location(bel);
        if loc.z == 0 || (loc.z & 1) != 0 {
            continue;
        }
        let cost = 64 * ((loc.x - root.x).abs() + (loc.y - root.y).abs()) + (loc.z - root.z).abs();
        if cost < best_cost {
            best_cost = cost;
            best = bel;
        }
    }
    if best.is_none() {
        bail!(
            "agrv2k: no same-cone stage-2 BEL for '{}'",
            arch.ctx.cell_name(sink)
        );
    }
    arch.ctx
        .cell_mut(follow)
        .attrs
        .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
    arch.bind_bel(best, follow, Strength::Locked);
    arch.ctx.log.info(format!(
        "agrv2k: input-sync packed stage 2 '{}' -> {}",
        arch.ctx.cell_name(follow),
        arch.ctx.bel_name(best)
    ));

    // Route the synchronizer handoff before router2 can consume its qualified
    // RMUX choice: in the dense three-UART image router2's equal-length
    // alternatives changed PIN_11 B->A8 and PIN_15 C->FF on silicon.
    let target = arch.ctx.bel_location(best);
    let nodes = input_sync_corridor(root, target);
    if !nodes.is_empty() {
        let source_name = arch.ctx.wire_name(qwire);
        let target_name = arch
            .ctx
            .wire_name(arch.ctx.bel_pin_wire_checked(best, follow_port)?);
        if source_name != nodes[0] || target_name != *nodes.last().unwrap() {
            bail!("agrv2k: qualified input-sync corridor endpoint mismatch");
        }
        for pair in nodes.windows(2) {
            let pip = arch
                .ctx
                .pip_by_name_str(&format!("{}.{}", pair[0], pair[1]));
            if pip.is_none() {
                bail!(
                    "agrv2k: missing qualified input-sync pip {} -> {}",
                    pair[0],
                    pair[1]
                );
            }
            if !arch.check_pip_avail_for_net(pip, Some(qnet)) {
                bail!(
                    "agrv2k: qualified input-sync corridor conflict at {} -> {}",
                    pair[0],
                    pair[1]
                );
            }
            arch.bind_pip(pip, qnet, Strength::Locked)?;
        }
        arch.ctx.log.info(format!(
            "agrv2k: pre-routed qualified input-sync corridor over {} pip(s)",
            nodes.len() - 1
        ));
    }
    Ok(())
}
