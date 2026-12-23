//! Slice B: `agrv2k.cc` lines 2146-3941. LUT/FF fusing and broadcast, constants
//! and local constants, shared clock-enable and async-clear control cells, IO
//! packing, generated-constant pruning, carry packing.

use super::Arch;
use super::cell_timing::LUT_INPUTS;
use super::csv::{Scan, to_int};
use super::requirements::{
    RegisterInputMode, async_clear_net_attr, clock_enable_net_attr, copy_clock_domain,
    init_depends_on, is_packable_ff, lift_async_clear, lift_clock_enable, make_relative_cluster,
    port_has_net, set_register_input_mode, shared_control_mode_attr,
};
use crate::collections::Pool;
use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef, Strength};
use crate::device::{BelId, Loc, PortType, WireId};
use crate::generic_cells::{
    bool_or_default, create_generic_cell, dff_to_lc, int_or_default, is_ff, is_lc, is_lut,
    lut_to_lc, net_only_drives, nxio_to_iob,
};
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// `Property(Property::S1).extract(0, width, Property::S1)`: `width` ones.
fn all_ones(width: usize) -> Property {
    Property::from_string(&"1".repeat(width))
}

/// nextpnr's `Property::operator==` (type and bits, not `intval`).
fn property_eq(a: &Property, b: &Property) -> bool {
    a.is_string == b.is_string && a.str == b.str
}

fn lut_width(ctx: &Ctx) -> usize {
    1usize << ctx.dev.lut_k
}

fn copy_attrs(ctx: &mut Ctx, from: CellIdx, to: CellIdx) {
    let attrs: Vec<(Id, Property)> = ctx
        .cell(from)
        .attrs
        .iter()
        .map(|(k, v)| (*k, v.clone()))
        .collect();
    for (k, v) in attrs {
        ctx.cell_mut(to).attrs.insert(k, v);
    }
}

fn users_of(ctx: &Ctx, net: NetIdx) -> Vec<PortRef> {
    ctx.net(net).users.iter().map(|(_, u)| *u).collect()
}

fn erase_cells(ctx: &mut Ctx, names: &Pool<Id>) {
    for name in names.iter().copied().collect::<Vec<_>>() {
        ctx.erase_cell(name);
    }
}

/// `pack_lut_ff_broadcast`: replicate a combinational LUT that feeds only
/// register D pins, one copy per register, so each fuses into its own slice.
pub fn pack_lut_ff_broadcast(ctx: &mut Ctx) -> Result<()> {
    let enabled = match ctx.env.get("AGRV2K_LUT_FF_BROADCAST") {
        None => return Ok(()),
        Some(v) => v.to_string(),
    };
    if enabled == "0" {
        return Ok(());
    }
    if enabled != "1" {
        bail!("agrv2k: AGRV2K_LUT_FF_BROADCAST must be 0 or 1");
    }
    let mut luts: Vec<CellIdx> = ctx
        .cell_list()
        .into_iter()
        .filter(|&c| is_lut(ctx, c))
        .collect();
    luts.sort_by(|&a, &b| ctx.cell_name(a).cmp(ctx.cell_name(b)));
    let (mut groups, mut copies) = (0, 0);
    for lut in luts {
        let cell = ctx.cell(lut);
        let mut plain = cell.bel.is_none() && cell.cluster.is_none() && cell.region.is_none();
        for (k, _) in cell.attrs.iter() {
            if *k != ids::SRC && *k != ids::MODULE_NOT_DERIVED {
                plain = false;
            }
        }
        let data = ctx.get_port(lut, ids::Q);
        let (true, Some(data)) = (plain, data) else {
            continue;
        };
        // Replication must not silently discard user net constraints, routes,
        // or observation requirements attached to the shared function.
        let n = ctx.net(data);
        if n.region.is_some() || n.clock_period.is_some() || !n.wires.is_empty() {
            continue;
        }
        for (k, _) in n.attrs.iter() {
            if *k != ids::SRC {
                plain = false;
            }
        }
        for (_, port) in ctx.ports.iter() {
            if port.net == Some(data) {
                plain = false;
            }
        }
        let mut registers = Vec::new();
        for user in users_of(ctx, data) {
            if user.port != ids::D || !is_packable_ff(ctx, user.cell) {
                plain = false;
                break;
            }
            let ff = user.cell;
            let f = ctx.cell(ff);
            if f.bel.is_some()
                || f.cluster.is_some()
                || f.region.is_some()
                || f.attrs.contains_key(&ids::BEL)
                || f.attrs.contains_key(&ids::NEXTPNR_BEL)
            {
                plain = false;
            }
            if f.attrs.contains_key(&ids::KEEP) || f.attrs.contains_key(&ids::DONT_TOUCH) {
                plain = false;
            }
            let ff_q = ctx.get_port(ff, ids::Q);
            for (_, port) in ctx.cell(lut).ports.iter() {
                if port.dir == PortType::In && port.net.is_some() && port.net == ff_q {
                    plain = false;
                }
            }
            registers.push(ff);
        }
        if !plain || registers.len() < 2 {
            continue;
        }
        registers.sort_by(|&a, &b| ctx.cell_name(a).cmp(ctx.cell_name(b)));
        if registers.windows(2).any(|w| w[0] == w[1]) {
            continue;
        }
        // Keep the original LUT and net for the first register. Only clones
        // are added; the existing fusion pass owns all net/cell deletion.
        for (i, &register) in registers.iter().enumerate().skip(1) {
            let prefix = format!("{}$ffcopy${}", ctx.cell_name(lut), i);
            let mut name = prefix.clone();
            let mut suffix = 0;
            loop {
                let id = ctx.id(&name);
                if !(ctx.cells.contains_key(&id) || ctx.nets.contains_key(&id)) {
                    break;
                }
                name = format!("{prefix}${suffix}");
                suffix += 1;
            }
            let name_id = ctx.id(&name);
            let lut_ty = ctx.cell(lut).ty;
            let clone = ctx.create_cell(name_id, lut_ty);
            let (params, attrs) = (ctx.cell(lut).params.clone(), ctx.cell(lut).attrs.clone());
            ctx.cell_mut(clone).params = params;
            ctx.cell_mut(clone).attrs = attrs;
            let inputs: Vec<(Id, Option<NetIdx>)> = ctx
                .cell(lut)
                .ports
                .iter()
                .filter(|(_, p)| p.dir == PortType::In)
                .map(|(k, p)| (*k, p.net))
                .collect();
            for (port, net) in inputs {
                ctx.add_input(clone, port);
                if let Some(net) = net {
                    ctx.connect_port(clone, port, net);
                }
            }
            let local = ctx.create_net(name_id);
            ctx.add_output(clone, ids::Q);
            ctx.connect_port(clone, ids::Q, local);
            ctx.disconnect_port(register, ids::D);
            ctx.connect_port(register, ids::D, local);
            copies += 1;
        }
        groups += 1;
    }
    ctx.log.info(format!(
        "agrv2k: duplicated {groups} shared data LUT(s), {copies} additional copy/copies for register fusion"
    ));
    Ok(())
}

/// `packing_bel_constraint`: the bound bel's name, else the `BEL` attribute, else "".
pub fn packing_bel_constraint(ctx: &Ctx, cell: CellIdx) -> String {
    let c = ctx.cell(cell);
    if c.bel.is_some() {
        return ctx.bel_name(c.bel).to_string();
    }
    c.attrs
        .get(&ids::BEL)
        .map_or_else(String::new, |p| p.as_string().to_string())
}

/// `transfer_packed_bel`: move an imported binding onto the packed cell,
/// keeping its strength.
pub fn transfer_packed_bel(arch: &mut Arch, original: CellIdx, replacement: CellIdx) {
    let bel = arch.ctx.cell(original).bel;
    if bel.is_none() {
        return;
    }
    let strength = arch.ctx.cell(original).bel_strength;
    assert!(arch.ctx.bound_bel_cell(bel) == Some(original));
    assert!(arch.ctx.cell(replacement).bel.is_none());
    // Imported NEXTPNR_BEL attributes bind the primitive before packing.
    // Copying attributes alone leaves the BEL pointing to a deleted cell.
    // Move the binding while both objects are alive, retaining its strength.
    arch.unbind_bel(bel);
    arch.bind_bel(bel, replacement, strength);
}

/// `pack_lut_lutffs`.
pub fn pack_lut_lutffs(arch: &mut Arch) -> Result<()> {
    arch.ctx.log.info("Packing LUT-FFs..");

    let mut packed_cells: Pool<Id> = Pool::new();
    let mut new_cells: Vec<CellIdx> = Vec::new();
    for ci in arch.ctx.cell_list() {
        let ctx = &mut arch.ctx;
        if ctx.verbose {
            ctx.log.info(format!(
                "cell '{}' is of type '{}'",
                ctx.cell_name(ci),
                ctx.s(ctx.cell(ci).ty)
            ));
        }
        if !is_lut(ctx, ci) {
            continue;
        }
        let ci_name = ctx.cell(ci).name;
        let packed =
            create_generic_cell(ctx, ids::GENERIC_SLICE, &format!("{}_LC", ctx.s(ci_name)))?;
        copy_attrs(ctx, ci, packed);
        packed_cells.insert(ci_name);
        if ctx.verbose {
            ctx.log.info(format!(
                "packed cell {} into {}",
                ctx.s(ci_name),
                ctx.cell_name(packed)
            ));
        }
        // See if we can pack into a DFF
        // TODO: LUT cascade
        let o = ctx
            .cell(ci)
            .ports
            .get(&ids::Q)
            .expect("LUT has no Q port")
            .net;
        let mut dff = net_only_drives(ctx, o, is_packable_ff, ids::D, true, None);
        let mut preserve_f = false;
        // Qin's direct-D composition exposes the LUT result as F while
        // keeping registered Q local to I[3]. Ordinary fanout on F must
        // not prevent fusion with the unique state register.
        if let (None, Some(o_net)) = (dff, o)
            && ctx
                .cell(ci)
                .attrs
                .contains_key(&ids::AGRV2K_DIRECT_D_FEEDBACK)
            && ctx
                .cell(ci)
                .attrs
                .contains_key(&ids::AGRV2K_DIRECT_D_OBSERVE_F)
        {
            let mut candidate = None;
            let mut dff_users = 0;
            for user in users_of(ctx, o_net) {
                if is_packable_ff(ctx, user.cell) && user.port == ids::D {
                    candidate = Some(user.cell);
                    dff_users += 1;
                }
            }
            if dff_users != 1 {
                bail!(
                    "agrv2k: observed direct-D LUT '{}' requires exactly one DFF D consumer",
                    ctx.cell_name(ci)
                );
            }
            let candidate = candidate.unwrap();
            if !port_has_net(ctx, ci, "I[3]")
                || !port_has_net(ctx, candidate, "Q")
                || ctx.get_port(ci, ids::I3) != ctx.get_port(candidate, ids::Q)
            {
                bail!(
                    "agrv2k: observed direct-D LUT '{}' requires own-Q feedback on I[3]",
                    ctx.cell_name(ci)
                );
            }
            dff = Some(candidate);
            preserve_f = true;
        }
        let mut packed_dff = false;
        if let Some(dff) = dff {
            if ctx.verbose {
                ctx.log
                    .info(format!("found attached dff {}", ctx.cell_name(dff)));
            }
            let dff_bel = ctx.cell(dff).attrs.get(&ids::BEL).cloned();
            let lut_location = packing_bel_constraint(ctx, ci);
            let dff_location = packing_bel_constraint(ctx, dff);
            if !lut_location.is_empty() && !dff_location.is_empty() && lut_location != dff_location
            {
                // Locations don't match, can't pack
            } else {
                lut_to_lc(ctx, ci, packed, false);
                dff_to_lc(ctx, dff, packed, false);
                copy_clock_domain(ctx, dff, packed);
                lift_clock_enable(ctx, dff, packed)?;
                lift_async_clear(ctx, dff, packed)?;
                let attrs = &ctx.cell(packed).attrs;
                let registered_pad = attrs.contains_key(&ids::AGRV2K_REGISTERED_PAD_INPUT);
                let direct_d = attrs.contains_key(&ids::AGRV2K_DIRECT_D_FEEDBACK);
                let local_qin = attrs.contains_key(&ids::AGRV2K_LOCAL_QIN_FEEDBACK);
                if i32::from(registered_pad) + i32::from(direct_d) + i32::from(local_qin) > 1 {
                    bail!(
                        "agrv2k: LUT '{}' has conflicting registered-pad and direct-D tags",
                        ctx.cell_name(ci)
                    );
                }
                set_register_input_mode(
                    ctx,
                    packed,
                    if registered_pad {
                        RegisterInputMode::RegisteredPadI3
                    } else if local_qin {
                        RegisterInputMode::LocalQinI2
                    } else if direct_d {
                        RegisterInputMode::DirectDI3
                    } else {
                        RegisterInputMode::LutComputeToFf
                    },
                );
                if preserve_f {
                    // The D input becomes internal to the fused slice;
                    // other consumers keep the same net, now driven by F.
                    ctx.disconnect_port(dff, ids::D);
                    ctx.move_port_to(ci, ids::Q, packed, ids::F);
                } else {
                    let name = ctx.net(o.expect("fused LUT output")).name;
                    ctx.erase_net(name);
                }
                if let Some(b) = dff_bel {
                    ctx.cell_mut(packed).attrs.insert(ids::BEL, b);
                }
                transfer_packed_bel(arch, dff, packed);
                let ctx = &mut arch.ctx;
                packed_cells.insert(ctx.cell(dff).name);
                if ctx.verbose {
                    ctx.log.info(format!(
                        "packed cell {} into {}",
                        ctx.cell_name(dff),
                        ctx.cell_name(packed)
                    ));
                }
                packed_dff = true;
            }
        }
        let ctx = &mut arch.ctx;
        if !packed_dff {
            lut_to_lc(ctx, ci, packed, true);
            set_register_input_mode(ctx, packed, RegisterInputMode::None);
        }
        transfer_packed_bel(arch, ci, packed);
        new_cells.push(packed);
    }
    let ctx = &mut arch.ctx;
    erase_cells(ctx, &packed_cells);
    for ncell in new_cells {
        ctx.attach_cell(ncell);
    }
    Ok(())
}

