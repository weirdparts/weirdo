//! Core LUT/FF preparation, baseline clearing and emission (`core_logic.py`), and the routed
//! OMUX F/Q ownership it consults (`routing.omux_output_sources`).

use super::native_endpoint::Q32EndpointBels;
use super::physmap::{Site, direct_d_sites, init_bit_pos};
use super::pyval::{
    attrs, cell_type, connections, int_base, obj, params, py_str, repr_opt, repr_str, truthy,
};
use super::route_through::{
    RouteThroughPolicyError, complete_footprint_for_cell, load_footprints, routed_nets,
};
use crate::canvas::Canvas;
use crate::cells::CellMap;
use crate::data::Data;
use crate::options::Options;
use crate::ownership::Writer;
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

/// `CONSTANTS["left_vendor_slices"]`.
pub const LEFT_VENDOR_SLICES: [Site; 3] = [(14, 11, 4), (14, 11, 5), (14, 4, 0)];
const NODE_PINOUT_LEFT_SLICES: [Site; 1] = [(14, 4, 0)];

static SLICE_SITE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap());
static ANY_SLICE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_(?:DUAL_)?SLICE(\d+)").unwrap());
static OMUX_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"X(\d+)Y(\d+)_OMUX(\d+)").unwrap());

fn site(caps: &regex::Captures) -> Site {
    let n = |i: usize| caps[i].parse::<i64>().unwrap_or(i64::MAX);
    (n(1), n(2), n(3))
}

/// `routing.omux_output_sources(module)`: `(x, y, omux index) -> registered (Q) or not (F)`.
pub fn omux_output_sources(module: &Value) -> Result<HashMap<Site, bool>> {
    let mut slices: HashMap<Site, (&String, &Value)> = HashMap::new();
    for (name, instance) in obj(module, "cells") {
        if cell_type(instance) != Some("GENERIC_SLICE") {
            continue;
        }
        let bel = attrs(instance)
            .get("NEXTPNR_BEL")
            .and_then(Value::as_str)
            .unwrap_or("");
        let Some(caps) = SLICE_SITE.captures(bel) else {
            continue;
        };
        let s = site(&caps);
        if slices.contains_key(&s) {
            bail!(
                "OMUX output ownership: multiple cells at ({}, {}, {})",
                s.0,
                s.1,
                s.2
            );
        }
        slices.insert(s, (name, instance));
    }
    let mut result: HashMap<Site, bool> = HashMap::new();
    for (net_name, net) in obj(module, "netnames") {
        let route = attrs(net)
            .get("ROUTING")
            .and_then(Value::as_str)
            .unwrap_or("");
        let bits = super::pyval::list(net, "bits");
        if route.trim().is_empty() {
            continue;
        }
        let refs: BTreeSet<Site> = OMUX_REF.captures_iter(route).map(|c| site(&c)).collect();
        for (x, y, index) in refs {
            let Some(&(name, instance)) = slices.get(&(x, y, index.div_euclid(3))) else {
                continue;
            };
            let conns = connections(instance);
            let ports: Vec<&str> = ["F", "Q"]
                .into_iter()
                .filter(|port| {
                    bits.len() == 1
                        && super::pyval::as_int(&bits[0]).is_some()
                        && conns
                            .get(*port)
                            .and_then(Value::as_array)
                            .is_some_and(|b| b.as_slice() == bits)
                })
                .collect();
            if ports.len() != 1 {
                bail!(
                    "OMUX output ownership: {} on X{}Y{}_OMUX{} has no unique F/Q driver at {}",
                    net_name,
                    x,
                    y,
                    index,
                    name
                );
            }
            let registered = ports[0] == "Q";
            if registered {
                let ff = params(instance)
                    .get("FF_USED")
                    .map(py_str)
                    .unwrap_or_else(|| "0".into());
                if int_base(&ff, 2) != Some(1) {
                    if int_base(&ff, 2).is_none() {
                        bail!("invalid literal for int() with base 2: '{ff}'");
                    }
                    bail!("OMUX output ownership: Q driver {name} has no active FF");
                }
            }
            let key = (x, y, index);
            if result.get(&key).is_some_and(|&r| r != registered) {
                bail!("OMUX output ownership: F and Q share ({x}, {y}, {index})");
            }
            result.insert(key, registered);
        }
    }
    Ok(result)
}

