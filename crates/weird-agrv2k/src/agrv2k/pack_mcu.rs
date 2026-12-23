//! Slice C: `agrv2k.cc` lines 3942-5315. MCU lane bit maps, the fabric AHB
//! request/payload guards, MCU edge packing, clock packing, BRAM trim,
//! constant localisation and pin drivers.

use super::{
    Arch, PackedNameAllocator, Scan, atoi, constant_slice_value, mcu_endpoint_intent,
    shared_clock_requirement,
};
use crate::ctx::{CellIdx, Ctx, NetIdx, Strength};
use crate::device::{BelId, Loc, PortType, WireId};
use crate::generic_cells::{create_generic_cell, int_or_default};
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::{BTreeSet, HashMap, HashSet};

/// `std::sscanf(s, "<prefix>%d", &v) == 1`: the integer after `prefix`.
fn scan_index(s: &str, prefix: &str) -> Option<i32> {
    let mut scan = Scan::new(s);
    scan.lit(prefix)?;
    scan.int()
}

/// `std::isdigit` on the byte at `i`.
fn digit_at(s: &[u8], i: usize) -> bool {
    s.get(i).is_some_and(u8::is_ascii_digit)
}

/// `parse_hk`: the number after the first `h` followed by a digit, -1 if none.
pub fn parse_hk(s: &str) -> i32 {
    let b = s.as_bytes();
    for i in 0..b.len().saturating_sub(1) {
        if b[i] == b'h' && digit_at(b, i + 1) {
            return atoi(&s[i + 1..]);
        }
    }
    -1
}

/// `hrdata_bel_bit`: read ids 10..19 stay, the rest continue at 23.
pub fn hrdata_bel_bit(k: i32) -> i32 {
    if (0..=9).contains(&k) {
        return 10 + k;
    }
    if (10..=31).contains(&k) {
        return 13 + k;
    }
    -1
}

/// `hwdata_bel_bit`.
pub fn hwdata_bel_bit(k: i32) -> i32 {
    if k == 0 {
        return 20; // the already public/qualified hwdata[0] BEL id
    }
    if (1..=31).contains(&k) {
        return 44 + k; // 45..75
    }
    -1
}

/// `haddr_bel_bit`.
pub fn haddr_bel_bit(k: i32) -> i32 {
    if (2..=27).contains(&k) {
        return 74 + k; // 76..101
    }
    if k == 0 || k == 1 {
        return 112 + k;
    }
    if (28..=31).contains(&k) {
        return 86 + k; // 114..117
    }
    -1
}

/// `slave_haddr_bel_bit`: `slave_ahb_haddr[k]` -> `X10Y5_MCU_DOUT(176+k)`.
pub fn slave_haddr_bel_bit(k: i32) -> i32 {
    if (0..=31).contains(&k) { 176 + k } else { -1 }
}

/// `slave_hwdata_bel_bit`: `slave_ahb_hwdata[k]` -> `X10Y5_MCU_DOUT(208+k)`.
pub fn slave_hwdata_bel_bit(k: i32) -> i32 {
    if (0..=31).contains(&k) { 208 + k } else { -1 }
}

/// `parse_lane_suffix`: the decimal run ending the leaf name, immediately
/// after `token`, which begins the leaf or follows a non-alphanumeric; -1 if
/// none.
pub fn parse_lane_suffix(name: &str, token: &str) -> i32 {
    let s = match name.rfind(['.', '/']) {
        None => name,
        Some(leaf) => &name[leaf + 1..],
    };
    let b = s.as_bytes();
    let end = b.len();
    if end == 0 || !b[end - 1].is_ascii_digit() {
        return -1;
    }
    let mut d = end;
    while d > 0 && b[d - 1].is_ascii_digit() {
        d -= 1;
    }
    if d < token.len() || &b[d - token.len()..d] != token.as_bytes() {
        return -1;
    }
    let t = d - token.len();
    if t > 0 && b[t - 1].is_ascii_alphanumeric() {
        return -1; // the token is a fragment of a longer word, not a lane name
    }
    atoi(&s[d..])
}

/// `McuDoutLane`: which boundary bus an MCU_DOUT cell belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum McuDoutLane {
    /// `LANE_NONE`.
    None = 0,
    /// `LANE_HRDATA`.
    Hrdata,
    /// `LANE_SHADDR`.
    Shaddr,
    /// `LANE_SHWDATA`.
    Shwdata,
}

/// `mcu_dout_lane`: the bus of an MCU_DOUT cell name, its lane in `bit`.
pub fn mcu_dout_lane(name: &str, bit: &mut i32) -> McuDoutLane {
    *bit = parse_lane_suffix(name, "hwdata");
    if *bit >= 0 {
        return McuDoutLane::Shwdata;
    }
    *bit = parse_lane_suffix(name, "haddr");
    if *bit >= 0 {
        return McuDoutLane::Shaddr;
    }
    *bit = parse_lane_suffix(name, "h");
    if *bit >= 0 {
        return McuDoutLane::Hrdata;
    }
    *bit = -1;
    McuDoutLane::None
}

/// `is_fabric_ahb_request_control`.
pub fn is_fabric_ahb_request_control(ctx: &Ctx, ci: CellIdx) -> bool {
    let ty = ctx.cell(ci).ty;
    ty == ids::MCU_SLAVE_AHB_HSEL
        || ty == ids::MCU_SLAVE_AHB_HREADY
        || ty == ids::MCU_SLAVE_AHB_HTRANS0
        || ty == ids::MCU_SLAVE_AHB_HTRANS1
        || ty == ids::MCU_SLAVE_AHB_HSIZE0
        || ty == ids::MCU_SLAVE_AHB_HSIZE1
        || ty == ids::MCU_SLAVE_AHB_HSIZE2
        || ty == ids::MCU_SLAVE_AHB_HBURST0
        || ty == ids::MCU_SLAVE_AHB_HBURST1
        || ty == ids::MCU_SLAVE_AHB_HBURST2
        || ty == ids::MCU_SLAVE_AHB_HWRITE
}

/// The `BEL` attribute of `c` as a string, if present.
fn requested_bel(ctx: &Ctx, c: CellIdx) -> Option<&str> {
    ctx.cell(c).attrs.get(&ids::BEL).map(Property::as_string)
}

/// `is_exact_fabric_ahb_safe_low`: driven by the pinned combinational
/// safe-low slice `X14Y12_SLICE0`.
pub fn is_exact_fabric_ahb_safe_low(ctx: &Ctx, net: Option<NetIdx>) -> bool {
    let Some(net) = net else { return false };
    let Some(drv) = ctx.net(net).driver else {
        return false;
    };
    if drv.port != ids::F {
        return false;
    }
    let driver = ctx.cell(drv.cell);
    if driver.ty != ids::GENERIC_SLICE
        || int_or_default(&driver.params, ids::INIT, -1) != 0
        || int_or_default(&driver.params, ids::FF_USED, 0) != 0
    {
        return false;
    }
    requested_bel(ctx, drv.cell) == Some("X14Y12_SLICE0")
}

/// `fabric_ahb_independent_source_bel`: the retained independent-control
/// composition's source BEL of a request control.
pub fn fabric_ahb_independent_source_bel(ctx: &Ctx, ci: CellIdx) -> Option<&'static str> {
    let ty = ctx.cell(ci).ty;
    Some(match ty {
        t if t == ids::MCU_SLAVE_AHB_HSEL => "X14Y7_SLICE14",
        t if t == ids::MCU_SLAVE_AHB_HREADY => "X14Y10_SLICE9",
        t if t == ids::MCU_SLAVE_AHB_HTRANS0 => "X14Y7_SLICE11",
        t if t == ids::MCU_SLAVE_AHB_HTRANS1 => "X16Y7_SLICE12",
        t if t == ids::MCU_SLAVE_AHB_HSIZE0 => "X16Y10_SLICE14",
        t if t == ids::MCU_SLAVE_AHB_HSIZE1 => "X17Y8_SLICE0",
        t if t == ids::MCU_SLAVE_AHB_HSIZE2 => "X14Y10_SLICE10",
        t if t == ids::MCU_SLAVE_AHB_HBURST0 => "X14Y7_SLICE12",
        t if t == ids::MCU_SLAVE_AHB_HBURST1 => "X14Y10_SLICE14",
        t if t == ids::MCU_SLAVE_AHB_HBURST2 => "X17Y8_SLICE2",
        t if t == ids::MCU_SLAVE_AHB_HWRITE => "X17Y8_SLICE12",
        _ => return None,
    })
}

/// `fabric_ahb_request_signal`.
pub fn fabric_ahb_request_signal(ctx: &Ctx, ci: CellIdx) -> Option<&'static str> {
    let ty = ctx.cell(ci).ty;
    Some(match ty {
        t if t == ids::MCU_SLAVE_AHB_HSEL => "slave_ahb_hsel",
        t if t == ids::MCU_SLAVE_AHB_HREADY => "slave_ahb_hready",
        t if t == ids::MCU_SLAVE_AHB_HTRANS0 => "slave_ahb_htrans[0]",
        t if t == ids::MCU_SLAVE_AHB_HTRANS1 => "slave_ahb_htrans[1]",
        t if t == ids::MCU_SLAVE_AHB_HSIZE0 => "slave_ahb_hsize[0]",
        t if t == ids::MCU_SLAVE_AHB_HSIZE1 => "slave_ahb_hsize[1]",
        t if t == ids::MCU_SLAVE_AHB_HSIZE2 => "slave_ahb_hsize[2]",
        t if t == ids::MCU_SLAVE_AHB_HBURST0 => "slave_ahb_hburst[0]",
        t if t == ids::MCU_SLAVE_AHB_HBURST1 => "slave_ahb_hburst[1]",
        t if t == ids::MCU_SLAVE_AHB_HBURST2 => "slave_ahb_hburst[2]",
        t if t == ids::MCU_SLAVE_AHB_HWRITE => "slave_ahb_hwrite",
        _ => return None,
    })
}

/// `is_exact_fabric_ahb_independent_ff`.
pub fn is_exact_fabric_ahb_independent_ff(
    ctx: &Ctx,
    control: CellIdx,
    net: Option<NetIdx>,
) -> bool {
    let Some(net) = net else { return false };
    let Some(drv) = ctx.net(net).driver else {
        return false;
    };
    if drv.port != ids::Q {
        return false;
    }
    let driver = ctx.cell(drv.cell);
    let expected_bel = fabric_ahb_independent_source_bel(ctx, control);
    let Some(expected_bel) = expected_bel else {
        return false;
    };
    if driver.ty != ids::GENERIC_SLICE || int_or_default(&driver.params, ids::FF_USED, 0) != 1 {
        return false;
    }
    if let Some(requested) = requested_bel(ctx, drv.cell) {
        return requested == expected_bel;
    }
    driver.bel.is_some() && ctx.bel_name(driver.bel) == expected_bel
}

/// `is_exact_fabric_ahb_independent_source_at`.
pub fn is_exact_fabric_ahb_independent_source_at(
    ctx: &Ctx,
    driver: CellIdx,
    candidate: BelId,
) -> bool {
    let d = ctx.cell(driver);
    if d.ty != ids::GENERIC_SLICE || int_or_default(&d.params, ids::FF_USED, 0) != 1 {
        return false;
    }
    let candidate_name = ctx.bel_name(candidate);
    let requested = requested_bel(ctx, driver);
    if requested.is_some_and(|r| r != candidate_name) {
        return false;
    }
    // During pack the exact source is bound and its consumed BEL attribute is
    // removed before nextpnr's generic constraint pass.  Accept that already-
    // established state, but never an unbound attribute-free cell or a cell
    // bound somewhere else.
    if requested.is_none() && d.bel != candidate {
        return false;
    }
    let Some(q) = ctx.get_port(driver, ids::Q) else {
        return false;
    };
    for (_, user) in ctx.net(q).users.iter() {
        if !is_fabric_ahb_request_control(ctx, user.cell) {
            continue;
        }
        let expected_bel = fabric_ahb_independent_source_bel(ctx, user.cell);
        if expected_bel.is_some_and(|e| candidate_name == e) {
            return true;
        }
    }
    false
}

/// `is_exact_fabric_ahb_haddr2_register`.
pub fn is_exact_fabric_ahb_haddr2_register(ctx: &Ctx, net: Option<NetIdx>) -> bool {
    let Some(net) = net else { return false };
    let Some(drv) = ctx.net(net).driver else {
        return false;
    };
    if drv.port != ids::Q {
        return false;
    }
    let driver = ctx.cell(drv.cell);
    if driver.ty != ids::GENERIC_SLICE || int_or_default(&driver.params, ids::FF_USED, 0) != 1 {
        return false;
    }
    requested_bel(ctx, drv.cell) == Some("X18Y9_SLICE15")
}

