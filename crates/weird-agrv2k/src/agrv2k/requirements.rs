//! `agrv2k.cc` lines 480-2145: the typed design-side requirements (shared
//! clock and control, native IOB endpoints, the MCU endpoint, registered
//! inputs and direct-D sites), relative clusters, and the register-lifting
//! helpers of the packer.

use super::cell_timing::LUT_INPUTS;
use crate::ctx::{CellIdx, Ctx, NetIdx};
use crate::device::{BelId, Loc, PortType};
use crate::generic_cells::{int_or_default, is_ff};
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::{BTreeMap, BTreeSet};

// ---- Shared clock ----

/// Whether a registered slice consumes the tile's shared clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SharedClockState {
    #[default]
    #[allow(missing_docs)]
    Inactive,
    #[allow(missing_docs)]
    Active,
    #[allow(missing_docs)]
    MalformedMissingPort,
    #[allow(missing_docs)]
    MalformedUnboundPort,
}

/// Physical register domain after merging logical clock nets for routing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RegisterDomain {
    /// Ordinary system clock or the primary external clock.
    #[default]
    Primary,
    /// Core clock or the second clock of a pin-clock design.
    Core,
    /// System clock alongside two independent pin clocks.
    System,
}

impl RegisterDomain {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Primary => "",
            Self::Core => " (cores' line)",
            Self::System => " (system clock)",
        }
    }
}

/// A registered slice's one shared clock control: `FF_USED` and the `CLK` net.
#[derive(Clone, Copy, Debug, Default)]
pub struct SharedClockRequirement {
    #[allow(missing_docs)]
    pub state: SharedClockState,
    #[allow(missing_docs)]
    pub cell: Option<CellIdx>,
    #[allow(missing_docs)]
    pub clock: Option<NetIdx>,
    /// Only registers in the same domain may share a tile.
    pub domain: RegisterDomain,
}

impl SharedClockRequirement {
    #[allow(missing_docs)]
    pub fn active(&self) -> bool {
        self.state == SharedClockState::Active
    }
    #[allow(missing_docs)]
    pub fn malformed(&self) -> bool {
        matches!(
            self.state,
            SharedClockState::MalformedMissingPort | SharedClockState::MalformedUnboundPort
        )
    }
    #[allow(missing_docs)]
    pub fn malformed_reason(&self) -> &'static str {
        assert!(self.malformed());
        if self.state == SharedClockState::MalformedMissingPort {
            "missing CLK port"
        } else {
            "CLK port has no bound net"
        }
    }
}

/// `shared_clock_requirement`.
pub fn shared_clock_requirement(ctx: &Ctx, cell: Option<CellIdx>) -> SharedClockRequirement {
    let inactive = |state| SharedClockRequirement {
        state,
        cell,
        ..Default::default()
    };
    let Some(c) = cell else {
        return inactive(SharedClockState::Inactive);
    };
    let ci = ctx.cell(c);
    if ci.ty != ids::GENERIC_SLICE || int_or_default(&ci.params, ids::FF_USED, 0) == 0 {
        return inactive(SharedClockState::Inactive);
    }
    let Some(clock) = ci.ports.get(&ids::CLK) else {
        return inactive(SharedClockState::MalformedMissingPort);
    };
    let Some(net) = clock.net else {
        return inactive(SharedClockState::MalformedUnboundPort);
    };
    SharedClockRequirement {
        state: SharedClockState::Active,
        cell,
        clock: Some(net),
        domain: register_domain(ctx, c),
    }
}

/// `shared_clock_requirements_compatible`.
pub fn shared_clock_requirements_compatible(
    a: &SharedClockRequirement,
    b: &SharedClockRequirement,
) -> bool {
    assert!(!a.malformed() && !b.malformed());
    !a.active() || !b.active() || (a.clock == b.clock && a.domain == b.domain)
}

/// `require_cluster_shared_clock_compatibility`: every tile of a relative
/// cluster has one shared clock.
pub fn require_cluster_shared_clock_compatibility(
    ctx: &Ctx,
    members: &[(CellIdx, Loc)],
) -> Result<()> {
    let mut per_tile: BTreeMap<(i32, i32), SharedClockRequirement> = BTreeMap::new();
    for &(cell, loc) in members {
        let requirement = shared_clock_requirement(ctx, Some(cell));
        if requirement.malformed() {
            bail!(
                "agrv2k: relative cluster rejects malformed active registered slice '{}' at tile offset X{}Y{}: {}",
                ctx.name_of_cell(requirement.cell),
                loc.x,
                loc.y,
                requirement.malformed_reason()
            );
        }
        if !requirement.active() {
            continue;
        }
        let tile = (loc.x, loc.y);
        let Some(prior) = per_tile.get(&tile) else {
            per_tile.insert(tile, requirement);
            continue;
        };
        if !shared_clock_requirements_compatible(prior, &requirement) {
            bail!(
                "agrv2k: relative cluster has incompatible shared CLOCK requirements at tile offset X{}Y{}: '{}' uses net '{}', while '{}' uses net '{}'",
                tile.0,
                tile.1,
                ctx.name_of_cell(prior.cell),
                ctx.name_of_net(prior.clock),
                ctx.name_of_cell(requirement.cell),
                ctx.name_of_net(requirement.clock)
            );
        }
    }
    Ok(())
}

// ---- Shared control ----

/// `shared_control_mode_attr`.
pub fn shared_control_mode_attr() -> Id {
    ids::AGRV2K_SHARED_CONTROL_MODE
}

/// The `AGRV2K_SHARED_CONTROL_MODE` protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SharedControlMode {
    #[default]
    #[allow(missing_docs)]
    None,
    #[allow(missing_docs)]
    AsyncClearPosZero,
    #[allow(missing_docs)]
    ClockEnablePos,
    #[allow(missing_docs)]
    Unknown,
    #[allow(missing_docs)]
    Malformed,
}

/// Spellings of [`SharedControlMode`], in order.
pub const SHARED_CONTROL_MODE_TOKENS: [&str; 5] = [
    "NONE",
    "ASYNC_CLEAR_POS_ZERO",
    "CLOCK_ENABLE_POS",
    "UNKNOWN",
    "MALFORMED",
];

/// `clock_enable_net_attr`: the enable net's name, carried on a packed slice.
pub fn clock_enable_net_attr() -> Id {
    ids::AGRV2K_CLOCK_ENABLE_NET
}

/// `async_clear_net_attr`: the async-clear net's name, carried on a packed slice.
pub fn async_clear_net_attr() -> Id {
    ids::AGRV2K_ASYNC_CLEAR_NET
}

/// Every frontend control port name.
pub const SHARED_CONTROL_PORT_TOKENS: [&str; 10] = [
    "ARST", "R", "ASET", "SET", "CE", "EN", "SRST", "SCLR", "SLOAD", "ALOAD",
];

/// Polarity of a shared control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SharedControlPolarity {
    #[default]
    #[allow(missing_docs)]
    Inactive,
    #[allow(missing_docs)]
    Positive,
}

/// Mode, polarity, reset value and control net of a register, kept together.
#[derive(Clone, Debug)]
pub struct SharedControlRequirement {
    #[allow(missing_docs)]
    pub mode: SharedControlMode,
    #[allow(missing_docs)]
    pub polarity: SharedControlPolarity,
    #[allow(missing_docs)]
    pub clear_value: i32,
    #[allow(missing_docs)]
    pub control: Option<NetIdx>,
    #[allow(missing_docs)]
    pub error: String,
    /// `async_clear_admitted()` when this was derived (C++ reads it in `active()`).
    pub async_clear_admitted: bool,
}

impl Default for SharedControlRequirement {
    fn default() -> Self {
        SharedControlRequirement {
            mode: SharedControlMode::None,
            polarity: SharedControlPolarity::Inactive,
            clear_value: -1,
            control: None,
            error: String::new(),
            async_clear_admitted: false,
        }
    }
}

impl SharedControlRequirement {
    /// A physical shared control this flow refuses: async clear without its
    /// admission switch. An admitted clock enable is never active.
    pub fn active(&self) -> bool {
        self.mode == SharedControlMode::AsyncClearPosZero && !self.async_clear_admitted
    }
    #[allow(missing_docs)]
    pub fn clock_enable(&self) -> bool {
        self.mode == SharedControlMode::ClockEnablePos
    }
    #[allow(missing_docs)]
    pub fn async_clear(&self) -> bool {
        self.mode == SharedControlMode::AsyncClearPosZero
    }
    #[allow(missing_docs)]
    pub fn malformed(&self) -> bool {
        !self.error.is_empty()
    }
}

/// `parse_shared_control_mode`.
pub fn parse_shared_control_mode(token: &str) -> SharedControlMode {
    use SharedControlMode::*;
    [None, AsyncClearPosZero, ClockEnablePos, Unknown, Malformed]
        .into_iter()
        .zip(SHARED_CONTROL_MODE_TOKENS)
        .find(|&(_, t)| t == token)
        .map_or(Unknown, |(m, _)| m)
}

