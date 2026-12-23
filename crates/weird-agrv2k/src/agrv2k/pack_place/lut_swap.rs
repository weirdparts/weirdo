use super::*;

// ---- Router-chosen LUT input pins (af.exe rt_swap_lut_input_pin) ----

/// `lut_pin_swap_enabled`: `AGRV2K_LUT_PIN_SWAP`, on unless `0`.
pub fn lut_pin_swap_enabled(ctx: &Ctx) -> Result<bool> {
    match ctx.env.get("AGRV2K_LUT_PIN_SWAP") {
        None | Some("1") => Ok(true),
        Some("0") => Ok(false),
        Some(_) => bail!(
            "agrv2k: AGRV2K_LUT_PIN_SWAP must be exactly 0 (off) or 1 (on, the default) when set"
        ),
    }
}

/// `lut_pin_swap_bias_ns`: `AGRV2K_LUT_PIN_SWAP_BIAS_NS`, default 0.05,
/// a number in [0, 10].
pub fn lut_pin_swap_bias_ns(ctx: &Ctx) -> Result<f64> {
    let Some(value) = ctx.env.get("AGRV2K_LUT_PIN_SWAP_BIAS_NS") else {
        return Ok(0.05);
    };
    let (bias, end) = strtod(value);
    if end == 0 || end != value.len() || !(bias >= 0.0) || bias > 10.0 {
        bail!("agrv2k: AGRV2K_LUT_PIN_SWAP_BIAS_NS must be a number in [0, 10]");
    }
    Ok(bias)
}

/// `lut_pin_swap_move_ns`: the cost of carrying logical input `logical` on
/// physical input `physical`.
pub fn lut_pin_swap_move_ns(physical: usize, logical: usize, bias_ns: f64) -> f64 {
    if physical == logical {
        return 0.0;
    }
    let comb = SLICE_LUT_TO_F_NS[physical] - SLICE_LUT_TO_F_NS[logical];
    let setup = SLICE_SETUP_NS[physical] - SLICE_SETUP_NS[logical];
    bias_ns + 0.0f64.max(comb.max(setup))
}

/// `permute_lut_init`: `perm[l]` is the physical input carrying logical input
/// `l`; the result is indexed by the physical inputs.
pub fn permute_lut_init(init: u64, perm: &[i32; 4]) -> u64 {
    let mut result = 0u64;
    for physical_row in 0..16 {
        let mut logical_row = 0;
        for (logical, &p) in perm.iter().enumerate() {
            if physical_row & (1 << p) != 0 {
                logical_row |= 1 << logical;
            }
        }
        if (init >> logical_row) & 1 != 0 {
            result |= 1u64 << physical_row;
        }
    }
    result
}