/// `pack_nonlut_ffs`.
pub fn pack_nonlut_ffs(arch: &mut Arch) -> Result<()> {
    arch.ctx.log.info("Packing non-LUT FFs..");

    let mut packed_cells: Pool<Id> = Pool::new();
    let mut new_cells: Vec<CellIdx> = Vec::new();

    for ci in arch.ctx.cell_list() {
        let ctx = &mut arch.ctx;
        if !is_packable_ff(ctx, ci) {
            continue;
        }
        let ci_name = ctx.cell(ci).name;
        let packed = create_generic_cell(
            ctx,
            ids::GENERIC_SLICE,
            &format!("{}_DFFLC", ctx.s(ci_name)),
        )?;
        copy_attrs(ctx, ci, packed);
        if ctx.verbose {
            ctx.log.info(format!(
                "packed cell {} into {}",
                ctx.s(ci_name),
                ctx.cell_name(packed)
            ));
        }
        packed_cells.insert(ci_name);
        dff_to_lc(ctx, ci, packed, true);
        lift_clock_enable(ctx, ci, packed)?;
        lift_async_clear(ctx, ci, packed)?;
        // The generic helper implements a physical LUT identity path:
        // INIT=0xAAAA, D on I[0], CLK/Q connected, and F unused.
        set_register_input_mode(ctx, packed, RegisterInputMode::LutFeedthroughI0);
        transfer_packed_bel(arch, ci, packed);
        new_cells.push(packed);
    }
    let ctx = &mut arch.ctx;
    erase_cells(ctx, &packed_cells);
    for ncell in new_cells {
        ctx.attach_cell(ncell);
    }
    Ok(())
}

/// `cofactor_disconnected_zero_lut_input`: rewrite INIT to the zero cofactor
/// of `port` (`I[n]`), so disconnecting a GND-tied input keeps the function.
pub fn cofactor_disconnected_zero_lut_input(ctx: &mut Ctx, cell: CellIdx, port: Id) {
    let port_name = ctx.s(port).as_bytes();
    if port_name.len() != 4
        || port_name[0] != b'I'
        || port_name[1] != b'['
        || port_name[3] != b']'
        || port_name[2] < b'0'
        || port_name[2] > b'9'
    {
        return;
    }
    let input = i32::from(port_name[2] - b'0');
    if input < 0 || input >= ctx.dev.lut_k {
        return;
    }

    let Some(init_prop) = ctx.cell(cell).params.get(&ids::INIT) else {
        return; // Preserve malformed imported cells for the existing fail-closed validator.
    };

    let width = 1i32 << ctx.dev.lut_k;
    let mut init = init_prop.as_int64() as u64;
    for row in 0..width {
        if row & (1 << input) == 0 {
            continue;
        }
        let zero_row = row & !(1 << input);
        let bit = (init >> zero_row) & 1;
        if bit != 0 {
            init |= 1u64 << row;
        } else {
            init &= !(1u64 << row);
        }
    }
    ctx.cell_mut(cell)
        .params
        .insert(ids::INIT, Property::int(init as i64, width as usize));
}

/// `set_net_constant`: move every user of `orig` onto `constnet`, folding
/// GND-tied LUT inputs (and, under `AGRV2K_LOCAL_CONSTANTS`, the CLK of
/// combinational slices) to disconnected.
pub fn set_net_constant(ctx: &mut Ctx, orig: NetIdx, constnet: NetIdx, constval: bool) {
    // AGRV2K_LOCAL_CONSTANTS (opt-in): also fold the spurious constant tied to the CLK pin of
    // combinational GENERIC_SLICE cells (FF_USED=0). Gated, so the default remains byte-identical.
    let local_constants_enabled = ctx.env.is_set("AGRV2K_LOCAL_CONSTANTS");
    ctx.net_mut(orig).driver = None;
    for user in users_of(ctx, orig) {
        let uc = user.cell;
        if ctx.verbose {
            ctx.log
                .info(format!("{} user {}", ctx.net_name(orig), ctx.cell_name(uc)));
        }
        let mut comb_clk_fold = false;
        if local_constants_enabled && user.port == ids::CLK && ctx.cell(uc).ty == ids::GENERIC_SLICE
        {
            comb_clk_fold = ctx
                .cell(uc)
                .params
                .get(&ids::FF_USED)
                .is_some_and(|ff| ff.is_fully_def() && ff.as_int64() == 0);
        }
        if ((is_lut(ctx, uc) || is_lc(ctx, uc)) && ctx.s(user.port).starts_with('I') && !constval)
            || comb_clk_fold
        {
            if !comb_clk_fold {
                // Disconnecting a defined-zero LUT input is safe ONLY after
                // INIT is canonicalized to that input's zero cofactor: an
                // undriven fabric input reads 1 (silicon: area_a_shift2_structural).
                // VCC stays connected and needs no equivalent rewrite.
                cofactor_disconnected_zero_lut_input(ctx, uc, user.port);
            }
            let p = ctx
                .cell_mut(uc)
                .ports
                .get_mut(&user.port)
                .expect("user port");
            p.net = None;
            p.user_idx = None;
        } else {
            let idx = ctx.net_mut(constnet).users.add(user);
            let p = ctx
                .cell_mut(uc)
                .ports
                .get_mut(&user.port)
                .expect("user port");
            p.net = Some(constnet);
            p.user_idx = Some(idx);
        }
    }
    ctx.net_mut(orig).users.clear();
}

/// `PackedNameAllocator`: generated objects must not replace an imported
/// cell/net with the same name; pending names are reserved as well as live ones.
#[derive(Debug, Default)]
pub struct PackedNameAllocator {
    #[allow(missing_docs)]
    pub cells: Pool<Id>,
    #[allow(missing_docs)]
    pub nets: Pool<Id>,
}

impl PackedNameAllocator {
    #[allow(missing_docs)]
    pub fn new() -> Self {
        Self::default()
    }

    /// `reserve`: `base`, then `base_1`, `base_2`, ... until free.
    pub fn reserve(&mut self, ctx: &mut Ctx, base: &str, cell: bool) -> Id {
        let mut suffix = 0usize;
        loop {
            let name = if suffix != 0 {
                ctx.id(&format!("{base}_{suffix}"))
            } else {
                ctx.id(base)
            };
            suffix += 1;
            let pending = if cell {
                &mut self.cells
            } else {
                &mut self.nets
            };
            let live = if cell {
                ctx.cells.contains_key(&name)
            } else {
                ctx.nets.contains_key(&name)
            };
            if live || pending.contains(&name) {
                continue;
            }
            pending.insert(name);
            return name;
        }
    }

    #[allow(missing_docs)]
    pub fn cell(&mut self, ctx: &mut Ctx, base: &str) -> Id {
        self.reserve(ctx, base, true)
    }

    #[allow(missing_docs)]
    pub fn net(&mut self, ctx: &mut Ctx, base: &str) -> Id {
        self.reserve(ctx, base, false)
    }
}

/// `replicate_local_constants` (`AGRV2K_LOCAL_CONSTANTS`): every consumer of
/// the shared constant but the first gets its own driver cell and net.
pub fn replicate_local_constants(
    ctx: &mut Ctx,
    net_name: Id,
    cell_name: Id,
    generated: &mut Vec<Id>,
) -> Result<()> {
    let mut names = PackedNameAllocator::new();
    let (Some(shared), Some(proto)) = (ctx.net_by_name(net_name), ctx.cell_by_name(cell_name))
    else {
        return Ok(());
    };
    let users = users_of(ctx, shared);
    if users.len() <= 1 {
        return Ok(());
    }
    ctx.net_mut(shared).users.clear();
    let mut new_cells = Vec::new();
    let mut new_nets = Vec::new();
    let mut idx = 0;
    for u in users {
        let first = idx == 0;
        idx += 1;
        if first {
            // Keep the first consumer on the original shared cell/net.
            let ui = ctx.net_mut(shared).users.add(u);
            let p = ctx
                .cell_mut(u.cell)
                .ports
                .get_mut(&u.port)
                .expect("user port");
            p.net = Some(shared);
            p.user_idx = Some(ui);
            continue;
        }
        let base = format!("{}_LOCAL_{}", ctx.s(cell_name), idx);
        let cname = names.cell(ctx, &base);
        let cname = ctx.s(cname).to_string();
        let cell = create_generic_cell(ctx, ids::GENERIC_SLICE, &cname)?;
        let params: Vec<(Id, Property)> = ctx
            .cell(proto)
            .params
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (k, v) in params {
            ctx.cell_mut(cell).params.insert(k, v);
        }
        let nname = names.net(ctx, &format!("{base}_NET"));
        let net = ctx.new_detached_net(nname);
        ctx.net_mut(net).driver = Some(PortRef { cell, port: ids::F });
        ctx.cell_mut(cell)
            .ports
            .get_mut(&ids::F)
            .expect("slice F")
            .net = Some(net);
        let ui = ctx.net_mut(net).users.add(u);
        let p = ctx
            .cell_mut(u.cell)
            .ports
            .get_mut(&u.port)
            .expect("user port");
        p.net = Some(net);
        p.user_idx = Some(ui);
        generated.push(ctx.cell(cell).name);
        new_cells.push(cell);
        new_nets.push(net);
    }
    for &c in &new_cells {
        ctx.attach_cell(c);
    }
    for &n in &new_nets {
        ctx.attach_net(n);
    }
    ctx.log.info(format!(
        "agrv2k: AGRV2K_LOCAL_CONSTANTS replicated {} local drivers off {}",
        new_cells.len(),
        ctx.s(cell_name)
    ));
    Ok(())
}

/// A tile control cell (`AGRV2K_TILE_CONTROL`) on `net`, detached.
fn new_tile_control(
    ctx: &mut Ctx,
    name: &str,
    net: NetIdx,
    mode: &str,
    net_attr: Id,
    net_name: &str,
) -> CellIdx {
    let id = ctx.id(name);
    let control = ctx.new_detached_cell(id, ids::AGRV2K_TILE_CONTROL);
    ctx.add_input(control, ids::I);
    ctx.connect_port(control, ids::I, net);
    let attrs = &mut ctx.cell_mut(control).attrs;
    attrs.insert(shared_control_mode_attr(), Property::string(mode));
    attrs.insert(net_attr, Property::string(net_name));
    control
}

/// The pinned tile of a chunk of members, as `pack_shared_control`'s and
/// `pack_shared_async_clear`'s identical loops: `(pinned, tile_x, tile_y)`.
fn pinned_chunk(
    ctx: &Ctx,
    chunk: &[CellIdx],
    key: &str,
    async_clear: bool,
) -> Result<(usize, i32, i32)> {
    let (mut pinned, mut tile_x, mut tile_y) = (0usize, -1, -1);
    for &member in chunk {
        let Some(attr) = ctx.cell(member).attrs.get(&ids::BEL) else {
            continue;
        };
        let bel = ctx.bel_by_name_str(attr.as_string());
        if bel.is_none() {
            if async_clear {
                bail!(
                    "agrv2k: async-cleared slice '{}' names BEL '{}', which this device does not have",
                    ctx.cell_name(member),
                    attr.as_string()
                );
            }
            bail!(
                "agrv2k: clock-enabled slice '{}' names BEL '{}', which this device does not have",
                ctx.cell_name(member),
                attr.as_string()
            );
        }
        let loc = ctx.bel_location(bel);
        if pinned != 0 && (loc.x != tile_x || loc.y != tile_y) {
            bail!(
                "agrv2k: {} set '{}' is pinned across tiles X{}Y{} and X{}Y{}; one control set is one tile",
                if async_clear {
                    "async-clear"
                } else {
                    "clock-enable"
                },
                key,
                tile_x,
                tile_y,
                loc.x,
                loc.y
            );
        }
        tile_x = loc.x;
        tile_y = loc.y;
        pinned += 1;
    }
    if pinned != 0 && pinned != chunk.len() {
        bail!(
            "agrv2k: {} set '{}' has {} of {} slice(s) pinned; pin all of them or none",
            if async_clear {
                "async-clear"
            } else {
                "clock-enable"
            },
            key,
            pinned,
            chunk.len()
        );
    }
    Ok((pinned, tile_x, tile_y))
}