/// `string_starts_with`.
pub fn string_starts_with(value: &str, prefix: &str) -> bool {
    value.starts_with(prefix)
}

fn has_port(ctx: &Ctx, c: CellIdx, name: &str) -> bool {
    ctx.find_id(name)
        .is_some_and(|id| ctx.cell(c).ports.contains_key(&id))
}

/// `shared_control_requirement`.
pub fn shared_control_requirement(ctx: &Ctx, cell: Option<CellIdx>) -> SharedControlRequirement {
    let mut result = SharedControlRequirement {
        async_clear_admitted: ctx.async_clear_admitted(),
        ..Default::default()
    };
    let Some(c) = cell else {
        return result;
    };
    let ci = ctx.cell(c);
    let cell_type = ctx.s(ci.ty);
    let generic_slice = ci.ty == ids::GENERIC_SLICE;
    let raw_async_clear = cell_type == "$_DFF_PP0_";
    let enable_register = ci.ty == ids::DFFE;
    let frontend_register = raw_async_clear || enable_register || ci.ty == ids::DFF;
    if !generic_slice && !frontend_register {
        return result;
    }

    if let Some(mode) = ci.attrs.get(&shared_control_mode_attr()) {
        result.mode = parse_shared_control_mode(mode.as_string());
        if result.mode == SharedControlMode::Unknown {
            result.error = format!(
                "unknown AGRV2K_SHARED_CONTROL_MODE token '{}'",
                mode.as_string()
            );
            return result;
        }
        if result.mode == SharedControlMode::Malformed {
            result.error = "explicit MALFORMED AGRV2K_SHARED_CONTROL_MODE".into();
            return result;
        }
    }

    let expected_port = if raw_async_clear { "R" } else { "ARST" };
    macro_rules! reject {
        ($($arg:tt)*) => {{
            result.error = format!($($arg)*);
            return result;
        }};
    }

    if result.mode == SharedControlMode::ClockEnablePos {
        // Admitted only behind the flag; without it the cell is malformed, so
        // it cannot reach placement by any path.
        if !ctx.shared_control_enable_admitted() {
            reject!("CLOCK_ENABLE_POS requires AGRV2K_SHARED_CONTROL_ENABLE");
        }
        if !enable_register && !generic_slice {
            reject!(
                "CLOCK_ENABLE_POS requires a DFFE frontend cell or a packed GENERIC_SLICE, not '{cell_type}'"
            );
        }
        for port in SHARED_CONTROL_PORT_TOKENS {
            if port != "EN" && has_port(ctx, c, port) {
                reject!("unsupported or combined control port {port}");
            }
        }
        if generic_slice {
            // Post-pack: EN was lifted onto the tile control cell, leaving the
            // net's name behind.
            if ci
                .params
                .get(&ids::FF_USED)
                .is_none_or(|p| p.as_int64() as i32 != 1)
            {
                reject!("CLOCK_ENABLE_POS requires FF_USED=1");
            }
            if !ci.attrs.contains_key(&clock_enable_net_attr()) {
                reject!("CLOCK_ENABLE_POS slice has no recorded enable net");
            }
            result.polarity = SharedControlPolarity::Positive;
            return result;
        }
        let Some(enable) = ci.ports.get(&ids::EN) else {
            reject!("CLOCK_ENABLE_POS requires an EN control port");
        };
        let Some(net) = enable.net else {
            reject!("EN control port has no bound net");
        };
        result.polarity = SharedControlPolarity::Positive;
        result.control = Some(net);
        return result;
    }

    if result.mode == SharedControlMode::None {
        for port in SHARED_CONTROL_PORT_TOKENS {
            if has_port(ctx, c, port) {
                reject!("NONE attribute disagrees with present {port} control port");
            }
        }
        return result;
    }

    if !generic_slice && !raw_async_clear {
        reject!(
            "ASYNC_CLEAR_POS_ZERO requires exact $_DFF_PP0_ frontend form or a packed GENERIC_SLICE"
        );
    }

    if generic_slice {
        // Post-pack: R/ARST was lifted onto the tile control cell.
        if ci
            .params
            .get(&ids::FF_USED)
            .is_none_or(|p| p.as_int64() as i32 != 1)
        {
            reject!("ASYNC_CLEAR_POS_ZERO requires FF_USED=1");
        }
        for port in SHARED_CONTROL_PORT_TOKENS {
            if has_port(ctx, c, port) {
                reject!("unsupported or combined control port {port}");
            }
        }
        if !ci.attrs.contains_key(&async_clear_net_attr()) {
            reject!("ASYNC_CLEAR_POS_ZERO slice has no recorded async-clear net");
        }
        result.polarity = SharedControlPolarity::Positive;
        result.clear_value = 0;
        return result;
    }

    // The exact $_DFF_PP0_ frontend shape, before packing lifts anything.
    for port in SHARED_CONTROL_PORT_TOKENS {
        if port != expected_port && has_port(ctx, c, port) {
            reject!("unsupported or combined control port {port}");
        }
    }
    let control = ctx.find_id(expected_port).and_then(|id| ci.ports.get(&id));
    let Some(control) = control else {
        reject!("ASYNC_CLEAR_POS_ZERO requires a {expected_port} control port");
    };
    let Some(net) = control.net else {
        reject!("{expected_port} control port has no bound net");
    };
    result.polarity = SharedControlPolarity::Positive;
    result.clear_value = 0;
    result.control = Some(net);
    result
}

/// `unsupported_shared_control_diagnostic`.
pub fn unsupported_shared_control_diagnostic() -> &'static str {
    "unsupported physical shared control ASYNC_CLEAR_POS_ZERO (positive polarity, clear value 0): control graph, selector codewords, and HIL qualification are absent"
}

/// `shared_control_cell_admitted`.
pub fn shared_control_cell_admitted(
    ctx: &Ctx,
    cell: CellIdx,
    bel: BelId,
    explain_invalid: bool,
) -> bool {
    let requirement = shared_control_requirement(ctx, Some(cell));
    if requirement.malformed() {
        if explain_invalid {
            ctx.log.info(format!(
                "agrv2k validity: shared-control cell '{}' at {} is malformed: {}",
                ctx.cell_name(cell),
                ctx.bel_name(bel),
                requirement.error
            ));
        }
        return false;
    }
    if !requirement.active() {
        return true;
    }
    if explain_invalid {
        ctx.log.info(format!(
            "agrv2k validity: cell '{}' at {} has {}",
            ctx.cell_name(cell),
            ctx.bel_name(bel),
            unsupported_shared_control_diagnostic()
        ));
    }
    false
}