/// `is_exact_fabric_ahb_haddr2_source_at`.
pub fn is_exact_fabric_ahb_haddr2_source_at(ctx: &Ctx, driver: CellIdx, candidate: BelId) -> bool {
    let d = ctx.cell(driver);
    if d.ty != ids::GENERIC_SLICE
        || int_or_default(&d.params, ids::FF_USED, 0) != 1
        || ctx.bel_name(candidate) != "X18Y9_SLICE15"
    {
        return false;
    }
    if let Some(requested) = requested_bel(ctx, driver) {
        return requested == "X18Y9_SLICE15";
    }
    d.bel == candidate
}

/// `is_exact_fabric_ahb_haddr29_hsel_register`.
pub fn is_exact_fabric_ahb_haddr29_hsel_register(ctx: &Ctx, net: Option<NetIdx>) -> bool {
    let Some(net) = net else { return false };
    let Some(drv) = ctx.net(net).driver else {
        return false;
    };
    if drv.port != ids::Q {
        return false;
    }
    let driver = ctx.cell(drv.cell);
    if driver.ty != ids::GENERIC_SLICE || int_or_default(&driver.params, ids::FF_USED, 0) != 1 {
        return false;
    }
    let exact_bel = match requested_bel(ctx, drv.cell) {
        Some(requested) => requested == "X14Y7_SLICE14",
        None => driver.bel.is_some() && ctx.bel_name(driver.bel) == "X14Y7_SLICE14",
    };
    if !exact_bel {
        return false;
    }
    let (mut has_hsel, mut has_haddr29) = (false, false);
    for (_, user) in ctx.net(net).users.iter() {
        let uc = ctx.cell(user.cell);
        has_hsel |= uc.ty == ids::MCU_SLAVE_AHB_HSEL;
        if uc.ty == ids::MCU_DOUT {
            let mut bit = -1;
            has_haddr29 |=
                mcu_dout_lane(ctx.s(uc.name), &mut bit) == McuDoutLane::Shaddr && bit == 29;
        }
    }
    has_hsel && has_haddr29
}

/// `is_exact_fabric_ahb_payload_safe_low`: driven from `F0`/`F2` of the pinned
/// zero `AGRV2K_DUAL_LUT_CONST` at `X14Y12_DUAL_SLICE0`, the same one as
/// `source` (which this sets).
pub fn is_exact_fabric_ahb_payload_safe_low(
    ctx: &Ctx,
    net: Option<NetIdx>,
    source: &mut Option<CellIdx>,
) -> bool {
    let Some(net) = net else { return false };
    let Some(drv) = ctx.net(net).driver else {
        return false;
    };
    if drv.port != ids::F0 && drv.port != ids::F2 {
        return false;
    }
    let driver = ctx.cell(drv.cell);
    if driver.ty != ids::AGRV2K_DUAL_LUT_CONST || int_or_default(&driver.params, ids::VALUE, 1) != 0
    {
        return false;
    }
    if requested_bel(ctx, drv.cell) != Some("X14Y12_DUAL_SLICE0") {
        return false;
    }
    if source.is_some_and(|s| s != drv.cell) {
        return false;
    }
    *source = Some(drv.cell);
    true
}

/// `guard_fabric_ahb_dynamic_payload`.
pub fn guard_fabric_ahb_dynamic_payload(ctx: &Ctx) -> Result<()> {
    struct Payload {
        lane: McuDoutLane,
        bit: i32,
        net: Option<NetIdx>,
    }
    let mut payload: Vec<Payload> = Vec::new();
    let mut haddr2: Option<NetIdx> = None;
    let mut haddr29: Option<NetIdx> = None;
    let mut hsel: Option<NetIdx> = None;
    let mut hsize0: Option<NetIdx> = None;
    let mut hsize2: Option<NetIdx> = None;
    let mut hsize0_cell: Option<CellIdx> = None;
    let mut hsize2_cell: Option<CellIdx> = None;
    for cell in ctx.cell_list() {
        let ty = ctx.cell(cell).ty;
        if ty == ids::MCU_SLAVE_AHB_HSEL {
            hsel = ctx.get_port(cell, ids::DOUT);
        }
        if ty == ids::MCU_SLAVE_AHB_HSIZE0 {
            hsize0 = ctx.get_port(cell, ids::DOUT);
            hsize0_cell = Some(cell);
        }
        if ty == ids::MCU_SLAVE_AHB_HSIZE2 {
            hsize2 = ctx.get_port(cell, ids::DOUT);
            hsize2_cell = Some(cell);
        }
        if ty != ids::MCU_DOUT {
            continue;
        }
        let mut bit = -1;
        let lane = mcu_dout_lane(ctx.cell_name(cell), &mut bit);
        if lane != McuDoutLane::Shaddr && lane != McuDoutLane::Shwdata {
            continue;
        }
        let net = ctx.get_port(cell, ids::DOUT);
        payload.push(Payload { lane, bit, net });
        if lane == McuDoutLane::Shaddr && bit == 2 {
            haddr2 = net;
        }
        if lane == McuDoutLane::Shaddr && bit == 29 {
            haddr29 = net;
        }
    }
    if haddr2.is_none() {
        return Ok(());
    }

    let mut safe_lanes: BTreeSet<(i32, i32)> = BTreeSet::new();
    let mut complete_safe_source: Option<CellIdx> = None;
    let mut complete_safe_low = payload.len() == 64;
    for item in &payload {
        complete_safe_low &= item.bit >= 0 && item.bit < 32;
        complete_safe_low &= safe_lanes.insert((item.lane as i32, item.bit));
        complete_safe_low &=
            is_exact_fabric_ahb_payload_safe_low(ctx, item.net, &mut complete_safe_source);
    }
    complete_safe_low &= safe_lanes.len() == 64 && complete_safe_source.is_some();
    if complete_safe_low {
        return Ok(()); // the existing complete shared-safe-low composition is unchanged
    }

    if !is_exact_fabric_ahb_haddr2_register(ctx, haddr2) {
        return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
            "agrv2k: fabric AHB request payload matches neither the complete exact shared safe-low tree nor a qualified HADDR[2] dynamic profile; arbitrary dynamic payload topologies fail closed"
        )));
    }

    let (mut haddr29_safe_low, mut haddr29_shared_hsel) = (false, false);
    let mut safe_source: Option<CellIdx> = None;
    if haddr29.is_some() {
        haddr29_safe_low = is_exact_fabric_ahb_payload_safe_low(ctx, haddr29, &mut safe_source);
        haddr29_shared_hsel =
            haddr29 == hsel && is_exact_fabric_ahb_haddr29_hsel_register(ctx, haddr29);
    }
    if !haddr29_safe_low && !haddr29_shared_hsel {
        return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
            "agrv2k: dynamic fabric AHB HADDR[29] is admitted only on the exact X14Y7_SLICE14 registered HSEL net; arbitrary SRAM-base payload topologies fail closed"
        )));
    }

    // CLAIM: mcu-ahb-haddr2-independent-register-oracle
    // CLAIM: mcu-ahb-haddr29-hsel-shared-register-oracle
    // The first profile has only exact HADDR[2] dynamic and 63 safe-low lanes.
    // The SRAM-base profile additionally shares HADDR[29] with the exact HSEL
    // register/net and branches HADDR[0]/HADDR[1] from the exact HSIZE[0]/
    // HSIZE[2] registered nets; its other 60 payload endpoints stay on the
    // qualified dual-output safe-low tree.
    let haddr01_hsize_branches = haddr29_shared_hsel
        && hsize0_cell.is_some()
        && hsize2_cell.is_some()
        && is_exact_fabric_ahb_independent_ff(ctx, hsize0_cell.unwrap(), hsize0)
        && is_exact_fabric_ahb_independent_ff(ctx, hsize2_cell.unwrap(), hsize2);
    let mut lanes: BTreeSet<(i32, i32)> = BTreeSet::new();
    let mut exact = payload.len() == 64;
    for item in &payload {
        exact &= item.bit >= 0 && item.bit < 32;
        exact &= lanes.insert((item.lane as i32, item.bit));
        if item.lane == McuDoutLane::Shaddr && item.bit == 2 {
            exact &= item.net == haddr2;
        } else if item.lane == McuDoutLane::Shaddr && item.bit == 0 && haddr01_hsize_branches {
            exact &= item.net == hsize0;
        } else if item.lane == McuDoutLane::Shaddr && item.bit == 1 && haddr01_hsize_branches {
            exact &= item.net == hsize2;
        } else if item.lane == McuDoutLane::Shaddr && item.bit == 29 {
            exact &= if haddr29_safe_low {
                is_exact_fabric_ahb_payload_safe_low(ctx, item.net, &mut safe_source)
            } else {
                item.net == hsel
            };
        } else {
            exact &= is_exact_fabric_ahb_payload_safe_low(ctx, item.net, &mut safe_source);
        }
    }
    exact &= lanes.len() == 64 && safe_source.is_some();
    if !exact {
        bail!(
            "agrv2k: qualified dynamic fabric AHB payload requires exact HADDR[2], optional SRAM-base HADDR[29]/HSEL plus HADDR[0:1]/HSIZE branches, all 64 endpoints, and every remaining lane on the X14Y12 safe-low oracle"
        );
    }
    if haddr29_shared_hsel {
        ctx.log.info(
            "agrv2k: admitted exact HADDR[2], HADDR[29]/HSEL, and HADDR[0:1]/HSIZE shared-source fabric AHB payload profile with 60 safe-low lanes",
        );
    } else {
        ctx.log
            .info("agrv2k: admitted one exact registered HADDR[2] source with 63 safe-low fabric AHB payload lanes");
    }
    Ok(())
}

/// `guard_fabric_ahb_request_controls`.
pub fn guard_fabric_ahb_request_controls(ctx: &Ctx) -> Result<()> {
    let mut request_controls: Vec<(CellIdx, Option<NetIdx>)> = Vec::new();
    let mut shared: Option<NetIdx> = None;
    let mut shared_safe_low = true;
    for ci in ctx.cell_list() {
        if !is_fabric_ahb_request_control(ctx, ci) {
            continue;
        }
        let net = ctx.cell(ci).ports.get(&ids::DOUT).and_then(|p| p.net);
        request_controls.push((ci, net));
        // CLAIM: mcu-ahb-request-control-shared-source-oracle
        // Only the pinned combinational safe-low source has a complete exact
        // simultaneous shared route.
        if !is_exact_fabric_ahb_safe_low(ctx, net) {
            shared_safe_low = false;
        }
        if shared.is_some() && shared != net {
            shared_safe_low = false;
        }
        shared = net;
    }

    if request_controls.is_empty() {
        return Ok(());
    }
    if shared_safe_low {
        ctx.log.info(format!(
            "agrv2k: admitted {} fabric AHB request control(s) on the exact shared safe-low oracle",
            request_controls.len() as i32
        ));
        return Ok(());
    }

    // CLAIM: mcu-ahb-request-control-independent-ff-oracle
    // The only independently driven composition admitted here is the exact
    // eleven-register source placement. Requiring all eleven controls, their
    // Q ports, unique nets/cells, and the exact BEL map keeps partial or
    // generalized dynamic topologies fail-closed.
    let mut independent_nets: BTreeSet<NetIdx> = BTreeSet::new();
    let mut independent_drivers: BTreeSet<CellIdx> = BTreeSet::new();
    let mut independent_ok = request_controls.len() == 11;
    for &(control, net) in &request_controls {
        independent_ok &= is_exact_fabric_ahb_independent_ff(ctx, control, net);
        if let Some(net) = net {
            independent_nets.insert(net);
            if let Some(d) = ctx.net(net).driver {
                independent_drivers.insert(d.cell);
            }
        }
    }
    independent_ok &= independent_nets.len() == 11 && independent_drivers.len() == 11;
    if !independent_ok {
        return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
            "agrv2k: fabric AHB master request controls match neither the exact shared safe-low oracle nor the exact eleven-source independent-FF oracle; dynamic request topology is unqualified and fails closed"
        )));
    }
    ctx.log.info(
        "agrv2k: admitted all 11 fabric AHB request controls on the exact independent-FF oracle",
    );
    Ok(())
}

/// `mcu_dout_exit_row`: the vendor boundary row (x=13 sink column) of a lane.
pub fn mcu_dout_exit_row(kind: McuDoutLane, bit: i32) -> i32 {
    match kind {
        McuDoutLane::Hrdata => {
            if bit <= 12 {
                12
            } else {
                11
            }
        }
        McuDoutLane::Shaddr => {
            if bit <= 3 {
                10
            } else if bit <= 18 {
                9
            } else {
                8
            }
        }
        McuDoutLane::Shwdata => {
            if bit <= 1 {
                8
            } else if bit <= 17 {
                7
            } else {
                6
            }
        }
        McuDoutLane::None => 12,
    }
}

