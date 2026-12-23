use super::*;

// ---- left OE quad (7136-7423) ----

/// Lock `edges` (wire name pairs) for `net`; `what(src, dst)` is the error
/// for an absent or unavailable edge.
fn lock_named_edges(
    arch: &mut Arch,
    net: NetIdx,
    edges: &[(&str, &str)],
    what: impl Fn(&str, &str) -> String,
) -> Result<()> {
    for &(a, b) in edges {
        let pip = arch.ctx.pip_by_name_str(&format!("{a}.{b}"));
        if pip.is_none() || !arch.check_pip_avail_for_net(pip, Some(net)) {
            bail!("{}", what(a, b));
        }
        arch.bind_pip(pip, net, Strength::Locked)?;
    }
    Ok(())
}

/// The qualified PIN10 entry: InputMUX02 through X20Y12/X19Y12 to the X19Y12
/// slice2 I3 boundary.
const PIN10_ENTRY: [(&str, &str); 3] = [
    ("X20Y13_InputMUX02", "X20Y12_RMUX15"),
    ("X20Y12_RMUX15", "X19Y12_RMUX53"),
    ("X19Y12_RMUX53", "X19Y12_IMUX11"),
];

/// One row of `pad_oe_L48_left_corridors.csv`.
#[derive(Clone, Debug)]
struct OeRow {
    source_bel: String,
    src: String,
    dst: String,
}

