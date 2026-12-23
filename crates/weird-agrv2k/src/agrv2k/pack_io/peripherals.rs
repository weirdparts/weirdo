use super::*;

// ---- hard-peripheral pad corridors (6524-7134) ----

/// Parse an exact corridor table: `signal,_,_,src,dst,...` rows of at least
/// six fields, grouped by signal in row order. `what` names the table in the
/// malformed-row error.
fn parse_exact_paths(lines: &[String], what: &str) -> Result<BTreeMap<String, EdgePath>> {
    let mut paths: BTreeMap<String, EdgePath> = BTreeMap::new();
    for line in lines {
        let c = split_fields(line);
        if c.len() < 6 {
            bail!("agrv2k: malformed {what} corridor row: {line}");
        }
        paths
            .entry(c[0].clone())
            .or_default()
            .push((c[3].clone(), c[4].clone()));
    }
    Ok(paths)
}

/// The `GENERIC_IOB` cells bound to any of `required` bels, by bel name.
fn pads_on(ctx: &Ctx, required: &[&str]) -> BTreeMap<String, CellIdx> {
    let mut pads = BTreeMap::new();
    for c in ctx.cell_list() {
        let cell = ctx.cell(c);
        if cell.ty != ids::GENERIC_IOB || cell.bel.is_none() {
            continue;
        }
        let bel_name = ctx.bel_name(cell.bel);
        if required.contains(&bel_name) {
            pads.insert(bel_name.to_string(), c);
        }
    }
    pads
}

/// One hard-source output lane of an exact pad composition.
struct TxLane {
    signal: String,
    driver_type: String,
    pad_bel: String,
    iob: CellIdx,
    iob_port: String,
}

/// Whether the lane's IOB port is driven by its typed hard source.
fn tx_lane_typed(ctx: &mut Ctx, lane: &TxLane) -> bool {
    let port = ctx.id(&lane.iob_port);
    let ty = ctx.id(&lane.driver_type);
    ctx.get_port(lane.iob, port)
        .and_then(|n| ctx.net(n).driver)
        .is_some_and(|d| ctx.cell(d.cell).ty == ty)
}

/// Bind the hard source BEL that presents the path's first wire (if the driver
/// is unplaced), then lock every exact pip of the lane. The shared lane body
/// of `lock_uart_tx_corridors` and `lock_spi{0,1}_tx_corridors`.
fn lock_tx_lane(arch: &mut Arch, lane: &TxLane, paths: &BTreeMap<String, EdgePath>) -> Result<i32> {
    let port = arch.ctx.id(&lane.iob_port);
    let ty = arch.ctx.id(&lane.driver_type);
    let net = arch.ctx.get_port(lane.iob, port);
    let found = net.and_then(|n| arch.ctx.net(n).driver.map(|d| (n, d)));
    let Some((net, dref)) = found.filter(|(_, d)| arch.ctx.cell(d.cell).ty == ty) else {
        bail!(
            "agrv2k: {}.{} requires typed {} driver",
            lane.pad_bel,
            lane.iob_port,
            lane.driver_type
        );
    };
    let driver = dref.cell;
    let Some(path) = paths.get(&lane.signal).filter(|p| !p.is_empty()) else {
        bail!("agrv2k: missing exact {} corridor", lane.signal);
    };
    // Viaduct performs hard-macro placement after pack(), but this exact
    // corridor must be reserved during pack(). Bind the uniquely typed
    // hard-source BEL whose output is the retained path's first wire.
    if arch.ctx.cell(driver).bel.is_none() {
        let mut source_bel = BelId::NONE;
        let mut candidates = 0;
        for bel in all_bels(&arch.ctx) {
            if arch.ctx.dev.bel(bel).ty != arch.ctx.cell(driver).ty {
                continue;
            }
            let output = arch.ctx.bel_pin_wire_checked(bel, dref.port)?;
            if output.is_none() || arch.ctx.wire_name(output) != path[0].0 {
                continue;
            }
            source_bel = bel;
            candidates += 1;
        }
        if candidates != 1 {
            bail!(
                "agrv2k: {} corridor has {} matching hard-source BELs",
                lane.driver_type,
                candidates
            );
        }
        if !arch.check_bel_avail(source_bel) {
            bail!("agrv2k: {} hard-source BEL is occupied", lane.driver_type);
        }
        arch.bind_bel(source_bel, driver, Strength::Locked);
    }
    let source = arch
        .ctx
        .bel_pin_wire_checked(arch.ctx.cell(driver).bel, dref.port)?;
    let target = arch
        .ctx
        .bel_pin_wire_checked(arch.ctx.cell(lane.iob).bel, port)?;
    lock_exact_lane_path(arch, &lane.signal, net, source, target, path)
}

