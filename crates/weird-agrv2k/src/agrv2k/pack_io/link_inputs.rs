use super::*;

// ---- left link inputs (7425-7623) ----

/// One row of `pad_input_L48_left_corridors.csv`.
#[derive(Clone, Debug)]
struct LinkInputRow {
    target_pin: i32,
    target_bel: String,
    src: String,
    dst: String,
}

/// The INIT of a one-input LUT passing `I[target_pin]` through, over `width` entries.
pub fn identity_lut_init(target_pin: i32, width: i32) -> u64 {
    let mut init = 0u64;
    for index in 0..width {
        if (index.wrapping_shr(target_pin as u32) & 1) != 0 {
            init |= 1u64.wrapping_shl(index as u32);
        }
    }
    init
}

/// The INIT of a two-input XOR of `I[tp0]` and `I[tp1]` over 16 entries.
pub fn xor_lut_init(tp0: i32, tp1: i32) -> u64 {
    let mut init = 0u64;
    for index in 0..16i32 {
        if (index.wrapping_shr(tp0 as u32) & 1) != (index.wrapping_shr(tp1 as u32) & 1) {
            init |= 1u64 << index;
        }
    }
    init
}

/// Whether inputs `p2` and `p3` of a 4-LUT enter only as `p2 ^ p3`.
pub fn xor_composable(old_init: u64, p2: i32, p3: i32) -> bool {
    for base in 0..16i32 {
        if base & (ibit(p2) | ibit(p3)) != 0 {
            continue;
        }
        let v00 = bit(old_init, base);
        let v10 = bit(old_init, base | ibit(p2));
        let v01 = bit(old_init, base | ibit(p3));
        let v11 = bit(old_init, base | ibit(p2) | ibit(p3));
        if v00 != v11 || v10 != v01 {
            return false;
        }
    }
    true
}

/// The 4-LUT INIT after input `p3` is dropped (its XOR moved onto `p2`).
pub fn drop_lut_input(old_init: u64, p3: i32) -> u64 {
    let mut init = 0u64;
    for index in 0..16i32 {
        let old_index = index & !ibit(p3);
        if bit(old_init, old_index) != 0 {
            init |= 1u64 << index;
        }
    }
    init
}

/// The 4-LUT INIT with logical inputs `a` and `b` swapped.
pub fn swap_lut_inputs(old_init: u64, a: i32, b: i32) -> u64 {
    let mut init = 0u64;
    for index in 0..16i32 {
        let mut old_index = index;
        if (index.wrapping_shr(a as u32) & 1) != (index.wrapping_shr(b as u32) & 1) {
            old_index ^= ibit(a) | ibit(b);
        }
        if bit(old_init, old_index) != 0 {
            init |= 1u64 << index;
        }
    }
    init
}

/// Lock one link-input corridor for `net`, from its first source to its last
/// destination.
fn lock_link_input_path(
    arch: &mut Arch,
    link: i32,
    net: NetIdx,
    path: &[LinkInputRow],
) -> Result<i32> {
    let mut locked = 0;
    let mut cursor = path[0].src.clone();
    for row in path {
        if row.src != cursor {
            bail!("agrv2k: discontinuous PIN_{} input corridor", 25 + link);
        }
        let pip = arch
            .ctx
            .pip_by_name_str(&format!("{}.{}", row.src, row.dst));
        if pip.is_none() || !arch.check_pip_avail_for_net(pip, Some(net)) {
            bail!(
                "agrv2k: unavailable exact PIN_{} input pip {} -> {}",
                25 + link,
                row.src,
                row.dst
            );
        }
        arch.bind_pip(pip, net, Strength::Locked)?;
        cursor = row.dst.clone();
        locked += 1;
    }
    Ok(locked)
}