/// The four L48 bidirectional link pads have independent dynamic-OE
/// corridors, recovered together in one vendor-routed control. Bind each live
/// EN driver to its observed source BEL and reserve every exact pip before
/// general placement.
pub fn pack_left_oe_quad(arch: &mut Arch) -> Result<()> {
    let Some(data_dir) = arch.ctx.env.get("AGRV2K_DATA").map(str::to_string) else {
        return Ok(());
    };
    let Some(lines) = data_lines(&data_dir, "pad_oe_L48_left_corridors.csv") else {
        return Ok(());
    };
    let mut paths: BTreeMap<i32, Vec<OeRow>> = BTreeMap::new();
    for line in &lines {
        let c = split_fields(line);
        if c.len() < 5 {
            bail!("agrv2k: malformed L48 OE corridor row: {line}");
        }
        paths.entry(atoi(&c[0])).or_default().push(OeRow {
            source_bel: c[2].clone(),
            src: c[3].clone(),
            dst: c[4].clone(),
        });
    }
    let k = arch.ctx.dev.lut_k;
    let (mut bound, mut locked) = (0, 0);
    for (&link, path) in &paths {
        if path.is_empty() {
            continue;
        }
        let target_name = &path.last().unwrap().dst;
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
            let en = ctx.bel_pin_wire_checked(cbel, ids::EN)?;
            if en.is_some() && ctx.wire_name(en) == target_name {
                iob = Some(candidate);
                break;
            }
        }
        // A design may use any subset of the four characterized links.
        let Some(iob) = iob else { continue };
        // The left-edge BEL is shared by scalar input, scalar output and
        // bidirectional cells; only a cell that actually connects EN is
        // subject to the fail-closed driver and exact-corridor checks.
        if !arch.ctx.cell(iob).ports.contains_key(&ids::EN) {
            continue;
        }
        let Some(mut net) = arch.ctx.get_port(iob, ids::EN) else {
            continue;
        };
        let Some(dref) = arch.ctx.net(net).driver else {
            bail!("agrv2k: PIN_{} OE has no fabric driver", 25 + link);
        };
        let front = &path[0];
        let exact_bel = arch.ctx.bel_by_name_str(&front.source_bel);
        if exact_bel.is_none() {
            bail!("agrv2k: L48 OE source BEL absent: {}", front.source_bel);
        }
        // The fourth observed source is LUT-F on OMUX00; a register-Q or an
        // external-input OE is represented through a transparent identity LUT
        // at the observed site. Only the IOB's EN branch is rewired.
        let mut incoming_driver = dref.cell;
        let requested_bel = arch.ctx.cell(incoming_driver).attrs.get(&ids::BEL).cloned();
        let mut requested_away = requested_bel
            .as_ref()
            .is_some_and(|r| r.as_string() != front.source_bel);
        // Matched entry control for the failed vendor-stage ingress (PIN10,
        // retained serial_mux image): terminate at X19Y12 slice2 I3.
        let entry_probe = arch
            .ctx
            .cell(incoming_driver)
            .attrs
            .contains_key(&ids::AGRV2K_PIN10_ENTRY_PROBE);
        if entry_probe {
            if link != 0
                || arch.ctx.cell(incoming_driver).ty != ids::GENERIC_SLICE
                || requested_bel
                    .as_ref()
                    .is_none_or(|r| r.as_string() != "X19Y12_SLICE2")
            {
                bail!("agrv2k: PIN10 entry probe must be X19Y12_SLICE2");
            }
            let probe_bel = arch.ctx.bel_by_name_str("X19Y12_SLICE2");
            if probe_bel.is_none() || !arch.check_bel_avail(probe_bel) {
                bail!("agrv2k: PIN10 entry probe BEL unavailable");
            }
            arch.bind_bel(probe_bel, incoming_driver, Strength::Locked);
            arch.ctx.cell_mut(incoming_driver).attrs.remove(&ids::BEL);
            let input_net = arch.ctx.get_port(incoming_driver, ids::I3);
            let input_net = input_net.filter(|&n| {
                arch.ctx
                    .net(n)
                    .driver
                    .is_some_and(|d| arch.ctx.cell(d.cell).bel.is_some())
            });
            let Some(input_net) = input_net else {
                bail!("agrv2k: PIN10 entry probe has no bound input");
            };
            lock_named_edges(arch, input_net, &PIN10_ENTRY, |a, b| {
                format!("agrv2k: unavailable PIN10 entry-probe edge {a} -> {b}")
            })?;
            arch.ctx
                .cell_mut(incoming_driver)
                .attrs
                .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
            arch.ctx.log.info(format!(
                "agrv2k: locked qualified PIN10 entry probe over {} exact pip(s)",
                PIN10_ENTRY.len()
            ));
        }
        // The retained vendor PIN_10 -> PIN_25 OE control enters X14Y4 slice4
        // on IMUX18, crosses an identity/XOR LUT, and leaves OMUX14 for the
        // X10Y4 presentation LUT. Fail-closed to link0, one BEL, one LUT input
        // and the vendor-observed wires.
        let vendor_stage = arch
            .ctx
            .cell(incoming_driver)
            .attrs
            .contains_key(&ids::AGRV2K_PIN25_VENDOR_STAGE);
        if vendor_stage {
            if link != 0
                || arch.ctx.cell(incoming_driver).ty != ids::GENERIC_SLICE
                || requested_bel
                    .as_ref()
                    .is_none_or(|r| r.as_string() != "X14Y4_SLICE4")
            {
                bail!("agrv2k: PIN25 vendor OE stage must be X14Y4_SLICE4");
            }
            let stage_bel = arch.ctx.bel_by_name_str("X14Y4_SLICE4");
            if stage_bel.is_none() || !arch.check_bel_avail(stage_bel) {
                bail!("agrv2k: PIN25 vendor OE stage BEL unavailable");
            }
            arch.bind_bel(stage_bel, incoming_driver, Strength::Locked);
            arch.ctx.cell_mut(incoming_driver).attrs.remove(&ids::BEL);

            let input_net = arch.ctx.get_port(incoming_driver, ids::I2);
            let input_net = input_net.filter(|&n| {
                arch.ctx
                    .net(n)
                    .driver
                    .is_some_and(|d| arch.ctx.cell(d.cell).bel.is_some())
            });
            let Some(input_net) = input_net else {
                bail!("agrv2k: PIN25 vendor OE stage has no bound PIN10 input");
            };
            const INGRESS: [(&str, &str); 6] = [
                ("X20Y13_InputMUX02", "X20Y12_RMUX20"),
                ("X20Y12_RMUX20", "X18Y12_RMUX80"),
                ("X18Y12_RMUX80", "X18Y8_RMUX43"),
                ("X18Y8_RMUX43", "X14Y8_RMUX73"),
                ("X14Y8_RMUX73", "X14Y4_RMUX22"),
                ("X14Y4_RMUX22", "X14Y4_IMUX18"),
            ];
            const EGRESS: [(&str, &str); 3] = [
                ("X14Y4_OMUX14", "X14Y4_RMUX43"),
                ("X14Y4_RMUX43", "X10Y4_RMUX94"),
                ("X10Y4_RMUX94", "X10Y4_IMUX00"),
            ];
            lock_named_edges(arch, input_net, &INGRESS, |a, b| {
                format!("agrv2k: unavailable PIN25 vendor ingress edge {a} -> {b}")
            })?;
            lock_named_edges(arch, net, &EGRESS, |a, b| {
                format!("agrv2k: unavailable PIN25 vendor egress edge {a} -> {b}")
            })?;
            arch.ctx
                .cell_mut(incoming_driver)
                .attrs
                .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
            arch.ctx.log.info(format!(
                "agrv2k: locked PIN10 through vendor X14Y4_SLICE4 OE pre-stage over {} exact pip(s)",
                INGRESS.len() + EGRESS.len()
            ));
        }
        // Production PIN10 -> PIN25 OE uses the entry boundary that passed the
        // constant-controlled silicon A/B: insert the same transparent X19Y12
        // slice2 stage as the diagnostic and lock only the three qualified
        // entry pips. Narrow and fail-closed: link0 and the bonded PIN10 BEL.
        let ib = arch.ctx.cell(incoming_driver).bel;
        let qualified_pin10_oe = link == 0
            && arch.ctx.cell(incoming_driver).ty == ids::GENERIC_IOB
            && ib.is_some()
            && arch.ctx.bel_name(ib) == "X20Y13_IPAD1";
        if qualified_pin10_oe {
            let sname = "$pin10_entry_oe0_identity";
            let stage = create_generic_cell(&mut arch.ctx, ids::GENERIC_SLICE, sname)?;
            arch.ctx
                .cell_mut(stage)
                .params
                .insert(ids::INIT, Property::int(0xff00, 1 << k));
            let staged_net = new_net(&mut arch.ctx, &format!("{sname}_NET"));
            arch.ctx.connect_port(stage, ids::I3, net);
            arch.ctx.connect_port(stage, ids::F, staged_net);
            arch.ctx.disconnect_port(iob, ids::EN);
            arch.ctx.connect_port(iob, ids::EN, staged_net);
            arch.ctx.attach_cell(stage);
            arch.ctx.attach_net(staged_net);

            let stage_bel = arch.ctx.bel_by_name_str("X19Y12_SLICE2");
            if stage_bel.is_none() || !arch.check_bel_avail(stage_bel) {
                bail!("agrv2k: qualified PIN10 OE entry BEL unavailable");
            }
            arch.bind_bel(stage_bel, stage, Strength::Locked);
            lock_named_edges(arch, net, &PIN10_ENTRY, |a, b| {
                format!("agrv2k: unavailable qualified PIN10 OE edge {a} -> {b}")
            })?;
            arch.ctx
                .cell_mut(stage)
                .attrs
                .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
            net = staged_net;
            incoming_driver = stage;
            requested_away = true;
            arch.ctx.log.info(format!(
                "agrv2k: inserted qualified PIN10 entry stage for PIN25 OE over {} exact pip(s)",
                PIN10_ENTRY.len()
            ));
        }
        let ib = arch.ctx.cell(incoming_driver).bel;
        let needs_identity = link == 3
            || arch.ctx.cell(incoming_driver).ty != ids::GENERIC_SLICE
            || (ib.is_some() && ib != exact_bel)
            || requested_away;
        if needs_identity {
            let bname = format!("$quad_oe{link}_identity");
            let buf = create_generic_cell(&mut arch.ctx, ids::GENERIC_SLICE, &bname)?;
            arch.ctx
                .cell_mut(buf)
                .params
                .insert(ids::INIT, Property::int(0xaaaa, 1 << k));
            let buffered_net = new_net(&mut arch.ctx, &format!("{bname}_NET"));
            arch.ctx.connect_port(buf, ids::I0, net);
            arch.ctx.connect_port(buf, ids::F, buffered_net);
            arch.ctx.disconnect_port(iob, ids::EN);
            arch.ctx.connect_port(iob, ids::EN, buffered_net);
            arch.ctx.attach_cell(buf);
            arch.ctx.attach_net(buffered_net);
            net = buffered_net;
            assert!(arch.ctx.net(net).driver.map(|d| d.cell) == Some(buf));
            arch.ctx.log.info(format!(
                "agrv2k: inserted exact PIN_{} OE identity presentation buffer",
                25 + link
            ));
        }
        let dref = arch.ctx.net(net).driver.expect("OE net has a driver");
        let driver = dref.cell;
        let dbel = arch.ctx.cell(driver).bel;
        if dbel.is_some() && dbel != exact_bel {
            bail!(
                "agrv2k: PIN_{} OE driver already bound away from {}",
                25 + link,
                front.source_bel
            );
        }
        if dbel.is_none() {
            if !arch.check_bel_avail(exact_bel) {
                bail!(
                    "agrv2k: L48 OE source BEL unavailable: {}",
                    front.source_bel
                );
            }
            arch.bind_bel(exact_bel, driver, Strength::Locked);
        }
        let source = arch.ctx.bel_pin_wire_checked(exact_bel, dref.port)?;
        let mut cursor = arch.ctx.wire_name(source).to_string();
        if cursor != front.src {
            bail!(
                "agrv2k: {} presents {}, expected {}",
                front.source_bel,
                cursor,
                front.src
            );
        }
        for row in path {
            if row.src != cursor {
                bail!(
                    "agrv2k: discontinuous PIN_{} OE corridor at {}",
                    25 + link,
                    cursor
                );
            }
            let pip = arch
                .ctx
                .pip_by_name_str(&format!("{}.{}", row.src, row.dst));
            if pip.is_none() {
                bail!(
                    "agrv2k: exact L48 OE pip absent: {} -> {}",
                    row.src,
                    row.dst
                );
            }
            if !arch.check_pip_avail_for_net(pip, Some(net)) {
                bail!(
                    "agrv2k: exact PIN_{} OE corridor conflict at {} -> {}",
                    25 + link,
                    row.src,
                    row.dst
                );
            }
            arch.bind_pip(pip, net, Strength::Locked)?;
            cursor = row.dst.clone();
            locked += 1;
        }
        arch.ctx
            .cell_mut(driver)
            .attrs
            .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
        bound += 1;
        arch.ctx.log.info(format!(
            "agrv2k: locked PIN_{} OE driver to {} over {} exact pip(s)",
            25 + link,
            front.source_bel,
            path.len()
        ));
    }
    if bound != 0 {
        arch.ctx.log.info(format!(
            "agrv2k: locked {bound} L48 dynamic-OE driver(s) over {locked} exact pip(s)"
        ));
    }
    Ok(())
}
