use super::*;

// ---- left pad data, output drivers (6400-6522) ----

/// Vendor alta_rio lowers a constant-zero bidirectional-pad data input as a
/// local IOB tie-off: the retained four-link route contains no fabric data
/// net, while the dynamic OE nets alone reach IOMUX06..09. Preserve that exact
/// topology for the characterized left links.
pub fn tie_left_link_data_gnd(ctx: &mut Ctx) {
    let mut tied = 0;
    for io in ctx.cell_list() {
        let c = ctx.cell(io);
        if c.ty != ids::GENERIC_IOB || c.bel.is_none() {
            continue;
        }
        if !starts(ctx.bel_name(c.bel), "X0Y4_IOB") {
            continue;
        }
        let old = ctx.get_port(io, ids::I);
        if constant_slice_value(ctx, old) != 0 {
            continue;
        }
        ctx.disconnect_port(io, ids::I);
        ctx.cell_mut(io)
            .attrs
            .insert(ids::AGRV2K_IO_DATA_GND, Property::from(1));
        tied += 1;
    }
    if tied != 0 {
        ctx.log.info(format!(
            "agrv2k: lowered {tied} left-link data-low input(s) to exact local IOB tie-offs"
        ));
    }
}

/// Whether `port` of `cell` may drive a typed left output: a slice's `Q`, or
/// its combinational `F` when it has no register.
pub fn left_output_source_port_valid(ctx: &Ctx, cell: Option<CellIdx>, port: Id) -> bool {
    let Some(c) = cell else { return false };
    let cell = ctx.cell(c);
    if cell.ty != ids::GENERIC_SLICE {
        return false;
    }
    if port == ids::Q {
        return true; // preserve the registered and retained Q-port protocol
    }
    port == ids::F
        && int_or_default(&cell.params, ids::FF_USED, 0) == 0
        && ctx.get_port(c, ids::Q).is_none()
}

/// Preserve the exact left-pad placements, but carry ordinary fixed
/// output-pad intent into native placement (`IOB_OUTPUT` endpoint mode).
pub fn pack_output_pin_drivers(arch: &mut Arch) -> Result<()> {
    if !arch.ctx.env.is_set("AGRV2K_IO_PINPACK") {
        return Ok(());
    }
    let mut left_corridor: HashMap<i32, Vec<String>> = HashMap::new();
    if let Some(data_dir) = arch.ctx.env.get("AGRV2K_DATA").map(str::to_string) {
        for line in data_lines(&data_dir, "padout_L48_left_corridors.csv").unwrap_or_default() {
            let f = split_fields(&line);
            if f.len() < 3 {
                continue;
            }
            let (zs, src, dst) = (&f[0], &f[1], &f[2]);
            let z = atoi(zs);
            let nodes = left_corridor.entry(z).or_default();
            if nodes.is_empty() {
                nodes.push(src.clone());
            }
            if nodes.last() != Some(src) {
                bail!(
                    "agrv2k: discontinuous PIN_{} left-pad corridor at {}",
                    25 + z,
                    src
                );
            }
            nodes.push(dst.clone());
        }
    }
    const SOURCE_BELS: [&str; 4] = [
        "X14Y11_SLICE4",
        "X14Y11_SLICE5",
        "X14Y11_SLICE6",
        "X14Y11_SLICE7",
    ];
    let mut exact_bound = 0;
    let mut native_drivers: BTreeSet<CellIdx> = BTreeSet::new();
    for io in arch.ctx.cell_list() {
        let ctx = &arch.ctx;
        let iob_bel = ctx.cell(io).bel;
        if ctx.cell(io).ty != ids::GENERIC_IOB || iob_bel.is_none() {
            continue;
        }
        let Some(net) = ctx.get_port(io, ids::I) else {
            continue;
        };
        let Some(dref) = ctx.net(net).driver else {
            continue;
        };
        let drv = dref.cell;
        if ctx.cell(drv).ty != ids::GENERIC_SLICE {
            continue;
        }
        let driver_preplaced = ctx.cell(drv).bel.is_some();
        // The PIN10 ingress diagnostic observes a stage retained at
        // X14Y4_SLICE4; pack_left_oe_quad() validates and binds it.
        let dattrs = &ctx.cell(drv).attrs;
        if dattrs.contains_key(&ids::AGRV2K_PIN25_VENDOR_STAGE)
            || dattrs.contains_key(&ids::AGRV2K_PIN10_ENTRY_PROBE)
        {
            continue;
        }
        let target = ctx.bel_pin_wire_checked(iob_bel, ids::I)?;
        if target.is_none() {
            continue;
        }
        // The silicon-positive pintest2 vendor oracle supplies one complete
        // conducting corridor per left pad. N5.5 keeps the exact source BEL
        // and Q endpoint; router2 negotiates the typed 36-PIP class.
        if let Some(left_z) = scan_int_after(ctx.wire_name(target), "X0Y4_IOMUX")
            && (0..=3).contains(&left_z)
            && left_corridor.contains_key(&left_z)
        {
            if driver_preplaced {
                continue; // preserve the legacy fixed-left behavior unchanged
            }
            let source_bel = SOURCE_BELS[left_z as usize];
            let exact_bel = ctx.bel_by_name_str(source_bel);
            if exact_bel.is_none() || !arch.check_bel_avail(exact_bel) {
                bail!("agrv2k: left-pad source BEL {source_bel} is unavailable");
            }
            if !left_output_source_port_valid(ctx, Some(drv), dref.port) {
                bail!(
                    "agrv2k: PIN_{} typed left output requires exact {}.Q or combinational F driver",
                    25 + left_z,
                    source_bel
                );
            }
            arch.bind_bel(exact_bel, drv, Strength::Locked);
            arch.ctx
                .cell_mut(drv)
                .attrs
                .insert(ids::AGRV2K_IO_PINPACKED, Property::from(1));
            exact_bound += 1;
            arch.ctx.log.info(format!(
                "agrv2k: fixed PIN_{} driver '{}' to {}.Q; typed corridor deferred to router2",
                25 + left_z,
                arch.ctx.cell_name(drv),
                source_bel
            ));
            continue;
        }
        set_native_endpoint_mode(&mut arch.ctx, drv, NativeEndpointMode::IobOutput);
        native_drivers.insert(drv);
        arch.ctx.log.info(format!(
            "agrv2k: native IOB_OUTPUT endpoint records driver '{}' for pad '{}' for {} legality",
            arch.ctx.cell_name(drv),
            arch.ctx.cell_name(io),
            if driver_preplaced {
                "user-fixed"
            } else {
                "ordinary-placement"
            }
        ));
    }
    arch.ctx.log.info(format!(
        "agrv2k: output endpoints retained {exact_bound} exact left-pad driver(s) and deferred {} native driver(s)",
        native_drivers.len()
    ));
    Ok(())
}