/// `native_clock_enable_tile_compatible`: native enables isolate a tile; the
/// mixed opt-in admits one enable group beside ordinary state.
pub fn native_clock_enable_tile_compatible(
    ctx: &Ctx,
    candidate: CellIdx,
    bel: BelId,
    explain_invalid: bool,
) -> bool {
    if !ctx.shared_control_enable_admitted() {
        return true;
    }
    let loc = ctx.bel_location(bel);
    let cand = ctx.cell(candidate);
    let candidate_control = cand.ty == ids::AGRV2K_TILE_CONTROL && (loc.z == 16 || loc.z == 17);
    if cand.ty == ids::AGRV2K_TILE_CONTROL && loc.z == 17 && !ctx.dual_native_control_enabled() {
        return false;
    }
    let candidate_ff =
        cand.ty == ids::GENERIC_SLICE && int_or_default(&cand.params, ids::FF_USED, 0) != 0;
    if !candidate_control && !candidate_ff {
        return true; // combinational slices do not consume a native clock-enable line.
    }

    let enable_group = |c: CellIdx| -> String {
        ctx.cell(c)
            .attrs
            .get(&clock_enable_net_attr())
            .map_or_else(String::new, |p| p.as_string().to_string())
    };
    let reject = |reason: &str, other: Option<CellIdx>| {
        if explain_invalid {
            ctx.log.info(format!(
                "agrv2k validity: native clock-enable tile isolation rejects {reason} '{}' at {} with FF '{}'",
                ctx.cell_name(candidate),
                ctx.bel_name(bel),
                other.map_or("<unbound-root>", |o| ctx.cell_name(o))
            ));
        }
        false
    };

    let candidate_group = enable_group(candidate);
    // A control root rejects pre-existing ordinary or differently enabled FFs;
    // a new FF compares against the root if present and against each placed FF.
    if candidate_control && candidate_group.is_empty() {
        if explain_invalid {
            ctx.log.info(format!(
                "agrv2k validity: native clock-enable tile control '{}' at {} has no enable group",
                ctx.cell_name(candidate),
                ctx.bel_name(bel)
            ));
        }
        return false;
    }
    let mut root_groups = BTreeSet::new();
    let mut occupied_root_lines = 0;
    for line in 0..2 {
        let root_bel = ctx.dev.bel_by_location(Loc::new(loc.x, loc.y, 16 + line));
        let root = if root_bel.is_none() {
            None
        } else {
            ctx.bound_bel_cell(root_bel)
        };
        if let Some(root) = root
            && ctx.cell(root).ty == ids::AGRV2K_TILE_CONTROL
        {
            let root_group = enable_group(root);
            if root_group.is_empty() {
                return reject("control root has no enable group", Some(root));
            }
            root_groups.insert(root_group);
            occupied_root_lines += 1;
        }
    }
    // Once a control root is bound, every enabled FF in the tile must belong
    // to one of those roots.
    if candidate_ff
        && !candidate_group.is_empty()
        && !root_groups.is_empty()
        && !root_groups.contains(&candidate_group)
    {
        return reject("control-group mismatch", None);
    }

    let mut native_groups = root_groups.clone();
    let mut ordinary_registered = candidate_ff && candidate_group.is_empty();
    if candidate_control || (candidate_ff && !candidate_group.is_empty()) {
        native_groups.insert(candidate_group.clone());
    }
    for z in 0..16 {
        let occupant_bel = ctx.dev.bel_by_location(Loc::new(loc.x, loc.y, z));
        let Some(occupant) = (if occupant_bel.is_none() {
            None
        } else {
            ctx.bound_bel_cell(occupant_bel)
        }) else {
            continue;
        };
        let occ = ctx.cell(occupant);
        if occupant == candidate
            || occ.ty != ids::GENERIC_SLICE
            || int_or_default(&occ.params, ids::FF_USED, 0) == 0
        {
            continue;
        }
        let occupant_group = enable_group(occupant);
        if occupant_group.is_empty() {
            ordinary_registered = true;
            continue;
        }
        // A native candidate compares against its own group, with a bound root
        // as the only alternative; an ordinary candidate needs a root for every
        // enabled occupant.
        let occupant_matches_candidate =
            !candidate_group.is_empty() && occupant_group == candidate_group;
        if !occupant_matches_candidate && !root_groups.contains(&occupant_group) {
            return reject("control-group mismatch", Some(occupant));
        }
        native_groups.insert(occupant_group);
    }

    if !ordinary_registered || native_groups.is_empty() {
        return true;
    }
    if !ctx.mixed_native_control_enabled() {
        return reject(
            "ordinary register requires AGRV2K_MIXED_NATIVE_CONTROL=1",
            None,
        );
    }
    if native_groups.len() != 1 {
        return reject("mixed tile requires exactly one native enable group", None);
    }
    if occupied_root_lines > 1 {
        return reject("mixed tile reserves the other local clock line", None);
    }
    true
}

/// `reject_unsupported_shared_control_ingress`.
pub fn reject_unsupported_shared_control_ingress(ctx: &Ctx) -> Result<()> {
    for c in ctx.cell_list() {
        let ty = ctx.s(ctx.cell(c).ty);
        let internal_ff =
            ty.starts_with("$_DFF") || ty.starts_with("$_SDFF") || ty.starts_with("$_ALDFF");
        if internal_ff && ty != "$_DFF_PP0_" {
            bail!(
                "agrv2k: shared-control ingress rejects unsupported frontend register type '{ty}' on '{}'; expected mapped DFF or exact $_DFF_PP0_",
                ctx.cell_name(c)
            );
        }
        // DFFE is examined too, so a malformed clock enable is caught at ingress.
        if ty != "$_DFF_PP0_" && ctx.cell(c).ty != ids::DFF && ctx.cell(c).ty != ids::DFFE {
            continue;
        }
        let requirement = shared_control_requirement(ctx, Some(c));
        if requirement.malformed() {
            bail!(
                "agrv2k: shared-control ingress rejects malformed register '{}': {}",
                ctx.cell_name(c),
                requirement.error
            );
        }
        if requirement.active() {
            bail!(
                "agrv2k: shared-control ingress rejects register '{}': {}; refusing packing and ordinary placement/router admission",
                ctx.cell_name(c),
                unsupported_shared_control_diagnostic()
            );
        }
    }
    Ok(())
}

/// `reject_unbound_shared_controls_before_placement`.
pub fn reject_unbound_shared_controls_before_placement(ctx: &Ctx) -> Result<()> {
    for c in ctx.cell_list() {
        let ci = ctx.cell(c);
        if ci.ty != ids::GENERIC_SLICE || ci.bel.is_some() || ci.cluster.is_some() {
            continue;
        }
        let requirement = shared_control_requirement(ctx, Some(c));
        if requirement.malformed() {
            bail!(
                "agrv2k: pre-placement shared-control DRC rejects malformed unbound slice '{}': {}",
                ctx.cell_name(c),
                requirement.error
            );
        }
        if requirement.active() {
            bail!(
                "agrv2k: pre-placement shared-control DRC rejects unbound slice '{}': {}",
                ctx.cell_name(c),
                unsupported_shared_control_diagnostic()
            );
        }
    }
    Ok(())
}

// ---- Native IOB endpoints ----

/// `native_endpoint_mode_attr`.
pub fn native_endpoint_mode_attr() -> Id {
    ids::AGRV2K_NATIVE_ENDPOINT_MODE
}

/// The `AGRV2K_NATIVE_ENDPOINT_MODE` protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeEndpointMode {
    #[default]
    #[allow(missing_docs)]
    None,
    #[allow(missing_docs)]
    IobOutput,
    #[allow(missing_docs)]
    IobInput,
    #[allow(missing_docs)]
    Unknown,
    #[allow(missing_docs)]
    Malformed,
}

/// Spellings of [`NativeEndpointMode`], in order.
pub const NATIVE_ENDPOINT_MODE_TOKENS: [&str; 5] =
    ["NONE", "IOB_OUTPUT", "IOB_INPUT", "UNKNOWN", "MALFORMED"];

/// `native_endpoint_mode_name`.
pub fn native_endpoint_mode_name(mode: NativeEndpointMode) -> &'static str {
    NATIVE_ENDPOINT_MODE_TOKENS[mode as usize]
}

/// `parse_native_endpoint_mode`.
pub fn parse_native_endpoint_mode(token: &str) -> NativeEndpointMode {
    use NativeEndpointMode::*;
    [None, IobOutput, IobInput, Unknown, Malformed]
        .into_iter()
        .zip(NATIVE_ENDPOINT_MODE_TOKENS)
        .find(|&(_, t)| t == token)
        .map_or(Unknown, |(m, _)| m)
}

/// `set_native_endpoint_mode`.
pub fn set_native_endpoint_mode(ctx: &mut Ctx, cell: CellIdx, mode: NativeEndpointMode) {
    ctx.cell_mut(cell).attrs.insert(
        native_endpoint_mode_attr(),
        Property::string(native_endpoint_mode_name(mode)),
    );
}

/// A slice's claim on fixed `GENERIC_IOB` endpoints.
#[derive(Clone, Debug, Default)]
pub struct NativeEndpointRequirement {
    #[allow(missing_docs)]
    pub mode: NativeEndpointMode,
    #[allow(missing_docs)]
    pub fixed_output_endpoints: i32,
    #[allow(missing_docs)]
    pub fixed_input_endpoints: i32,
    #[allow(missing_docs)]
    pub error: String,
}

impl NativeEndpointRequirement {
    #[allow(missing_docs)]
    pub fn active(&self) -> bool {
        matches!(
            self.mode,
            NativeEndpointMode::IobOutput | NativeEndpointMode::IobInput
        )
    }
    #[allow(missing_docs)]
    pub fn allows_odd_slice(&self) -> bool {
        self.mode == NativeEndpointMode::IobOutput
    }
    #[allow(missing_docs)]
    pub fn malformed(&self) -> bool {
        !self.error.is_empty()
    }
}

