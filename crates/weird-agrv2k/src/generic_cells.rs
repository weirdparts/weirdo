//! The generic architecture's cell helpers (`generic/cells.cc`) and the
//! kernel's `design_utils.h`/`util.h` helpers the AGRV2K packer uses.

use crate::collections::{Dict, Pool};
use crate::ctx::{CellIdx, Ctx, NetIdx};
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};

/// `std::stoi`: leading whitespace, sign and digits; `None` when no digits or
/// out of range (where C++ throws).
pub fn stoi(s: &str) -> Option<i32> {
    let t = s.trim_start();
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let end = rest.bytes().take_while(u8::is_ascii_digit).count();
    if end == 0 {
        return None;
    }
    let v: i64 = rest[..end].parse().ok()?;
    i32::try_from(if neg { -v } else { v }).ok()
}

/// `int_or_default` on a property dict. A non-numeric string is nextpnr's
/// `log_error("Expecting numeric value ...")`, here a panic.
pub fn int_or_default(ct: &Dict<Id, Property>, key: Id, def: i32) -> i32 {
    match ct.get(&key) {
        None => def,
        Some(p) if p.is_string => stoi(p.as_string())
            .unwrap_or_else(|| panic!("Expecting numeric value but got '{}'.", p.as_string())),
        Some(p) => p.as_int64() as i32,
    }
}

/// `bool_or_default` on a property dict.
pub fn bool_or_default(ct: &Dict<Id, Property>, key: Id, def: bool) -> bool {
    int_or_default(ct, key, def as i32) != 0
}

/// `str_or_default` on a property dict; an integer is an error.
pub fn str_or_default(ct: &Dict<Id, Property>, key: Id, def: &str) -> Result<String> {
    match ct.get(&key) {
        None => Ok(def.to_string()),
        Some(p) if !p.is_string => bail!(
            "Expecting string value but got integer {}.",
            p.intval as i32
        ),
        Some(p) => Ok(p.as_string().to_string()),
    }
}

/// `is_lut`.
pub fn is_lut(ctx: &Ctx, c: CellIdx) -> bool {
    ctx.cell(c).ty == ids::LUT
}
/// `is_ff`.
pub fn is_ff(ctx: &Ctx, c: CellIdx) -> bool {
    ctx.cell(c).ty == ids::DFF
}
/// `is_lc`.
pub fn is_lc(ctx: &Ctx, c: CellIdx) -> bool {
    ctx.cell(c).ty == ids::GENERIC_SLICE
}

/// `port_used`.
pub fn port_used(ctx: &Ctx, c: CellIdx, port: Id) -> bool {
    ctx.port_net(c, port).is_some()
}

/// `net_only_drives`: the first user of `net` on `port` that satisfies `pred`
/// (other than `exclude`); with `exclusive`, only if it is the sole user
/// (besides `exclude`).
pub fn net_only_drives(
    ctx: &Ctx,
    net: Option<NetIdx>,
    pred: impl Fn(&Ctx, CellIdx) -> bool,
    port: Id,
    exclusive: bool,
    exclude: Option<CellIdx>,
) -> Option<CellIdx> {
    let n = ctx.net(net?);
    if exclusive {
        match exclude {
            None if n.users.len() != 1 => return None,
            Some(_) if n.users.len() > 2 => return None,
            Some(ex) if n.users.len() == 2 && !n.users.iter().any(|(_, u)| u.cell == ex) => {
                return None;
            }
            _ => {}
        }
    }
    n.users
        .iter()
        .map(|(_, u)| *u)
        .find(|u| Some(u.cell) != exclude && pred(ctx, u.cell) && u.port == port)
        .map(|u| u.cell)
}

/// `net_driven_by`: the driver of `net` if it satisfies `pred` on `port`.
pub fn net_driven_by(
    ctx: &Ctx,
    net: Option<NetIdx>,
    pred: impl Fn(&Ctx, CellIdx) -> bool,
    port: Id,
) -> Option<CellIdx> {
    let d = ctx.net(net?).driver?;
    (pred(ctx, d.cell) && d.port == port).then_some(d.cell)
}

/// `create_generic_cell`: a detached `GENERIC_SLICE` or `GENERIC_IOB`; an
/// empty `name` gets `$nextpnr_<type>_<n>`. Attach it with [`Ctx::attach_cell`].
pub fn create_generic_cell(ctx: &mut Ctx, ty: Id, name: &str) -> Result<CellIdx> {
    let name_id = if name.is_empty() {
        let n = format!("$nextpnr_{}_{}", ctx.s(ty), ctx.generic_cell_auto_idx);
        ctx.generic_cell_auto_idx += 1;
        ctx.id(&n)
    } else {
        ctx.id(name)
    };
    let c = ctx.new_detached_cell(name_id, ty);
    if ty == ids::GENERIC_SLICE {
        let k = ctx.dev.lut_k;
        let cell = ctx.cell_mut(c);
        cell.params.insert(ids::K, Property::from(k as i64));
        cell.params.insert(ids::INIT, Property::from(0));
        cell.params.insert(ids::FF_USED, Property::from(0));
        for i in 0..k {
            let port = ctx.id(&format!("I[{i}]"));
            ctx.add_input(c, port);
        }
        ctx.add_input(c, ids::CLK);
        ctx.add_output(c, ids::F);
        ctx.add_output(c, ids::Q);
    } else if ty == ids::GENERIC_IOB {
        let (input_used, output_used, enable_used) = (
            ctx.id("INPUT_USED"),
            ctx.id("OUTPUT_USED"),
            ctx.id("ENABLE_USED"),
        );
        let cell = ctx.cell_mut(c);
        cell.params.insert(input_used, Property::from(0));
        cell.params.insert(output_used, Property::from(0));
        cell.params.insert(enable_used, Property::from(0));
        ctx.add_inout(c, ids::PAD);
        ctx.add_input(c, ids::I);
        ctx.add_input(c, ids::EN);
        ctx.add_output(c, ids::O);
    } else {
        bail!("unable to create generic cell of type {}", ctx.s(ty));
    }
    Ok(c)
}