/// Lock the four recorded left-link input corridors into the LUTs of the
/// unchanged node reduction tree: an exact XOR per link pair (or a
/// transparent identity for a lone link) at the observed slice.
pub fn pack_left_link_inputs(arch: &mut Arch) -> Result<()> {
    let Some(data_dir) = arch.ctx.env.get("AGRV2K_DATA").map(str::to_string) else {
        return Ok(());
    };
    let Some(lines) = data_lines(&data_dir, "pad_input_L48_left_corridors.csv") else {
        return Ok(());
    };
    let mut paths: BTreeMap<i32, Vec<LinkInputRow>> = BTreeMap::new();
    for line in &lines {
        let c = split_fields(line);
        if c.len() < 6 {
            bail!("agrv2k: malformed L48 link-input row: {line}");
        }
        paths.entry(atoi(&c[0])).or_default().push(LinkInputRow {
            target_pin: atoi(&c[3]),
            target_bel: c[2].clone(),
            src: c[4].clone(),
            dst: c[5].clone(),
        });
    }
    let k = arch.ctx.dev.lut_k;
    let mut locked = 0;
    // Each link pair terminates on two pins of one observed slice: insert an
    // exact two-input XOR at each site and substitute that combined bit into
    // the unchanged synthesized UART reduction tree.
    for pair_start in [0, 2] {
        if !paths.contains_key(&pair_start) || !paths.contains_key(&(pair_start + 1)) {
            continue;
        }
        let mut nets: [Option<NetIdx>; 2] = [None, None];
        let mut users: [Option<PortRef>; 2] = [None, None];
        for kk in 0..2 {
            let link = pair_start + kk as i32;
            let path = &paths[&link];
            let mut iob = None;
            for candidate in arch.ctx.cell_list() {
                let ctx = &arch.ctx;
                let cbel = ctx.cell(candidate).bel;
                if ctx.cell(candidate).ty != ids::GENERIC_IOB || cbel.is_none() {
                    continue;
                }
                if !starts(ctx.bel_name(cbel), "X0Y4_IOB") {
                    continue;
                }
                let out = ctx.bel_pin_wire_checked(cbel, ids::O)?;
                if out.is_some() && ctx.wire_name(out) == path[0].src {
                    iob = Some(candidate);
                    break;
                }
            }
            let Some(iob) = iob else { continue };
            nets[kk] = arch.ctx.get_port(iob, ids::O);
            // Scalar outputs share these BELs but have no live input net.
            let Some(n) = nets[kk] else { continue };
            let mut count = 0;
            for (_, u) in arch.ctx.net(n).users.iter() {
                users[kk] = Some(*u);
                count += 1;
            }
            if count != 1 {
                bail!(
                    "agrv2k: PIN_{} input requires one reduction-LUT consumer",
                    25 + link
                );
            }
        }
        if nets[0].is_some() != nets[1].is_some() {
            // A scalar input or a one-link probe still terminates at the
            // characterized X1Y4 boundary: insert a transparent one-input LUT
            // for the lone link and leave its consumer free to route onward.
            let kk = if nets[0].is_some() { 0 } else { 1 };
            let link = pair_start + kk as i32;
            let path = paths[&link].clone();
            let net = nets[kk].unwrap();
            let user = users[kk].expect("one consumer");
            let sink = user.cell;
            if arch.ctx.cell(sink).ty != ids::GENERIC_SLICE {
                bail!("agrv2k: PIN_{} input consumer is not a LUT", 25 + link);
            }
            let bname = format!("$single_link{link}_identity");
            let buf = create_generic_cell(&mut arch.ctx, ids::GENERIC_SLICE, &bname)?;
            let target_pin = path[0].target_pin;
            let identity_init = identity_lut_init(target_pin, 1 << k);
            arch.ctx
                .cell_mut(buf)
                .params
                .insert(ids::INIT, Property::int(identity_init as i64, 1 << k));
            let buffered_net = new_net(&mut arch.ctx, &format!("{bname}_NET"));
            let tport = arch.ctx.id(&format!("I[{target_pin}]"));
            arch.ctx.connect_port(buf, tport, net);
            arch.ctx.connect_port(buf, ids::F, buffered_net);
            arch.ctx.disconnect_port(sink, user.port);
            arch.ctx.connect_port(sink, user.port, buffered_net);
            arch.ctx.attach_cell(buf);
            arch.ctx.attach_net(buffered_net);
            let exact_bel = arch.ctx.bel_by_name_str(&path[0].target_bel);
            if exact_bel.is_none() || !arch.check_bel_avail(exact_bel) {
                bail!(
                    "agrv2k: PIN_{} input identity BEL unavailable: {}",
                    25 + link,
                    path[0].target_bel
                );
            }
            arch.bind_bel(exact_bel, buf, Strength::Locked);
            let target = arch
                .ctx
                .wire_name(arch.ctx.bel_pin_wire_checked(exact_bel, tport)?);
            if target != path.last().unwrap().dst {
                bail!("agrv2k: PIN_{} input identity endpoint mismatch", 25 + link);
            }
            locked += lock_link_input_path(arch, link, net, &path)?;
            arch.ctx
                .cell_mut(buf)
                .attrs
                .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
            arch.ctx.log.info(format!(
                "agrv2k: locked PIN_{} through one exact input identity at {}",
                25 + link,
                path[0].target_bel
            ));
        } else if let [Some(net0), Some(net1)] = nets {
            let (u0, u1) = (users[0].unwrap(), users[1].unwrap());
            let sink = u0.cell;
            if sink != u1.cell || arch.ctx.cell(sink).ty != ids::GENERIC_SLICE {
                bail!(
                    "agrv2k: PIN_{}/{} do not share one reduction LUT",
                    25 + pair_start,
                    26 + pair_start
                );
            }
            let p2 = lut_pin_index(arch.ctx.s(u0.port));
            let p3 = lut_pin_index(arch.ctx.s(u1.port));
            if p2 < 0 || p3 < 0 || p2 == p3 {
                bail!(
                    "agrv2k: PIN_{}/{} reduction ports are invalid",
                    25 + pair_start,
                    26 + pair_start
                );
            }
            let Some(init) = arch.ctx.cell(sink).params.get(&ids::INIT) else {
                bail!("agrv2k: link-pair reduction LUT has no INIT");
            };
            let old_init = init.as_int64() as u64;
            if !xor_composable(old_init, p2, p3) {
                bail!(
                    "agrv2k: PIN_{}/{} inputs are not XOR-composable in the unchanged LUT",
                    25 + pair_start,
                    26 + pair_start
                );
            }
            let bname = format!("$quad_link{}{}_xor", pair_start, pair_start + 1);
            let buf = create_generic_cell(&mut arch.ctx, ids::GENERIC_SLICE, &bname)?;
            let tp0 = paths[&pair_start][0].target_pin;
            let tp1 = paths[&(pair_start + 1)][0].target_pin;
            let xor_init = xor_lut_init(tp0, tp1);
            arch.ctx
                .cell_mut(buf)
                .params
                .insert(ids::INIT, Property::int(xor_init as i64, 1 << k));
            let combined_net = new_net(&mut arch.ctx, &format!("{bname}_NET"));
            let (port0, port1) = (
                arch.ctx.id(&format!("I[{tp0}]")),
                arch.ctx.id(&format!("I[{tp1}]")),
            );
            arch.ctx.connect_port(buf, port0, net0);
            arch.ctx.connect_port(buf, port1, net1);
            arch.ctx.connect_port(buf, ids::F, combined_net);
            arch.ctx.disconnect_port(sink, u0.port);
            arch.ctx.disconnect_port(sink, u1.port);
            arch.ctx.connect_port(sink, u0.port, combined_net);
            let new_init = drop_lut_input(old_init, p3);
            arch.ctx
                .cell_mut(sink)
                .params
                .insert(ids::INIT, Property::int(new_init as i64, 16));
            arch.ctx.attach_cell(buf);
            arch.ctx.attach_net(combined_net);
            let target_bel = paths[&pair_start][0].target_bel.clone();
            let exact_bel = arch.ctx.bel_by_name_str(&target_bel);
            if exact_bel.is_none() || !arch.check_bel_avail(exact_bel) {
                bail!(
                    "agrv2k: PIN_{}/{} XOR BEL unavailable: {}",
                    25 + pair_start,
                    26 + pair_start,
                    target_bel
                );
            }
            arch.bind_bel(exact_bel, buf, Strength::Locked);
            for (kk, net) in [net0, net1].into_iter().enumerate() {
                let link = pair_start + kk as i32;
                let path = paths[&link].clone();
                let tport = arch.ctx.id(&format!("I[{}]", path[0].target_pin));
                let target = arch
                    .ctx
                    .wire_name(arch.ctx.bel_pin_wire_checked(exact_bel, tport)?);
                if target != path.last().unwrap().dst {
                    bail!("agrv2k: PIN_{} XOR endpoint mismatch", 25 + link);
                }
                locked += lock_link_input_path(arch, link, net, &path)?;
            }
            arch.ctx
                .cell_mut(buf)
                .attrs
                .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
            arch.ctx.log.info(format!(
                "agrv2k: locked PIN_{}/{} through one exact input XOR at {}",
                25 + pair_start,
                26 + pair_start,
                target_bel
            ));
        }
    }
    if locked != 0 {
        arch.ctx.log.info(format!(
            "agrv2k: locked four-link input reduction over {locked} exact pip(s)"
        ));
    }
    Ok(())
}