/// `pad_input_identity_shape_error`: `""` when the cell is exactly the
/// generated pad identity LUT, else why not.
pub fn pad_input_identity_shape_error(ctx: &Ctx, c: CellIdx) -> String {
    let cell = ctx.cell(c);
    let Some(marker) = cell.attrs.get(&ids::AGRV2K_PAD_INPUT_IDENTITY) else {
        return "missing AGRV2K_PAD_INPUT_IDENTITY marker".into();
    };
    if marker.is_string || marker.as_int64() != 1 {
        return "AGRV2K_PAD_INPUT_IDENTITY marker is not numeric 1".into();
    }
    if cell.ty != ids::GENERIC_SLICE {
        return "pad identity requires a GENERIC_SLICE cell".into();
    }
    if cell
        .params
        .get(&ids::INIT)
        .is_none_or(|p| p.is_string || p.as_int64() as u64 != 0xaaaa)
    {
        return "pad identity requires exact INIT=0xAAAA".into();
    }
    if cell
        .params
        .get(&ids::K)
        .is_none_or(|p| p.is_string || p.as_int64() as i32 != 4)
    {
        return "pad identity requires exact K=4".into();
    }
    if cell
        .params
        .get(&ids::FF_USED)
        .is_none_or(|p| p.is_string || p.as_int64() as i32 != 0)
    {
        return "pad identity requires explicit FF_USED=0".into();
    }

    let connected_port = |name: Id, ty: PortType| -> Option<NetIdx> {
        cell.ports
            .get(&name)
            .filter(|p| p.dir == ty)
            .and_then(|p| p.net)
    };
    let input = connected_port(ids::I0, PortType::In);
    let output = connected_port(ids::F, PortType::Out);
    let q = cell.ports.get(&ids::Q);
    let Some(input) = input else {
        return "pad identity requires exactly one live I[0] input".into();
    };
    for port in &LUT_INPUTS[1..] {
        if cell
            .ports
            .get(port)
            .is_none_or(|p| p.dir != PortType::In || p.net.is_some())
        {
            return "pad identity requires I[1:3] disconnected".into();
        }
    }
    let Some(output) = output else {
        return "pad identity requires a live F output".into();
    };
    if q.is_some_and(|q| q.dir != PortType::Out || q.net.is_some()) {
        return "pad identity requires Q disconnected".into();
    }
    if cell.ports.contains_key(&ids::CIN) || cell.ports.contains_key(&ids::COUT) {
        return "pad identity cannot carry dedicated carry ports".into();
    }
    for (&name, port) in cell.ports.iter() {
        if port.net.is_none() || name == ids::I0 || name == ids::F {
            continue;
        }
        return format!("pad identity has an unexpected live port '{}'", ctx.s(name));
    }

    let driver = ctx.net(input).driver;
    let Some(driver) = driver.filter(|d| {
        let dc = ctx.cell(d.cell);
        dc.ty == ids::GENERIC_IOB && dc.bel.is_some() && d.port == ids::O
    }) else {
        return "pad identity I[0] requires one genuine fixed GENERIC_IOB.O endpoint".into();
    };
    if ctx
        .cell(driver.cell)
        .ports
        .get(&ids::O)
        .is_none_or(|p| p.dir != PortType::Out)
    {
        return "pad identity I[0] endpoint port O is not declared output".into();
    }
    let mut fixed_inputs = 0;
    for port in cell.ports.values() {
        let (PortType::In, Some(net)) = (port.dir, port.net) else {
            continue;
        };
        if let Some(src) = ctx.net(net).driver
            && ctx.cell(src.cell).ty == ids::GENERIC_IOB
            && ctx.cell(src.cell).bel.is_some()
        {
            fixed_inputs += 1;
        }
    }
    if fixed_inputs != 1 {
        return "pad identity requires exactly one fixed GENERIC_IOB.O endpoint".into();
    }

    let mut ordinary_fabric_consumer = false;
    for (_, user) in ctx.net(output).users.iter() {
        if user.cell == c || ctx.cell(user.cell).ty != ids::GENERIC_SLICE {
            return "pad identity F may drive only ordinary fabric consumers".into();
        }
        if ctx
            .cell(user.cell)
            .ports
            .get(&user.port)
            .is_none_or(|p| p.dir != PortType::In)
        {
            return "pad identity F consumer port is not declared input".into();
        }
        ordinary_fabric_consumer = true;
    }
    if !ordinary_fabric_consumer {
        return "pad identity F requires at least one ordinary fabric consumer".into();
    }

    for attribute in [
        "agrv2k_pad_sync_stage",
        "agrv2k_pad_sync_group",
        "agrv2k_direct_d_feedback",
        "AGRV2K_ROUTE_THROUGH",
        "AGRV2K_IO_PINPACKED",
        "AGRV2K_BRAM_PINPACKED",
        "AGRV2K_MCU_PINPACKED",
        "NEXTPNR_CLUSTER",
    ] {
        if ctx
            .find_id(attribute)
            .is_some_and(|id| cell.attrs.contains_key(&id))
        {
            return format!("pad identity cannot carry special attribute '{attribute}'");
        }
    }
    if let Some(mode) = cell.attrs.get(&ids::AGRV2K_REGISTER_INPUT_MODE)
        && (!mode.is_string || mode.as_string() != "NONE")
    {
        return "pad identity requires AGRV2K_REGISTER_INPUT_MODE=NONE".into();
    }
    if cell.cluster.is_some() || !cell.constr_children.is_empty() {
        return "pad identity cannot participate in a relative cluster".into();
    }
    String::new()
}

/// `native_endpoint_requirement`.
pub fn native_endpoint_requirement(ctx: &Ctx, cell: Option<CellIdx>) -> NativeEndpointRequirement {
    let mut result = NativeEndpointRequirement::default();
    let Some(c) = cell else { return result };
    let ci = ctx.cell(c);
    let Some(mode) = ci.attrs.get(&native_endpoint_mode_attr()) else {
        return result;
    };
    result.mode = parse_native_endpoint_mode(mode.as_string());
    if result.mode == NativeEndpointMode::Unknown {
        result.error = format!(
            "unknown AGRV2K_NATIVE_ENDPOINT_MODE token '{}'",
            mode.as_string()
        );
        return result;
    }
    if result.mode == NativeEndpointMode::Malformed {
        result.error = "explicit MALFORMED AGRV2K_NATIVE_ENDPOINT_MODE".into();
        return result;
    }
    if ci.ty != ids::GENERIC_SLICE {
        result.error = "AGRV2K_NATIVE_ENDPOINT_MODE requires a GENERIC_SLICE cell".into();
        return result;
    }
    for port in ci.ports.values() {
        let Some(net) = port.net else { continue };
        if port.dir == PortType::Out {
            for (_, user) in ctx.net(net).users.iter() {
                let uc = ctx.cell(user.cell);
                if uc.ty != ids::GENERIC_IOB {
                    continue;
                }
                // A slice may drive a pad's data or its output enable.
                if uc.bel.is_none()
                    || (user.port != ids::I && user.port != ids::EN)
                    || uc
                        .ports
                        .get(&user.port)
                        .is_none_or(|p| p.dir != PortType::In)
                {
                    result.error =
                        "fixed GENERIC_IOB output endpoint has a malformed mixed type/placement/port claim".into();
                    return result;
                }
                result.fixed_output_endpoints += 1;
            }
        } else if port.dir == PortType::In {
            let Some(driver) = ctx.net(net).driver else {
                continue;
            };
            let dc = ctx.cell(driver.cell);
            if dc.ty != ids::GENERIC_IOB {
                continue;
            }
            if dc.bel.is_none()
                || driver.port != ids::O
                || dc
                    .ports
                    .get(&driver.port)
                    .is_none_or(|p| p.dir != PortType::Out)
            {
                result.error =
                    "fixed GENERIC_IOB input endpoint has a malformed mixed type/placement/port claim".into();
                return result;
            }
            result.fixed_input_endpoints += 1;
        }
    }
    match result.mode {
        NativeEndpointMode::None => {
            if result.fixed_output_endpoints != 0 || result.fixed_input_endpoints != 0 {
                result.error =
                    "NONE attribute disagrees with a fixed GENERIC_IOB endpoint shape".into();
            }
            return result;
        }
        NativeEndpointMode::IobOutput => {
            if result.fixed_output_endpoints == 0 {
                result.error =
                    "IOB_OUTPUT requires a connected, fixed GENERIC_IOB.I endpoint".into();
            }
            return result;
        }
        _ => {}
    }
    if result.fixed_input_endpoints == 0 {
        result.error = "IOB_INPUT requires a connected, fixed GENERIC_IOB.O endpoint".into();
        return result;
    }
    if result.fixed_output_endpoints != 0 {
        result.error = "IOB_INPUT cannot also claim a GENERIC_IOB.I output endpoint".into();
        return result;
    }
    if ci
        .params
        .get(&ids::FF_USED)
        .is_none_or(|p| p.as_int64() as i32 != 0)
    {
        result.error = "IOB_INPUT requires an explicit combinational FF_USED=0 slice".into();
    } else if ci.attrs.contains_key(&ids::AGRV2K_PAD_SYNC_STAGE)
        || ci.attrs.contains_key(&ids::AGRV2K_PAD_SYNC_GROUP)
    {
        result.error = "IOB_INPUT cannot claim a synchronizer root".into();
    } else if ci.attrs.contains_key(&ids::AGRV2K_PAD_INPUT_IDENTITY) {
        result.error = pad_input_identity_shape_error(ctx, c);
    }
    result
}