/// `pack_shared_control`: one `AGRV2K_TILE_CONTROL` cell per (enable net,
/// tile) on CLKEN line 0, clustered at z=16 with up to sixteen registers.
pub fn pack_shared_control(ctx: &mut Ctx) -> Result<()> {
    if !ctx.shared_control_enable_admitted() {
        return Ok(());
    }

    // Deterministic order: cluster shapes must not depend on hash iteration.
    let mut by_enable: BTreeMap<String, Vec<CellIdx>> = BTreeMap::new();
    for cell in ctx.cell_list() {
        let c = ctx.cell(cell);
        if c.ty != ids::GENERIC_SLICE {
            continue;
        }
        let Some(it) = c.attrs.get(&clock_enable_net_attr()) else {
            continue;
        };
        by_enable
            .entry(it.as_string().to_string())
            .or_default()
            .push(cell);
    }
    if by_enable.is_empty() {
        return Ok(());
    }

    ctx.log.info("Packing shared controls..");
    let mut new_cells: Vec<CellIdx> = Vec::new();
    let mut controls = 0;
    let mut paired_secondary: BTreeSet<String> = BTreeSet::new();
    let mut paired_with: BTreeMap<String, String> = BTreeMap::new();
    if ctx.dual_native_control_enabled() {
        let mut previous = String::new();
        for (key, members) in &by_enable {
            if !previous.is_empty() && by_enable[&previous].len() + members.len() <= 16 {
                paired_with.insert(previous.clone(), key.clone());
                paired_with.insert(key.clone(), previous.clone());
                paired_secondary.insert(key.clone());
                previous.clear();
            } else {
                previous = key.clone();
            }
        }
    }
    for (key, group) in &by_enable {
        let pair = paired_with.get(key).cloned();
        if pair.is_some() && paired_secondary.contains(key) {
            continue;
        }
        let mut members = group.clone();
        members.sort_by_key(|&c| ctx.cell(c).name);

        // Under the explicit dual-line opt-in, pair two stable enable groups
        // into one heterogeneous cluster: CLKEN0 at z16, CLKEN1 at z17.
        if let Some(partner) = pair {
            let other_members = &by_enable[&partner];
            let mut pinned = false;
            for &member in &members {
                pinned |= ctx.cell(member).attrs.contains_key(&ids::BEL);
            }
            for &member in other_members {
                pinned |= ctx.cell(member).attrs.contains_key(&ids::BEL);
            }
            if !pinned {
                let id0 = ctx.id(key);
                let enable0 = ctx.net_by_name(id0);
                let id1 = ctx.id(&partner);
                let enable1 = ctx.net_by_name(id1);
                let (Some(enable0), Some(enable1)) = (enable0, enable1) else {
                    bail!("agrv2k: paired clock-enable group has missing input net");
                };
                let name0 = format!("$agrv2k_clken${key}$dual");
                let name1 = format!("$agrv2k_clken${partner}$dual");
                let control0 = new_tile_control(
                    ctx,
                    &name0,
                    enable0,
                    "CLOCK_ENABLE_POS",
                    clock_enable_net_attr(),
                    key,
                );
                let control1 = new_tile_control(
                    ctx,
                    &name1,
                    enable1,
                    "CLOCK_ENABLE_POS",
                    clock_enable_net_attr(),
                    &partner,
                );
                let mut shape = vec![
                    (control0, Loc::new(0, 0, 16)),
                    (control1, Loc::new(0, 0, 17)),
                ];
                let mut z = 0;
                for &member in members.iter().chain(other_members) {
                    shape.push((member, Loc::new(0, 0, z)));
                    z += 1;
                }
                make_relative_cluster(ctx, &shape, true)?;
                ctx.log.info(format!(
                    "  paired clock enables '{}' + '{}': {} + {} register(s) on CLKEN0/1",
                    key,
                    partner,
                    members.len(),
                    other_members.len()
                ));
                new_cells.push(control0);
                new_cells.push(control1);
                controls += 2;
                continue;
            }
            // Explicit pins are left to the existing fixed-placement path;
            // pairing pinned groups would silently change their chosen tiles.
            paired_with.remove(key);
            paired_with.remove(&partner);
            paired_secondary.remove(&partner);
        }

        let key_id = ctx.id(key);
        let Some(enable) = ctx.net_by_name(key_id) else {
            bail!(
                "agrv2k: clock-enable net '{}' named by {} slice(s) does not exist",
                key,
                members.len()
            );
        };

        let cluster_size = ctx
            .env
            .get("AGRV2K_SHARED_CONTROL_CHUNK")
            .map(|value| value.parse::<usize>())
            .transpose()?
            .unwrap_or(16);
        if !(1..=16).contains(&cluster_size) {
            bail!("agrv2k: shared-control chunk must be between 1 and 16");
        }
        let mut base = 0;
        while base < members.len() {
            let count = cluster_size.min(members.len() - base);
            let chunk = &members[base..base + count];
            let control_name = format!("$agrv2k_clken${}${}", key, base / cluster_size);
            let control = new_tile_control(
                ctx,
                &control_name,
                enable,
                "CLOCK_ENABLE_POS",
                clock_enable_net_attr(),
                key,
            );

            // A member that already carries an explicit BEL is placement the
            // caller has decided. If every member of the chunk is pinned, pin
            // the control cell to the same tile's line-0 sink and add no cluster.
            let (pinned, tile_x, tile_y) = pinned_chunk(ctx, chunk, key, false)?;

            if pinned != 0 {
                let sink = format!("X{tile_x}Y{tile_y}_CLKEN0");
                if ctx.bel_by_name_str(&sink).is_none() {
                    bail!(
                        "agrv2k: pinned tile X{tile_x}Y{tile_y} has no clock-enable sink bel '{sink}'"
                    );
                }
                ctx.cell_mut(control)
                    .attrs
                    .insert(ids::BEL, Property::string(sink.as_str()));
                ctx.log.info(format!(
                    "  clock enable '{key}': {count} pinned register(s) in X{tile_x}Y{tile_y}, control pinned to {sink}"
                ));
            } else if ctx.env.is_set("AGRV2K_SHARED_CONTROL_NOCLUSTER") {
                // DIAGNOSTIC ONLY. Skips the cluster; the emitted image is WRONG.
                ctx.log.info(format!(
                    "  clock enable '{key}': {count} register(s), CLUSTER SKIPPED (AGRV2K_SHARED_CONTROL_NOCLUSTER; diagnostic, image invalid)"
                ));
            } else {
                let mut shape = vec![(control, Loc::new(0, 0, 16))];
                for (index, &member) in chunk.iter().enumerate() {
                    shape.push((member, Loc::new(0, 0, index as i32)));
                }
                make_relative_cluster(ctx, &shape, true)?;
                ctx.log.info(format!(
                    "  clock enable '{key}': tile cluster of {count} register(s) on line 0"
                ));
            }
            new_cells.push(control);
            controls += 1;
            base += cluster_size;
        }
    }
    for cell in new_cells {
        ctx.attach_cell(cell);
    }
    ctx.log.info(format!(
        "  {} tile control cell(s) for {} enable net(s)",
        controls,
        by_enable.len()
    ));
    Ok(())
}

/// `pack_shared_async_clear`: as [`pack_shared_control`] for async clear,
/// line 1 only, control at z=18.
pub fn pack_shared_async_clear(ctx: &mut Ctx) -> Result<()> {
    if !ctx.async_clear_admitted() {
        return Ok(());
    }

    // Deterministic order: cluster shapes must not depend on hash iteration.
    let mut by_clear: BTreeMap<String, Vec<CellIdx>> = BTreeMap::new();
    for cell in ctx.cell_list() {
        let c = ctx.cell(cell);
        if c.ty != ids::GENERIC_SLICE {
            continue;
        }
        let Some(it) = c.attrs.get(&async_clear_net_attr()) else {
            continue;
        };
        by_clear
            .entry(it.as_string().to_string())
            .or_default()
            .push(cell);
    }
    if by_clear.is_empty() {
        return Ok(());
    }

    ctx.log.info("Packing shared async-clear controls..");
    let mut new_cells: Vec<CellIdx> = Vec::new();
    let mut controls = 0;
    for (key, group) in &by_clear {
        let mut members = group.clone();
        members.sort_by_key(|&c| ctx.cell(c).name);

        let key_id = ctx.id(key);
        let Some(clear) = ctx.net_by_name(key_id) else {
            bail!(
                "agrv2k: async-clear net '{}' named by {} slice(s) does not exist",
                key,
                members.len()
            );
        };

        let mut base = 0;
        while base < members.len() {
            let count = 16.min(members.len() - base);
            let chunk = &members[base..base + count];
            let control_name = format!("$agrv2k_asyncclr${}${}", key, base / 16);
            let control = new_tile_control(
                ctx,
                &control_name,
                clear,
                "ASYNC_CLEAR_POS_ZERO",
                async_clear_net_attr(),
                key,
            );

            let (pinned, tile_x, tile_y) = pinned_chunk(ctx, chunk, key, true)?;

            if pinned != 0 {
                let sink = format!("X{tile_x}Y{tile_y}_ASYNCCLR1");
                if ctx.bel_by_name_str(&sink).is_none() {
                    bail!(
                        "agrv2k: pinned tile X{tile_x}Y{tile_y} has no async-clear sink bel '{sink}'"
                    );
                }
                ctx.cell_mut(control)
                    .attrs
                    .insert(ids::BEL, Property::string(sink.as_str()));
                ctx.log.info(format!(
                    "  async clear '{key}': {count} pinned register(s) in X{tile_x}Y{tile_y}, control pinned to {sink}"
                ));
            } else {
                let mut shape = vec![(control, Loc::new(0, 0, 18))];
                for (index, &member) in chunk.iter().enumerate() {
                    shape.push((member, Loc::new(0, 0, index as i32)));
                }
                make_relative_cluster(ctx, &shape, true)?;
                ctx.log.info(format!(
                    "  async clear '{key}': tile cluster of {count} register(s)"
                ));
            }
            new_cells.push(control);
            controls += 1;
            base += 16;
        }
    }
    for cell in new_cells {
        ctx.attach_cell(cell);
    }
    ctx.log.info(format!(
        "  {} tile control cell(s) for {} async-clear net(s)",
        controls,
        by_clear.len()
    ));
    Ok(())
}

/// A detached constant slice named `cell_name` driving a detached net
/// `net_name` from F, as `pack_constants` builds them.
fn new_constant_driver(
    ctx: &mut Ctx,
    cell_name: Id,
    net_name: Id,
    init: Property,
) -> Result<(CellIdx, NetIdx)> {
    let name = ctx.s(cell_name).to_string();
    let cell = create_generic_cell(ctx, ids::GENERIC_SLICE, &name)?;
    ctx.cell_mut(cell).params.insert(ids::INIT, init);
    let net = ctx.new_detached_net(net_name);
    ctx.net_mut(net).driver = Some(PortRef { cell, port: ids::F });
    ctx.cell_mut(cell)
        .ports
        .get_mut(&ids::F)
        .expect("slice F")
        .net = Some(net);
    Ok((cell, net))
}

/// `pack_constants`: replace GND/VCC cells by `$PACKER_GND`/`$PACKER_VCC`
/// slices; returns the generated cells' names.
pub fn pack_constants(ctx: &mut Ctx) -> Result<Vec<Id>> {
    ctx.log.info("Packing constants..");
    let mut names = PackedNameAllocator::new();
    let mut generated = Vec::new();
    let gnd_cell_name = names.cell(ctx, "$PACKER_GND");
    let gnd_net_name = names.net(ctx, "$PACKER_GND_NET");
    let vcc_cell_name = names.cell(ctx, "$PACKER_VCC");
    let vcc_net_name = names.net(ctx, "$PACKER_VCC_NET");
    let width = lut_width(ctx);
    let (gnd_cell, gnd_net) =
        new_constant_driver(ctx, gnd_cell_name, gnd_net_name, Property::int(0, width))?;
    // Fill with 1s
    let (vcc_cell, vcc_net) =
        new_constant_driver(ctx, vcc_cell_name, vcc_net_name, all_ones(width))?;

    let mut dead_nets = Vec::new();
    let (mut gnd_used, mut vcc_used) = (false, false);

    let nets: Vec<(Id, NetIdx)> = ctx.nets.iter().map(|(k, v)| (*k, *v)).collect();
    for (key, ni) in nets {
        let Some(driver) = ctx.net(ni).driver else {
            continue;
        };
        let dty = ctx.cell(driver.cell).ty;
        if dty == ids::GND {
            let drv_cell = ctx.cell(driver.cell).name;
            set_net_constant(ctx, ni, gnd_net, false);
            gnd_used = true;
            dead_nets.push(key);
            ctx.erase_cell(drv_cell);
        } else if dty == ids::VCC {
            let drv_cell = ctx.cell(driver.cell).name;
            set_net_constant(ctx, ni, vcc_net, true);
            vcc_used = true;
            dead_nets.push(key);
            ctx.erase_cell(drv_cell);
        }
    }

    if gnd_used {
        generated.push(gnd_cell_name);
        ctx.attach_cell(gnd_cell);
        ctx.attach_net(gnd_net);
    }

    if vcc_used {
        generated.push(vcc_cell_name);
        ctx.attach_cell(vcc_cell);
        ctx.attach_net(vcc_net);
    }

    for dn in dead_nets {
        ctx.erase_net(dn);
    }

    if ctx.env.is_set("AGRV2K_LOCAL_CONSTANTS") {
        replicate_local_constants(ctx, gnd_net_name, gnd_cell_name, &mut generated)?;
        replicate_local_constants(ctx, vcc_net_name, vcc_cell_name, &mut generated)?;
    }
    Ok(generated)
}