/// The common exact-path walk: endpoints must match the path, every edge must
/// be continuous, present and available; each pip is locked for `net`.
fn lock_exact_lane_path(
    arch: &mut Arch,
    signal: &str,
    net: NetIdx,
    source: WireId,
    target: WireId,
    path: &EdgePath,
) -> Result<i32> {
    let mut cursor = arch.ctx.wire_name(source).to_string();
    let target_name = arch.ctx.wire_name(target).to_string();
    let (front, back) = (&path[0].0, &path.last().unwrap().1);
    if cursor != *front || target_name != *back {
        bail!(
            "agrv2k: {signal} corridor endpoint mismatch ({cursor} -> {target_name}, expected {front} -> {back})"
        );
    }
    let mut locked = 0;
    for (a, b) in path {
        if *a != cursor {
            bail!("agrv2k: discontinuous {signal} corridor at {cursor}");
        }
        let pip = arch.ctx.pip_by_name_str(&format!("{a}.{b}"));
        if pip.is_none() {
            bail!("agrv2k: exact {signal} pip absent: {a} -> {b}");
        }
        if !arch.check_pip_avail_for_net(pip, Some(net)) {
            bail!("agrv2k: exact {signal} corridor conflict: {a} -> {b}");
        }
        arch.bind_pip(pip, net, Strength::Locked)?;
        cursor = b.clone();
        locked += 1;
    }
    Ok(locked)
}

/// UART TX data and output-enable meet only at the characterized PIN_10
/// dynamic-output BEL. When that exact typed source pair terminates at
/// X20Y13_OEPAD1, reserve both checked-in routes atomically.
pub fn lock_uart_tx_corridors(arch: &mut Arch) -> Result<()> {
    let Some(data_dir) = arch.ctx.env.get("AGRV2K_DATA").map(str::to_string) else {
        return Ok(());
    };
    let mut uart_cells = [0; 3];
    let types: Vec<(Id, Id)> = (0..3)
        .map(|i| {
            let prefix = format!("MCU_UART{i}_");
            (
                arch.ctx.id(&format!("{prefix}TXD_DATA")),
                arch.ctx.id(&format!("{prefix}TXD_OE")),
            )
        })
        .collect();
    for c in arch.ctx.cell_list() {
        let ty = arch.ctx.cell(c).ty;
        for (i, &(data, oe)) in types.iter().enumerate() {
            if ty == data || ty == oe {
                uart_cells[i] += 1;
            }
        }
    }
    let mut controller = -1;
    for (i, &n) in uart_cells.iter().enumerate() {
        if n == 0 {
            continue;
        }
        if controller != -1 {
            bail!("agrv2k: mixed UART controller typed composition is not characterized");
        }
        controller = i as i32;
    }
    if controller == -1 {
        return Ok(());
    }
    let controller_name = format!("UART{controller}");
    let signal_prefix = format!("uart{controller}_");
    let hard_prefix = format!("MCU_UART{controller}_");
    let filename = format!("mcu_uart{controller}_tx_l48_paths.csv");
    let Some(lines) = data_lines(&data_dir, &filename) else {
        bail!("agrv2k: missing exact {controller_name} corridor table {filename}");
    };
    let paths = parse_exact_paths(&lines, &format!("{controller_name} TX"))?;

    // A hard UART source may legitimately feed internal fabric logic; the
    // corridor lock is inert unless the exact PIN_10 pad BEL is present.
    let Some(&iob) = pads_on(&arch.ctx, &["X20Y13_OEPAD1"]).get("X20Y13_OEPAD1") else {
        return Ok(());
    };
    let lane = |signal: &str, driver: &str, port: &str| TxLane {
        signal: format!("{signal_prefix}{signal}"),
        driver_type: format!("{hard_prefix}{driver}"),
        pad_bel: "X20Y13_OEPAD1".into(),
        iob,
        iob_port: port.into(),
    };
    let lanes = [
        lane("txd_data", "TXD_DATA", "I"),
        lane("txd_oe", "TXD_OE", "EN"),
    ];
    let typed_lanes = lanes
        .iter()
        .filter(|l| tx_lane_typed(&mut arch.ctx, l))
        .count();
    if typed_lanes == 0 {
        return Ok(());
    }
    if typed_lanes != 2 {
        bail!("agrv2k: partial {controller_name} typed composition ({typed_lanes}/2 lanes)");
    }
    let mut locked = 0;
    for lane in &lanes {
        locked += lock_tx_lane(arch, lane, &paths)?;
    }
    arch.ctx.log.info(format!(
        "agrv2k: locked {controller_name} TX data/OE pair over {locked} exact pip(s)"
    ));
    Ok(())
}