/// `native_endpoint_cell_admitted`.
pub fn native_endpoint_cell_admitted(
    ctx: &Ctx,
    cell: CellIdx,
    bel: BelId,
    explain_invalid: bool,
) -> bool {
    let requirement = native_endpoint_requirement(ctx, Some(cell));
    if requirement.malformed() {
        if explain_invalid {
            ctx.log.info(format!(
                "agrv2k validity: native endpoint for '{}' at {} is malformed: {}",
                ctx.cell_name(cell),
                ctx.bel_name(bel),
                requirement.error
            ));
        }
        return false;
    }
    if !requirement.active() {
        return true;
    }
    if ctx.dev.bel(bel).ty != ids::GENERIC_SLICE {
        if explain_invalid {
            ctx.log.info(format!(
                "agrv2k validity: native endpoint cell '{}' requires a GENERIC_SLICE BEL, not {}",
                ctx.cell_name(cell),
                ctx.bel_name(bel)
            ));
        }
        return false;
    }
    if ctx
        .cell(cell)
        .attrs
        .contains_key(&ids::AGRV2K_PAD_INPUT_IDENTITY)
    {
        let loc = ctx.bel_location(bel);
        if loc.z == 0 || (loc.z & 1) != 0 || (loc.x == 1 && loc.y == 4 && loc.z == 4) {
            if explain_invalid {
                ctx.log.info(format!(
                    "agrv2k validity: pad identity '{}' at {} requires a nonzero even slice other than X1Y4_SLICE4",
                    ctx.cell_name(cell),
                    ctx.bel_name(bel)
                ));
            }
            return false;
        }
    }
    true
}

/// `reject_malformed_native_endpoints_before_placement`.
pub fn reject_malformed_native_endpoints_before_placement(ctx: &Ctx) -> Result<()> {
    for c in ctx.cell_list() {
        if ctx.cell(c).bel.is_some() {
            continue;
        }
        let requirement = native_endpoint_requirement(ctx, Some(c));
        if requirement.malformed() {
            bail!(
                "agrv2k: pre-placement native-endpoint DRC rejects '{}': {}",
                ctx.cell_name(c),
                requirement.error
            );
        }
    }
    Ok(())
}

// ---- Typed MCU endpoint (HWDATA25) ----

/// `mcu_endpoint_interface_attr`.
pub fn mcu_endpoint_interface_attr() -> Id {
    ids::AGRV2K_MCU_ENDPOINT_INTERFACE
}
/// `mcu_endpoint_lane_attr`.
pub fn mcu_endpoint_lane_attr() -> Id {
    ids::AGRV2K_MCU_ENDPOINT_LANE
}
/// `mcu_endpoint_mode_attr`.
pub fn mcu_endpoint_mode_attr() -> Id {
    ids::AGRV2K_MCU_ENDPOINT_MODE
}
/// `mcu_endpoint_version_attr`.
pub fn mcu_endpoint_version_attr() -> Id {
    ids::AGRV2K_MCU_ENDPOINT_VERSION
}

/// The design-side intent of a typed MCU endpoint cell.
#[derive(Clone, Debug)]
pub struct McuEndpointIntent {
    #[allow(missing_docs)]
    pub present: bool,
    #[allow(missing_docs)]
    pub active: bool,
    #[allow(missing_docs)]
    pub interface: String,
    #[allow(missing_docs)]
    pub mode: String,
    #[allow(missing_docs)]
    pub lane: i32,
    #[allow(missing_docs)]
    pub version: i32,
    #[allow(missing_docs)]
    pub net: Option<NetIdx>,
    #[allow(missing_docs)]
    pub error: String,
}

impl Default for McuEndpointIntent {
    fn default() -> Self {
        McuEndpointIntent {
            present: false,
            active: false,
            interface: String::new(),
            mode: String::new(),
            lane: -1,
            version: -1,
            net: None,
            error: String::new(),
        }
    }
}

impl McuEndpointIntent {
    #[allow(missing_docs)]
    pub fn malformed(&self) -> bool {
        !self.error.is_empty()
    }
}

/// `mcu_endpoint_intent`: exactly HWDATA25 v1 direct input, or malformed.
pub fn mcu_endpoint_intent(ctx: &Ctx, cell: Option<CellIdx>) -> McuEndpointIntent {
    let mut result = McuEndpointIntent::default();
    let Some(c) = cell else { return result };
    let ci = ctx.cell(c);
    let attrs = [
        mcu_endpoint_interface_attr(),
        mcu_endpoint_lane_attr(),
        mcu_endpoint_mode_attr(),
        mcu_endpoint_version_attr(),
    ];
    let present = attrs.iter().filter(|a| ci.attrs.contains_key(a)).count();
    if present == 0 {
        return result;
    }
    result.present = true;
    if present != 4 {
        result.error = "partial typed MCU endpoint intent metadata".into();
        return result;
    }
    let [interface, lane, mode, version] = attrs.map(|a| ci.attrs.get(&a).unwrap());
    if !interface.is_string || lane.is_string || !mode.is_string || version.is_string {
        result.error = "typed MCU endpoint intent has malformed field types".into();
        return result;
    }
    result.interface = interface.as_string().to_string();
    result.lane = lane.as_int64() as i32;
    result.mode = mode.as_string().to_string();
    result.version = version.as_int64() as i32;
    if result.interface != "HWDATA"
        || result.lane != 25
        || result.mode != "DIRECT_FABRIC_INPUT"
        || result.version != 1
    {
        result.error =
            "typed MCU endpoint tuple has no exact capability; HWDATA24/26 and other lanes are not generalized".into();
        return result;
    }
    if ci.ty != ids::MCU_DIN {
        result.error = "typed HWDATA25 endpoint requires an MCU_DIN cell".into();
        return result;
    }
    let Some(port) = ci.ports.get(&ids::DIN).filter(|p| p.dir == PortType::Out) else {
        result.error = "typed HWDATA25 endpoint requires output port DIN".into();
        return result;
    };
    result.net = port.net;
    let Some(net) = result.net else {
        return result; // kept but unused boundary cell; no route authority
    };
    let mut users = 0;
    for (_, user) in ctx.net(net).users.iter() {
        users += 1;
        let uc = ctx.cell(user.cell);
        if uc.ty != ids::GENERIC_SLICE {
            result.error = "typed HWDATA25 endpoint drives a non-slice consumer".into();
            return result;
        }
        if uc
            .ports
            .get(&user.port)
            .is_none_or(|p| p.dir != PortType::In)
            || !ctx.s(user.port).starts_with("I[")
        {
            result.error = "typed HWDATA25 endpoint requires ordinary slice I[n] sinks".into();
            return result;
        }
    }
    result.active = users != 0;
    result
}

/// A consumer's requirement derived from the typed hard endpoint feeding it.
#[derive(Clone, Debug, Default)]
pub struct McuEndpointRequirement {
    #[allow(missing_docs)]
    pub active: bool,
    #[allow(missing_docs)]
    pub endpoint: Option<CellIdx>,
    #[allow(missing_docs)]
    pub net: Option<NetIdx>,
    #[allow(missing_docs)]
    pub input_ports: Vec<Id>,
    #[allow(missing_docs)]
    pub error: String,
}

impl McuEndpointRequirement {
    #[allow(missing_docs)]
    pub fn malformed(&self) -> bool {
        !self.error.is_empty()
    }
}

/// `mcu_endpoint_requirement`: names and hierarchy have no authority here.
pub fn mcu_endpoint_requirement(ctx: &Ctx, cell: Option<CellIdx>) -> McuEndpointRequirement {
    let mut result = McuEndpointRequirement::default();
    let Some(c) = cell else { return result };
    let ci = ctx.cell(c);
    for (&name, port) in ci.ports.iter() {
        let (PortType::In, Some(net)) = (port.dir, port.net) else {
            continue;
        };
        let Some(driver) = ctx.net(net).driver else {
            continue;
        };
        let intent = mcu_endpoint_intent(ctx, Some(driver.cell));
        if !intent.present {
            continue;
        }
        if intent.malformed() {
            result.error = format!("connected typed endpoint is malformed: {}", intent.error);
            return result;
        }
        if !intent.active {
            continue;
        }
        if driver.port != ids::DIN {
            result.error = "typed endpoint signal is not driven through MCU_DIN.DIN".into();
            return result;
        }
        if result.endpoint.is_some_and(|e| e != driver.cell) {
            result.error = "consumer has conflicting typed MCU endpoints".into();
            return result;
        }
        result.endpoint = Some(driver.cell);
        result.net = Some(net);
        result.input_ports.push(name);
    }
    result.active = result.endpoint.is_some();
    if result.active && ci.ty != ids::GENERIC_SLICE {
        result.error = "typed HWDATA25 consumer is not a GENERIC_SLICE".into();
    }
    if result.active && result.input_ports.is_empty() {
        result.error = "typed HWDATA25 consumer has no slice input pin".into();
    }
    result
}

// ---- Registered input ----

/// `register_input_mode_attr`.
pub fn register_input_mode_attr() -> Id {
    ids::AGRV2K_REGISTER_INPUT_MODE
}

/// The physical path feeding a slice's FF (`AGRV2K_REGISTER_INPUT_MODE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RegisterInputMode {
    #[allow(missing_docs)]
    None,
    #[allow(missing_docs)]
    LutComputeToFf,
    #[allow(missing_docs)]
    LutFeedthroughI0,
    #[allow(missing_docs)]
    RegisteredPadI3,
    #[allow(missing_docs)]
    DirectDI3,
    #[allow(missing_docs)]
    LocalQinI2,
    #[allow(missing_docs)]
    CarrySumToFf,
    #[default]
    #[allow(missing_docs)]
    Unknown,
    #[allow(missing_docs)]
    Malformed,
}