/// `pack_inactive_constant_slice_clocks`: disconnect CLK of every slice with
/// FF_USED=0 (no GCLK0 leaf for a clock bitgen does not emit).
pub fn pack_inactive_constant_slice_clocks(ctx: &mut Ctx) {
    let mut disconnected = 0;

    for cell in ctx.cell_list() {
        let c = ctx.cell(cell);
        if c.ty != ids::GENERIC_SLICE || int_or_default(&c.params, ids::FF_USED, 0) != 0 {
            continue;
        }
        if ctx.get_port(cell, ids::CLK).is_none() {
            continue;
        }
        ctx.disconnect_port(cell, ids::CLK);
        disconnected += 1;
    }
    if disconnected != 0 {
        ctx.log.info(format!(
            "agrv2k: canonicalized {disconnected} inactive slice clock connection(s)"
        ));
    }
}

/// `is_nextpnr_iob`.
pub fn is_nextpnr_iob(ctx: &Ctx, cell: CellIdx) -> bool {
    let ty = ctx.cell(cell).ty;
    ty == ids::NEXTPNR_IBUF || ty == ids::NEXTPNR_OBUF || ty == ids::NEXTPNR_IOBUF
}

/// `is_generic_iob`.
pub fn is_generic_iob(ctx: &Ctx, cell: CellIdx) -> bool {
    ctx.cell(cell).ty == ids::GENERIC_IOB
}

/// `pack_io`.
pub fn pack_io(ctx: &mut Ctx) -> Result<()> {
    let mut packed_cells: Pool<Id> = Pool::new();
    let mut delete_nets: Pool<Id> = Pool::new();

    let mut new_cells: Vec<CellIdx> = Vec::new();
    ctx.log.info("Packing IOs..");

    for ci in ctx.cell_list() {
        if !is_nextpnr_iob(ctx, ci) {
            continue;
        }
        let ty = ctx.cell(ci).ty;
        let port_at =
            |ctx: &Ctx, c: CellIdx, p: Id| ctx.cell(c).ports.get(&p).expect("missing IO port").net;
        let mut iob = None;
        if ty == ids::NEXTPNR_IBUF || ty == ids::NEXTPNR_IOBUF {
            iob = net_only_drives(
                ctx,
                port_at(ctx, ci, ids::O),
                is_generic_iob,
                ids::PAD,
                true,
                Some(ci),
            );
        } else if ty == ids::NEXTPNR_OBUF {
            let net = port_at(ctx, ci, ids::I);
            iob = net_only_drives(ctx, net, is_generic_iob, ids::PAD, true, Some(ci));
        }
        if let Some(iobc) = iob {
            // Trivial case, GENERIC_IOB used. Just destroy the net and the
            // iobuf
            ctx.log.info(format!(
                "{} feeds GENERIC_IOB {}, removing {} {}.",
                ctx.cell_name(ci),
                ctx.cell_name(iobc),
                ctx.s(ty),
                ctx.cell_name(ci)
            ));
            let net = port_at(ctx, iobc, ids::PAD);
            let n = ctx.net(net.expect("GENERIC_IOB PAD net"));
            if ((ty == ids::NEXTPNR_IBUF || ty == ids::NEXTPNR_IOBUF) && n.users.len() > 1)
                || (ty == ids::NEXTPNR_OBUF && (n.users.len() > 2 || n.driver.is_some()))
            {
                bail!(
                    "PAD of {} '{}' connected to more than a single top level IO.",
                    ctx.s(ctx.cell(iobc).ty),
                    ctx.cell_name(iobc)
                );
            }

            if let Some(net) = net {
                delete_nets.insert(ctx.net(net).name);
                ctx.cell_mut(iobc).ports.get_mut(&ids::PAD).unwrap().net = None;
            }
            if ty == ids::NEXTPNR_IOBUF
                && let Some(net2) = port_at(ctx, ci, ids::I)
            {
                delete_nets.insert(ctx.net(net2).name);
            }
        } else if bool_or_default(&ctx.settings, ids::DISABLE_IOBS, false) {
            // No IO buffer insertion; just remove nextpnr_[io]buf
            let ports: Vec<Id> = ctx.cell(ci).ports.keys().copied().collect();
            for p in ports {
                ctx.disconnect_port(ci, p);
            }
        } else {
            // Create a GENERIC_IOB buffer
            let name = format!("{}$iob", ctx.cell_name(ci));
            let ice_cell = create_generic_cell(ctx, ids::GENERIC_IOB, &name)?;
            nxio_to_iob(ctx, ci, ice_cell, &mut packed_cells)?;
            new_cells.push(ice_cell);
            iob = Some(ice_cell);
        }
        packed_cells.insert(ctx.cell(ci).name);
        if let Some(iob) = iob {
            copy_attrs(ctx, ci, iob);
        }
    }
    erase_cells(ctx, &packed_cells);
    for dnet in delete_nets.iter().copied().collect::<Vec<_>>() {
        ctx.erase_net(dnet);
    }
    for ncell in new_cells {
        ctx.attach_cell(ncell);
    }
    Ok(())
}

/// `constant_slice_value`: 0 or 1 when `net` is driven from F of a
/// combinational slice whose fully defined INIT is all zeros or all ones; -1
/// otherwise. Signal names do not establish constant value.
pub fn constant_slice_value(ctx: &Ctx, net: Option<NetIdx>) -> i32 {
    let Some(net) = net else {
        return -1;
    };
    let Some(d) = ctx.net(net).driver else {
        return -1;
    };
    let driver = ctx.cell(d.cell);
    if driver.ty != ids::GENERIC_SLICE || d.port != ids::F {
        return -1;
    }
    let width = lut_width(ctx);
    let (Some(init), Some(ff), Some(k)) = (
        driver.params.get(&ids::INIT),
        driver.params.get(&ids::FF_USED),
        driver.params.get(&ids::K),
    ) else {
        return -1;
    };
    if init.is_string
        || !init.is_fully_def()
        || init.size() != width
        || ff.is_string
        || !ff.is_fully_def()
        || ff.as_int64() != 0
        || k.is_string
        || !k.is_fully_def()
        || k.as_int64() != i64::from(ctx.dev.lut_k)
    {
        return -1;
    }
    if property_eq(init, &Property::int(0, width)) {
        return 0;
    }
    if property_eq(init, &all_ones(width)) {
        return 1;
    }
    -1
}

/// `prune_unused_generated_constants` (`AGRV2K_PRUNE_UNUSED_CONSTANTS=1`):
/// remove generated constant sources left without users.
pub fn prune_unused_generated_constants(ctx: &mut Ctx, generated: &[Id]) {
    // Removing even an unused cell changes placement. Keep this area recovery
    // opt-in until its changed timing is qualified for the target design.
    if ctx.env.get("AGRV2K_PRUNE_UNUSED_CONSTANTS") != Some("1") {
        return;
    }
    let f = ids::F;
    let mut removed = 0;
    for &name in generated {
        let Some(cell) = ctx.cell_by_name(name) else {
            continue;
        };
        let c = ctx.cell(cell);
        if c.bel.is_some()
            || c.attrs.contains_key(&ids::BEL)
            || c.attrs.contains_key(&ids::NEXTPNR_BEL)
            || c.attrs.contains_key(&ids::KEEP)
            || c.attrs.contains_key(&ids::DONT_TOUCH)
        {
            continue;
        }
        let Some(net) = ctx.get_port(cell, f) else {
            continue;
        };
        let n = ctx.net(net);
        if !n.users.is_empty() || !n.wires.is_empty() || constant_slice_value(ctx, Some(net)) < 0 {
            continue;
        }
        let other_connection = c.ports.iter().any(|(k, p)| *k != f && p.net.is_some());
        if other_connection {
            continue;
        }
        let net_name = n.name;
        ctx.disconnect_port(cell, f);
        ctx.erase_net(net_name);
        ctx.erase_cell(name);
        removed += 1;
    }
    if removed != 0 {
        ctx.log.info(format!(
            "agrv2k: removed {removed} unused generated constant source(s)"
        ));
    }
}

/// `CarryResetCapture`: a synchronous reset gate on an FA's SUM that can
/// ride the input a constant operand frees.
#[derive(Clone, Copy, Debug)]
pub struct CarryResetCapture {
    #[allow(missing_docs)]
    pub lut: CellIdx,
    #[allow(missing_docs)]
    pub dff: CellIdx,
    #[allow(missing_docs)]
    pub reset: NetIdx,
    #[allow(missing_docs)]
    pub operand_axis: i32,
    #[allow(missing_docs)]
    pub active: i32,
    #[allow(missing_docs)]
    pub value: i32,
}

/// `find_carry_reset_capture`: recognise the complete truth table and
/// exclusive consumers before mutation; `None` is C++ `false`.
pub fn find_carry_reset_capture(ctx: &Ctx, fa: CellIdx) -> Option<CarryResetCapture> {
    let ac = constant_slice_value(ctx, ctx.get_port(fa, ids::A));
    let bc = constant_slice_value(ctx, ctx.get_port(fa, ids::B));
    if (ac >= 0) == (bc >= 0) {
        return None;
    }
    ctx.get_port(fa, if ac >= 0 { ids::B } else { ids::A })?;
    let sum = ctx.get_port(fa, ids::SUM)?;
    if ctx.net(sum).users.len() != 1 {
        return None;
    }
    let user = *ctx.net(sum).users.iter().next()?.1;
    let lut = user.cell;
    if !is_lut(ctx, lut) || ctx.dev.lut_k != 4 {
        return None;
    }
    let lc = ctx.cell(lut);
    let (Some(init), Some(k)) = (lc.params.get(&ids::INIT), lc.params.get(&ids::K)) else {
        return None;
    };
    if init.is_string
        || !init.is_fully_def()
        || init.size() != 16
        || k.is_string
        || !k.is_fully_def()
        || k.as_int64() != 4
    {
        return None;
    }
    if lc.params.keys().any(|p| *p != ids::INIT && *p != ids::K) {
        return None;
    }
    let mask = init.as_int64() as i32;
    let (mut sum_axis, mut reset_axis) = (-1i32, -1i32);
    for axis in 0..4 {
        if user.port == LUT_INPUTS[axis as usize] {
            sum_axis = axis;
        } else if init_depends_on(mask as u64, axis) {
            if reset_axis >= 0 {
                return None;
            }
            reset_axis = axis;
        }
    }
    if sum_axis < 0 || reset_axis < 0 || !init_depends_on(mask as u64, sum_axis) {
        return None;
    }
    let reset = ctx.get_port(lut, LUT_INPUTS[reset_axis as usize])?;
    let reset_driver = ctx.net(reset).driver;
    if reset == sum || reset_driver.is_none() || constant_slice_value(ctx, Some(reset)) >= 0 {
        return None;
    }
    // An AND of two FA sums can look like a reset gate from either side.
    // Do not claim that shared LUT/DFF twice or erase another carry's SUM.
    if ctx.cell(reset_driver.unwrap().cell).ty == ids::AG32_FA {
        return None;
    }
    let (mut active, mut value) = (-1, -1);
    for level in 0..2 {
        let lo = (mask >> (level << reset_axis)) & 1;
        let hi = (mask >> ((level << reset_axis) | (1 << sum_axis))) & 1;
        let other_lo = (mask >> ((1 - level) << reset_axis)) & 1;
        let other_hi = (mask >> (((1 - level) << reset_axis) | (1 << sum_axis))) & 1;
        if lo == hi && other_lo == 0 && other_hi == 1 {
            active = level;
            value = lo;
        }
    }
    if active < 0 {
        return None;
    }
    let out = ctx.get_port(lut, ids::Q);
    let dff = if out.is_some() {
        net_only_drives(ctx, out, is_ff, ids::D, true, None)
    } else {
        None
    }?;
    if ctx.get_port(dff, ids::CLK).is_none()
        || ctx.get_port(dff, ids::Q).is_none()
        || !ctx.cell(dff).params.is_empty()
    {
        return None;
    }
    // Unknown user/control metadata and fixed reset LUTs stay on the ordinary
    // path. DFF BEL intent participates in whole-chain preflight below.
    for cell in [lut, dff] {
        let c = ctx.cell(cell);
        if c.bel.is_some() || c.cluster.is_some() {
            return None;
        }
        for (attr, _) in c.attrs.iter() {
            if *attr != ids::SRC
                && *attr != ids::MODULE_NOT_DERIVED
                && *attr != ids::HDLNAME
                && !(cell == dff && *attr == ids::BEL)
            {
                return None;
            }
        }
        for (port, p) in c.ports.iter() {
            if p.net.is_none() {
                continue;
            }
            let mut ordinary = *port == ids::Q;
            if cell == dff {
                ordinary |= *port == ids::D || *port == ids::CLK;
            } else {
                ordinary |= LUT_INPUTS.contains(port);
            }
            if !ordinary {
                return None;
            }
        }
    }
    Some(CarryResetCapture {
        lut,
        dff,
        reset,
        operand_axis: if ac >= 0 { 0 } else { 1 },
        active,
        value,
    })
}