/// The SCK/CSN/MOSI pad triplet both SPI controllers' TX compositions end on.
const SPI_TX_PADS: [&str; 3] = ["X20Y13_OEPAD3", "X19Y13_OEPAD3", "X19Y13_OEPAD2"];

/// `lock_spi0_tx_corridors`/`lock_spi1_tx_corridors`: reserve the six-lane
/// simultaneous composition of SPI `n` only when the complete OEPAD triplet
/// is present.
fn lock_spi_tx_corridors(arch: &mut Arch, n: i32) -> Result<()> {
    let Some(data_dir) = arch.ctx.env.get("AGRV2K_DATA").map(str::to_string) else {
        return Ok(());
    };
    let Some(lines) = data_lines(&data_dir, &format!("mcu_spi{n}_tx_l48_paths.csv")) else {
        return Ok(());
    };
    let paths = parse_exact_paths(&lines, &format!("SPI{n} TX"))?;
    let pads = pads_on(&arch.ctx, &SPI_TX_PADS);
    if pads.len() != SPI_TX_PADS.len() {
        return Ok(());
    }
    let lane = |signal: &str, driver: &str, pad: &str, port: &str| TxLane {
        signal: format!("spi{n}_{signal}"),
        driver_type: format!("MCU_SPI{n}_{driver}"),
        pad_bel: pad.into(),
        iob: pads[pad],
        iob_port: port.into(),
    };
    let lanes = [
        lane("sck_data", "SCK_DATA", "X20Y13_OEPAD3", "I"),
        lane("sck_oe", "SCK_OE", "X20Y13_OEPAD3", "EN"),
        lane("csn_data", "CSN_DATA", "X19Y13_OEPAD3", "I"),
        lane("csn_oe", "CSN_OE", "X19Y13_OEPAD3", "EN"),
        lane("mosi_data", "MOSI_DATA", "X19Y13_OEPAD2", "I"),
        lane("mosi_oe", "MOSI_OE", "X19Y13_OEPAD2", "EN"),
    ];
    let typed_lanes = lanes
        .iter()
        .filter(|l| tx_lane_typed(&mut arch.ctx, l))
        .count();
    if typed_lanes == 0 {
        return Ok(());
    }
    if typed_lanes != 6 {
        bail!("agrv2k: partial SPI{n} TX typed composition ({typed_lanes}/6 lanes)");
    }
    let mut locked = 0;
    for lane in &lanes {
        locked += lock_tx_lane(arch, lane, &paths)?;
    }
    arch.ctx.log.info(format!(
        "agrv2k: locked SPI{n} TX six-lane composition over {locked} exact pip(s)"
    ));
    Ok(())
}

/// SPI0 master TX: six independently routed hard-source nets, the
/// structural-6907 vendor witness ending at PIN_12/SCK, PIN_13/CSN and
/// PIN_14/MOSI.
pub fn lock_spi0_tx_corridors(arch: &mut Arch) -> Result<()> {
    lock_spi_tx_corridors(arch, 0)
}