/// `lut_swap_cell_freeze_reason`: why `cell` may not swap any input; empty
/// when it may.
pub fn lut_swap_cell_freeze_reason(ctx: &Ctx, cell: CellIdx) -> String {
    let ci = ctx.cell(cell);
    if ci.ty != ids::GENERIC_SLICE {
        return "not a GENERIC_SLICE".into();
    }
    if ci.bel.is_none() {
        return "unplaced".into();
    }
    // af.exe: a hard-fixed (user-assigned) location never swaps.
    if ci.bel_strength >= Strength::User {
        return "user-fixed location".into();
    }
    const FIXED_ATTRS: [&str; 15] = [
        "BEL",
        "AGRV2K_IO_PINPACKED",
        "AGRV2K_PAD_INPUT_IDENTITY",
        "AGRV2K_ROUTE_THROUGH",
        "AGRV2K_MCU_PINPACKED",
        "AGRV2K_BRAM_PINPACKED",
        "AGRV2K_BRAM_OUTPUT_BRIDGE",
        "AGRV2K_MCU_ENTRY_ROW",
        "AGRV2K_DENSE_MCU_ODD_OK",
        "AGRV2K_PIN25_VENDOR_STAGE",
        "AGRV2K_PIN10_ENTRY_PROBE",
        "AGRV2K_IO_DATA_GND",
        "AGRV2K_OMUX_SEL",
        "agrv2k_registered_pad_input",
        "agrv2k_local_qin_feedback",
    ];
    for attr in FIXED_ATTRS {
        if ctx
            .find_id(attr)
            .is_some_and(|id| ci.attrs.contains_key(&id))
        {
            return format!("fixed/typed attribute {attr}");
        }
    }
    const FIXED_PREFIXES: [&str; 6] = [
        "AGRV2K_CARRY_",
        "AGRV2K_NATIVE_DIRECT_D_",
        "AGRV2K_SPECIAL_ROUTE_",
        "agrv2k_direct_d_",
        "agrv2k_pad_sync_",
        "AGRV2K_MCU_ENDPOINT_",
    ];
    for (&attr, _) in ci.attrs.iter() {
        let name = ctx.s(attr);
        for prefix in FIXED_PREFIXES {
            if string_starts_with(name, prefix) {
                return format!("fixed/typed attribute {name}");
            }
        }
    }
    if port_has_net(ctx, cell, "CIN") || port_has_net(ctx, cell, "COUT") {
        return "carry mode".into();
    }
    let input = register_input_requirement(ctx, Some(cell));
    if input.malformed() {
        return "malformed register input".into();
    }
    if input.mode != RegisterInputMode::None && input.mode != RegisterInputMode::LutComputeToFf {
        return format!(
            "register input mode {}",
            register_input_mode_name(input.mode)
        );
    }
    let endpoint = native_endpoint_requirement(ctx, Some(cell));
    if endpoint.malformed() || endpoint.active() {
        return "typed native endpoint".into();
    }
    let mcu = mcu_endpoint_requirement(ctx, Some(cell));
    if mcu.malformed() || mcu.active {
        return "typed MCU endpoint consumer".into();
    }
    let f = ctx.get_port(cell, ids::F);
    let q = ctx.get_port(cell, ids::Q);
    for port in LUT_INPUTS {
        let net = ctx.get_port(cell, port);
        if net.is_some() && (net == f || net == q) {
            return "LUT self-loop".into();
        }
    }
    let Some(init) = ci.params.get(&ids::INIT) else {
        return "no INIT".into();
    };
    let init_value = (init.as_int64() as u64) & 0xffff;
    for (input_index, port) in LUT_INPUTS.into_iter().enumerate() {
        if ctx.get_port(cell, port).is_none() && init_depends_on(init_value, input_index as i32) {
            return "INIT depends on an unconnected input".into();
        }
    }
    String::new()
}

/// `lut_swap_pin_freeze_reason`: why connected input `input_index` of an
/// otherwise swappable cell must keep its pin; empty when it may move.
pub fn lut_swap_pin_freeze_reason(ctx: &Ctx, cell: CellIdx, input_index: usize) -> String {
    let Some(net) = ctx.get_port(cell, LUT_INPUTS[input_index]) else {
        return "unconnected".into();
    };
    for (other, &port) in LUT_INPUTS.iter().enumerate() {
        if other != input_index && ctx.get_port(cell, port) == Some(net) {
            return "net repeats on another input of the same LUT".into();
        }
    }
    let n = ctx.net(net);
    let Some(driver) = n.driver else {
        return "undriven net".into();
    };
    let driver = driver.cell;
    let dc = ctx.cell(driver);
    if dc.ty != ids::GENERIC_SLICE {
        return format!("hard-block driver {}", ctx.s(dc.ty));
    }
    let driver_has_input = LUT_INPUTS
        .iter()
        .any(|&p| ctx.get_port(driver, p).is_some());
    if !driver_has_input && !port_has_net(ctx, driver, "CIN") && ff_used(ctx, driver) == 0 {
        return "constant net".into();
    }
    if !n.wires.is_empty() {
        return "pre-routed net".into();
    }
    String::new()
}