/// `parse_after`: the number right after the first `marker`, -1 if none.
pub fn parse_after(s: &str, marker: &str) -> i32 {
    let Some(p) = s.find(marker) else { return -1 };
    let p = p + marker.len();
    if p < s.len() && digit_at(s.as_bytes(), p) {
        atoi(&s[p..])
    } else {
        -1
    }
}

/// `pack_mcu_edge`: bind MCU edge cells to their fixed bus lanes by name.
pub fn pack_mcu_edge(arch: &mut Arch) -> Result<()> {
    // The oracles below are the 48-pin package's. On QFN-32 the master port's
    // lanes come from the package's own table and route like any other net.
    if arch.ctx.env.get("AGRV2K_DEVICE") != Some("AGRV2KQ32") {
        guard_fabric_ahb_request_controls(&arch.ctx)?;
        guard_fabric_ahb_dynamic_payload(&arch.ctx)?;
    }
    let (mut nout, mut nin, mut nresp, mut nrequest, mut nslave, mut npinned) =
        (0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
    let mut typed_h25 = 0i32;
    let mut skipped_dout: Vec<String> = Vec::new();
    for ci in arch.ctx.cell_list() {
        let ctx = &arch.ctx;
        let name = ctx.cell_name(ci).to_string();
        let ty = ctx.cell(ci).ty;
        let bn: String;
        let mut is_slave_lane = false;
        let typed_intent = mcu_endpoint_intent(ctx, Some(ci));
        if typed_intent.malformed() {
            bail!(
                "agrv2k: typed MCU endpoint intent on '{}' is malformed: {}",
                name,
                typed_intent.error
            );
        }
        if typed_intent.present {
            typed_h25 += 1;
        }
        if ty == ids::MCU_DOUT {
            // An explicit (* keep, BEL="X10Y5_MCU_DOUT<n>" *) constraint wins.
            if ctx.cell(ci).attrs.contains_key(&ids::BEL) {
                npinned += 1;
                continue;
            }
            let lane;
            let mut k = parse_lane_suffix(&name, "hwdata");
            if k >= 0 {
                lane = slave_hwdata_bel_bit(k);
                if lane < 0 {
                    bail!(
                        "agrv2k: MCU_DOUT cell '{name}' requests slave_ahb_hwdata[{k}], valid range is 0..31"
                    );
                }
                is_slave_lane = true;
            } else if {
                k = parse_lane_suffix(&name, "haddr");
                k >= 0
            } {
                lane = slave_haddr_bel_bit(k);
                if lane < 0 {
                    bail!(
                        "agrv2k: MCU_DOUT cell '{name}' requests slave_ahb_haddr[{k}], valid range is 0..31"
                    );
                }
                is_slave_lane = true;
            } else if {
                k = parse_lane_suffix(&name, "h");
                k >= 0
            } {
                lane = hrdata_bel_bit(k);
                if lane < 0 {
                    bail!(
                        "agrv2k: MCU_DOUT cell '{name}' requests hrdata[{k}], valid range is 0..31"
                    );
                }
            } else {
                // FAIL CLOSED (G23). AGRV2K_ALLOW_UNBOUND_MCU_DOUT=1 restores
                // the old lenient path for workbench probes.
                if ctx.env.is_set("AGRV2K_ALLOW_UNBOUND_MCU_DOUT") {
                    skipped_dout.push(name);
                    continue;
                }
                bail!(
                    "agrv2k: MCU_DOUT cell '{name}' has no recognised boundary lane. Name it <..>h<k> for hrdata[k], <..>haddr<k> for slave_ahb_haddr[k], or <..>hwdata<k> for slave_ahb_hwdata[k] (k=0..31), or pin it with (* BEL=\"X10Y5_MCU_DOUT<n>\" *). Set AGRV2K_ALLOW_UNBOUND_MCU_DOUT=1 to fall back to the generic placer instead -- the lane will then NOT land on its vendor boundary bel."
                );
            }
            bn = format!("X10Y5_MCU_DOUT{lane}");
        } else if ty == ids::MCU_DIN {
            let mut lane = -1;
            if typed_intent.present {
                // The exact semantic tuple, not the instance name, owns this
                // one capability.
                lane = 69;
            } else {
                let hwbit = parse_after(&name, "hwdata");
                let habit = parse_after(&name, "haddr");
                if habit >= 0 {
                    lane = haddr_bel_bit(habit);
                } else if hwbit >= 0 {
                    lane = hwdata_bel_bit(hwbit);
                } else if name.contains("hwrite") {
                    lane = 21;
                } else if name.contains("htrans1") {
                    lane = 22;
                }
            }
            if lane < 0 {
                bail!("agrv2k: MCU_DIN cell '{name}' has no known AHB input lane");
            }
            bn = format!("X10Y5_MCU_DIN{lane}");
        } else if ty == ids::MCU_AHB_HREADY
            || ty == ids::MCU_AHB_HREADYOUT
            || ty == ids::MCU_AHB_HRESP
        {
            // Fabric-driven External-AHB response controls have one fixed typed
            // bel each; bind them during pack like the hrdata lanes.
            let mut tb = BelId::NONE;
            for (i, b) in ctx.dev.bels.iter().enumerate() {
                if b.ty == ty {
                    tb = BelId(i as u32);
                    break;
                }
            }
            if tb.is_none() {
                bail!(
                    "agrv2k: no bel of type '{}' for cell '{}' (built without MCU features?)",
                    ctx.s(ty),
                    name
                );
            }
            bn = ctx.bel_name(tb).to_string();
        } else if is_fabric_ahb_request_control(ctx, ci) {
            // Fabric-master request controls are also one-to-one typed hard
            // endpoints.
            let mut tb = BelId::NONE;
            let mut matches = 0;
            for (i, b) in ctx.dev.bels.iter().enumerate() {
                if b.ty == ty {
                    tb = BelId(i as u32);
                    matches += 1;
                }
            }
            if matches != 1 {
                bail!(
                    "agrv2k: expected one bel of type '{}' for request control '{}', got {}",
                    ctx.s(ty),
                    name,
                    matches
                );
            }
            bn = ctx.bel_name(tb).to_string();
        } else {
            continue;
        }
        let b = ctx.bel_by_name_str(&bn);
        if b.is_some() && arch.check_bel_avail(b) {
            arch.bind_bel(b, ci, Strength::Locked);
            if ty == ids::MCU_DOUT {
                if is_slave_lane {
                    nslave += 1;
                } else {
                    nout += 1;
                }
            } else if ty == ids::MCU_DIN || ty == ids::MCU_AHB_HREADY {
                nin += 1;
            } else if is_fabric_ahb_request_control(&arch.ctx, ci) {
                nrequest += 1;
            } else {
                nresp += 1;
            }
        } else {
            bail!("agrv2k: fixed MCU bus bel '{bn}' is unavailable for cell '{name}'");
        }
    }
    let log = &arch.ctx.log;
    if typed_h25 > 1 {
        bail!("agrv2k: duplicate typed HWDATA25 endpoint intents are forbidden");
    }
    if nout != 0 {
        log.info(format!(
            "agrv2k: bound {nout} MCU_DOUT exit cell(s) to hrdata lanes by name"
        ));
    }
    if nslave != 0 {
        log.info(format!(
            "agrv2k: bound {nslave} MCU_DOUT cell(s) to slave_ahb haddr/hwdata boundary lanes by name"
        ));
    }
    if npinned != 0 {
        log.info(format!(
            "agrv2k: {npinned} MCU_DOUT cell(s) carry an explicit BEL constraint"
        ));
    }
    if nin != 0 {
        log.info(format!(
            "agrv2k: bound {nin} MCU_DIN entry cell(s) to AHB lanes by name"
        ));
    }
    if typed_h25 != 0 {
        log.info("agrv2k: bound one typed HWDATA25 endpoint by semantic identity");
    }
    if nresp != 0 {
        log.info(format!(
            "agrv2k: bound {nresp} AHB response control cell(s) to typed bels"
        ));
    }
    if nrequest != 0 {
        log.info(format!(
            "agrv2k: bound {nrequest} fabric-master request control cell(s) to typed bels"
        ));
    }
    if !skipped_dout.is_empty() {
        log.warning(format!(
            "agrv2k: {} MCU_DOUT cell(s) left to the generic placer via AGRV2K_ALLOW_UNBOUND_MCU_DOUT -- these lanes do NOT land on their vendor boundary bels: {}",
            skipped_dout.len() as i32,
            skipped_dout.join(", ")
        ));
    }
    Ok(())
}

/// `pack_clk`: bind the one logical external clock owner to the dedicated
/// CLKIN BEL, only when it is an unplaced IOB `O` with no conflicting BEL
/// constraint.
pub fn pack_clk(arch: &mut Arch) {
    let ctx = &arch.ctx;
    if ctx.env.is_set("AGRV2K_NO_PACKCLK") {
        return;
    }
    let mut clk_nets: BTreeSet<NetIdx> = BTreeSet::new();
    for ci in ctx.cell_list() {
        let ty = ctx.cell(ci).ty;
        if ty == ids::GENERIC_SLICE {
            let requirement = shared_clock_requirement(ctx, Some(ci));
            if requirement.active() {
                clk_nets.insert(requirement.clock.expect("active requirement has a clock"));
            }
        } else if ty == ids::ALTA_BRAM9K {
            for pn in [ids::CLK0, ids::CLK1] {
                if let Some(net) = ctx.get_port(ci, pn) {
                    clk_nets.insert(net);
                }
            }
        }
    }
    // A later typed audit supplies the precise multi-owner diagnostic.
    if clk_nets.len() != 1 {
        return;
    }
    let owner = *clk_nets.iter().next().unwrap();
    let clkin = ctx.bel_by_name_str("CLKIN");
    if clkin.is_none() || !arch.check_bel_avail(clkin) {
        return;
    }
    let Some(drv) = ctx.net(owner).driver else {
        return;
    };
    let driver = ctx.cell(drv.cell);
    if driver.ty != ids::GENERIC_IOB || drv.port != ids::O || driver.bel.is_some() {
        return;
    }
    for key in [ids::BEL, ids::NEXTPNR_BEL] {
        if driver
            .attrs
            .get(&key)
            .is_some_and(|fixed| fixed.as_string() != "CLKIN")
        {
            return;
        }
    }
    arch.bind_bel(clkin, drv.cell, Strength::Locked);
    arch.ctx.log.info(format!(
        "agrv2k: bound typed external clock owner '{}' to CLKIN",
        arch.ctx.cell_name(drv.cell)
    ));
}

/// `pack_bram_trim`: disconnect a read-only BRAM port's don't-care write data
/// and an entirely unused Port B input surface.
pub fn pack_bram_trim(ctx: &mut Ctx) {
    for ci in ctx.cell_list() {
        if ctx.cell(ci).ty != ids::ALTA_BRAM9K {
            continue;
        }
        let mut drop: Vec<Id> = Vec::new();
        for port in ['A', 'B'] {
            let we_id = ctx.id(&format!("We{port}"));
            let we = ctx.get_port(ci, we_id);
            let read_only = we.is_none() || constant_slice_value(ctx, we) == 0;
            if !read_only {
                continue;
            }
            let prefix = format!("DataIn{port}");
            for (p, _) in ctx.cell(ci).ports.iter() {
                if ctx.s(*p).starts_with(&prefix) {
                    drop.push(*p);
                }
            }
        }
        // memory_libmap leaves the unused half of a single-port memory tied to
        // constants. If no Port-B output has a consumer and WeB is absent/zero,
        // the entire B input surface is a hardware don't-care.
        let mut port_b_read_used = false;
        for (p, port) in ctx.cell(ci).ports.iter() {
            let Some(net) = port.net else { continue };
            if !ctx.s(*p).starts_with("DataOutB[") {
                continue;
            }
            if !ctx.net(net).users.is_empty() {
                port_b_read_used = true;
                break;
            }
        }
        let we_b = ctx.get_port(ci, ids::WEB);
        let port_b_write_used = we_b.is_some() && constant_slice_value(ctx, we_b) != 0;
        if !port_b_read_used && !port_b_write_used {
            for (p, port) in ctx.cell(ci).ports.iter() {
                if port.dir != PortType::In || port.net.is_none() {
                    continue;
                }
                let name = ctx.s(*p);
                if name.starts_with("AddressB[")
                    || name.starts_with("DataInB[")
                    || name.starts_with("ByteEnB[")
                    || name == "WeB"
                    || name == "ReB"
                    || name == "Clk1"
                    || name == "ClkEn1"
                    || name == "AsyncReset1"
                {
                    drop.push(*p);
                }
            }
            ctx.log
                .info("agrv2k: unused BRAM Port B -> disconnected constant input surface");
        }
        drop.sort();
        drop.dedup();
        for &pn in &drop {
            ctx.disconnect_port(ci, pn);
        }
        if !drop.is_empty() {
            ctx.log.info(format!(
                "agrv2k: read-only BRAM port(s) -> disconnected {} don't-care DataIn pin(s)",
                drop.len() as i32
            ));
        }
    }
}

/// Whether some `<prefix>*` port of `ci` drives a net with users.
fn bram_read_used(ctx: &Ctx, ci: CellIdx, prefix: &str) -> bool {
    for (p, port) in ctx.cell(ci).ports.iter() {
        if ctx.s(*p).starts_with(prefix) && port.net.is_some_and(|n| !ctx.net(n).users.is_empty()) {
            return true;
        }
    }
    false
}

/// `pack_bram_localize_const`: hard-default, keep on the shared ground, or
/// give a private local constant slice to each constant BRAM input.
pub fn pack_bram_localize_const(ctx: &mut Ctx) -> Result<()> {
    guard_dynamic_bram_byteen(ctx)?;
    let hardconst = ctx.env.is_set("AGRV2K_BRAM_HARDCONST");
    // AGRV2K_BRAM_NARROW_WRITE: keep a padded upper DataIn lane that carries
    // a real (non-constant) driver instead of trimming it. Opt-in.
    let narrow_write_optin = ctx.env.is_set("AGRV2K_BRAM_NARROW_WRITE");
    // Kill switch for the board-proven x18 unconditional-write admission.
    let outreg_writethru_kill = ctx.env.is_set("AGRV2K_NO_BRAM_OUTREG_WRITETHRU");
    let mut names = PackedNameAllocator::new();
    let mut idx = 0;
    let (mut n, mut hard_n, mut local_n, mut routed_gnd_n) = (0i64, 0i64, 0i64, 0i64);
    let mut new_cells: Vec<CellIdx> = Vec::new();
    let mut new_nets: Vec<NetIdx> = Vec::new();
    let lut_k = ctx.dev.lut_k;
    for ci in ctx.cell_list() {
        if ctx.cell(ci).ty != ids::ALTA_BRAM9K {
            continue;
        }
        let mut pins: Vec<(Id, bool)> = Vec::new(); // (port, wants 1)
        let mut unused_data: Vec<Id> = Vec::new();
        let active_width = |ctx: &mut Ctx, port: char| {
            let key = ctx.id(&format!("PORT{port}_WIDTH"));
            let dwsel = ctx
                .cell(ci)
                .params
                .get(&key)
                .map_or(0, |p| p.as_int64() as i32);
            match dwsel {
                0 => 18,
                8 => 9,
                12 => 4,
                14 => 2,
                _ => 1,
            }
        };
        let active_a = active_width(ctx, 'A');
        let active_b = active_width(ctx, 'B');
        let suffix_bits = |width: i32| match width {
            18 => 4,
            9 => 3,
            4 => 2,
            2 => 1,
            _ => 0,
        };
        // A padded upper DataIn lane is a genuine width-padding don't-care only
        // when it carries no real data: a constant or a dangling net.
        let is_dontcare_data = |ctx: &Ctx, net: Option<NetIdx>| -> bool {
            match net {
                None => true,
                Some(n) => ctx.net(n).driver.is_none() || constant_slice_value(ctx, net) >= 0,
            }
        };
        for (p, port) in ctx.cell(ci).ports.iter() {
            if port.dir != PortType::In || port.net.is_none() {
                continue;
            }
            let pname = ctx.s(*p);
            let mut padded_a = scan_index(pname, "DataInA[").is_some_and(|d| d >= active_a);
            let mut padded_b = scan_index(pname, "DataInB[").is_some_and(|d| d >= active_b);
            if (padded_a || padded_b) && narrow_write_optin && !is_dontcare_data(ctx, port.net) {
                // Replicated narrow-write data for an address-selected upper
                // window: keep it so nextpnr routes it to the BRAM terminal.
                padded_a = false;
                padded_b = false;
            }
            if padded_a || padded_b {
                // Narrow BRAM modes physically ignore the padded upper data pins.
                unused_data.push(*p);
                continue;
            }
            // Only the actual driver truth establishes a constant value.
            let const_value = constant_slice_value(ctx, port.net);
            if const_value == 0 {
                pins.push((*p, false));
            } else if const_value == 1 {
                pins.push((*p, true));
            }
        }
        let port_b_read_used = bram_read_used(ctx, ci, "DataOutB[");
        // 2026-09-25: an unconditional x18 WeA/WeB on a BRAM whose own read
        // side is real is the board-proven bmd_rdw18_wt0/wt1 shape.
        let port_a_read_used = bram_read_used(ctx, ci, "DataOutA[");
        let bram_read_side_is_real = port_a_read_used || port_b_read_used;
        for &p in &unused_data {
            ctx.disconnect_port(ci, p);
        }
        if !unused_data.is_empty() {
            ctx.log.info(format!(
                "agrv2k: narrow BRAM A=x{} B=x{} -> disconnected {} padded DataIn pin(s)",
                active_a,
                active_b,
                unused_data.len() as i32
            ));
        }
        for &(pin, wants_one) in &pins {
            let pin_name = ctx.s(pin).to_string();
            let addr_a_bit = scan_index(&pin_name, "AddressA[");
            let addr_b_bit = scan_index(&pin_name, "AddressB[");
            let data_a_bit = scan_index(&pin_name, "DataInA[");
            let data_b_bit = scan_index(&pin_name, "DataInB[");
            let (addr_a, addr_b, data_a, data_b) = (
                addr_a_bit.is_some(),
                addr_b_bit.is_some(),
                data_a_bit.is_some(),
                data_b_bit.is_some(),
            );
            let default_high_suffix = wants_one
                && (addr_a_bit.is_some_and(|b| b < suffix_bits(active_a))
                    || addr_b_bit.is_some_and(|b| b < suffix_bits(active_b)));
            let default_high_data = wants_one
                && (data_a_bit.is_some_and(|b| b < active_a)
                    || data_b_bit.is_some_and(|b| b < active_b));
            let is_write_enable = pin_name.starts_with("WeA") || pin_name.starts_with("WeB");
            // Board-proven admission (2026-09-25), scoped to x18.
            let this_port_is_x18 = if pin_name.starts_with("WeA") {
                active_a == 18
            } else {
                active_b == 18
            };
            let unconditional_write_admitted = is_write_enable
                && wants_one
                && bram_read_side_is_real
                && this_port_is_x18
                && !outreg_writethru_kill;
            let characterized_control = (pin_name.starts_with("ReA")
                || pin_name.starts_with("ReB")
                || is_write_enable
                || pin_name.starts_with("ByteEnA")
                || pin_name.starts_with("ByteEnB")
                || pin_name.starts_with("ClkEn0")
                || pin_name.starts_with("ClkEn1"))
                && !unconditional_write_admitted;
            // A live Port-B address bus is a simultaneously routed tree; give
            // its zero lanes independent local drivers.
            let split_live_portb_address = port_b_read_used && addr_b_bit.is_some_and(|b| b >= 3);
            // A constant-HIGH We* is an unconditional write. Refuse instead of
            // guessing unless it is the board-proven x18 read-side-real shape.
            if hardconst && is_write_enable && wants_one {
                if unconditional_write_admitted {
                    ctx.log.warning(format!(
                        "agrv2k: BRAM pin '{pin_name}' is tied to a constant 1 (an unconditional write-enable), admitted because this x18 BRAM's own read side is real (DataOutA or DataOutB reaches a live consumer): routing it as a real per-pin driven constant instead of the ROM control-blob default. Board-proven shape: AG32-Docs tools/vendor_witness/designs_open/bmd_rdw18_wt0.v / bmd_rdw18_wt1.v (2026-09-25)."
                    ));
                } else {
                    bail!(
                        "agrv2k: BRAM pin '{pin_name}' is tied to a constant 1 (an unconditional write-enable). The generic control-blob path has no silicon-qualified write-enabled default for this shape, so silently dropping it would fold the image to the read-only ROM control blob. Route a dynamic write-enable signal, pair the write with a live Port-B read, add a real read on this port at x18, or use --qualified-bram-write."
                    );
                }
            }
            if hardconst
                && !wants_one
                && (addr_a || addr_b || data_a || data_b)
                && !split_live_portb_address
            {
                // Required inputs, not implicit zeroes: keep the shared ground
                // driver so one routed tree serves all remaining zero pins.
                routed_gnd_n += 1;
                n += 1;
                continue;
            }
            if hardconst
                && (!wants_one || characterized_control || default_high_suffix || default_high_data)
                && !split_live_portb_address
            {
                // The BRAM control/default blob supplies fixed Re/ByteEn/ClkEn
                // and the constant-one address suffixes / active HIGH DataIn
                // stay at the unselected HIGH default.
                ctx.disconnect_port(ci, pin);
                n += 1;
                hard_n += 1;
                continue;
            }
            let cn_id = names.cell(ctx, &format!("$BRAM_CONST_{idx}"));
            idx += 1;
            let cn = ctx.s(cn_id).to_string();
            let cc = create_generic_cell(ctx, ids::GENERIC_SLICE, &cn)?;
            let width = 1usize << lut_k;
            let init = if wants_one {
                // Property(Property::S1).extract(0, width, Property::S1): all ones.
                Property::from_string(&"1".repeat(width))
            } else {
                Property::int(0, width)
            };
            ctx.cell_mut(cc).params.insert(ids::INIT, init);
            let nn_name = names.net(ctx, &format!("{cn}_NET"));
            let nn = ctx.new_detached_net(nn_name);
            ctx.connect_port(cc, ids::F, nn);
            ctx.disconnect_port(ci, pin); // off the shared global constant net
            ctx.connect_port(ci, pin, nn); // onto this pin's private local constant
            new_cells.push(cc);
            new_nets.push(nn);
            n += 1;
            local_n += 1;
        }
    }
    for c in new_cells {
        ctx.attach_cell(c);
    }
    for nn in new_nets {
        ctx.attach_net(nn);
    }
    if routed_gnd_n != 0 {
        ctx.log.info(format!(
            "agrv2k: retained shared ground for {routed_gnd_n} required BRAM input(s)"
        ));
    }
    if n != 0 {
        if hardconst {
            ctx.log.info(format!(
                "agrv2k: hard-defaulted {hard_n} and localized {local_n} BRAM constant input(s)"
            ));
        } else {
            ctx.log.info(format!(
                "agrv2k: localized {local_n} BRAM constant input(s)"
            ));
        }
    }
    Ok(())
}

fn q32_x18_site_and_oscillator(ctx: &Ctx, ci: CellIdx) -> bool {
    ctx.env.get("AGRV2K_DEVICE") == Some("AGRV2KQ32")
        && matches!(ctx.env.get("AGRV2K_SYSCLK"), Some("10" | "20"))
        && ctx.env.get("AGRV2K_HSE") == Some("8")
        && !["AGRV2K_PIN_CLOCK0", "AGRV2K_Q32_PLL_OSC"]
            .iter()
            .any(|name| ctx.env.is_set(name))
        && if ctx.cell(ci).bel.is_some() {
            ctx.bel_name(ctx.cell(ci).bel) == "X13Y4_BRAM"
        } else {
            requested_bel(ctx, ci) == Some("X13Y4_BRAM")
        }
}

fn q32_x18_bus_profile(ctx: &Ctx, ci: CellIdx) -> bool {
    q32_x18_site_and_oscillator(ctx, ci) && !ctx.env.is_set("AGRV2K_CORE_DIVIDER")
}

fn q32_core_sdp18(ctx: &Ctx, ci: CellIdx) -> bool {
    // Both clock pins share the logical processor clock pin during packing.
    // The routed cell's core-domain tag selects the fabric core clock buffer at bitgen.
    let clock_pair = (
        ctx.env.get("AGRV2K_SYSCLK"),
        ctx.env.get("AGRV2K_TIMING_MHZ"),
        ctx.env.get("AGRV2K_CORE_DIVIDER"),
    );
    if !q32_x18_site_and_oscillator(ctx, ci)
        || !matches!(
            clock_pair,
            (Some("10"), Some("20"), Some("1")) | (Some("20"), Some("10"), Some("2"))
        )
        || !ctx
            .cell(ci)
            .attrs
            .get(&ids::AGRV2K_CLOCK_DOMAIN)
            .is_some_and(|domain| domain.is_string && domain.as_string() == "core")
    {
        return false;
    }
    full_word_b_writer(ctx, ci)
}

fn full_word_b_writer(ctx: &Ctx, ci: CellIdx) -> bool {
    // Only the single full-word B writer with a separate A reader has
    // been qualified on the core and pin clocks. Other styles share the tag.
    let fixed = |name: &str, expected: i32| {
        constant_slice_value(
            ctx,
            ctx.find_id(name).and_then(|port| ctx.get_port(ci, port)),
        ) == expected
    };
    fixed("WeA", 0) && fixed("ByteEnB[0]", 1) && fixed("ByteEnB[1]", 1)
}

fn is_mcu_bus_clock(ctx: &Ctx, net: Option<NetIdx>) -> bool {
    net.and_then(|n| ctx.net(n).driver)
        .is_some_and(|d| ctx.s(ctx.cell(d.cell).ty) == "MCU_BUS_CLOCK" && d.port == ids::CLK)
}

// Direct MCU-fed x18 ingress has a retained silicon-negative masked-write
// image. Only the separately qualified registered-ingress profile is admitted.
fn registered_mask18(ctx: &Ctx, ci: CellIdx) -> bool {
    if !q32_x18_bus_profile(ctx, ci) {
        return false;
    }
    let cell = ctx.cell(ci);
    if cell
        .params
        .iter()
        .find(|(k, _)| ctx.s(**k) == "INIT_VAL")
        .is_some_and(|(_, v)| {
            let unspecified_or_zero = v.str.bytes().all(|b| matches!(b, b'0' | b'x'));
            let known_full_bank = v.str.len() == 9216 && v.is_fully_def();
            v.is_string || !(unspecified_or_zero || known_full_bank)
        })
    {
        return false;
    }
    for (name, expected) in [
        ("PORTA_WIDTH", 0),
        ("PORTB_WIDTH", 0),
        ("CLKMODE", 0),
        ("PORTA_OUTREG", 0),
        ("PORTA_WRITETHRU", 0),
        ("PORTA_CLKIN_EN", 0),
        ("PORTA_CLKOUT_EN", 0),
        ("PORTA_RSTIN_EN", 0),
        ("PORTA_RSTOUT_EN", 0),
        ("PACKEDMODE", 0),
    ] {
        if cell
            .params
            .iter()
            .find(|(k, _)| ctx.s(**k) == name)
            .is_some_and(|(_, v)| v.is_string || !v.is_fully_def() || v.as_int64() != expected)
        {
            return false;
        }
    }
    let signal = |name: &str| {
        cell.ports
            .iter()
            .find(|(p, _)| ctx.s(**p) == name)
            .and_then(|(_, p)| p.net)
    };
    let Some(clock) = signal("Clk0") else {
        return false;
    };
    for (name, expected) in [("ClkEn0", 1), ("ReA", 1)] {
        if constant_slice_value(ctx, signal(name)) != expected {
            return false;
        }
    }
    let writes_b = signal("WeB").is_some_and(|n| constant_slice_value(ctx, Some(n)) < 0);
    if writes_b {
        // A is read-only. The native B clock enables and both byte lanes
        // have independent storage checks in the same-clock X13Y4 probe.
        if !is_mcu_bus_clock(ctx, Some(clock))
            || signal("Clk1") != Some(clock)
            || [
                ("ClkEn1", 1),
                ("WeA", 0),
                ("ReB", 0),
                ("ByteEnA[0]", 1),
                ("ByteEnA[1]", 1),
            ]
            .iter()
            .any(|(name, value)| constant_slice_value(ctx, signal(name)) != *value)
        {
            return false;
        }
        for (name, expected) in [
            ("PORTB_CLKIN_EN", 1),
            ("PORTB_CLKOUT_EN", 1),
            ("PORTB_OUTREG", 0),
            ("PORTB_WRITETHRU", 0),
            ("PORTB_RSTIN_EN", 0),
            ("PORTB_RSTOUT_EN", 0),
        ] {
            if !cell
                .params
                .iter()
                .find(|(k, _)| ctx.s(**k) == name)
                .map_or(expected == 0, |(_, v)| {
                    !v.is_string && v.is_fully_def() && v.as_int64() == expected
                })
            {
                return false;
            }
        }
    } else if ["Clk1", "ClkEn1", "WeB"]
        .iter()
        .any(|name| signal(name).is_some() && constant_slice_value(ctx, signal(name)) != 0)
    {
        return false;
    }
    if cell.ports.iter().any(|(p, port)| {
        let name = ctx.s(*p);
        let unused_input = if writes_b {
            name.starts_with("DataInA[")
        } else {
            name.starts_with("ByteEnB[")
                || name.starts_with("DataInB[")
                || name.starts_with("AddressB[")
        };
        (name.starts_with("DataOutB[") && port.net.is_some_and(|n| !ctx.net(n).users.is_empty()))
            || (unused_input && port.net.is_some() && constant_slice_value(ctx, port.net) < 0)
    }) {
        return false;
    }
    fn staged(ctx: &Ctx, net: Option<NetIdx>, clock: NetIdx, depth: usize) -> bool {
        if constant_slice_value(ctx, net) >= 0 {
            return true;
        }
        let Some(driver) = net.and_then(|n| ctx.net(n).driver) else {
            return false;
        };
        let c = ctx.cell(driver.cell);
        if c.ty != ids::GENERIC_SLICE {
            return false;
        }
        if driver.port == ids::Q {
            return int_or_default(&c.params, ids::FF_USED, 0) == 1
                && ctx.get_port(driver.cell, ids::CLK) == Some(clock);
        }
        // memory_libmap combines the staged lane mask with the staged write
        // strobe and ORs those two enables. No MCU/combinational leaf is legal.
        if depth == 0 || driver.port != ids::F || int_or_default(&c.params, ids::FF_USED, 0) != 0 {
            return false;
        }
        let inputs: Vec<_> = c
            .ports
            .values()
            .filter(|p| p.dir == PortType::In && p.net.is_some())
            .collect();
        !inputs.is_empty() && inputs.iter().all(|p| staged(ctx, p.net, clock, depth - 1))
    }
    let inputs: &[(&str, usize)] = if writes_b {
        &[("DataInB", 18), ("AddressB", 13), ("AddressA", 13)]
    } else {
        &[("DataInA", 18), ("AddressA", 13)]
    };
    for &(prefix, count) in inputs {
        for bit in 0..count {
            let net = signal(&format!("{prefix}[{bit}]"));
            if staged(ctx, net, clock, 0) {
                continue;
            }
            // Synthesis may add a dedicated identity presentation for a
            // BRAM pin which shares its source register with another user.
            let Some(d) = net.and_then(|n| ctx.net(n).driver) else {
                return false;
            };
            let c = ctx.cell(d.cell);
            if d.port != ids::F
                || c.ty != ids::GENERIC_SLICE
                || int_or_default(&c.params, ids::FF_USED, 0) != 0
                || int_or_default(&c.params, ids::K, 0) != 4
                || int_or_default(&c.params, ids::INIT, 0) != 0xaaaa
                || !staged(ctx, ctx.get_port(d.cell, ids::I0), clock, 0)
            {
                return false;
            }
        }
    }
    let controls = if writes_b {
        ["WeB", "ByteEnB[0]", "ByteEnB[1]"]
    } else {
        ["WeA", "ByteEnA[0]", "ByteEnA[1]"]
    };
    controls
        .iter()
        .all(|name| staged(ctx, signal(name), clock, 2))
}

fn guard_dynamic_bram_byteen(ctx: &Ctx) -> Result<()> {
    if ctx.env.is_set("AGRV2K_RESEARCH_UNSAFE") {
        return Ok(());
    }
    for ci in ctx.cell_list() {
        if ctx.cell(ci).ty != ids::ALTA_BRAM9K {
            continue;
        }
        if registered_mask18(ctx, ci) {
            continue;
        }
        for (&pin, port) in ctx.cell(ci).ports.iter() {
            let name = ctx.s(pin);
            if (name.starts_with("ByteEnA[") || name.starts_with("ByteEnB["))
                && port.net.is_some()
                && constant_slice_value(ctx, port.net) < 0
            {
                bail!(
                    "dynamic BRAM byte-enable {}.{} requires the qualified Q32 X13Y4 10 or 20 MHz registered-ingress x18 profile; direct MCU ingress failed lane preservation; use full-word writes or --research-unsafe for an explicitly unqualified experiment",
                    ctx.cell_name(ci),
                    name
                );
            }
        }
    }
    Ok(())
}

/// `assigned_or_requested_bram_bel`: the bound or requested BRAM BEL, `NONE`
/// for an unconstrained BRAM.
pub fn assigned_or_requested_bram_bel(ctx: &Ctx, bram: CellIdx) -> Result<BelId> {
    let b = ctx.cell(bram);
    if b.bel.is_some() {
        if ctx.dev.bel(b.bel).ty != ids::ALTA_BRAM9K {
            bail!(
                "agrv2k: BRAM '{}' is bound to a non-BRAM BEL",
                ctx.cell_name(bram)
            );
        }
        return Ok(b.bel);
    }
    let Some(requested) = b.attrs.get(&ids::BEL) else {
        return Ok(BelId::NONE);
    };
    let name = requested.as_string();
    for (i, bel) in ctx.dev.bels.iter().enumerate() {
        if ctx.s(bel.name) == name && bel.ty == ids::ALTA_BRAM9K {
            return Ok(BelId(i as u32));
        }
    }
    bail!(
        "agrv2k: invalid requested BRAM BEL '{}' on '{}'",
        name,
        ctx.cell_name(bram)
    );
}

/// Resolve array ownership before any ingress or egress placement. All packer
/// passes must refer to the same physical RAM rather than a per-pass default.
pub fn pack_bram_sites(arch: &mut Arch) -> Result<()> {
    let ctx = &arch.ctx;
    for ci in ctx.cell_list() {
        if ctx.cell(ci).ty != ids::ALTA_BRAM9K
            || !ctx.cell(ci).attrs.keys().any(|&k| {
                matches!(
                    ctx.s(k),
                    "agrv2k_common_clock_x18" | crate::clockbram::split::STYLE
                )
            })
        {
            continue;
        }
        let clock = ctx.get_port(ci, ids::CLK0);
        let processor = (q32_x18_bus_profile(ctx, ci) || q32_core_sdp18(ctx, ci))
            && is_mcu_bus_clock(ctx, clock);
        let external = ctx.env.get("AGRV2K_PIN_CLOCK0") == Some("1")
            && ctx.env.get("AGRV2K_DEVICE") == Some("AGRV2KQ32")
            && requested_bel(ctx, ci)
                .and_then(|bel| {
                    crate::validate::clock_resources::bram_site(
                        bel,
                        crate::validate::clock_resources::BramSites::env(&ctx.env),
                    )
                })
                .is_some()
            && clock.and_then(|net| ctx.net(net).driver).is_some_and(|d| {
                ctx.s(ctx.cell(d.cell).ty) == crate::clockbram::pin_entry::CELL
                    && d.port == ids::CLK
            })
            && full_word_b_writer(ctx, ci);
        if !(processor || external) || clock != ctx.get_port(ci, ids::CLK1) {
            bail!(
                "x18 port profiles require Q32 HSE8 and either X13Y4_BRAM on a qualified 10 or 20 MHz clock or an external PIN21 profile. The separate core clock and PIN21 support a full-word B writer and A reader"
            );
        }
    }
    if !arch.ctx.env.is_set("AGRV2K_BRAM_MULTISITE") {
        // Single-array Q32 builds already route against Y4 by default in the
        // ingress passes. Make that ownership visible to egress passes too,
        // before dependent slice placement. Otherwise output bridging skips
        // an unconstrained RAM and the placer can strand its readout cone.
        if arch.ctx.env.get("AGRV2K_DEVICE") == Some("AGRV2KQ32") {
            // Choosing a site must not admit an unqualified dynamic-mask
            // design that was missing an explicit placement constraint.
            guard_dynamic_bram_byteen(&arch.ctx)?;
            let rams: Vec<_> = arch
                .ctx
                .cell_list()
                .into_iter()
                .filter(|&c| arch.ctx.cell(c).ty == ids::ALTA_BRAM9K)
                .collect();
            if let [ram] = rams.as_slice()
                && assigned_or_requested_bram_bel(&arch.ctx, *ram)?.is_none()
            {
                let bel = arch.ctx.bel_by_name_str("X13Y4_BRAM");
                if bel.is_none() {
                    bail!("agrv2k: single-array Q32 placement requires X13Y4_BRAM");
                }
                arch.ctx
                    .cell_mut(*ram)
                    .attrs
                    .insert(ids::BEL, Property::string("X13Y4_BRAM"));
                arch.ctx
                    .log
                    .info("agrv2k: selected X13Y4_BRAM before single-array dependent placement");
            }
        }
        return Ok(());
    }
    let mut rams: Vec<_> = arch
        .ctx
        .cell_list()
        .into_iter()
        .filter(|&c| arch.ctx.cell(c).ty == ids::ALTA_BRAM9K)
        .collect();
    rams.sort_by_key(|&c| arch.ctx.cell_name(c).to_string());
    if rams.len() > 2 {
        bail!("agrv2k: only two RAM arrays are qualified at Y4/Y3");
    }
    let mut occupied = BTreeSet::new();
    let mut selected = Vec::new();
    for &ram in &rams {
        let bel = assigned_or_requested_bram_bel(&arch.ctx, ram)?;
        if bel.is_some() {
            if crate::validate::clock_resources::bram_site(
                arch.ctx.bel_name(bel),
                crate::validate::clock_resources::BramSites::Pair,
            )
            .is_none()
            {
                bail!("agrv2k: only RAM arrays Y4/Y3 are qualified");
            }
            if !occupied.insert(bel) {
                bail!(
                    "agrv2k: two RAMs request the same physical array {}",
                    arch.ctx.bel_name(bel)
                );
            }
            selected.push((ram, bel));
        }
    }
    for ram in rams {
        if selected.iter().any(|(r, _)| *r == ram) {
            continue;
        }
        // Y4 and Y3 have independent full-depth source read evidence. Keep
        // the partially characterized arrays last in this research allocator.
        let bel = [4, 3]
            .into_iter()
            .map(|y| arch.ctx.bel_by_name_str(&format!("X13Y{y}_BRAM")))
            .find(|b| b.is_some() && !occupied.contains(b))
            .ok_or_else(|| {
                anyhow::anyhow!("agrv2k: design requires more than four physical RAM arrays")
            })?;
        occupied.insert(bel);
        selected.push((ram, bel));
    }
    for (ram, bel) in selected {
        if arch.ctx.cell(ram).bel.is_none() {
            let name = arch.ctx.bel_name(bel).to_string();
            arch.ctx
                .cell_mut(ram)
                .attrs
                .insert(ids::BEL, Property::string(name));
            // The ordinary placer owns the actual binding. Binding here as
            // well would make its BEL-constraint import bind the cell twice.
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
struct PinCandidate {
    score: i32,
    bel: BelId,
}

#[derive(Clone, Debug)]
struct PinItem {
    port: Id,
    drv: CellIdx,
    candidates: Vec<PinCandidate>,
    address_a_bit: i32,
    address_b_bit: i32,
    data_a_bit: i32,
    write_a: bool,
    clken1: bool,
}

/// `Loc()`: nextpnr's default location is (-1, -1, -1).
const LOC_NONE: Loc = Loc::new(-1, -1, -1);

/// The conflict-free dual-port SERV slot assignment of Port-A address sources.
const PORTA_ADDR_SOURCE: [Loc; 13] = [
    LOC_NONE,
    LOC_NONE,
    LOC_NONE,
    Loc::new(14, 4, 1),
    Loc::new(14, 4, 0),
    Loc::new(14, 4, 9),
    Loc::new(14, 4, 8),
    Loc::new(14, 10, 0),
    Loc::new(14, 10, 8),
    Loc::new(14, 4, 13),
    Loc::new(14, 4, 4),
    LOC_NONE,
    LOC_NONE,
];
/// The conflict-free dual-port SERV slot assignment of Port-B address sources.
const PORTB_ADDR_SOURCE: [Loc; 13] = [
    Loc::new(14, 10, 6),
    Loc::new(14, 10, 9),
    Loc::new(14, 4, 12),
    Loc::new(14, 4, 2),
    Loc::new(14, 4, 7),
    Loc::new(14, 4, 6),
    Loc::new(14, 4, 3),
    Loc::new(14, 10, 4),
    Loc::new(14, 10, 15),
    Loc::new(14, 4, 10),
    Loc::new(14, 4, 11),
    Loc::new(14, 4, 14),
    Loc::new(14, 4, 15),
];
const PORTA_OMUX_SEL: [i32; 13] = [-1, -1, -1, 2, 2, 2, 2, 0, 2, 2, 2, 2, -1];
const PORTB_OMUX_SEL: [i32; 13] = [2, 2, 2, 2, 2, 2, 2, 0, 0, 2, 2, 2, 2];

/// The augmenting-path step of `pack_bram_pin_drivers`' bipartite matching.
fn bram_pin_match(
    ctx: &Ctx,
    items: &[PinItem],
    ii: usize,
    seen: &mut HashSet<String>,
    owner: &mut HashMap<String, usize>,
    chosen: &mut [i32],
) -> bool {
    for (ci, cand) in items[ii].candidates.iter().enumerate() {
        let bn = ctx.bel_name(cand.bel).to_string();
        if !seen.insert(bn.clone()) {
            continue;
        }
        let prior = owner.get(&bn).copied();
        if prior.is_none() || bram_pin_match(ctx, items, prior.unwrap(), seen, owner, chosen) {
            owner.insert(bn, ii);
            chosen[ii] = ci as i32;
            return true;
        }
    }
    false
}

/// `pack_bram_pin_drivers`: bind dynamic BRAM-input driver slices to slots
/// whose output reaches the target pin in the loaded graph, solved as one
/// matching.
pub fn pack_bram_pin_drivers(arch: &mut Arch) -> Result<()> {
    if !arch.ctx.env.is_set("AGRV2K_BRAM_PINPACK") {
        return Ok(());
    }
    let experimental_site_read_paths = arch.ctx.env.is_set("AGRV2K_BRAM_SITE_READ_PATHS");
    let mut items: Vec<PinItem> = Vec::new();
    {
        let ctx = &arch.ctx;
        for bram in ctx.cell_list() {
            if ctx.cell(bram).ty != ids::ALTA_BRAM9K {
                continue;
            }
            let mut bram_bel = assigned_or_requested_bram_bel(ctx, bram)?;
            if bram_bel.is_none() {
                bram_bel = ctx.bel_by_name_str("X13Y4_BRAM");
            }
            if bram_bel.is_none() {
                continue;
            }
            let bloc = ctx.bel_location(bram_bel);
            for (pid, port) in ctx.cell(bram).ports.iter() {
                let pid = *pid;
                let Some(net) = port.net else { continue };
                if port.dir != PortType::In {
                    continue;
                }
                let Some(net_driver) = ctx.net(net).driver else {
                    continue;
                };
                let drv = net_driver.cell;
                let dc = ctx.cell(drv);
                if dc.ty != ids::GENERIC_SLICE || dc.bel.is_some() {
                    continue;
                }
                if pid == ids::CLK0 || pid == ids::CLK1 {
                    continue;
                }
                let target = ctx.bel_pin_wire_checked(bram_bel, pid)?;
                if target.is_none() {
                    continue;
                }
                let mut reach: HashSet<WireId> = HashSet::new();
                let mut q: Vec<WireId> = Vec::new();
                let mut entry_tiles: HashSet<i32> = HashSet::new();
                reach.insert(target);
                q.push(target);
                let mut h = 0;
                while h < q.len() {
                    let dst = q[h];
                    for &pip in ctx.dev.pips_uphill(dst) {
                        let src = ctx.dev.pip(pip).src;
                        let mut ss = Scan::new(ctx.wire_name(src));
                        let s_xy = ss.lit("X").and_then(|_| ss.int()).and_then(|x| {
                            ss.lit("Y")?;
                            Some((x, ss.int()?))
                        });
                        let mut ds = Scan::new(ctx.wire_name(dst));
                        let d_xy = ds.lit("X").and_then(|_| ds.int()).and_then(|x| {
                            ds.lit("Y")?;
                            Some((x, ds.int()?))
                        });
                        if let (Some((sx, sy)), Some((dx, dy))) = (s_xy, d_xy)
                            && dx == bloc.x
                            && dy == bloc.y
                            && (sx != bloc.x || sy != bloc.y)
                        {
                            entry_tiles.insert((sx << 16) ^ (sy & 0xffff));
                        }
                        if reach.insert(src) {
                            q.push(src);
                        }
                    }
                    h += 1;
                }
                // One vendor image routes the SERV-like x2 Port-A write address,
                // mixed Port-B read address and dynamic ClkEn1 simultaneously;
                // use its conflict-free dual-port slot assignment.
                let pname = ctx.s(pid);
                let address_a_bit = scan_index(pname, "AddressA[").unwrap_or(-1);
                let exact_porta =
                    scan_index(pname, "AddressA[").is_some() && (3..=10).contains(&address_a_bit);
                let address_b_bit = scan_index(pname, "AddressB[").unwrap_or(-1);
                let exact_portb =
                    scan_index(pname, "AddressB[").is_some() && (0..13).contains(&address_b_bit);
                let data_a_bit = scan_index(pname, "DataInA[").unwrap_or(-1);
                let exact_data_a =
                    scan_index(pname, "DataInA[").is_some() && (0..=1).contains(&data_a_bit);
                let exact_write_a = pid == ids::WEA;
                let exact_clken1 = pid == ids::CLKEN1;
                // A proven combinational zero is one shared placement variable.
                let init = dc.params.get(&ids::INIT);
                let ff = dc.params.get(&ids::FF_USED);
                let constant_zero = net_driver.port == ids::F
                    && init.is_some_and(|i| i.is_fully_def() && i.size() > 0 && !i.as_bool())
                    && ff.is_some_and(|f| f.is_fully_def() && f.as_int64() == 0);
                // Keep ordinary F presentation for constants.
                let mut item = PinItem {
                    port: pid,
                    drv,
                    candidates: Vec::new(),
                    address_a_bit: if exact_porta && !constant_zero {
                        address_a_bit
                    } else {
                        -1
                    },
                    address_b_bit: if exact_portb && !constant_zero {
                        address_b_bit
                    } else {
                        -1
                    },
                    data_a_bit: if exact_data_a && !constant_zero {
                        data_a_bit
                    } else {
                        -1
                    },
                    write_a: exact_write_a,
                    clken1: exact_clken1,
                };
                // Single-source, single-consumer nets can use the normal
                // output bridge planner. For shared outputs or several
                // RAM inputs, match the slice against both fixed ends.
                let mut ram_inputs = Vec::new();
                if ctx.env.is_set("AGRV2K_PIN_RAM_SITES") {
                    let mut shared = false;
                    for (&pin, input) in dc.ports.iter() {
                        if input.dir != PortType::In {
                            continue;
                        }
                        let Some(net) = input.net else { continue };
                        let Some(driver) = ctx.net(net).driver else {
                            continue;
                        };
                        if ctx.cell(driver.cell).ty != ids::ALTA_BRAM9K {
                            continue;
                        }
                        let source = assigned_or_requested_bram_bel(ctx, driver.cell)?;
                        if source.is_none() {
                            continue;
                        }
                        let wire = ctx.bel_pin_wire_checked(source, driver.port)?;
                        if wire.is_some() {
                            shared |= ctx.net(net).users.len() > 1;
                            ram_inputs.push((pin, wire));
                        }
                    }
                    if !shared && ram_inputs.len() == 1 {
                        ram_inputs.clear();
                    }
                }
                let ram_inputs: Vec<_> = ram_inputs
                    .into_iter()
                    .map(|(pin, wire)| (pin, arch.reachable_from(wire)))
                    .collect();
                let requested = dc.attrs.get(&ids::BEL);
                for bi in 0..ctx.dev.bels.len() {
                    let b = BelId(bi as u32);
                    if ctx.dev.bel(b).ty != ids::GENERIC_SLICE || !arch.check_bel_avail(b) {
                        continue;
                    }
                    if requested.is_some_and(|r| ctx.bel_name(b) != r.as_string()) {
                        continue;
                    }
                    let ow = ctx.bel_pin_wire_checked(b, net_driver.port)?;
                    if ow.is_none() || !reach.contains(&ow) {
                        continue;
                    }
                    if ram_inputs.iter().any(|(pin, reachable)| {
                        let target = ctx.dev.bel_pin_wire(b, *pin);
                        target.is_none() || !reachable.contains(&(target.0 as i32))
                    }) {
                        continue;
                    }
                    let loc = ctx.bel_location(b);
                    let serv_bram = bloc == Loc::new(13, 4, 0);
                    if exact_porta
                        && !constant_zero
                        && serv_bram
                        && loc != PORTA_ADDR_SOURCE[address_a_bit as usize]
                    {
                        continue;
                    }
                    if exact_portb
                        && !constant_zero
                        && serv_bram
                        && loc != PORTB_ADDR_SOURCE[address_b_bit as usize]
                    {
                        continue;
                    }
                    // The qualified dependent SERV store proves these Q-output
                    // footprints together: DataInA[0] = X14Y4_SLICE4,
                    // DataInA[1] = X14Y4_SLICE13, WeA = X15Y4_SLICE0. Prefer the
                    // retained tuple without making it a legality constraint.
                    let serv_data_a_source = [Loc::new(14, 4, 4), Loc::new(14, 4, 13)];
                    let nonpreferred_data_slot = exact_data_a
                        && !constant_zero
                        && serv_bram
                        && loc != serv_data_a_source[data_a_bit as usize];
                    let experimental_control = experimental_site_read_paths
                        && dc.attrs.contains_key(&ids::AGRV2K_ROUTE_THROUGH);
                    if exact_write_a
                        && !experimental_control
                        && serv_bram
                        && loc != Loc::new(15, 4, 0)
                    {
                        continue;
                    }
                    if exact_clken1 && serv_bram && loc != Loc::new(14, 4, 5) {
                        continue;
                    }
                    let d = (loc.x - bloc.x).abs() + (loc.y - bloc.y).abs();
                    let tk = (loc.x << 16) ^ (loc.y & 0xffff);
                    let mut score =
                        (if entry_tiles.contains(&tk) { 0 } else { 10000 }) + d * 100 + loc.z;
                    if nonpreferred_data_slot {
                        score += 100000;
                    }
                    item.candidates.push(PinCandidate { score, bel: b });
                }
                item.candidates.sort_by_key(|c| c.score);
                if item.candidates.is_empty() {
                    ctx.log.event(crate::log::Event::UnreachableBramPin);
                    ctx.log.warning(format!(
                        "agrv2k: no gated-graph slice output reaches dynamic BRAM pin {} (driver '{}')",
                        ctx.s(pid),
                        ctx.cell_name(drv)
                    ));
                }
                // One packed slice output feeding several BRAM terminals is one
                // placement variable: intersect its candidate sets.
                match items.iter_mut().find(|x| x.drv == drv) {
                    None => items.push(item),
                    Some(prior) => {
                        let allowed: HashSet<BelId> =
                            item.candidates.iter().map(|c| c.bel).collect();
                        prior.candidates.retain(|c| allowed.contains(&c.bel));
                        if item.address_b_bit >= 0 {
                            prior.address_b_bit = item.address_b_bit;
                        }
                        if item.address_a_bit >= 0 {
                            prior.address_a_bit = item.address_a_bit;
                        }
                        if item.data_a_bit >= 0 {
                            prior.data_a_bit = item.data_a_bit;
                        }
                        prior.write_a = prior.write_a || item.write_a;
                        prior.clken1 = prior.clken1 || item.clken1;
                        if prior.candidates.is_empty() {
                            bail!(
                                "agrv2k: shared BRAM driver '{}' has no BEL reaching all of its terminals",
                                ctx.cell_name(drv)
                            );
                        }
                    }
                }
            }
        }
    }
    // Keep the original assignment whenever it leaves room for the output
    // bridges. On a B write the input pins and narrow A output corridors
    // can need the same site. Reserve egress and rematch only on conflict.
    let assign = |ctx: &Ctx, items: &[PinItem]| {
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&i| items[i].candidates.len());
        let mut chosen = vec![-1; items.len()];
        let mut owner = HashMap::new();
        for ii in order {
            bram_pin_match(ctx, items, ii, &mut HashSet::new(), &mut owner, &mut chosen);
        }
        chosen
    };
    let mut chosen = assign(&arch.ctx, &items);
    // A permanent high WeB is a live writer too. Reserve the narrow A
    // output bridges before binding B input drivers that can use other BELs.
    if arch.ctx.cell_list().into_iter().any(|ci| {
        arch.ctx.cell(ci).ty == ids::ALTA_BRAM9K
            && bram_read_used(&arch.ctx, ci, "DataOutA[")
            && arch
                .ctx
                .get_port(ci, ids::WEB)
                .is_some_and(|net| constant_slice_value(&arch.ctx, Some(net)) != 0)
    }) {
        let (sites, drivers) = items
            .iter()
            .zip(&chosen)
            .filter_map(|(item, &index)| {
                let candidate = item.candidates.get(usize::try_from(index).ok()?)?;
                Some((candidate.bel, item.drv))
            })
            .unzip();
        if arch
            .plan_bram_output_reach_bridges(&sites, &drivers)
            .is_err()
        {
            arch.pack_bram_output_reach_bridges()?;
            for item in &mut items {
                item.candidates.retain(|c| arch.check_bel_avail(c.bel));
            }
            chosen = assign(&arch.ctx, &items);
        }
    }
    let mut bound = 0;
    for (ii, item) in items.iter().enumerate() {
        if chosen[ii] < 0 {
            arch.ctx.log.warning(format!(
                "agrv2k: no simultaneous BEL assignment for dynamic BRAM pin {}",
                arch.ctx.s(item.port)
            ));
            continue;
        }
        let b = item.candidates[chosen[ii] as usize].bel;
        let drv = item.drv;
        let attrs = &mut arch.ctx.cell_mut(drv).attrs;
        attrs.insert(ids::AGRV2K_BRAM_PINPACKED, Property::from(1));
        let address_b_bit = item.address_b_bit;
        let address_a_bit = item.address_a_bit;
        if (3..=10).contains(&address_a_bit) {
            attrs.insert(
                ids::AGRV2K_OMUX_SEL,
                Property::from(PORTA_OMUX_SEL[address_a_bit as usize] as i64),
            );
        }
        if (0..13).contains(&address_b_bit) {
            attrs.insert(
                ids::AGRV2K_OMUX_SEL,
                Property::from(PORTB_OMUX_SEL[address_b_bit as usize] as i64),
            );
        }
        if item.clken1 {
            attrs.insert(ids::AGRV2K_OMUX_SEL, Property::from(2));
        }
        arch.bind_bel(b, drv, Strength::Locked);
        // The requested BEL was consumed by this packer; leaving it would make
        // generic constraint placement bind the same cell a second time.
        arch.ctx.cell_mut(drv).attrs.remove(&ids::BEL);
        bound += 1;
        let ctx = &arch.ctx;
        let q_used =
            ctx.cell(drv).ports.contains_key(&ids::Q) && ctx.get_port(drv, ids::Q).is_some();
        ctx.log.info(format!(
            "agrv2k: BRAM-pin packed {} driver '{}'.{} (FF_USED={}) -> {}",
            ctx.s(item.port),
            ctx.cell_name(drv),
            if q_used { "Q" } else { "F" },
            int_or_default(&ctx.cell(drv).params, ids::FF_USED, 0),
            ctx.bel_name(b)
        ));
    }
    arch.ctx.log.info(format!(
        "agrv2k: BRAM-pin packed {bound} dynamic input driver(s)"
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Device;
    use crate::id::Interner;

    #[test]
    fn single_array_site_is_visible_before_dependent_placement() {
        let mut names = Interner::default();
        let mut dev = Device::default();
        for y in [4, 3] {
            dev.add_bel(
                names.intern(&format!("X13Y{y}_BRAM")),
                ids::ALTA_BRAM9K,
                Loc::new(13, y, 0),
                false,
                false,
            );
        }
        let mut ctx = Ctx::new(names, dev);
        ctx.env = crate::env::Env::from_vars([("AGRV2K_DEVICE".into(), "AGRV2KQ32".into())]);
        let name = ctx.id("ram");
        let ram = ctx.create_cell(name, ids::ALTA_BRAM9K);
        let mut arch = Arch {
            ctx,
            ua: super::super::Ua::new(String::new()),
        };
        pack_bram_sites(&mut arch).unwrap();
        assert_eq!(
            arch.ctx.cell(ram).attrs.get(&ids::BEL).unwrap().as_string(),
            "X13Y4_BRAM"
        );
        // Attribute ownership only: the ordinary placer imports the constraint.
        assert!(arch.ctx.cell(ram).bel.is_none());
        arch.ctx
            .cell_mut(ram)
            .attrs
            .insert(ids::BEL, Property::string("X13Y3_BRAM"));
        pack_bram_sites(&mut arch).unwrap();
        assert_eq!(
            arch.ctx.cell(ram).attrs.get(&ids::BEL).unwrap().as_string(),
            "X13Y3_BRAM"
        );
        arch.ctx.cell_mut(ram).attrs.remove(&ids::BEL);
        let name = arch.ctx.id("second");
        arch.ctx.create_cell(name, ids::ALTA_BRAM9K);
        pack_bram_sites(&mut arch).unwrap();
        assert!(!arch.ctx.cell(ram).attrs.contains_key(&ids::BEL));
    }

    #[test]
    fn registered_mask18_checks_complete_ingress_and_scope() {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        ctx.dev.lut_k = 4;
        let profile_env = || {
            crate::env::Env::from_vars([
                ("AGRV2K_DEVICE".into(), "AGRV2KQ32".into()),
                ("AGRV2K_SYSCLK".into(), "10".into()),
                ("AGRV2K_HSE".into(), "8".into()),
            ])
        };
        ctx.env = profile_env();
        let name = ctx.id("ram");
        let ram = ctx.create_cell(name, ids::ALTA_BRAM9K);
        ctx.cell_mut(ram)
            .attrs
            .insert(ids::BEL, Property::string("X13Y4_BRAM"));
        let clock_name = ctx.id("clock");
        let clock = ctx.create_net(clock_name);
        let q = slice_driving(&mut ctx, "reg", ids::Q, "staged", &[(ids::FF_USED, 1)], "");
        let ff = ctx.net(q).driver.unwrap().cell;
        ctx.add_input(ff, ids::CLK);
        ctx.connect_port(ff, ids::CLK, clock);
        let zero = slice_driving(
            &mut ctx,
            "zero",
            ids::F,
            "zero_net",
            &[(ids::FF_USED, 0), (ids::K, 4)],
            "",
        );
        let z = ctx.net(zero).driver.unwrap().cell;
        ctx.cell_mut(z)
            .params
            .insert(ids::INIT, Property::int(0, 16));
        let one = slice_driving(
            &mut ctx,
            "one",
            ids::F,
            "one_net",
            &[(ids::FF_USED, 0), (ids::K, 4)],
            "",
        );
        let o = ctx.net(one).driver.unwrap().cell;
        ctx.cell_mut(o)
            .params
            .insert(ids::INIT, Property::int(65535, 16));
        let mut inputs = vec![
            ("Clk0".into(), clock),
            ("ClkEn0".into(), one),
            ("ReA".into(), one),
            ("Clk1".into(), zero),
            ("ClkEn1".into(), zero),
            ("WeB".into(), zero),
            ("WeA".into(), q),
            ("ByteEnA[0]".into(), q),
            ("ByteEnA[1]".into(), q),
        ];
        for (prefix, count) in [("DataInA", 18), ("AddressA", 13)] {
            for bit in 0..count {
                inputs.push((format!("{prefix}[{bit}]"), q));
            }
        }
        for (name, net) in &inputs {
            let pin = ctx.id(name);
            ctx.add_input(ram, pin);
            ctx.connect_port(ram, pin, *net);
        }
        assert!(registered_mask18(&ctx, ram));
        guard_dynamic_bram_byteen(&ctx).unwrap();
        let bel_name = ctx.id("X13Y4_BRAM");
        let bel = ctx
            .dev
            .add_bel(bel_name, ids::ALTA_BRAM9K, Loc::new(13, 4, 0), false, false);
        ctx.cell_mut(ram).bel = bel;
        ctx.cell_mut(ram).attrs.remove(&ids::BEL);
        assert!(registered_mask18(&ctx, ram));
        ctx.cell_mut(ram).bel = BelId::NONE;
        ctx.cell_mut(ram)
            .attrs
            .insert(ids::BEL, Property::string("X13Y4_BRAM"));
        let identity = slice_driving(
            &mut ctx,
            "identity",
            ids::F,
            "presented",
            &[(ids::K, 4), (ids::FF_USED, 0)],
            "",
        );
        let buf = ctx.net(identity).driver.unwrap().cell;
        ctx.cell_mut(buf)
            .params
            .insert(ids::INIT, Property::int(0xaaaa, 16));
        for (pin, net) in [
            (ids::I0, q),
            (ids::I1, zero),
            (ids::I2, zero),
            (ids::I3, zero),
        ] {
            ctx.add_input(buf, pin);
            ctx.connect_port(buf, pin, net);
        }
        let address = ctx.id("AddressA[4]");
        ctx.disconnect_port(ram, address);
        ctx.connect_port(ram, address, identity);
        assert!(registered_mask18(&ctx, ram));
        for pin in [ids::I1, ids::I2, ids::I3] {
            ctx.disconnect_port(buf, pin);
        }
        // INIT=0xaaaa is independent of these inputs; constant cofactoring
        // disconnects them before BRAM admission in real inferred designs.
        assert!(registered_mask18(&ctx, ram));
        ctx.cell_mut(buf)
            .params
            .insert(ids::INIT, Property::int(0xcccc, 16));
        assert!(!registered_mask18(&ctx, ram));
        ctx.cell_mut(buf)
            .params
            .insert(ids::INIT, Property::int(0xaaaa, 16));
        ctx.disconnect_port(ram, address);
        ctx.connect_port(ram, address, q);
        // Every data/address/control pin is required; a combinational source
        // or a different register clock must not inherit the profile.
        for (name, _) in &inputs {
            let pin = ctx.id(name);
            let prior = ctx.get_port(ram, pin).unwrap();
            ctx.disconnect_port(ram, pin);
            if !["Clk1", "ClkEn1", "WeB"].contains(&name.as_str()) {
                assert!(!registered_mask18(&ctx, ram), "{name}");
            }
            ctx.connect_port(ram, pin, prior);
        }
        ctx.disconnect_port(ff, ids::CLK);
        assert!(!registered_mask18(&ctx, ram));
        ctx.connect_port(ff, ids::CLK, clock);
        ctx.cell_mut(ff)
            .params
            .insert(ids::FF_USED, Property::from(0));
        assert!(!registered_mask18(&ctx, ram));
        ctx.cell_mut(ff)
            .params
            .insert(ids::FF_USED, Property::from(1));
        for name in [
            "PORTA_WIDTH",
            "CLKMODE",
            "PORTA_WRITETHRU",
            "PACKEDMODE",
            "INIT_VAL",
        ] {
            let id = ctx.id(name);
            ctx.cell_mut(ram).params.insert(id, Property::from(1));
            assert!(!registered_mask18(&ctx, ram));
            ctx.cell_mut(ram).params.remove(&id);
        }
        let init_id = ctx.id("INIT_VAL");
        for (bits, expected) in [
            ("01".repeat(4608), true),
            (format!("1{}", "x".repeat(9215)), false),
            ("1".repeat(9215), false),
        ] {
            ctx.cell_mut(ram)
                .params
                .insert(init_id, Property::from_string(&bits));
            assert_eq!(registered_mask18(&ctx, ram), expected);
        }
        ctx.cell_mut(ram).params.remove(&init_id);
        for (rate, expected) in [("20", true), ("40", false)] {
            ctx.env = crate::env::Env::from_vars([
                ("AGRV2K_DEVICE".into(), "AGRV2KQ32".into()),
                ("AGRV2K_HSE".into(), "8".into()),
                ("AGRV2K_SYSCLK".into(), rate.into()),
            ]);
            assert_eq!(registered_mask18(&ctx, ram), expected);
        }
        ctx.env = profile_env();
        ctx.cell_mut(ram)
            .attrs
            .insert(ids::BEL, Property::string("X13Y3_BRAM"));
        assert!(!registered_mask18(&ctx, ram));
    }

    #[test]
    fn dynamic_bram_byteen_requires_research_override() {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        ctx.dev.lut_k = 4;
        let name = ctx.id("memory");
        let bram = ctx.create_cell(name, ids::ALTA_BRAM9K);
        for pin_name in ["ByteEnA[0]", "ByteEnA[1]", "ByteEnB[0]", "ByteEnB[1]"] {
            let pin = ctx.id(pin_name);
            ctx.add_input(bram, pin);
            let net = slice_driving(
                &mut ctx,
                &format!("source_{pin_name}"),
                ids::F,
                &format!("enable_{pin_name}"),
                &[(ids::K, 4), (ids::FF_USED, 0)],
                "",
            );
            ctx.connect_port(bram, pin, net);
            assert!(
                guard_dynamic_bram_byteen(&ctx)
                    .unwrap_err()
                    .to_string()
                    .contains(pin_name)
            );
            let driver = ctx.net(net).driver.unwrap().cell;
            ctx.env = crate::env::Env::from_vars([("AGRV2K_RESEARCH_UNSAFE".into(), "1".into())]);
            guard_dynamic_bram_byteen(&ctx).unwrap();
            ctx.env = crate::env::Env::default();
            ctx.cell_mut(driver)
                .params
                .insert(ids::INIT, Property::int(0, 16));
            guard_dynamic_bram_byteen(&ctx).unwrap();
            ctx.cell_mut(driver)
                .params
                .insert(ids::INIT, Property::int(65535, 16));
            guard_dynamic_bram_byteen(&ctx).unwrap();
            ctx.disconnect_port(bram, pin);
            ctx.disconnect_port(driver, ids::F);
            ctx.erase_net(ctx.net(net).name);
            let name = ctx.cell(driver).name;
            ctx.erase_cell(name);
        }
    }

    #[test]
    fn lane_suffix_is_exact_trailing_token() {
        assert_eq!(parse_lane_suffix("mcu_h3", "h"), 3);
        assert_eq!(parse_lane_suffix("haddr31", "haddr"), 31);
        assert_eq!(parse_lane_suffix("u_hwdata7", "hwdata"), 7);
        assert_eq!(parse_lane_suffix("top.sub/u_hwdata12", "hwdata"), 12);
        assert_eq!(parse_lane_suffix("eth3", "h"), -1);
        assert_eq!(parse_lane_suffix("out0", "h"), -1);
        assert_eq!(parse_lane_suffix("arch2", "h"), -1);
        assert_eq!(parse_lane_suffix("mcu_h", "h"), -1);
        assert_eq!(parse_lane_suffix("h3.x", "h"), -1);
        let mut bit = 0;
        assert_eq!(mcu_dout_lane("bus.hwdata5", &mut bit), McuDoutLane::Shwdata);
        assert_eq!(bit, 5);
        assert_eq!(mcu_dout_lane("bus_haddr29", &mut bit), McuDoutLane::Shaddr);
        assert_eq!(bit, 29);
        assert_eq!(mcu_dout_lane("mcu_h0", &mut bit), McuDoutLane::Hrdata);
        assert_eq!(bit, 0);
        assert_eq!(mcu_dout_lane("bram_ch0_dout", &mut bit), McuDoutLane::None);
        assert_eq!(bit, -1);
    }

    #[test]
    fn lane_bel_bits() {
        assert_eq!(
            (
                hrdata_bel_bit(0),
                hrdata_bel_bit(9),
                hrdata_bel_bit(10),
                hrdata_bel_bit(31)
            ),
            (10, 19, 23, 44)
        );
        assert_eq!(hrdata_bel_bit(32), -1);
        assert_eq!(
            (
                hwdata_bel_bit(0),
                hwdata_bel_bit(1),
                hwdata_bel_bit(31),
                hwdata_bel_bit(-1)
            ),
            (20, 45, 75, -1)
        );
        assert_eq!(
            (
                haddr_bel_bit(0),
                haddr_bel_bit(1),
                haddr_bel_bit(2),
                haddr_bel_bit(27)
            ),
            (112, 113, 76, 101)
        );
        assert_eq!(
            (haddr_bel_bit(28), haddr_bel_bit(31), haddr_bel_bit(32)),
            (114, 117, -1)
        );
        assert_eq!(
            (
                slave_haddr_bel_bit(0),
                slave_haddr_bel_bit(31),
                slave_haddr_bel_bit(32)
            ),
            (176, 207, -1)
        );
        assert_eq!(
            (slave_hwdata_bel_bit(0), slave_hwdata_bel_bit(31)),
            (208, 239)
        );
    }

    #[test]
    fn exit_rows_and_name_parsers() {
        assert_eq!(mcu_dout_exit_row(McuDoutLane::Hrdata, 12), 12);
        assert_eq!(mcu_dout_exit_row(McuDoutLane::Hrdata, 13), 11);
        assert_eq!(mcu_dout_exit_row(McuDoutLane::Shaddr, 3), 10);
        assert_eq!(mcu_dout_exit_row(McuDoutLane::Shaddr, 18), 9);
        assert_eq!(mcu_dout_exit_row(McuDoutLane::Shaddr, 19), 8);
        assert_eq!(mcu_dout_exit_row(McuDoutLane::Shwdata, 1), 8);
        assert_eq!(mcu_dout_exit_row(McuDoutLane::Shwdata, 17), 7);
        assert_eq!(mcu_dout_exit_row(McuDoutLane::Shwdata, 18), 6);
        assert_eq!(mcu_dout_exit_row(McuDoutLane::None, 0), 12);
        assert_eq!(parse_after("din_hwdata12_x", "hwdata"), 12);
        assert_eq!(parse_after("din_hwdata", "hwdata"), -1);
        assert_eq!(parse_after("din_hwdatax", "hwdata"), -1);
        assert_eq!(parse_hk("eth3_mcu_h5"), 3);
        assert_eq!(parse_hk("none"), -1);
    }

    fn slice_driving(
        ctx: &mut Ctx,
        name: &str,
        port: Id,
        net: &str,
        params: &[(Id, i64)],
        bel: &str,
    ) -> NetIdx {
        let n = ctx.id(name);
        let c = ctx.create_cell(n, ids::GENERIC_SLICE);
        ctx.add_output(c, port);
        for &(k, v) in params {
            ctx.cell_mut(c).params.insert(k, Property::from(v));
        }
        ctx.cell_mut(c)
            .attrs
            .insert(ids::BEL, Property::string(bel));
        let nn = ctx.id(net);
        let net = ctx.create_net(nn);
        ctx.connect_port(c, port, net);
        net
    }

    #[test]
    fn safe_low_requires_pinned_zero_slice() {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        let good = slice_driving(
            &mut ctx,
            "z",
            ids::F,
            "z_net",
            &[(ids::INIT, 0), (ids::FF_USED, 0)],
            "X14Y12_SLICE0",
        );
        let moved = slice_driving(
            &mut ctx,
            "m",
            ids::F,
            "m_net",
            &[(ids::INIT, 0)],
            "X14Y12_SLICE1",
        );
        let one = slice_driving(
            &mut ctx,
            "o",
            ids::F,
            "o_net",
            &[(ids::INIT, 1)],
            "X14Y12_SLICE0",
        );
        let noinit = slice_driving(&mut ctx, "n", ids::F, "n_net", &[], "X14Y12_SLICE0");
        assert!(is_exact_fabric_ahb_safe_low(&ctx, Some(good)));
        assert!(!is_exact_fabric_ahb_safe_low(&ctx, Some(moved)));
        assert!(!is_exact_fabric_ahb_safe_low(&ctx, Some(one)));
        assert!(!is_exact_fabric_ahb_safe_low(&ctx, Some(noinit)));
        assert!(!is_exact_fabric_ahb_safe_low(&ctx, None));
        let reg = slice_driving(
            &mut ctx,
            "r",
            ids::Q,
            "r_net",
            &[(ids::FF_USED, 1)],
            "X18Y9_SLICE15",
        );
        assert!(is_exact_fabric_ahb_haddr2_register(&ctx, Some(reg)));
        assert!(!is_exact_fabric_ahb_haddr2_register(&ctx, Some(good)));
    }

    #[test]
    fn payload_safe_low_shares_one_source() {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        let mk = |ctx: &mut Ctx, name: &str, bel: &str| {
            let n = ctx.id(name);
            let c = ctx.create_cell(n, ids::AGRV2K_DUAL_LUT_CONST);
            ctx.add_output(c, ids::F0);
            ctx.add_output(c, ids::F2);
            ctx.cell_mut(c).params.insert(ids::VALUE, Property::from(0));
            ctx.cell_mut(c)
                .attrs
                .insert(ids::BEL, Property::string(bel));
            let (a, b) = (ctx.id(&format!("{name}_f0")), ctx.id(&format!("{name}_f2")));
            let (a, b) = (ctx.create_net(a), ctx.create_net(b));
            ctx.connect_port(c, ids::F0, a);
            ctx.connect_port(c, ids::F2, b);
            (c, a, b)
        };
        let (c, f0, f2) = mk(&mut ctx, "k", "X14Y12_DUAL_SLICE0");
        let (_, g0, _) = mk(&mut ctx, "k2", "X14Y12_DUAL_SLICE0");
        let (_, bad, _) = mk(&mut ctx, "k3", "X14Y11_DUAL_SLICE0");
        let mut source = None;
        assert!(is_exact_fabric_ahb_payload_safe_low(
            &ctx,
            Some(f0),
            &mut source
        ));
        assert_eq!(source, Some(c));
        assert!(is_exact_fabric_ahb_payload_safe_low(
            &ctx,
            Some(f2),
            &mut source
        ));
        assert!(!is_exact_fabric_ahb_payload_safe_low(
            &ctx,
            Some(g0),
            &mut source
        ));
        let mut fresh = None;
        assert!(!is_exact_fabric_ahb_payload_safe_low(
            &ctx,
            Some(bad),
            &mut fresh
        ));
        assert_eq!(fresh, None);
    }

    #[test]
    fn request_controls_without_cells_pass() {
        let ctx = Ctx::new(Interner::default(), Device::default());
        guard_fabric_ahb_request_controls(&ctx).unwrap();
        guard_fabric_ahb_dynamic_payload(&ctx).unwrap();
    }
}