/// SPI1 reaches the same L48 pad triplet through six different hard roots and
/// a separately recovered composition; never substitute SPI0's sources.
pub fn lock_spi1_tx_corridors(arch: &mut Arch) -> Result<()> {
    lock_spi_tx_corridors(arch, 1)
}

/// I2C uses two fully bidirectional pads. Preserve the one exact
/// vendor-observed six-lane composition atomically: hard data/OE to each pad,
/// plus the same pad's sampled value back to its typed hard sink.
pub fn lock_i2c_corridors(arch: &mut Arch) -> Result<()> {
    let Some(data_dir) = arch.ctx.env.get("AGRV2K_DATA").map(str::to_string) else {
        return Ok(());
    };
    // The corridor tables are the 48-pin package's. On QFN-32 the I2C lanes
    // route like any other net.
    if arch.ctx.env.get("AGRV2K_DEVICE") == Some("AGRV2KQ32") {
        return Ok(());
    }
    const SUFFIXES: [&str; 6] = [
        "SCL_DATA",
        "SCL_OE",
        "SCL_INPUT",
        "SDA_DATA",
        "SDA_OE",
        "SDA_INPUT",
    ];
    let types: Vec<(Id, Id)> = SUFFIXES
        .iter()
        .map(|s| {
            (
                arch.ctx.id(&format!("MCU_I2C0_{s}")),
                arch.ctx.id(&format!("MCU_I2C1_{s}")),
            )
        })
        .collect();
    let (mut i2c0_cells, mut i2c1_cells) = (0, 0);
    for c in arch.ctx.cell_list() {
        let ty = arch.ctx.cell(c).ty;
        for &(t0, t1) in &types {
            if ty == t0 {
                i2c0_cells += 1;
            }
            if ty == t1 {
                i2c1_cells += 1;
            }
        }
    }
    if i2c0_cells == 0 && i2c1_cells == 0 {
        return Ok(());
    }
    if i2c0_cells != 0 && i2c1_cells != 0 {
        bail!("agrv2k: mixed I2C0/I2C1 typed composition is not characterized");
    }
    let controller = if i2c1_cells != 0 { 1 } else { 0 };
    let controller_name = format!("I2C{controller}");
    let signal_prefix = format!("i2c{controller}_");
    let hard_prefix = format!("MCU_I2C{controller}_");
    let filename = format!("mcu_i2c{controller}_l48_paths.csv");
    let Some(lines) = data_lines(&data_dir, &filename) else {
        bail!("agrv2k: missing exact {controller_name} corridor table {filename}");
    };
    let paths = parse_exact_paths(&lines, &controller_name)?;

    const REQUIRED_PADS: [&str; 2] = ["X19Y13_IOB1", "X20Y13_IOB2"];
    let pads = pads_on(&arch.ctx, &REQUIRED_PADS);
    if pads.len() != REQUIRED_PADS.len() {
        return Ok(());
    }
    // (signal, hard type, pad bel, iob port, input)
    let lanes: Vec<(String, String, &str, &str, bool)> = [
        ("scl_data", "SCL_DATA", "X19Y13_IOB1", "I", false),
        ("scl_oe", "SCL_OE", "X19Y13_IOB1", "EN", false),
        ("scl_input", "SCL_INPUT", "X19Y13_IOB1", "O", true),
        ("sda_data", "SDA_DATA", "X20Y13_IOB2", "I", false),
        ("sda_oe", "SDA_OE", "X20Y13_IOB2", "EN", false),
        ("sda_input", "SDA_INPUT", "X20Y13_IOB2", "O", true),
    ]
    .into_iter()
    .map(|(s, h, p, port, input)| {
        (
            format!("{signal_prefix}{s}"),
            format!("{hard_prefix}{h}"),
            p,
            port,
            input,
        )
    })
    .collect();

    // `input_sink`: the one typed hard sink on the pad-input net's DOUT.
    let input_sink = |ctx: &Ctx, net: Option<NetIdx>, ty: Id| -> Result<Option<CellIdx>> {
        let Some(net) = net else { return Ok(None) };
        let mut found = None;
        for (_, user) in ctx.net(net).users.iter() {
            if ctx.cell(user.cell).ty != ty || user.port != ids::DOUT {
                continue;
            }
            if found.is_some() {
                bail!("agrv2k: multiple typed {controller_name} sinks share one pad-input net");
            }
            found = Some(user.cell);
        }
        Ok(found)
    };
    let lane_endpoint =
        |arch: &mut Arch, iob: CellIdx, port: &str, hard_type: &str, input: bool| {
            let port = arch.ctx.id(port);
            let ty = arch.ctx.id(hard_type);
            let net = arch.ctx.get_port(iob, port);
            let hard = if input {
                input_sink(&arch.ctx, net, ty)?
            } else {
                net.and_then(|n| arch.ctx.net(n).driver).map(|d| d.cell)
            };
            Ok::<_, anyhow::Error>((port, ty, net, hard))
        };

    let mut typed_lanes = 0;
    for (_, hard_type, pad_bel, port, input) in &lanes {
        let (_, ty, _, hard) = lane_endpoint(arch, pads[*pad_bel], port, hard_type, *input)?;
        if hard.is_some_and(|h| arch.ctx.cell(h).ty == ty) {
            typed_lanes += 1;
        }
    }
    if typed_lanes == 0 {
        return Ok(());
    }
    if typed_lanes != 6 {
        bail!("agrv2k: partial {controller_name} typed composition ({typed_lanes}/6 lanes)");
    }

    let mut locked = 0;
    for (signal, hard_type, pad_bel, port_name, input) in &lanes {
        let iob = pads[*pad_bel];
        let (iob_port, ty, net, hard) = lane_endpoint(arch, iob, port_name, hard_type, *input)?;
        let Some(hard) = hard.filter(|&h| arch.ctx.cell(h).ty == ty) else {
            bail!("agrv2k: {pad_bel}.{port_name} requires typed {hard_type} endpoint");
        };
        let Some(path) = paths.get(signal).filter(|p| !p.is_empty()) else {
            bail!("agrv2k: missing exact {signal} corridor");
        };
        let hard_port = if *input { ids::DOUT } else { ids::DIN };

        if arch.ctx.cell(hard).bel.is_none() {
            let mut exact_bel = BelId::NONE;
            let mut candidates = 0;
            for bel in all_bels(&arch.ctx) {
                if arch.ctx.dev.bel(bel).ty != arch.ctx.cell(hard).ty {
                    continue;
                }
                let endpoint = arch.ctx.bel_pin_wire_checked(bel, hard_port)?;
                if endpoint.is_none() {
                    continue;
                }
                let expected = if *input {
                    &path.last().unwrap().1
                } else {
                    &path[0].0
                };
                if arch.ctx.wire_name(endpoint) != expected {
                    continue;
                }
                exact_bel = bel;
                candidates += 1;
            }
            if candidates != 1 {
                bail!("agrv2k: {hard_type} corridor has {candidates} matching hard BELs");
            }
            if !arch.check_bel_avail(exact_bel) {
                bail!("agrv2k: {hard_type} hard BEL is occupied");
            }
            arch.bind_bel(exact_bel, hard, Strength::Locked);
        }

        let iob_wire = arch
            .ctx
            .bel_pin_wire_checked(arch.ctx.cell(iob).bel, iob_port)?;
        let hard_wire = arch
            .ctx
            .bel_pin_wire_checked(arch.ctx.cell(hard).bel, hard_port)?;
        let (source, target) = if *input {
            (iob_wire, hard_wire)
        } else {
            (hard_wire, iob_wire)
        };
        // `hard` is a typed endpoint of `net`, so the net exists.
        let net = net.expect("typed endpoint implies a net");
        locked += lock_exact_lane_path(arch, signal, net, source, target, path)?;
    }
    arch.ctx.log.info(format!(
        "agrv2k: locked {controller_name} six-lane bidirectional composition over {locked} exact pip(s)"
    ));
    Ok(())
}