#[derive(Clone, Copy, Debug)]
struct CarrySite {
    x: i32,
    y: i32,
    z: i32,
}

#[derive(Clone, Debug, Default)]
struct CarryChain {
    fa: Vec<CellIdx>,
    /// Seed first, then one site per FA.
    sites: Vec<CarrySite>,
    root_constraint: BelId,
    fixed_bels: Vec<BelId>,
    export_cout: bool,
    packed_export: Option<CellIdx>,
}

struct CarrySeed {
    input_const: i32,
    cell: CellIdx,
    net: NetIdx,
}

/// `sscanf(name, "X%dY%d_SLICE%d%n")` consuming the whole name with
/// non-negative coordinates.
fn parse_exact_slice_name(name: &str) -> Option<Loc> {
    let mut s = Scan::new(name);
    s.lit("X")?;
    let x = s.int()?;
    s.lit("Y")?;
    let y = s.int()?;
    s.lit("_SLICE")?;
    let z = s.int()?;
    (s.rest().is_empty() && x >= 0 && y >= 0 && z >= 0).then_some(Loc::new(x, y, z))
}

fn has_direct_pip(ctx: &Ctx, source: WireId, target: WireId, local_only: bool) -> bool {
    if source.is_none() || target.is_none() {
        return false;
    }
    for &pip in ctx.dev.pips_downhill(source) {
        let p = ctx.dev.pip(pip);
        if p.dst != target {
            continue;
        }
        if p.ty == ids::CARRY || (!local_only && p.ty == ids::CARRY_SEAM) {
            return true;
        }
    }
    false
}

/// `getBelByName(IdStringList(ctx->id(name)))`: a flat lookup that asserts
/// on an absent name.
fn bel_by_flat_name(ctx: &Ctx, name: &str) -> Result<BelId> {
    match ctx
        .find_id(name)
        .and_then(|id| ctx.dev.bel_by_name.get(&id).copied())
    {
        Some(bel) => Ok(bel),
        None => bail!("no bel named {name}"),
    }
}