/// Every protocol spelling of [`RegisterInputMode`], in order. Python's
/// conformance test compares this table with its strict-emitter token set.
pub const REGISTER_INPUT_MODE_TOKENS: [&str; 9] = [
    "NONE",
    "LUT_COMPUTE_TO_FF",
    "LUT_FEEDTHROUGH_I0",
    "REGISTERED_PAD_I3",
    "DIRECT_D_I3",
    "LOCAL_QIN_I2",
    "CARRY_SUM_TO_FF",
    "UNKNOWN",
    "MALFORMED",
];

/// `register_input_mode_name`.
pub fn register_input_mode_name(mode: RegisterInputMode) -> &'static str {
    REGISTER_INPUT_MODE_TOKENS[mode as usize]
}

/// `parse_register_input_mode`.
pub fn parse_register_input_mode(token: &str) -> RegisterInputMode {
    use RegisterInputMode::*;
    [
        None,
        LutComputeToFf,
        LutFeedthroughI0,
        RegisteredPadI3,
        DirectDI3,
        LocalQinI2,
        CarrySumToFf,
        Unknown,
        Malformed,
    ]
    .into_iter()
    .zip(REGISTER_INPUT_MODE_TOKENS)
    .find(|&(_, t)| t == token)
    .map_or(Unknown, |(m, _)| m)
}

/// `set_register_input_mode`.
pub fn set_register_input_mode(ctx: &mut Ctx, cell: CellIdx, mode: RegisterInputMode) {
    ctx.cell_mut(cell).attrs.insert(
        register_input_mode_attr(),
        Property::string(register_input_mode_name(mode)),
    );
}

/// `port_has_net`.
pub fn port_has_net(ctx: &Ctx, cell: CellIdx, port: &str) -> bool {
    ctx.find_id(port)
        .is_some_and(|id| ctx.port_net(cell, id).is_some())
}

/// `port_is_unconnected`: no net, or an undriven net whose only user is this port.
pub fn port_is_unconnected(ctx: &Ctx, cell: CellIdx, port: &str) -> bool {
    let id = ctx.find_id(port);
    let Some(net) = id.and_then(|id| ctx.port_net(cell, id)) else {
        return true;
    };
    let n = ctx.net(net);
    if n.driver.is_some() || n.users.len() != 1 {
        return false;
    }
    n.users
        .iter()
        .next()
        .is_some_and(|(_, u)| u.cell == cell && Some(u.port) == id)
}

/// `init_depends_on`: whether a 4-input LUT mask depends on `input`.
pub fn init_depends_on(init: u64, input: i32) -> bool {
    (0..16).any(|row: u64| {
        row & (1 << input) == 0 && ((init >> row) & 1) != ((init >> (row | (1 << input))) & 1)
    })
}

/// `direct_d_q_is_local_only`: Q drives exactly the same cell's `I[3]`.
pub fn direct_d_q_is_local_only(ctx: &Ctx, cell: CellIdx) -> bool {
    let Some(q_port) = ctx.cell(cell).ports.get(&ids::Q) else {
        return false;
    };
    let (Some(q), PortType::Out) = (q_port.net, q_port.dir) else {
        return false;
    };
    let n = ctx.net(q);
    if n.driver.is_none_or(|d| d.cell != cell || d.port != ids::Q) || n.users.len() != 1 {
        return false;
    }
    n.users
        .iter()
        .next()
        .is_some_and(|(_, u)| u.cell == cell && u.port == ids::I3)
}

/// A slice's registered-input mode and, if malformed, why.
#[derive(Clone, Debug, Default)]
pub struct RegisterInputRequirement {
    #[allow(missing_docs)]
    pub mode: RegisterInputMode,
    #[allow(missing_docs)]
    pub error: String,
}

impl RegisterInputRequirement {
    #[allow(missing_docs)]
    pub fn malformed(&self) -> bool {
        !self.error.is_empty()
    }
}

/// `register_input_requirement`.
pub fn register_input_requirement(ctx: &Ctx, cell: Option<CellIdx>) -> RegisterInputRequirement {
    use RegisterInputMode as M;
    let mut result = RegisterInputRequirement::default();
    let Some(c) = cell.filter(|&c| ctx.cell(c).ty == ids::GENERIC_SLICE) else {
        result.mode = M::None;
        return result;
    };
    let ci = ctx.cell(c);
    let malformed = |error: &str| RegisterInputRequirement {
        mode: M::Malformed,
        error: error.into(),
    };
    let Some(ff) = ci.params.get(&ids::FF_USED) else {
        return malformed("missing FF_USED parameter");
    };
    let ff_used = ff.as_int64() as i32;
    if ff_used != 0 && ff_used != 1 {
        return malformed("FF_USED is neither 0 nor 1");
    }
    let Some(init) = ci.params.get(&ids::INIT) else {
        return malformed("missing INIT parameter");
    };
    let init = (init.as_int64() as u64) & 0xffff;
    let tagged_pad = ci.attrs.contains_key(&ids::AGRV2K_REGISTERED_PAD_INPUT);
    let tagged_direct = ci.attrs.contains_key(&ids::AGRV2K_DIRECT_D_FEEDBACK);
    let tagged_qin = ci.attrs.contains_key(&ids::AGRV2K_LOCAL_QIN_FEEDBACK);
    let carry_shape = ci.ports.contains_key(&ids::CIN) || ci.ports.contains_key(&ids::COUT);
    let special_shapes = i32::from(tagged_pad)
        + i32::from(tagged_direct)
        + i32::from(tagged_qin)
        + i32::from(carry_shape);
    if special_shapes > 1 {
        return malformed("conflicting registered-pad, direct-D, and carry shapes");
    }
    let has = |port: &str| port_has_net(ctx, c, port);

    let mode_attr = ci.attrs.get(&register_input_mode_attr());
    let legacy_derived = mode_attr.is_none();
    if let Some(mode) = mode_attr {
        result.mode = parse_register_input_mode(mode.as_string());
        if result.mode == M::Unknown {
            result.error = format!(
                "unknown AGRV2K_REGISTER_INPUT_MODE token '{}'",
                mode.as_string()
            );
            return result;
        }
        if result.mode == M::Malformed {
            result.error = "explicit MALFORMED AGRV2K_REGISTER_INPUT_MODE".into();
            return result;
        }
    } else if ff_used == 0 {
        // Retained routed artifacts predate the attribute; derive a legacy mode
        // only from a physically unambiguous shape.
        result.mode = M::None;
    } else if tagged_pad {
        result.mode = M::RegisteredPadI3;
    } else if tagged_direct {
        result.mode = M::DirectDI3;
    } else if tagged_qin {
        result.mode = M::LocalQinI2;
    } else if carry_shape {
        result.mode = M::CarrySumToFf;
    } else if init == 0xaaaa && has("I[0]") && !has("I[1]") && !has("I[2]") && !has("I[3]") {
        result.mode = M::LutFeedthroughI0;
    } else {
        result.mode = M::LutComputeToFf;
    }

    macro_rules! reject {
        ($reason:expr) => {{
            result.error = format!("{}: {}", register_input_mode_name(result.mode), $reason);
        }};
    }
    let unconnected_dependency =
        |init: u64| (0..4).any(|i| init_depends_on(init, i) && !has(&format!("I[{i}]")));
    let has_clk = has("CLK");
    let has_q = has("Q");
    let has_f = has("F");
    if result.mode == M::None {
        // COUT is the low LUT cofactor: D is fixed to zero internally, so a
        // COUT-only seed does not acquire I[3] requirements from its unused F half.
        let cout_only = carry_shape && has("COUT") && !has_f && !has_q;
        let required_init = if cout_only {
            (init & 0xff) * 0x101
        } else {
            init
        };
        if ff_used != 0 {
            reject!("requires FF_USED=0");
        } else if tagged_pad || tagged_direct || tagged_qin {
            reject!("special registered tag requires an active FF mode");
        } else {
            // An undriven fabric input reads 1, not 0: a combinational INIT that
            // depends on one is a silent wrong answer on silicon.
            for input in 0..4 {
                if init_depends_on(required_init, input)
                    // Dedicated carry supplies the third arithmetic variable through CIN.
                    && !(input == 2 && carry_shape && has("CIN"))
                    && !has(&format!("I[{input}]"))
                {
                    reject!("INIT depends on an unconnected LUT input");
                    break;
                }
            }
        }
        return result;
    }
    if result.mode == M::Unknown {
        reject!("explicit UNKNOWN mode is fail-closed");
        return result;
    }
    if ff_used != 1 {
        reject!("requires FF_USED=1");
        return result;
    }
    if !has_clk || !has_q {
        reject!("requires connected CLK/Q");
        return result;
    }
    if has_f && result.mode != M::DirectDI3 && result.mode != M::LutComputeToFf {
        reject!("requires unused F");
        return result;
    }

    let port_net = |id: Id| ci.ports.get(&id).expect("ports.at").net;
    match result.mode {
        M::LutFeedthroughI0 => {
            if init != 0xaaaa {
                reject!("requires INIT=0xAAAA");
            } else if !has("I[0]") || has("I[1]") || has("I[2]") || has("I[3]") {
                reject!("requires the data net on I[0] only");
            } else if special_shapes != 0 {
                reject!("cannot inherit registered-pad, direct-D, or carry support");
            }
        }
        M::RegisteredPadI3 => {
            if !tagged_pad || tagged_direct || tagged_qin || carry_shape {
                reject!("requires only the existing agrv2k_registered_pad_input tag");
            } else if init != 0xff00 {
                reject!("requires the qualified I[3] identity INIT=0xFF00");
            } else if has("I[0]") || has("I[1]") || has("I[2]") || !has("I[3]") {
                reject!("requires the registered pad data net on I[3] only");
            }
        }
        M::DirectDI3 => {
            if (!tagged_direct && legacy_derived) || tagged_pad || tagged_qin || carry_shape {
                reject!("requires an explicit DIRECT_D_I3 mode or the existing direct-D tag");
            } else if !has("I[3]") || port_net(ids::I3) != port_net(ids::Q) {
                reject!("requires own-Q feedback on I[3]");
            } else if !direct_d_q_is_local_only(ctx, c) {
                reject!("requires registered Q to be local-only on the same cell's I[3]");
            } else if !init_depends_on(init, 3) {
                reject!("INIT does not depend on the tagged I[3] feedback input");
            }
        }
        M::LocalQinI2 => {
            if !tagged_qin || tagged_pad || tagged_direct || carry_shape {
                reject!("requires only the local Qin feedback tag");
            } else if !has("I[2]") || port_net(ids::I2) != port_net(ids::Q) {
                reject!("requires own-Q feedback on I[2]");
            } else if !init_depends_on(init, 2) {
                reject!("INIT does not depend on internal C feedback");
            } else if unconnected_dependency(init) {
                reject!("INIT depends on an unconnected LUT input");
            }
        }
        M::CarrySumToFf => {
            let d = ci.port_net(ids::I3);
            let default_attr = ci.attrs.get(&ids::AGRV2K_CARRY_D_DEFAULT_HIGH);
            let default_high =
                || default_attr.is_some_and(|a| a.as_string() == "IMUX_UNSELECTED_HIGH_V1");
            if !carry_shape || tagged_pad || tagged_direct || tagged_qin {
                reject!("requires only the dedicated carry resource shape");
            } else if default_attr.is_some()
                && (!default_high() || !port_is_unconnected(ctx, c, "I[3]"))
            {
                reject!("requires an unconnected carry local-input D selector");
            // Serialized unconnected vector inputs become anonymous, undriven
            // nets on JSON import. A non-null port alone is not a D supply.
            } else if d.is_none_or(|d| ctx.net(d).driver.is_none()) && !default_high() {
                reject!("requires the carry I[3] sum selector");
            }
        }
        M::LutComputeToFf => {
            if special_shapes != 0 {
                reject!("cannot inherit registered-pad, direct-D, or carry support");
            } else if unconnected_dependency(init) {
                reject!("INIT depends on an unconnected LUT input");
            }
        }
        _ => {}
    }
    result
}