#[derive(Clone, Debug, Default)]
pub struct CoreLogicState {
    pub lut_sets: Vec<(usize, u8)>,
    pub register_sets: Vec<(usize, u8)>,
    pub slices: Vec<Site>,
    pub clocked_tiles: BTreeSet<(i64, i64)>,
    /// Tiles whose registers synthesis tagged for the cores' clock (global line 1).
    pub core_tiles: BTreeSet<(i64, i64)>,
    /// System-clock registers in three-domain external designs.
    pub system_tiles: BTreeSet<(i64, i64)>,
    pub left_vendor_slices: BTreeSet<Site>,
    pub route_through_slices: HashSet<Site>,
    /// The `CFG_OMUX<z>` selector cells of every placed slice (`selector_cells` lookups).
    omux_cells: HashMap<Site, [Option<(usize, u8)>; 3]>,
}

pub fn require_omux(
    cells: &CellMap,
    x: i64,
    y: i64,
    z: i64,
    selection: i64,
) -> Result<(usize, u8)> {
    match cells.get(
        x as i32,
        y as i32,
        &format!("CFG_OMUX{z}"),
        selection as i32,
    ) {
        Some(bit) => Ok(bit),
        None => bail!(
            "core logic: pips_full.csv has no CFG_OMUX{z} sel {selection} cell at X{x}Y{y}; refusing to emit a slice whose output would never be presented on a mesh wire"
        ),
    }
}

fn binary(value: Option<&Value>, default: &str) -> Result<i128> {
    let text = value.map(py_str).unwrap_or_else(|| default.to_string());
    int_base(&text, 2).ok_or_else(|| {
        anyhow::anyhow!("invalid literal for int() with base 2: {}", repr_str(&text))
    })
}

/// Cross-area inputs of `CoreLogicFeature.prepare`.
pub struct CoreLogicInputs<'a> {
    pub node_pinout: bool,
    /// `retained_replay.enabled(options)`.
    pub retained_replay: bool,
    /// Additional package endpoint BELs for Q32, L64 or L100.
    pub q32_endpoint_bels: Option<&'a Q32EndpointBels>,
}