/// `lut_to_lc`.
pub fn lut_to_lc(ctx: &mut Ctx, lut: CellIdx, lc: CellIdx, no_dff: bool) {
    // `lut->params[INIT]` inserts a default when absent.
    let init = ctx.cell_mut(lut).params.entry_or_default(ids::INIT).clone();
    ctx.cell_mut(lc).params.insert(ids::INIT, init);
    let lut_k = int_or_default(&ctx.cell(lut).params, ids::K, 4);
    assert!(lut_k <= ctx.dev.lut_k);
    for i in 0..lut_k {
        let port = ctx.id(&format!("I[{i}]"));
        ctx.move_port_to(lut, port, lc, port);
    }
    if no_dff {
        ctx.cell_mut(lc)
            .params
            .insert(ids::FF_USED, Property::from(0));
        ctx.move_port_to(lut, ids::Q, lc, ids::F);
    }
}

/// `dff_to_lc`.
pub fn dff_to_lc(ctx: &mut Ctx, dff: CellIdx, lc: CellIdx, pass_thru_lut: bool) {
    ctx.cell_mut(lc)
        .params
        .insert(ids::FF_USED, Property::from(1));
    ctx.move_port_to(dff, ids::CLK, lc, ids::CLK);
    if pass_thru_lut {
        let k = ctx.cell_mut(lc).params.entry_or_default(ids::K).as_int64();
        let init = "10".repeat((1usize << k) / 2);
        ctx.cell_mut(lc)
            .params
            .insert(ids::INIT, Property::from_string(&init));
        ctx.move_port_to(dff, ids::D, lc, ids::I0);
    }
    ctx.move_port_to(dff, ids::Q, lc, ids::Q);
}

/// `nxio_to_iob`.
pub fn nxio_to_iob(
    ctx: &mut Ctx,
    nxio: CellIdx,
    iob: CellIdx,
    todelete_cells: &mut Pool<Id>,
) -> Result<()> {
    let ty = ctx.cell(nxio).ty;
    let (input_used, output_used, enable_used) = (
        ctx.id("INPUT_USED"),
        ctx.id("OUTPUT_USED"),
        ctx.id("ENABLE_USED"),
    );
    if ty == ids::NEXTPNR_IBUF {
        ctx.cell_mut(iob)
            .params
            .insert(input_used, Property::from(1));
        ctx.move_port_to(nxio, ids::O, iob, ids::O);
    } else if ty == ids::NEXTPNR_OBUF {
        ctx.cell_mut(iob)
            .params
            .insert(output_used, Property::from(1));
        ctx.move_port_to(nxio, ids::I, iob, ids::I);
    } else if ty == ids::NEXTPNR_IOBUF {
        ctx.cell_mut(iob)
            .params
            .insert(input_used, Property::from(1));
        ctx.cell_mut(iob)
            .params
            .insert(output_used, Property::from(1));
        ctx.move_port_to(nxio, ids::I, iob, ids::I);
        ctx.move_port_to(nxio, ids::O, iob, ids::O);
    } else {
        panic!("nxio_to_iob on a non-IO cell");
    }
    let donet = ctx
        .cell(iob)
        .ports
        .get(&ids::I)
        .expect("IOB has no I port")
        .net;
    let tbuf_ty = ctx.id("$_TBUF_");
    let y = ctx.id("Y");
    let tbuf = net_driven_by(ctx, donet, |ctx, c| ctx.cell(c).ty == tbuf_ty, y);
    if let (Some(tbuf), Some(donet)) = (tbuf, donet) {
        ctx.cell_mut(iob)
            .params
            .insert(enable_used, Property::from(1));
        let (a, e) = (ctx.id("A"), ctx.id("E"));
        ctx.move_port_to(tbuf, a, iob, ids::I);
        ctx.move_port_to(tbuf, e, iob, ids::EN);
        if ctx.net(donet).users.len() > 1 {
            for (_, u) in ctx.net(donet).users.iter() {
                ctx.log.info(format!(
                    "     remaining tristate user: {}.{}",
                    ctx.cell_name(u.cell),
                    ctx.s(u.port)
                ));
            }
            bail!(
                "unsupported tristate IO pattern for IO buffer '{}', instantiate GENERIC_IOB manually to ensure correct behaviour",
                ctx.cell_name(nxio)
            );
        }
        let name = ctx.net(donet).name;
        ctx.erase_net(name);
        todelete_cells.insert(ctx.cell(tbuf).name);
    }
    Ok(())
}