/// `qualified_direct_d_site`: X14Y11_SLICE4..7, plus the experimental sites.
pub fn qualified_direct_d_site(ctx: &Ctx, bel: BelId) -> bool {
    let loc = ctx.bel_location(bel);
    let mut qualified = loc.x == 14 && loc.y == 11 && (4..=7).contains(&loc.z);
    let (x15y8_s12, x14y11_s8) = ctx.direct_d_site_experiments();
    if x15y8_s12 {
        qualified = qualified || (loc.x == 15 && loc.y == 8 && loc.z == 12);
    }
    if x14y11_s8 {
        qualified = qualified || (loc.x == 14 && loc.y == 11 && loc.z == 8);
    }
    let extra_sites = ctx.direct_d_extra_sites();
    qualified || (!extra_sites.is_empty() && extra_sites.contains(ctx.bel_name(bel)))
}

/// The one native direct-D pool capability token.
pub const NATIVE_DIRECT_D_POOL_TOKEN: &str = "X14Y11_SLICE4_7_V1";

/// `native_direct_d_pool_cell`.
pub fn native_direct_d_pool_cell(ctx: &Ctx, cell: Option<CellIdx>) -> bool {
    cell.is_some_and(|c| {
        let attrs = &ctx.cell(c).attrs;
        attrs.contains_key(&ids::AGRV2K_NATIVE_DIRECT_D_POOL)
            || attrs.contains_key(&ids::AGRV2K_NATIVE_DIRECT_D_COUNT)
    })
}

/// `native_direct_d_pool_site`.
pub fn native_direct_d_pool_site(ctx: &Ctx, bel: BelId) -> bool {
    if bel.is_none() {
        return false;
    }
    let loc = ctx.bel_location(bel);
    loc.x == 14 && loc.y == 11 && (4..=7).contains(&loc.z)
}

/// `native_direct_d_pool_count`: 1..=3, or the C++ `error` out-parameter.
pub fn native_direct_d_pool_count(ctx: &Ctx, cell: CellIdx) -> Result<i32, String> {
    let attrs = &ctx.cell(cell).attrs;
    let (Some(pool), Some(count)) = (
        attrs.get(&ids::AGRV2K_NATIVE_DIRECT_D_POOL),
        attrs.get(&ids::AGRV2K_NATIVE_DIRECT_D_COUNT),
    ) else {
        return Err(
            "requires both AGRV2K_NATIVE_DIRECT_D_POOL and AGRV2K_NATIVE_DIRECT_D_COUNT".into(),
        );
    };
    if !pool.is_string || pool.as_string() != NATIVE_DIRECT_D_POOL_TOKEN {
        return Err(format!(
            "unknown AGRV2K_NATIVE_DIRECT_D_POOL capability token '{}'",
            pool.to_json_string()
        ));
    }
    let mut value = -1;
    if count.is_string {
        if let t @ ("1" | "2" | "3") = count.as_string() {
            value = i32::from(t.as_bytes()[0] - b'0');
        }
    } else if count.is_fully_def() {
        value = count.as_int64() as i32;
    }
    if !(1..=3).contains(&value) {
        return Err("AGRV2K_NATIVE_DIRECT_D_COUNT must be exactly 1, 2, or 3".into());
    }
    Ok(value)
}

/// `register_input_bel_valid`: the cell's registered-input mode is
/// implementable at `bel`.
pub fn register_input_bel_valid(
    ctx: &Ctx,
    cell: CellIdx,
    bel: BelId,
    explain_invalid: bool,
) -> bool {
    use RegisterInputMode as M;
    let requirement = register_input_requirement(ctx, Some(cell));
    let explain = |msg: String| {
        if explain_invalid {
            ctx.log.info(msg);
        }
        false
    };
    if requirement.malformed() {
        return explain(format!(
            "agrv2k validity: registered input for '{}' at {} is malformed: {}",
            ctx.cell_name(cell),
            ctx.bel_name(bel),
            requirement.error
        ));
    }
    let has_bel_pin = |pin: &str| {
        ctx.find_id(pin)
            .is_some_and(|p| ctx.dev.bel_pin_wire(bel, p).is_some())
    };
    if ctx.dev.bel(bel).ty != ids::GENERIC_SLICE {
        return false;
    }
    if native_direct_d_pool_cell(ctx, Some(cell)) {
        let count = native_direct_d_pool_count(ctx, cell);
        let origin_ok = ctx
            .cell(cell)
            .attrs
            .get(&ids::AGRV2K_DIRECT_D_ORIGIN)
            .is_some_and(|o| o.is_string && o.as_string() == "qin-pack-inferred-own-q");
        if count.is_err() || requirement.mode != M::DirectDI3 || !origin_ok {
            return explain(format!(
                "agrv2k validity: native direct-D pool metadata on '{}' at {} is malformed: {}",
                ctx.cell_name(cell),
                ctx.bel_name(bel),
                count
                    .err()
                    .as_deref()
                    .unwrap_or("requires inferred own-Q DIRECT_D_I3 provenance")
            ));
        }
        if !native_direct_d_pool_site(ctx, bel) {
            return explain(format!(
                "agrv2k validity: native direct-D cell '{}' at {} is outside X14Y11_SLICE4..7",
                ctx.cell_name(cell),
                ctx.bel_name(bel)
            ));
        }
    }
    if requirement.mode == M::DirectDI3 && !qualified_direct_d_site(ctx, bel) {
        return explain(format!(
            "agrv2k validity: DIRECT_D_I3 cell '{}' at {} is outside the qualified direct-D site/presentation pool",
            ctx.cell_name(cell),
            ctx.bel_name(bel)
        ));
    }
    let pins: &[&str] = match requirement.mode {
        M::None => return true,
        M::LutFeedthroughI0 => &["I[0]", "CLK", "Q"],
        M::RegisteredPadI3 | M::DirectDI3 => &["I[3]", "CLK", "Q"],
        M::CarrySumToFf => &["I[3]", "CIN", "COUT", "CLK", "Q"],
        M::LocalQinI2 | M::LutComputeToFf => {
            for input in 0..4 {
                let port = format!("I[{input}]");
                if port_has_net(ctx, cell, &port) && !has_bel_pin(&port) {
                    return explain(format!(
                        "agrv2k validity: compute FF '{}' requires absent BEL input I[{input}] at {}",
                        ctx.cell_name(cell),
                        ctx.bel_name(bel)
                    ));
                }
            }
            &["CLK", "Q"]
        }
        M::Unknown | M::Malformed => unreachable!("NPNR_ASSERT(false)"),
    };
    for pin in pins {
        if !has_bel_pin(pin) {
            return explain(format!(
                "agrv2k validity: {} cell '{}' requires absent BEL pin {pin} at {}",
                register_input_mode_name(requirement.mode),
                ctx.cell_name(cell),
                ctx.bel_name(bel)
            ));
        }
    }
    true
}