/// `pack_carries`: fuse each AG32_FA (and the DFF its SUM drives) into one
/// GENERIC_SLICE keeping CIN/COUT, add a seed per chain, and cluster each
/// chain in its qualified relative shape.
pub fn pack_carries(arch: &mut Arch) -> Result<()> {
    let fa_type = ids::AG32_FA;
    let cin_port = ids::CIN;
    let cout_port = ids::COUT;
    let sum_port = ids::SUM;
    let ctx = &mut arch.ctx;
    if !ctx
        .cell_list()
        .into_iter()
        .any(|c| ctx.cell(c).ty == fa_type)
    {
        return Ok(());
    }
    ctx.log.info("Packing carry chains..");
    let mut names = PackedNameAllocator::new();

    // Inventory and validate the complete logical graph before mutating it. A
    // dedicated carry COUT may have one following AG32_FA.CIN, or it may be a
    // terminal value exported through an additional CIN-to-F slice. It may not do both.
    let mut fa_cells: Vec<CellIdx> = ctx
        .cell_list()
        .into_iter()
        .filter(|&c| ctx.cell(c).ty == fa_type)
        .collect();
    fa_cells.sort_by(|&a, &b| ctx.cell_name(a).cmp(ctx.cell_name(b)));

    let mut successor: HashMap<CellIdx, Option<CellIdx>> = HashMap::new();
    let mut predecessor: HashMap<CellIdx, Option<CellIdx>> = HashMap::new();
    for &ci in &fa_cells {
        let require_port = |port: Id, ty: PortType, require_net: bool| -> Result<Option<NetIdx>> {
            let found = ctx.cell(ci).ports.get(&port);
            if found.is_none_or(|p| p.dir != ty || (require_net && p.net.is_none())) {
                bail!(
                    "agrv2k: dedicated carry cell '{}' has malformed or disconnected {} port",
                    ctx.cell_name(ci),
                    ctx.s(port)
                );
            }
            Ok(found.and_then(|p| p.net))
        };
        require_port(ids::A, PortType::In, false)?;
        require_port(ids::B, PortType::In, false)?;
        let cin = require_port(cin_port, PortType::In, false)?;
        require_port(sum_port, PortType::Out, true)?;
        let cout = require_port(cout_port, PortType::Out, true)?.unwrap();
        let driver = ctx.net(cout).driver;
        if driver.is_none_or(|d| d.cell != ci || d.port != cout_port) {
            bail!(
                "agrv2k: dedicated carry cell '{}' does not exclusively drive its COUT net '{}'",
                ctx.cell_name(ci),
                ctx.net_name(cout)
            );
        }

        let mut next: Option<CellIdx> = None;
        let mut has_external_user = false;
        for user in users_of(ctx, cout) {
            if ctx.cell(user.cell).ty == fa_type && user.port == cin_port {
                if next.is_some() && next != Some(user.cell) {
                    bail!(
                        "agrv2k: dedicated carry COUT net '{}' branches to multiple AG32_FA.CIN users",
                        ctx.net_name(cout)
                    );
                }
                next = Some(user.cell);
            } else {
                has_external_user = true;
                if ctx.cell(user.cell).ty == fa_type {
                    bail!(
                        "agrv2k: dedicated carry COUT net '{}' drives AG32_FA '{}' through non-CIN port {}",
                        ctx.net_name(cout),
                        ctx.cell_name(user.cell),
                        ctx.s(user.port)
                    );
                }
            }
        }
        if next.is_some() && has_external_user {
            bail!(
                "agrv2k: dedicated carry COUT net '{}' has unsupported interior non-carry fanout",
                ctx.net_name(cout)
            );
        }
        successor.insert(ci, next);

        match cin.and_then(|n| ctx.net(n).driver) {
            Some(d) if ctx.cell(d.cell).ty == fa_type => {
                if d.port != cout_port {
                    bail!(
                        "agrv2k: dedicated carry cell '{}' CIN is driven by AG32_FA '{}' through non-COUT port {}",
                        ctx.cell_name(ci),
                        ctx.cell_name(d.cell),
                        ctx.s(d.port)
                    );
                }
                predecessor.insert(ci, Some(d.cell));
            }
            _ => {
                predecessor.insert(ci, None);
            }
        }
    }

    let mut chains: Vec<CarryChain> = Vec::new();
    let mut seen: HashSet<CellIdx> = HashSet::new();
    for &head in &fa_cells {
        if predecessor[&head].is_some() {
            continue;
        }
        let mut chain = CarryChain::default();
        let mut cur = Some(head);
        while let Some(c) = cur {
            if !seen.insert(c) {
                bail!(
                    "agrv2k: dedicated carry graph merges or cycles at cell '{}'",
                    ctx.cell_name(c)
                );
            }
            chain.fa.push(c);
            cur = successor[&c];
        }
        let tail_cout = ctx
            .get_port(*chain.fa.last().unwrap(), cout_port)
            .expect("required COUT");
        if !ctx.net(tail_cout).users.is_empty() {
            chain.export_cout = true;
        }
        chains.push(chain);
    }
    if chains.is_empty() {
        return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
            "agrv2k: dedicated carry contains no chain head (cycle or malformed netlist)"
        )));
    }
    if seen.len() != fa_cells.len() {
        bail!(
            "agrv2k: dedicated carry graph contains {} untraced cell(s) (headless cycle or merged interior)",
            fa_cells.len() - seen.len()
        );
    }
    // AGRV2K_CARRY_SEGMENTS=1: any number of chains, each kept inside one
    // tile. A chain too long for one tile is cut into segments of 7 stages
    // (AGRV2K_CARRY_SEGMENT_STAGES, up to 14); each segment but the last
    // exports its carry and the next begins with a dynamic seed that reads it.
    let carry_segments = ctx.carry_segments_enabled();
    let cap = ctx.carry_native_short_cap();
    if carry_segments {
        let mut segment: usize = 7usize.min(cap.wrapping_sub(2));
        if let Some(e) = ctx.env.get("AGRV2K_CARRY_SEGMENT_STAGES") {
            segment = 1.max((cap.wrapping_sub(2) as i32).min(to_int(e, segment as i32))) as usize;
        }
        let mut split = Vec::new();
        let chain_count = chains.len();
        for chain in chains {
            if chain.fa.len() <= segment {
                split.push(chain);
                continue;
            }
            let mut begin = 0;
            while begin < chain.fa.len() {
                let end = chain.fa.len().min(begin + segment);
                split.push(CarryChain {
                    fa: chain.fa[begin..end].to_vec(),
                    export_cout: end < chain.fa.len() || chain.export_cout,
                    ..Default::default()
                });
                begin += segment;
            }
        }
        if split.len() != chain_count {
            ctx.log.info(format!(
                "  carry segments: {} chain(s) cut into {} one-tile segment(s)",
                chain_count,
                split.len()
            ));
        }
        chains = split;
    }
    chains.sort_by(|a, b| {
        b.fa.len()
            .cmp(&a.fa.len())
            .then_with(|| ctx.cell_name(a.fa[0]).cmp(ctx.cell_name(b.fa[0])))
    });

    // A capture DFF is semantically one physical member with its FA; its
    // fixed placement is whole-chain intent too.
    let mut capture_dff: HashMap<CellIdx, CellIdx> = HashMap::new();
    let mut reset_capture: HashMap<CellIdx, CarryResetCapture> = HashMap::new();
    let reset_enabled = ctx.env.get("AGRV2K_CARRY_RESET_FUSION") == Some("1");
    for &fa in &fa_cells {
        let sum = ctx.get_port(fa, sum_port);
        let dff = if sum.is_some() {
            net_only_drives(ctx, sum, is_ff, ids::D, true, None)
        } else {
            None
        };
        if let Some(dff) = dff {
            capture_dff.entry(fa).or_insert(dff);
        } else if reset_enabled && let Some(candidate) = find_carry_reset_capture(ctx, fa) {
            capture_dff.entry(fa).or_insert(candidate.dff);
            reset_capture.entry(fa).or_insert(candidate);
        }
    }

    // Admit only the already-qualified physical templates, before mutation.
    let mut sites: Vec<CarrySite> = Vec::new();
    let append_tile = |sites: &mut Vec<CarrySite>, x: i32, y: i32, limit: i32| {
        for z in 0..limit {
            sites.push(CarrySite { x, y, z });
        }
    };
    let mut total = chains.len(); // one seed per chain
    for chain in &chains {
        total += chain.fa.len() + usize::from(chain.export_cout);
    }
    let mut native_short_profile = total <= cap;
    if carry_segments {
        native_short_profile = true;
        for chain in &chains {
            if chain.fa.len() + 1 + usize::from(chain.export_cout) > cap {
                native_short_profile = false;
            }
        }
    }

    // Fixed-root prefixes reuse the witnessed X20 corridor's sites and local
    // inputs. Mutually exclusive with native_short_profile: the D-default-high /
    // CARRY_QFB_A mechanism is silicon-witnessed only at the fixed X20 corridor.
    let mut d_default_high = !native_short_profile
        && reset_capture.is_empty()
        && chains.len() == 1
        && fa_cells.len() >= 9
        && fa_cells.len() <= 32
        && !chains[0].export_cout
        && capture_dff.len() == fa_cells.len();
    if d_default_high {
        let shared_clock = ctx.get_port(capture_dff[&fa_cells[0]], ids::CLK);
        for &fa in &fa_cells {
            let dff = capture_dff[&fa];
            let q = ctx.get_port(dff, ids::Q);
            let own_a = q.is_some() && ctx.get_port(fa, ids::A) == q;
            let own_b = q.is_some() && ctx.get_port(fa, ids::B) == q;
            if own_a == own_b
                || shared_clock.is_none()
                || ctx.get_port(dff, ids::CLK) != shared_clock
            {
                d_default_high = false;
            }
        }
    }

    if !native_short_profile && chains.len() == 1 && total <= 25 {
        append_tile(&mut sites, 20, 12, 16);
        append_tile(&mut sites, 20, 11, 9);
    } else if !native_short_profile && chains.len() == 1 && total <= 33 {
        append_tile(&mut sites, 20, 12, 16);
        append_tile(&mut sites, 20, 11, 16);
        append_tile(&mut sites, 20, 10, 1);
    } else if !native_short_profile {
        return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
            "agrv2k: dedicated carry requires {} slices across {} chain(s), but the qualified vendor-observed corridor supports one chain through 33 stages or multiple same-tile chains through nine stages (including seeds)",
            total,
            chains.len()
        )));
    }
    let mut next_site = 0;
    for chain in chains.iter_mut() {
        let stages = chain.fa.len() + 1 + usize::from(chain.export_cout);
        if native_short_profile {
            // N5.6A: each bounded chain is an independent same-tile shape.
            for z in 0..stages {
                chain.sites.push(CarrySite {
                    x: 0,
                    y: 0,
                    z: z as i32,
                });
            }
        } else {
            chain.sites = sites[next_site..next_site + stages].to_vec();
            next_site += stages;
        }

        // nextpnr constrains a relative cluster through its root. Convert any
        // explicit member BEL to the equivalent seed/root BEL now, reject
        // conflicting constraints, and prove every translated carry hop is an
        // exact direct pip before any cell or net is rewritten.
        let first = chain.sites[0];
        for index in 0..chain.fa.len() {
            let fa = chain.fa[index];
            let mut requests: Vec<(CellIdx, Property)> = Vec::new();
            if let Some(p) = ctx.cell(fa).attrs.get(&ids::BEL) {
                requests.push((fa, p.clone()));
            }
            if let Some(&dff) = capture_dff.get(&fa)
                && let Some(p) = ctx.cell(dff).attrs.get(&ids::BEL)
            {
                requests.push((dff, p.clone()));
            }
            if requests.is_empty() {
                continue;
            }
            let site = chain.sites[index + 1];
            for (requester, request) in requests {
                let requested_name = request.as_string().to_string();
                // BEL attributes are untrusted imported/user input: parse the
                // exact slice spelling and use the non-asserting location lookup.
                let requested_bel = parse_exact_slice_name(&requested_name)
                    .map_or(BelId::NONE, |loc| ctx.dev.bel_by_location(loc));
                if requested_bel.is_none()
                    || ctx.dev.bel(requested_bel).ty != ids::GENERIC_SLICE
                    || ctx.bel_name(requested_bel) != requested_name
                {
                    bail!(
                        "agrv2k: carry member '{}' requests invalid slice BEL '{}'",
                        ctx.cell_name(requester),
                        requested_name
                    );
                }
                let requested_loc = ctx.bel_location(requested_bel);
                if !native_short_profile && requested_loc.z != site.z {
                    bail!(
                        "agrv2k: carry member '{}' requests BEL '{}' at slice {}, but its qualified chain position requires absolute slice {}",
                        ctx.cell_name(requester),
                        requested_name,
                        requested_loc.z,
                        site.z
                    );
                }
                let implied_root = Loc::new(
                    requested_loc.x - (site.x - first.x),
                    requested_loc.y - (site.y - first.y),
                    if native_short_profile {
                        requested_loc.z - (site.z - first.z)
                    } else {
                        first.z
                    },
                );
                let implied_root_bel = ctx.dev.bel_by_location(implied_root);
                if implied_root_bel.is_none()
                    || ctx.dev.bel(implied_root_bel).ty != ids::GENERIC_SLICE
                {
                    bail!(
                        "agrv2k: carry member '{}' BEL '{}' implies an unavailable cluster root",
                        ctx.cell_name(requester),
                        requested_name
                    );
                }
                if chain.root_constraint.is_some() && chain.root_constraint != implied_root_bel {
                    bail!("agrv2k: carry chain has mutually inconsistent BEL constraints");
                }
                chain.root_constraint = implied_root_bel;
            }
        }
        if chain.root_constraint.is_some() {
            let root_loc = ctx.bel_location(chain.root_constraint);
            for site in &chain.sites {
                let bel = ctx.dev.bel_by_location(Loc::new(
                    root_loc.x + site.x - first.x,
                    root_loc.y + site.y - first.y,
                    if native_short_profile {
                        root_loc.z + site.z - first.z
                    } else {
                        site.z
                    },
                ));
                if bel.is_none() || ctx.dev.bel(bel).ty != ids::GENERIC_SLICE {
                    bail!(
                        "agrv2k: fixed carry footprint rooted at {} contains an unavailable member",
                        ctx.bel_name(chain.root_constraint)
                    );
                }
                chain.fixed_bels.push(bel);
            }
            for index in 1..chain.fixed_bels.len() {
                let before = chain.sites[index - 1];
                let after = chain.sites[index];
                let before_bel = chain.fixed_bels[index - 1];
                let after_bel = chain.fixed_bels[index];
                if !has_direct_pip(
                    ctx,
                    ctx.bel_pin_wire_checked(before_bel, cout_port)?,
                    ctx.bel_pin_wire_checked(after_bel, cin_port)?,
                    native_short_profile,
                ) {
                    bail!(
                        "agrv2k: constrained carry translation from X{}Y{}_SLICE{} to X{}Y{}_SLICE{} has no dedicated COUT->CIN pip",
                        root_loc.x + before.x - first.x,
                        root_loc.y + before.y - first.y,
                        before.z,
                        root_loc.x + after.x - first.x,
                        root_loc.y + after.y - first.y,
                        after.z
                    );
                }
            }

            let mut own_cells: HashSet<CellIdx> = chain.fa.iter().copied().collect();
            for (fa, dff) in &capture_dff {
                if own_cells.contains(fa) {
                    own_cells.insert(*dff);
                }
            }
            let footprint: HashSet<usize> = chain.fixed_bels.iter().map(|b| b.index()).collect();
            for other in ctx.cell_list() {
                if own_cells.contains(&other) {
                    continue;
                }
                let Some(requested) = ctx.cell(other).attrs.get(&ids::BEL) else {
                    continue;
                };
                let reserved = bel_by_flat_name(ctx, requested.as_string())?;
                if reserved.is_some() && footprint.contains(&reserved.index()) {
                    bail!(
                        "agrv2k: fixed carry footprint overlaps foreign fixed cell '{}' at {}",
                        ctx.cell_name(other),
                        ctx.bel_name(reserved)
                    );
                }
            }
        }
    }

    // The physical chain has no defined external Cin at slice 0. The vendor
    // therefore places a combinational seed slice ahead of every arithmetic
    // bit and drives the first real Cin from that slice's Cout.
    let fa_heads: Vec<CellIdx> = chains.iter().map(|c| c.fa[0]).collect();

    // -1 = routed signal; 0/1 = folded constant
    let const_of = |ctx: &Ctx, n: Option<NetIdx>| -> i32 {
        if n.is_none() {
            0
        } else {
            constant_slice_value(ctx, n)
        }
    };
    let width = lut_width(ctx);
    let mut seeds: Vec<CarrySeed> = Vec::new();
    let mut head_seed: HashMap<CellIdx, usize> = HashMap::new();
    for (index, &head) in fa_heads.iter().enumerate() {
        let input_const = const_of(ctx, ctx.get_port(head, ids::CIN));
        // Keep the original names for the single-chain case so its routed
        // evidence remains byte-for-byte reproducible.
        let suffix = if fa_heads.len() == 1 {
            String::new()
        } else {
            format!("_{index}")
        };
        let seed_name = names.cell(ctx, &format!("$CARRY_SEED{suffix}"));
        let seed_name = ctx.s(seed_name).to_string();
        let seed = create_generic_cell(ctx, ids::GENERIC_SLICE, &seed_name)?;
        ctx.add_output(seed, ids::COUT);
        // Cout uses mask[7:0]. A constant seed directly emits 0/1; a dynamic
        // chain input is buffered through physical input A (0xAA => Cout=A).
        let seed_mask = if input_const == 0 {
            0x0000
        } else if input_const == 1 {
            0x00ff
        } else {
            0x00aa
        };
        let params = &mut ctx.cell_mut(seed).params;
        params.insert(ids::INIT, Property::int(seed_mask, width));
        params.insert(ids::FF_USED, Property::from(0));
        set_register_input_mode(ctx, seed, RegisterInputMode::None);
        if input_const < 0 {
            ctx.add_input(seed, ids::I0);
        }
        let seed_net_name = names.net(ctx, &format!("$CARRY_SEED_NET{suffix}"));
        let seed_net = ctx.new_detached_net(seed_net_name);
        ctx.connect_port(seed, ids::COUT, seed_net);
        head_seed.insert(head, seeds.len());
        seeds.push(CarrySeed {
            input_const,
            cell: seed,
            net: seed_net,
        });
    }

    // one shared VCC slice fans out to every carry cell's D input (I[3]=1)
    let vcc_name = names.cell(ctx, "$CARRY_VCC");
    let vcc_name = ctx.s(vcc_name).to_string();
    let vcc_cell = create_generic_cell(ctx, ids::GENERIC_SLICE, &vcc_name)?;
    let params = &mut ctx.cell_mut(vcc_cell).params;
    params.insert(ids::INIT, all_ones(width));
    params.insert(ids::FF_USED, Property::from(0));
    set_register_input_mode(ctx, vcc_cell, RegisterInputMode::None);
    let vcc_net_name = names.net(ctx, "$CARRY_VCC_NET");
    let vcc_net = ctx.new_detached_net(vcc_net_name);
    ctx.connect_port(vcc_cell, ids::F, vcc_net);

    let mut packed_cells: Pool<Id> = Pool::new();
    let mut new_cells: Vec<CellIdx> = Vec::new();
    let mut packed_fa: HashMap<CellIdx, CellIdx> = HashMap::new();
    let (mut n_fa, mut n_ffused) = (0i64, 0i64);
    for ci in ctx.cell_list() {
        if ctx.cell(ci).ty != fa_type {
            continue;
        }
        let lc_name = names.cell(ctx, &format!("{}_CARRY", ctx.cell_name(ci)));
        let lc_name = ctx.s(lc_name).to_string();
        let lc = create_generic_cell(ctx, ids::GENERIC_SLICE, &lc_name)?;
        // Preserve ordinary placement/user metadata across the legalization
        // boundary; an explicit BEL remains a hard constraint on the packed slice.
        ctx.cell_mut(lc).attrs = ctx.cell(ci).attrs.clone();
        ctx.add_input(lc, ids::CIN); // create_generic_cell doesn't add the carry ports
        ctx.add_output(lc, ids::COUT);
        // Some A pins in the fixed local-input corridor admit only their own
        // register's Q. Addition is commutative: keep a live external addend
        // on B and use that local A path for feedback.
        if d_default_high
            && ctx.get_port(ci, ids::B) == ctx.get_port(capture_dff[&ci], ids::Q)
            && const_of(ctx, ctx.get_port(ci, ids::A)) < 0
        {
            let a = ctx.get_port(ci, ids::A);
            let b = ctx.get_port(ci, ids::B);
            ctx.disconnect_port(ci, ids::A);
            ctx.disconnect_port(ci, ids::B);
            if let Some(b) = b {
                ctx.connect_port(ci, ids::A, b);
            }
            if let Some(a) = a {
                ctx.connect_port(ci, ids::B, a);
            }
        }
        // CONSTANT FOLD: a full adder whose A/B input is a constant bakes that
        // value into the LUT mask so GND/VCC is not routed to every dense slice.
        // The unfolded mask is 0x96E8: LutOut(D=1)=A^B^Cin, Cout=maj(A,B,Cin).
        let ac = const_of(ctx, ctx.get_port(ci, ids::A));
        let bc = const_of(ctx, ctx.get_port(ci, ids::B));
        let reset = reset_capture.get(&ci).copied();
        let mut mask = 0i64;
        for i in 0..16 {
            let (p_a, p_b, p_c, d) = (i & 1, (i >> 1) & 1, (i >> 2) & 1, (i >> 3) & 1);
            let a = if ac >= 0 { ac } else { p_a };
            let b = if bc >= 0 { bc } else { p_b };
            // hi byte=sum, lo byte=Cout(maj)
            let mut bit = if d != 0 {
                a ^ b ^ p_c
            } else if a + b + p_c >= 2 {
                1
            } else {
                0
            };
            if let Some(r) = reset
                && d != 0
                && ((i >> r.operand_axis) & 1) == r.active
            {
                bit = r.value;
            }
            if bit != 0 {
                mask |= 1 << i;
            }
        }
        ctx.cell_mut(lc)
            .params
            .insert(ids::INIT, Property::int(mask, width));
        if ac < 0 {
            ctx.move_port_to(ci, ids::A, lc, ids::I0);
        } else {
            ctx.disconnect_port(ci, ids::A); // folded -> don't route the constant
        }
        if bc < 0 {
            ctx.move_port_to(ci, ids::B, lc, ids::I1);
        } else {
            ctx.disconnect_port(ci, ids::B);
        }
        if let Some(r) = reset {
            ctx.connect_port(lc, LUT_INPUTS[r.operand_axis as usize], r.reset);
        }
        // The head always receives the explicit seed Cout. For a dynamic CI,
        // move that original signal to the seed's A input; for a constant CI,
        // its value is already folded into the seed mask.
        if let Some(&si) = head_seed.get(&ci) {
            let seed = &seeds[si];
            if seed.input_const < 0 {
                ctx.move_port_to(ci, ids::CIN, seed.cell, ids::I0);
            } else {
                ctx.disconnect_port(ci, ids::CIN);
            }
            ctx.connect_port(lc, ids::CIN, seed.net);
        } else if const_of(ctx, ctx.get_port(ci, ids::CIN)) < 0 {
            ctx.move_port_to(ci, ids::CIN, lc, ids::CIN);
        } else {
            ctx.disconnect_port(ci, ids::CIN);
        }
        ctx.move_port_to(ci, ids::COUT, lc, ids::COUT);
        if d_default_high {
            ctx.cell_mut(lc).attrs.insert(
                ids::AGRV2K_CARRY_D_DEFAULT_HIGH,
                Property::string("IMUX_UNSELECTED_HIGH_V1"),
            );
        } else {
            ctx.connect_port(lc, ids::I3, vcc_net);
        }

        // fuse the DFF the SUM drives (reset-free counter: SUM -> DFF.D directly), else comb F=SUM
        let sum = ctx.cell(ci).ports.get(&ids::SUM).expect("AG32_FA SUM").net;
        let mut dff = if sum.is_some() {
            net_only_drives(ctx, sum, is_ff, ids::D, true, None)
        } else {
            None
        };
        if let Some(r) = reset {
            dff = Some(r.dff);
            let reset_result = ctx.get_port(r.lut, ids::Q).expect("reset LUT output");
            // Disconnect before erasing nets so no stale input user survives.
            ctx.disconnect_port(r.dff, ids::D);
            let ports: Vec<Id> = ctx.cell(r.lut).ports.keys().copied().collect();
            for port in ports {
                ctx.disconnect_port(r.lut, port);
            }
            ctx.disconnect_port(ci, ids::SUM);
            let name = ctx.net(reset_result).name;
            ctx.erase_net(name);
            packed_cells.insert(ctx.cell(r.lut).name);
        }
        if let Some(dff) = dff {
            ctx.cell_mut(lc)
                .params
                .insert(ids::FF_USED, Property::from(1));
            set_register_input_mode(ctx, lc, RegisterInputMode::CarrySumToFf);
            copy_clock_domain(ctx, dff, lc);
            ctx.move_port_to(dff, ids::CLK, lc, ids::CLK);
            ctx.move_port_to(dff, ids::Q, lc, ids::Q);
            let sum_name = ctx.net(sum.expect("captured SUM")).name;
            ctx.erase_net(sum_name); // internal LUT->FF net; F stays unconnected
            packed_cells.insert(ctx.cell(dff).name);
            n_ffused += 1;
            if d_default_high
                && ctx.get_port(lc, ids::Q).is_some()
                && ctx.get_port(lc, ids::Q) == ctx.get_port(lc, ids::I0)
            {
                ctx.cell_mut(lc).attrs.insert(
                    ids::AGRV2K_CARRY_A_Q_FEEDBACK,
                    Property::string("LOCAL_PRESENTATION_V1"),
                );
            }
        } else {
            if d_default_high {
                bail!("agrv2k: carry D default requires registered arithmetic members");
            }
            ctx.cell_mut(lc)
                .params
                .insert(ids::FF_USED, Property::from(0));
            set_register_input_mode(ctx, lc, RegisterInputMode::None);
            ctx.move_port_to(ci, ids::SUM, lc, ids::F);
        }
        packed_cells.insert(ctx.cell(ci).name);
        packed_fa.insert(ci, lc);
        new_cells.push(lc);
        n_fa += 1;
    }
    // COUT has only a dedicated successor, not a connection to the ordinary
    // mesh. Preserve the externally visible net on F of one extra slice:
    // with A=B=0 and D=1 the sum is CIN.
    for chain in chains.iter_mut() {
        if !chain.export_cout {
            continue;
        }
        if d_default_high {
            bail!("agrv2k: carry D default does not admit fabric carry export");
        }
        let tail = packed_fa[chain.fa.last().unwrap()];
        let export_base = format!("{}_EXPORT", ctx.cell_name(tail));
        let export_name = names.cell(ctx, &export_base);
        let export_name = ctx.s(export_name).to_string();
        let exporter = create_generic_cell(ctx, ids::GENERIC_SLICE, &export_name)?;
        ctx.add_input(exporter, cin_port);
        ctx.add_output(exporter, cout_port);
        let params = &mut ctx.cell_mut(exporter).params;
        params.insert(ids::INIT, Property::int(0xf000, width));
        params.insert(ids::FF_USED, Property::from(0));
        set_register_input_mode(ctx, exporter, RegisterInputMode::None);
        ctx.connect_port(exporter, ids::I3, vcc_net);
        let external = ctx.get_port(tail, cout_port);
        ctx.disconnect_port(tail, cout_port);
        if let Some(external) = external {
            ctx.connect_port(exporter, ids::F, external);
        }
        let internal_name = names.net(ctx, &format!("{export_name}_CIN"));
        let internal = ctx.new_detached_net(internal_name);
        ctx.connect_port(tail, cout_port, internal);
        ctx.connect_port(exporter, cin_port, internal);
        ctx.attach_net(internal);
        // Preserve an explicitly driven, unused COUT net in the serialized
        // carry shape, as for every arithmetic tail.
        let unused_name = names.net(ctx, &format!("{export_name}_COUT"));
        let unused = ctx.new_detached_net(unused_name);
        ctx.connect_port(exporter, cout_port, unused);
        ctx.attach_net(unused);
        chain.packed_export = Some(exporter);
        new_cells.push(exporter);
    }
    for seed in &seeds {
        ctx.attach_cell(seed.cell);
        ctx.attach_net(seed.net);
    }
    if !d_default_high {
        ctx.attach_cell(vcc_cell);
        ctx.attach_net(vcc_net);
    }
    erase_cells(ctx, &packed_cells);
    for nc in new_cells {
        ctx.attach_cell(nc);
    }
    if !reset_capture.is_empty() {
        ctx.log.info(format!(
            "  folded {} synchronous reset gate(s) into carry SUM banks",
            reset_capture.len()
        ));
    }
    if d_default_high {
        ctx.log.info(format!(
            "  fused {} AG32_FA carry slices ({} registered) + {} seed(s), qualified local inputs",
            n_fa,
            n_ffused,
            seeds.len()
        ));
    } else {
        ctx.log.info(format!(
            "  fused {} AG32_FA carry slices ({} registered) + {} seed(s) + shared VCC",
            n_fa,
            n_ffused,
            seeds.len()
        ));
    }

    // ---- constructive placement: each logical chain is now an independent
    // relative cluster, preserving its exact qualified internal geometry.
    for (carry_chain_index, chain) in chains.iter().enumerate() {
        let ctx = &mut arch.ctx;
        let mut clustered: Vec<(CellIdx, Loc)> = Vec::new();
        let seed = &seeds[head_seed[&chain.fa[0]]];
        // A fixed member expresses one whole-chain root. Keep exactly that
        // root constraint on the synthetic seed and erase member-local BEL
        // attributes.
        for fa in &chain.fa {
            ctx.cell_mut(packed_fa[fa]).attrs.remove(&ids::BEL);
        }
        if chain.root_constraint.is_some() {
            let name = ctx.bel_name(chain.root_constraint).to_string();
            ctx.cell_mut(seed.cell)
                .attrs
                .insert(ids::BEL, Property::string(name));
        }
        let first = chain.sites[0];
        clustered.push((seed.cell, Loc::new(first.x, first.y, first.z)));
        for (index, fa) in chain.fa.iter().enumerate() {
            let site = chain.sites[index + 1];
            clustered.push((packed_fa[fa], Loc::new(site.x, site.y, site.z)));
        }
        if let Some(exporter) = chain.packed_export {
            let site = *chain.sites.last().unwrap();
            clustered.push((exporter, Loc::new(site.x, site.y, site.z)));
        }
        let last = *chain.sites.last().unwrap();
        ctx.log.info(format!(
            "  carry chain: independent relative cluster of {} cells in shape X{}Y{}_SLICE{} to X{}Y{}_SLICE{}",
            clustered.len(),
            first.x,
            first.y,
            first.z,
            last.x,
            last.y,
            last.z
        ));
        make_relative_cluster(ctx, &clustered, !native_short_profile)?;
        let profile = if native_short_profile {
            "SHORT_LOCAL"
        } else if clustered.len() <= 25 {
            "LEGACY_25"
        } else {
            "X20_DOWNWARD_33"
        };
        for (index, &(member, _)) in clustered.iter().enumerate() {
            let role = if index == 0 {
                "SEED"
            } else if clustered.len() == 2 {
                "FIRST_TAIL"
            } else if index == 1 {
                "FIRST"
            } else if index + 1 == clustered.len() {
                "TAIL"
            } else {
                "INTERIOR"
            };
            let attrs = &mut ctx.cell_mut(member).attrs;
            attrs.insert(ids::AGRV2K_CARRY_SCHEMA, Property::from(1));
            attrs.insert(ids::AGRV2K_CARRY_PROFILE, Property::string(profile));
            attrs.insert(
                ids::AGRV2K_CARRY_CHAIN,
                Property::from(carry_chain_index as i64),
            );
            attrs.insert(ids::AGRV2K_CARRY_POSITION, Property::from(index as i64));
            attrs.insert(
                ids::AGRV2K_CARRY_LENGTH,
                Property::from(clustered.len() as i64),
            );
            attrs.insert(ids::AGRV2K_CARRY_ROLE, Property::string(role));
        }
        if !chain.fixed_bels.is_empty() {
            assert!(chain.fixed_bels.len() == clustered.len());
            // HeAP seeds a fixed cluster root as an individual BEL and can
            // otherwise leave its children unplaced. Validate the complete
            // fixed footprint first, then bind every member at user strength.
            for (index, &(member, _)) in clustered.iter().enumerate() {
                let occupant = ctx.bound_bel_cell(chain.fixed_bels[index]);
                if occupant.is_some() && occupant != Some(member) {
                    bail!(
                        "agrv2k: fixed carry member '{}' requires occupied BEL {}",
                        ctx.cell_name(member),
                        ctx.bel_name(chain.fixed_bels[index])
                    );
                }
            }
            for (index, &(member, _)) in clustered.iter().enumerate() {
                let bel = chain.fixed_bels[index];
                arch.ctx.cell_mut(member).attrs.remove(&ids::BEL);
                if arch.ctx.bound_bel_cell(bel).is_none() {
                    arch.bind_bel(bel, member, Strength::User);
                }
            }
            arch.ctx.log.info(format!(
                "  carry chain: atomically retained fixed root {} across {} members",
                arch.ctx.bel_name(chain.fixed_bels[0]),
                clustered.len()
            ));
        }
    }
    arch.ctx.log.info(format!(
        "  carry placement: {} chain(s), {} cells clustered in qualified relative shape",
        chains.len(),
        total
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;

    fn ctx_with(env: &[(&str, &str)]) -> Ctx {
        let mut ctx = Ctx::default();
        ctx.dev.lut_k = 4;
        ctx.env = Env::from_vars(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        ctx
    }

    fn cell(ctx: &mut Ctx, name: &str, ty: Id, inputs: &[Id], outputs: &[Id]) -> CellIdx {
        let id = ctx.id(name);
        let c = ctx.create_cell(id, ty);
        for &p in inputs {
            ctx.add_input(c, p);
        }
        for &p in outputs {
            ctx.add_output(c, p);
        }
        c
    }

    fn net(ctx: &mut Ctx, name: &str) -> NetIdx {
        let id = ctx.id(name);
        ctx.create_net(id)
    }

    fn arch(ctx: Ctx) -> Arch {
        Arch {
            ctx,
            ua: super::super::Ua::new(String::new()),
        }
    }

    #[test]
    fn cofactor_takes_zero_row() {
        let mut ctx = ctx_with(&[]);
        let lut = cell(&mut ctx, "l", ids::LUT, &[], &[]);
        // f = I0 | I1 (0xEEEE); tying I1 low leaves f = I0 (0xAAAA).
        ctx.cell_mut(lut)
            .params
            .insert(ids::INIT, Property::int(0xeeee, 16));
        cofactor_disconnected_zero_lut_input(&mut ctx, lut, ids::I1);
        assert_eq!(
            ctx.cell(lut).params.get(&ids::INIT).unwrap().as_int64(),
            0xaaaa
        );
        // Not a LUT input name: untouched.
        cofactor_disconnected_zero_lut_input(&mut ctx, lut, ids::CLK);
        assert_eq!(
            ctx.cell(lut).params.get(&ids::INIT).unwrap().as_int64(),
            0xaaaa
        );
    }

    #[test]
    fn constants_fold_gnd_lut_inputs_and_keep_vcc() {
        let mut ctx = ctx_with(&[]);
        let gnd = cell(&mut ctx, "gnd", ids::GND, &[], &[ids::Y]);
        let vcc = cell(&mut ctx, "vcc", ids::VCC, &[], &[ids::Y]);
        let lut = cell(&mut ctx, "lut", ids::LUT, &[ids::I0, ids::I1], &[ids::Q]);
        ctx.cell_mut(lut)
            .params
            .insert(ids::INIT, Property::int(0xeeee, 16));
        let (g, v) = (net(&mut ctx, "g"), net(&mut ctx, "v"));
        ctx.connect_port(gnd, ids::Y, g);
        ctx.connect_port(vcc, ids::Y, v);
        ctx.connect_port(lut, ids::I1, g);
        ctx.connect_port(lut, ids::I0, v);
        let generated = pack_constants(&mut ctx).unwrap();
        assert_eq!(generated.len(), 2);
        assert!(ctx.get_port(lut, ids::I1).is_none());
        assert_eq!(
            ctx.cell(lut).params.get(&ids::INIT).unwrap().as_int64(),
            0xaaaa
        );
        let vnet = ctx.get_port(lut, ids::I0).unwrap();
        assert_eq!(ctx.net_name(vnet), "$PACKER_VCC_NET");
        assert_eq!(constant_slice_value(&ctx, Some(vnet)), 1);
        assert!(ctx.cell_by_name(ctx.find_id("gnd").unwrap()).is_none());
        assert!(ctx.net_by_name(ctx.find_id("g").unwrap()).is_none());
        // The GND source has no users left; pruning is opt-in.
        prune_unused_generated_constants(&mut ctx, &generated);
        assert!(ctx.cell_by_name(generated[0]).is_some());
        ctx.env = Env::from_vars([("AGRV2K_PRUNE_UNUSED_CONSTANTS".to_string(), "1".to_string())]);
        prune_unused_generated_constants(&mut ctx, &generated);
        assert!(ctx.cell_by_name(generated[0]).is_none());
        assert!(ctx.cell_by_name(generated[1]).is_some());
    }

    #[test]
    fn name_allocator_skips_live_and_pending() {
        let mut ctx = ctx_with(&[]);
        cell(&mut ctx, "$PACKER_GND", ids::LUT, &[], &[]);
        let mut names = PackedNameAllocator::new();
        let a = names.cell(&mut ctx, "$PACKER_GND");
        let b = names.cell(&mut ctx, "$PACKER_GND");
        assert_eq!(ctx.s(a), "$PACKER_GND_1");
        assert_eq!(ctx.s(b), "$PACKER_GND_2");
        let n = names.net(&mut ctx, "$PACKER_GND");
        assert_eq!(ctx.s(n), "$PACKER_GND");
    }

    #[test]
    fn lut_ff_fuse_and_lone_ff() {
        let mut ctx = ctx_with(&[]);
        let lut = cell(&mut ctx, "lut", ids::LUT, &[ids::I0], &[ids::Q]);
        let ff = cell(&mut ctx, "ff", ids::DFF, &[ids::D, ids::CLK], &[ids::Q]);
        let ff2 = cell(&mut ctx, "ff2", ids::DFF, &[ids::D, ids::CLK], &[ids::Q]);
        ctx.cell_mut(lut)
            .params
            .insert(ids::INIT, Property::int(0x5555, 16));
        let (a, o, clk, q, q2) = (
            net(&mut ctx, "a"),
            net(&mut ctx, "o"),
            net(&mut ctx, "clk"),
            net(&mut ctx, "q"),
            net(&mut ctx, "q2"),
        );
        ctx.connect_port(lut, ids::I0, a);
        ctx.connect_port(lut, ids::Q, o);
        ctx.connect_port(ff, ids::D, o);
        ctx.connect_port(ff, ids::CLK, clk);
        ctx.connect_port(ff, ids::Q, q);
        ctx.connect_port(ff2, ids::D, a);
        ctx.connect_port(ff2, ids::CLK, clk);
        ctx.connect_port(ff2, ids::Q, q2);
        let mut arch = arch(ctx);
        pack_lut_lutffs(&mut arch).unwrap();
        pack_nonlut_ffs(&mut arch).unwrap();
        let ctx = &arch.ctx;
        let lc = ctx.cell_by_name(ctx.find_id("lut_LC").unwrap()).unwrap();
        assert_eq!(ctx.get_port(lc, ids::Q), Some(q));
        assert_eq!(ctx.get_port(lc, ids::I0), Some(a));
        assert_eq!(
            ctx.cell(lc)
                .attrs
                .get(&ids::AGRV2K_REGISTER_INPUT_MODE)
                .unwrap()
                .as_string(),
            "LUT_COMPUTE_TO_FF"
        );
        assert!(ctx.net_by_name(ctx.find_id("o").unwrap()).is_none());
        let dlc = ctx.cell_by_name(ctx.find_id("ff2_DFFLC").unwrap()).unwrap();
        assert_eq!(
            ctx.cell(dlc)
                .attrs
                .get(&ids::AGRV2K_REGISTER_INPUT_MODE)
                .unwrap()
                .as_string(),
            "LUT_FEEDTHROUGH_I0"
        );
        assert_eq!(ctx.cells.len(), 2);
    }

    #[test]
    fn broadcast_rejects_bad_switch_and_clones_per_register() {
        let mut ctx = ctx_with(&[("AGRV2K_LUT_FF_BROADCAST", "2")]);
        assert_eq!(
            pack_lut_ff_broadcast(&mut ctx).unwrap_err().to_string(),
            "agrv2k: AGRV2K_LUT_FF_BROADCAST must be 0 or 1"
        );
        let mut ctx = ctx_with(&[("AGRV2K_LUT_FF_BROADCAST", "1")]);
        let lut = cell(&mut ctx, "lut", ids::LUT, &[ids::I0], &[ids::Q]);
        let (a, o) = (net(&mut ctx, "a"), net(&mut ctx, "o"));
        ctx.connect_port(lut, ids::I0, a);
        ctx.connect_port(lut, ids::Q, o);
        for name in ["r1", "r0", "r2"] {
            let ff = cell(&mut ctx, name, ids::DFF, &[ids::D], &[ids::Q]);
            ctx.connect_port(ff, ids::D, o);
        }
        pack_lut_ff_broadcast(&mut ctx).unwrap();
        // r0 keeps the original; r1 and r2 get copies 1 and 2.
        let r0 = ctx.cell_by_name(ctx.find_id("r0").unwrap()).unwrap();
        let r2 = ctx.cell_by_name(ctx.find_id("r2").unwrap()).unwrap();
        assert_eq!(ctx.get_port(r0, ids::D), Some(o));
        assert_eq!(
            ctx.net_name(ctx.get_port(r2, ids::D).unwrap()),
            "lut$ffcopy$2"
        );
        let copy = ctx
            .cell_by_name(ctx.find_id("lut$ffcopy$1").unwrap())
            .unwrap();
        assert_eq!(ctx.get_port(copy, ids::I0), Some(a));
        assert_eq!(
            ctx.log.lines().last().unwrap(),
            "Info: agrv2k: duplicated 1 shared data LUT(s), 2 additional copy/copies for register fusion"
        );
    }

    #[test]
    fn carry_reset_capture_truth_table() {
        let mut ctx = ctx_with(&[]);
        // Constant driver for A: a zero combinational slice on F.
        let k = cell(&mut ctx, "k", ids::GENERIC_SLICE, &[], &[ids::F]);
        let p = &mut ctx.cell_mut(k).params;
        p.insert(ids::INIT, Property::int(0, 16));
        p.insert(ids::FF_USED, Property::int(0, 32));
        p.insert(ids::K, Property::int(4, 32));
        let fa = cell(
            &mut ctx,
            "fa",
            ids::AG32_FA,
            &[ids::A, ids::B, ids::CIN],
            &[ids::SUM, ids::COUT],
        );
        let rst_drv = cell(&mut ctx, "rd", ids::LUT, &[], &[ids::Q]);
        let lut = cell(&mut ctx, "rl", ids::LUT, &[ids::I0, ids::I1], &[ids::Q]);
        // Q = I0 & !I1: SUM on I0, reset on I1 active high, value 0.
        ctx.cell_mut(lut)
            .params
            .insert(ids::INIT, Property::int(0x2222, 16));
        ctx.cell_mut(lut)
            .params
            .insert(ids::K, Property::int(4, 32));
        let ff = cell(&mut ctx, "rf", ids::DFF, &[ids::D, ids::CLK], &[ids::Q]);
        let names = ["kn", "bn", "sum", "rst", "out", "clk", "q"];
        let n: Vec<NetIdx> = names.iter().map(|s| net(&mut ctx, s)).collect();
        let bsrc = cell(&mut ctx, "bs", ids::LUT, &[], &[ids::Q]);
        ctx.connect_port(k, ids::F, n[0]);
        ctx.connect_port(fa, ids::A, n[0]);
        ctx.connect_port(bsrc, ids::Q, n[1]);
        ctx.connect_port(fa, ids::B, n[1]);
        ctx.connect_port(fa, ids::SUM, n[2]);
        ctx.connect_port(lut, ids::I0, n[2]);
        ctx.connect_port(rst_drv, ids::Q, n[3]);
        ctx.connect_port(lut, ids::I1, n[3]);
        ctx.connect_port(lut, ids::Q, n[4]);
        ctx.connect_port(ff, ids::D, n[4]);
        ctx.connect_port(ff, ids::CLK, n[5]);
        ctx.connect_port(ff, ids::Q, n[6]);
        let r = find_carry_reset_capture(&ctx, fa).unwrap();
        assert_eq!((r.operand_axis, r.active, r.value), (0, 1, 0));
        assert_eq!((r.lut, r.dff, r.reset), (lut, ff, n[3]));
        // Extra LUT parameter: refused.
        ctx.cell_mut(lut)
            .params
            .insert(ids::FF_USED, Property::int(0, 32));
        assert!(find_carry_reset_capture(&ctx, fa).is_none());
    }

    #[test]
    fn exact_slice_name_parse() {
        assert_eq!(
            parse_exact_slice_name("X20Y12_SLICE3"),
            Some(Loc::new(20, 12, 3))
        );
        assert_eq!(parse_exact_slice_name("X20Y12_SLICE3x"), None);
        assert_eq!(parse_exact_slice_name("X-1Y12_SLICE3"), None);
        assert_eq!(parse_exact_slice_name("X20Y12_CLKEN0"), None);
    }

    #[test]
    fn short_carry_chain_packs_into_seeded_cluster() {
        let mut ctx = ctx_with(&[]);
        let a = net(&mut ctx, "a");
        let src = cell(&mut ctx, "src", ids::LUT, &[], &[ids::Q]);
        ctx.connect_port(src, ids::Q, a);
        let fa0 = cell(
            &mut ctx,
            "fa0",
            ids::AG32_FA,
            &[ids::A, ids::B, ids::CIN],
            &[ids::SUM, ids::COUT],
        );
        let fa1 = cell(
            &mut ctx,
            "fa1",
            ids::AG32_FA,
            &[ids::A, ids::B, ids::CIN],
            &[ids::SUM, ids::COUT],
        );
        let (c0, c1, s0, s1) = (
            net(&mut ctx, "c0"),
            net(&mut ctx, "c1"),
            net(&mut ctx, "s0"),
            net(&mut ctx, "s1"),
        );
        ctx.connect_port(fa0, ids::A, a);
        ctx.connect_port(fa1, ids::A, a);
        ctx.connect_port(fa0, ids::COUT, c0);
        ctx.connect_port(fa1, ids::CIN, c0);
        ctx.connect_port(fa1, ids::COUT, c1);
        ctx.connect_port(fa0, ids::SUM, s0);
        ctx.connect_port(fa1, ids::SUM, s1);
        let mut arch = arch(ctx);
        pack_carries(&mut arch).unwrap();
        let ctx = &arch.ctx;
        let id = |s: &str| ctx.cell_by_name(ctx.find_id(s).unwrap()).unwrap();
        let (seed, l0, l1) = (id("$CARRY_SEED"), id("fa0_CARRY"), id("fa1_CARRY"));
        // B and CIN unconnected fold to 0: seed emits 0, mask is A's half adder.
        assert_eq!(ctx.cell(seed).params.get(&ids::INIT).unwrap().as_int64(), 0);
        let expect: i64 = (0..16)
            .filter(|i| {
                let (a, c, d) = (i & 1, (i >> 2) & 1, (i >> 3) & 1);
                if d != 0 { (a ^ c) != 0 } else { a + c >= 2 }
            })
            .map(|i| 1 << i)
            .sum();
        assert_eq!(
            ctx.cell(l0).params.get(&ids::INIT).unwrap().as_int64(),
            expect
        );
        assert_eq!(ctx.get_port(l0, ids::CIN), ctx.get_port(seed, ids::COUT));
        assert_eq!(ctx.get_port(l1, ids::CIN), Some(c0));
        assert_eq!(ctx.get_port(l1, ids::F), Some(s1));
        assert_eq!(ctx.cell(l1).cluster, Some(seed));
        assert_eq!(ctx.cell(l1).constr_z, 2);
        assert_eq!(
            ctx.cell(l1)
                .attrs
                .get(&ids::AGRV2K_CARRY_ROLE)
                .unwrap()
                .as_string(),
            "TAIL"
        );
        assert_eq!(
            ctx.cell(l0)
                .attrs
                .get(&ids::AGRV2K_CARRY_PROFILE)
                .unwrap()
                .as_string(),
            "SHORT_LOCAL"
        );
        let vcc = id("$CARRY_VCC");
        assert_eq!(ctx.get_port(l1, ids::I3), ctx.get_port(vcc, ids::F));
    }
}