/// `CoreLogicFeature.prepare(module, selector_cells, options, CONSTANTS, chipdb_root, node_pinout)`.
pub fn prepare(
    module: &Value,
    cells: &CellMap,
    options: &Options,
    data: &Data,
    inputs: &CoreLogicInputs,
) -> Result<CoreLogicState> {
    super::native_endpoint::validate_module_native_endpoints(
        module,
        data,
        inputs.q32_endpoint_bels,
    )?;
    super::mcu_endpoint::validate_module_mcu_endpoints(module, data)?;
    let register_inputs = super::register_input::validate_module_register_inputs(module)?;
    let shared_controls = super::shared_control::validate_module_shared_controls(module)?;
    for (cell_name, requirement) in &shared_controls {
        if requirement.active(options) {
            bail!(
                "shared control: cell {} mode ASYNC_CLEAR_POS_ZERO (positive polarity, clear value 0) is unsupported physically; AGRV2K_SHARED_CONTROL_ASYNC_CLEAR is not set (the control graph, selector codewords, and HIL qualification this build carries are not admitted); refusing image emission before any bit claim",
                repr_str(cell_name)
            );
        }
    }
    let direct_sites = direct_d_sites(options)?;
    let module_cells = obj(module, "cells");
    for (cell_name, requirement) in &register_inputs {
        if requirement.mode != "DIRECT_D_I3" {
            continue;
        }
        let bel = attrs(&module_cells[cell_name]).get("NEXTPNR_BEL");
        let text = bel.map(py_str).unwrap_or_else(|| "None".into());
        let Some(caps) = SLICE_SITE.captures(&text) else {
            bail!(
                "core logic: typed register cell {} has malformed NEXTPNR_BEL {}",
                repr_str(cell_name),
                repr_opt(bel)
            );
        };
        let s = site(&caps);
        if !direct_sites.contains(&s) {
            bail!(
                "core logic: DIRECT_D_I3 cell {} at X{}Y{}_SLICE{} is outside _direct_d_sites(options); refusing unqualified direct-D presentation",
                repr_str(cell_name),
                s.0,
                s.1,
                s.2
            );
        }
    }

    let mut state = CoreLogicState::default();
    let mut routed_output_sources: Option<HashMap<Site, bool>> = None;
    let mut footprints = load_footprints(data, &data.chipdb_path("route_through_footprints.csv"))?;
    if options.enabled("AGRV2K_BRAM_SITE_READ_PATHS") {
        let experimental = load_footprints(
            data,
            &data.chipdb_path("bram_control_route_through_footprints.csv"),
        )?;
        for (s, entries) in experimental {
            footprints.insert(s, entries);
        }
    }
    let nets = routed_nets(module);
    let vendor_out_all = options.enabled("AGRV2K_VENDOR_OUT_ALL");
    let vendor_out = match options.raw("AGRV2K_VENDOR_OUT_SLICE") {
        Some(raw) if !raw.is_empty() => {
            let c = options.coordinates("AGRV2K_VENDOR_OUT_SLICE", 3)?;
            Some((c[0], c[1], c[2]))
        }
        _ => None,
    };
    if options.enabled("AGRV2K_LEFT_PAD_OUT") {
        state.left_vendor_slices.extend(LEFT_VENDOR_SLICES);
    }
    if !inputs.node_pinout {
        for s in NODE_PINOUT_LEFT_SLICES {
            state.left_vendor_slices.remove(&s);
        }
    }
    let left_non_node: BTreeSet<Site> = state
        .left_vendor_slices
        .iter()
        .filter(|s| !NODE_PINOUT_LEFT_SLICES.contains(s))
        .copied()
        .collect();

    for cell in module_cells.values() {
        let ty = cell_type(cell);
        if !matches!(ty, Some("GENERIC_SLICE" | "AGRV2K_DUAL_LUT_CONST")) {
            continue;
        }
        let bel = attrs(cell)
            .get("NEXTPNR_BEL")
            .and_then(Value::as_str)
            .unwrap_or("");
        let Some(caps) = ANY_SLICE.captures(bel) else {
            bail!("core logic: cell has no slice NEXTPNR_BEL {bel:?}")
        };
        let (x, y, z) = site(&caps);
        let direct_d_site = direct_sites.contains(&(x, y, z));
        let init = if ty == Some("AGRV2K_DUAL_LUT_CONST") {
            let value = binary(params(cell).get("VALUE"), "0")?;
            state.register_sets.push(require_omux(cells, x, y, z, 0)?);
            if value != 0 { 0xFFFF } else { 0 }
        } else {
            let Some(raw) = params(cell).get("INIT") else {
                bail!("core logic: slice has no INIT parameter")
            };
            binary(Some(raw), "0")?
        };
        state.slices.push((x, y, z));
        let explicit = attrs(cell)
            .get("AGRV2K_ROUTE_THROUGH")
            .map(py_str)
            .and_then(|t| int_base(&t, 2))
            .is_some_and(|v| v != 0);
        let mut claimed = explicit;
        if !claimed {
            claimed = match complete_footprint_for_cell(cell, &nets, &footprints) {
                Ok(footprint) => !footprint.is_empty(),
                Err(err) if err.downcast_ref::<RouteThroughPolicyError>().is_some() => false,
                Err(err) => return Err(err),
            };
        }
        if claimed {
            state.route_through_slices.insert((x, y, z));
            continue;
        }
        let bram_selection = match attrs(cell).get("AGRV2K_OMUX_SEL") {
            Some(v) => Some(binary(Some(v), "0")?),
            None => None,
        };
        let ff_used = binary(params(cell).get("FF_USED"), "0")?;
        if ff_used != 0 {
            let alternate = vendor_out_all
                || vendor_out == Some((x, y, z))
                || state.left_vendor_slices.contains(&(x, y, z))
                || direct_d_site;
            let mut selections: Vec<i64> = if alternate {
                vec![0, 1]
            } else {
                vec![bram_selection.map(|s| s as i64).unwrap_or(2)]
            };
            if bram_selection.is_some() && !alternate {
                if routed_output_sources.is_none() {
                    routed_output_sources = Some(omux_output_sources(module)?);
                }
                let sources = routed_output_sources.as_ref().unwrap();
                let mut set: BTreeSet<i64> = selections.iter().copied().collect();
                set.extend((0..3).filter(|i| sources.get(&(x, y, 3 * z + i)) == Some(&true)));
                set.retain(|i| sources.get(&(x, y, 3 * z + i)) != Some(&false));
                selections = set.into_iter().collect();
            }
            for selection in selections {
                state
                    .register_sets
                    .push(require_omux(cells, x, y, z, selection)?);
            }
            state.clocked_tiles.insert((x, y));
            match attrs(cell)
                .get("agrv2k_clock_domain")
                .and_then(Value::as_str)
            {
                Some("core") => {
                    state.core_tiles.insert((x, y));
                }
                Some(crate::clockbram::split::SYSTEM_DOMAIN) => {
                    state.system_tiles.insert((x, y));
                }
                _ => {}
            }
        } else if (vendor_out_all || state.left_vendor_slices.contains(&(x, y, z)) || direct_d_site)
            && (inputs.retained_replay
                || !(left_non_node.contains(&(x, y, z)) && truthy(connections(cell).get("F"))))
        {
            state.register_sets.push(require_omux(cells, x, y, z, 0)?);
        } else if inputs.retained_replay
            && let Some(selection) = bram_selection
        {
            state
                .register_sets
                .push(require_omux(cells, x, y, z, selection as i64)?);
        }
        for index in 0..16 {
            if (init >> index) & 1 == 0 {
                state.lut_sets.push(init_bit_pos(x, y, z, index));
            }
        }
    }
    for &(x, y, z) in &state.slices {
        let lookup = |s: i32| cells.get(x as i32, y as i32, &format!("CFG_OMUX{z}"), s);
        state
            .omux_cells
            .insert((x, y, z), [lookup(0), lookup(1), lookup(2)]);
    }
    Ok(state)
}