/// `make_relative_cluster`: record a qualified footprint as a native cluster.
/// x/y become offsets from the root; z is absolute when `absolute_z`.
pub fn make_relative_cluster(
    ctx: &mut Ctx,
    members: &[(CellIdx, Loc)],
    absolute_z: bool,
) -> Result<()> {
    assert!(!members.is_empty());
    require_cluster_shared_clock_compatibility(ctx, members)?;
    for &(cell, loc) in members {
        let control = shared_control_requirement(ctx, Some(cell));
        if control.malformed() {
            bail!(
                "agrv2k: relative cluster rejects malformed shared control on '{}' at tile offset X{}Y{}Z{}: {}",
                ctx.cell_name(cell),
                loc.x,
                loc.y,
                loc.z,
                control.error
            );
        }
        if control.active() {
            bail!(
                "agrv2k: relative cluster rejects shared control on '{}' at tile offset X{}Y{}Z{}: {}",
                ctx.cell_name(cell),
                loc.x,
                loc.y,
                loc.z,
                unsupported_shared_control_diagnostic()
            );
        }
        let requirement = register_input_requirement(ctx, Some(cell));
        if requirement.malformed() {
            return Err(crate::pnr::FailureKind::RegisterInput.error(format_args!(
                "agrv2k: relative cluster rejects malformed register input on '{}' at tile offset X{}Y{}Z{}: {}",
                ctx.cell_name(cell),
                loc.x,
                loc.y,
                loc.z,
                requirement.error
            )));
        }
    }
    let (root, root_loc) = members[0];
    for &(cell, loc) in members {
        let ci = ctx.cell_mut(cell);
        assert!(ci.cluster.is_none());
        assert!(ci.constr_children.is_empty());
        ci.cluster = Some(root);
        ci.constr_x = loc.x - root_loc.x;
        ci.constr_y = loc.y - root_loc.y;
        ci.constr_z = if absolute_z {
            loc.z
        } else {
            loc.z - root_loc.z
        };
        ci.constr_abs_z = absolute_z;
        if cell != root {
            ctx.cell_mut(root).constr_children.push(cell);
        }
    }
    Ok(())
}

/// `copy_clock_domain`: carry the cores'-clock tag onto the packed slice.
pub fn copy_clock_domain(ctx: &mut Ctx, dff: CellIdx, lc: CellIdx) {
    if let Some(domain) = ctx.cell(dff).attrs.get(&ids::AGRV2K_CLOCK_DOMAIN).cloned() {
        ctx.cell_mut(lc)
            .attrs
            .insert(ids::AGRV2K_CLOCK_DOMAIN, domain);
    }
}

/// `cell_on_core_clock`.
pub fn cell_on_core_clock(ctx: &Ctx, cell: CellIdx) -> bool {
    register_domain(ctx, cell) == RegisterDomain::Core
}

pub(crate) fn register_domain(ctx: &Ctx, cell: CellIdx) -> RegisterDomain {
    match ctx
        .cell(cell)
        .attrs
        .get(&ids::AGRV2K_CLOCK_DOMAIN)
        .map(|d| d.as_string())
    {
        Some("core") => RegisterDomain::Core,
        Some(crate::clockbram::split::SYSTEM_DOMAIN) => RegisterDomain::System,
        _ => RegisterDomain::Primary,
    }
}

/// `is_packable_ff`: DFF, DFFE behind `AGRV2K_SHARED_CONTROL_ENABLE`, or
/// `$_DFF_PP0_` behind `AGRV2K_SHARED_CONTROL_ASYNC_CLEAR`.
pub fn is_packable_ff(ctx: &Ctx, cell: CellIdx) -> bool {
    if is_ff(ctx, cell) {
        return true;
    }
    let ty = ctx.cell(cell).ty;
    if ctx.shared_control_enable_admitted() && ty == ids::DFFE {
        return true;
    }
    ctx.async_clear_admitted() && ty == ids::DFF_PP0
}

/// `lift_clock_enable`: move a DFFE's enable onto the packed slice as a net
/// name (the slice has no CE pin; the enable ends on a tile control line).
pub fn lift_clock_enable(ctx: &mut Ctx, dff: CellIdx, lc: CellIdx) -> Result<()> {
    if ctx.cell(dff).ty != ids::DFFE {
        return Ok(());
    }
    if !ctx.shared_control_enable_admitted() {
        bail!(
            "agrv2k: DFFE '{}' reached packing without AGRV2K_SHARED_CONTROL_ENABLE",
            ctx.cell_name(dff)
        );
    }
    let Some(enable) = ctx.get_port(dff, ids::EN) else {
        bail!("agrv2k: DFFE '{}' has no enable net", ctx.cell_name(dff));
    };
    let enable_name = ctx.net_name(enable).to_string();
    let group = ctx
        .cell(dff)
        .attrs
        .get(&ids::AGRV2K_ENABLE_GROUP_ID)
        .cloned();
    let attrs = &mut ctx.cell_mut(lc).attrs;
    attrs.insert(clock_enable_net_attr(), Property::string(enable_name));
    attrs.insert(
        shared_control_mode_attr(),
        Property::string("CLOCK_ENABLE_POS"),
    );
    if let Some(group) = group {
        attrs.insert(ids::AGRV2K_ENABLE_GROUP_ID, group);
    }
    ctx.disconnect_port(dff, ids::EN);
    Ok(())
}

/// `lift_async_clear`: as [`lift_clock_enable`] for a `$_DFF_PP0_` clear, and
/// move its clock from `C` (dff_to_lc only knows `CLK`) by hand.
pub fn lift_async_clear(ctx: &mut Ctx, dff: CellIdx, lc: CellIdx) -> Result<()> {
    if ctx.cell(dff).ty != ids::DFF_PP0 {
        return Ok(());
    }
    if !ctx.async_clear_admitted() {
        bail!(
            "agrv2k: $_DFF_PP0_ '{}' reached packing without AGRV2K_SHARED_CONTROL_ASYNC_CLEAR",
            ctx.cell_name(dff)
        );
    }
    let Some(clear) = ctx.get_port(dff, ids::R) else {
        bail!(
            "agrv2k: $_DFF_PP0_ '{}' has no async-clear net",
            ctx.cell_name(dff)
        );
    };
    let clear_name = ctx.net_name(clear).to_string();
    let attrs = &mut ctx.cell_mut(lc).attrs;
    attrs.insert(async_clear_net_attr(), Property::string(clear_name));
    attrs.insert(
        shared_control_mode_attr(),
        Property::string("ASYNC_CLEAR_POS_ZERO"),
    );
    ctx.disconnect_port(dff, ids::R);

    // Without this the packed slice's CLK stays disconnected: every
    // registered bit silently undriven.
    let Some(clock) = ctx.get_port(dff, ids::C) else {
        bail!(
            "agrv2k: $_DFF_PP0_ '{}' has no clock net",
            ctx.cell_name(dff)
        );
    };
    ctx.disconnect_port(lc, ids::CLK);
    ctx.connect_port(lc, ids::CLK, clock);
    ctx.disconnect_port(dff, ids::C);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lut_dependency() {
        assert!(init_depends_on(0xaaaa, 0));
        assert!(!init_depends_on(0xaaaa, 1));
        assert!(init_depends_on(0xff00, 3));
        assert!(!init_depends_on(0xff00, 2));
        assert_eq!(
            parse_register_input_mode("DIRECT_D_I3"),
            RegisterInputMode::DirectDI3
        );
        assert_eq!(
            parse_register_input_mode("bogus"),
            RegisterInputMode::Unknown
        );
        assert_eq!(
            register_input_mode_name(RegisterInputMode::CarrySumToFf),
            "CARRY_SUM_TO_FF"
        );
    }
}