fn owned_slices(state: &CoreLogicState) -> impl Iterator<Item = &Site> {
    state
        .slices
        .iter()
        .filter(|s| !state.route_through_slices.contains(s))
}

pub fn clear_bitstream(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &CoreLogicState,
) -> Result<usize> {
    let mut count = 0;
    for &(x, y, z) in owned_slices(state) {
        for index in 0..16 {
            let (byte, mask) = init_bit_pos(x, y, z, index);
            if byte < canvas.image.len() {
                canvas.clear(writer, byte, mask, "LUT")?;
                count += 1;
            }
        }
        for bit in state.omux_cells[&(x, y, z)].iter().flatten() {
            if bit.0 < canvas.image.len() {
                canvas.clear(writer, bit.0, bit.1, "LUT")?;
                count += 1;
            }
        }
    }
    Ok(count)
}

pub fn writable_bits(state: &CoreLogicState) -> Vec<(usize, u8)> {
    let mut bits: BTreeSet<(usize, u8)> = state
        .lut_sets
        .iter()
        .chain(&state.register_sets)
        .copied()
        .collect();
    for &(x, y, z) in owned_slices(state) {
        bits.extend((0..16).map(|index| init_bit_pos(x, y, z, index)));
        bits.extend(state.omux_cells[&(x, y, z)].iter().flatten().copied());
    }
    bits.into_iter().collect()
}

pub fn emit_bitstream(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &CoreLogicState,
) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.lut_sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "LUT")?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn emit_register_modes(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &CoreLogicState,
) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.register_sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "register_mode")?;
            count += 1;
        }
    }
    Ok(count)
}
