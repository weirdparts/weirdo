//! `RoutingFeature.prepare`: resolve every routed data pip to its selector codeword.

use super::mesh::{BASIS_CLOSED_FORM, closed_form_selector};
use super::selectors::{self, is_bram_destination};
use super::*;
use crate::cells::CellMap;
use std::collections::BTreeMap;

const ANALOG_OUTPUT_TILES: [(i64, i64); 4] = [(22, 7), (22, 8), (22, 9), (22, 10)];
const SHARED_CONTROL_RESOURCES: [&str; 5] = [
    "CtrlMUX",
    "TileClkEnMUX",
    "TileSyncMUX",
    "TileAsyncMUX",
    "TileClkMUX",
];
const NOCFG: [&str; 3] = ["BufMUX", "InputMUX", "SinkMUXPseudo"];

pub const MCU_ENTRY: [((i64, i64, i64), [(&str, i64); 2]); 3] = [
    ((14, 10, 14), [("CFG_RMUX2", 22), ("CFG_RMUX2", 28)]),
    ((14, 12, 73), [("CFG_RMUX12", 12), ("CFG_RMUX12", 18)]),
    ((14, 12, 21), [("CFG_RMUX3", 32), ("CFG_RMUX3", 38)]),
];
pub const VENDOR_OBSERVED_EXACT_MCU_ENTRY: [((i64, i64, i64, i64, i64, i64), (&str, [i64; 2])); 2] = [
    ((15, 10, 92, 13, 10, 11), ("CFG_RMUX15", [23, 28])),
    ((14, 10, 34, 13, 10, 5), ("CFG_RMUX5", [42, 48])),
];
pub const SILICON_QUALIFIED_UNSCOPED_ENTRY: ((i64, i64, i64), (&str, [i64; 2])) =
    ((11, 4, 93), ("CFG_RMUX15", [33, 39]));

fn cell_get(cell: &CellMap, x: i64, y: i64, mux: &str, sel: i64) -> Option<Bit> {
    cell.get(x as i32, y as i32, mux, sel as i32)
}

/// `resolve_selector_cells`: every key or a refusal naming the missing ones.
pub fn resolve_selector_cells(
    cell: &CellMap,
    keys: &[(i64, i64, String, i64)],
    table: &str,
    what: &str,
) -> Result<Vec<Bit>> {
    let mut bits = Vec::new();
    let mut missing = Vec::new();
    for (x, y, mux, sel) in keys {
        match cell_get(cell, *x, *y, mux, *sel) {
            Some(bit) => bits.push(bit),
            None => missing.push(format!("({x}, {y}, '{mux}', {sel})")),
        }
    }
    if !missing.is_empty() {
        bail!(
            "{what}: {table} has no config cell for {}; refusing to emit a partial selector codeword (a subset of a \
             codeword selects a different mux input, which config-accepts and does not conduct)",
            missing.join(", ")
        );
    }
    Ok(bits)
}

pub type Entry = (String, i64);

/// `_resolve_mcu_inputmux_entry`: `(entries, source_class, predicted)`.
#[allow(clippy::too_many_arguments)]
pub fn resolve_mcu_inputmux_entry(
    q32_entries: &HashMap<(i64, i64, i64, i64, i64, i64), (String, Vec<i64>)>,
    dx: i64,
    dy: i64,
    di: i64,
    sx: i64,
    sy: i64,
    si: i64,
    clean_pair: Option<(u8, u8)>,
    relative_pair: Option<(u8, u8)>,
    label: &str,
) -> Result<(Vec<Entry>, &'static str, bool)> {
    let block = 10 * di.rem_euclid(NPG_RMUX);
    let cfg = format!("CFG_RMUX{}", di.div_euclid(NPG_RMUX));
    if let Some((a, b)) = clean_pair {
        return Ok((
            vec![
                (cfg.clone(), block + i64::from(a)),
                (cfg, block + i64::from(b)),
            ],
            "conflict-free-physical-observation",
            false,
        ));
    }
    if let Some((a, b)) = relative_pair {
        return Ok((
            vec![
                (cfg.clone(), block + i64::from(a)),
                (cfg, block + i64::from(b)),
            ],
            "unanimous-relative-observation",
            false,
        ));
    }
    let key = (dx, dy, di, sx, sy, si);
    if let Some((cfg, selections)) = q32_entries.get(&key) {
        return Ok((
            selections.iter().map(|&s| (cfg.clone(), s)).collect(),
            "mcu-entry-vendor-observed-exact",
            false,
        ));
    }
    if let Some((_, (cfg, selections))) = VENDOR_OBSERVED_EXACT_MCU_ENTRY
        .iter()
        .find(|(k, _)| *k == key)
    {
        return Ok((
            selections.iter().map(|&s| (cfg.to_string(), s)).collect(),
            "mcu-entry-vendor-observed-exact",
            false,
        ));
    }
    if let Some((_, entries)) = MCU_ENTRY.iter().find(|(k, _)| *k == (dx, dy, di)) {
        return Ok((
            entries.iter().map(|(c, s)| (c.to_string(), *s)).collect(),
            "mcu-entry-curated-observation",
            false,
        ));
    }
    if SILICON_QUALIFIED_UNSCOPED_ENTRY.0 == (dx, dy, di) {
        let (cfg, selections) = SILICON_QUALIFIED_UNSCOPED_ENTRY.1;
        return Ok((
            selections.iter().map(|&s| (cfg.to_string(), s)).collect(),
            "mcu-entry-silicon-qualified-interior",
            false,
        ));
    }
    if sx == 13 {
        return Ok((
            vec![(cfg.clone(), block + 2), (cfg, block + 8)],
            "mcu-entry-inputmux-x13-formula",
            true,
        ));
    }
    bail!(
        "MCU/InputMUX entry {label} has no exact edge, no curated MCU_ENTRY row, and source x={sx} is outside the \
         InputMUX-at-x13 -> RMUX fabric-entry mechanism the fallback formula is evidenced for. Refusing to guess a \
         codeword for an unevidenced source family (see MCU_ENTRY / _mcu_entry_pair in routing.py)."
    )
}

/// `RoutingFeature.prepare`. Mutates `pad_input_used` (Python: `physical_io_state.pad_input_used`).
#[allow(clippy::too_many_arguments)]
pub fn prepare(
    data: &Data,
    options: &Options,
    tables: &RoutingSelectorTables,
    cell: &CellMap,
    physical_io: &PhysicalIoInputs,
    pad_input_used: &mut BTreeSet<PadInputUse>,
    mcu: &McuMetadata,
    mcu_cells: &IndexMap<(i64, i64, String, i64), Bit>,
    bram: &mut dyn BramRouter,
    slice_config: &HashMap<(i64, i64, String), Bit>,
    left_vendor_slices: &HashSet<(i64, i64, i64)>,
    output_modes: &HashMap<(i64, i64, i64), i64>,
    omux_sources: &HashMap<(i64, i64, i64), bool>,
    retained_withdrawn_pips: &HashSet<String>,
    q32: &Q32Inputs,
) -> Result<RoutingState> {
    let mut state = RoutingState::default();
    let logic_tile_coords = logic_tiles(data)?;
    state.admission_binding = tables.admission_binding.clone();
    let clean = &tables.clean_edge;
    let identity_conflicts = selectors::rmux_identity_conflicts(clean, &tables.relative_edge);
    let mut general: IndexMap<(i64, i64, String, String), Vec<(i64, String, i64, i64, i64)>> =
        IndexMap::new();
    let debug = options.env_set("AGRV2K_DEBUG");
    let mut unmapped_details = Vec::new();
    macro_rules! mark_unmapped {
        ($pip:expr) => {{
            state.unmapped += 1;
            if debug {
                unmapped_details.push($pip.to_string());
            }
        }};
    }
    let mesh_template = options.enabled("AGRV2K_MESH_TEMPLATE");
    let (mut exact_groups, mut clean_count, mut relative_count, mut absolute_count) =
        (0i64, 0i64, 0i64, 0i64);
    let mut provenance: BTreeMap<String, i64> = BTreeMap::new();
    let count = |provenance: &mut BTreeMap<String, i64>, class: &str, n: i64| {
        *provenance.entry(class.to_string()).or_insert(0) += n;
    };
    let q32_device = options.env("AGRV2K_DEVICE") == Some("AGRV2KQ32");
    let empty_entries = HashMap::new();
    let q32_entries = if q32_device {
        &q32.mcu_entry_hops
    } else {
        &empty_entries
    };

    let mut passthrough: HashSet<(i64, i64, i64)> = HashSet::new();
    if q32_device {
        for (_source, destination) in &q32.fixed_hops {
            let wire = parse_wire(destination)
                .with_context(|| format!("bad FIXED_HOPS wire {destination}"))?;
            passthrough.insert((wire.0, wire.1, wire.3));
        }
    }
    let replay = retained_replay_enabled(options)?;

    let present = |state: &mut RoutingState, x: i64, y: i64, index: i64| -> Result<()> {
        let key = (x, y, index);
        let Some(&registered) = omux_sources.get(&key) else {
            bail!("OMUX output ownership missing for X{x}Y{y}_OMUX{index}");
        };
        let typed_mode = output_modes.get(&(x, y, index / 3)).copied();
        if index % 3 == 1 && typed_mode.is_some_and(|m| (m != 0) != registered) {
            bail!("Typed crossbar source disagrees with OMUX ownership at {key:?}");
        }
        let bits = resolve_selector_cells(
            cell,
            &[(x, y, format!("CFG_OMUX{}", index / 3), index % 3)],
            "pips_full.csv",
            &format!("OMUX output selection at X{x}Y{y}_OMUX{index}"),
        )?;
        if replay {
            if index % 3 == 1 && output_modes.get(&(x, y, index / 3)).copied().unwrap_or(1) == 0 {
                state.clears.extend(bits);
            } else {
                state.sets.extend(bits);
            }
        } else if registered {
            state.sets.extend(bits);
        }
        Ok(())
    };

    let mut pin_entry = if crate::validate::clock_resources::pin_clock0_enabled(
        options.env("AGRV2K_PIN_CLOCK0"),
    )? {
        use crate::clockbram::pin_entry;
        pin_entry::Buffer::select(options.env(pin_entry::BUFFER_OPTION))?.configuration(data)?
    } else {
        BTreeMap::new()
    };
    if let Some(route) = crate::clockbram::enable_entry::Pin5::profile(options)? {
        pin_entry.extend(route.configuration(data)?);
    }
    if options.enabled(crate::validate::clock_resources::EXTERNAL_SITES) {
        // The clock validator owns the exact branch. assign_clocks
        // programs both selector banks, including clearing inactive bits.
        for y in 1..=3 {
            for (src, dst) in crate::validate::clock_resources::bram_site_branches(y) {
                pin_entry.insert(format!("{src}.{dst}"), Vec::new());
            }
        }
    }
    let physical_io_enabled = options.enabled("AGRV2K_PHYSICAL_IO");
    for pip in &physical_io.pips {
        let Some((source_text, destination_text)) = pip.split_once('.') else {
            bail!("routed pip {pip:?} has no source/destination separator");
        };
        if selectors::nonportable_translation(
            clean,
            &identity_conflicts,
            source_text,
            destination_text,
        ) && !retained_withdrawn_pips.contains(pip)
        {
            bail!("withdrawn selector translation: {pip}");
        }
        let (Some(source), Some(destination)) =
            (parse_wire(source_text), parse_wire(destination_text))
        else {
            continue;
        };
        let (sx, sy, sf, si) = (source.0, source.1, source.2.as_str(), source.3);
        let (dx, dy, df, di) = (
            destination.0,
            destination.1,
            destination.2.as_str(),
            destination.3,
        );
        let edge: Edge = (source.clone(), destination.clone());
        if tables.unsupported_edges.contains(&edge) {
            bail!("unsupported positioned selector: {pip}");
        }
        if sf.starts_with("CARRY") || df.starts_with("CARRY") {
            continue;
        }
        if (SHARED_CONTROL_RESOURCES.contains(&sf) || SHARED_CONTROL_RESOURCES.contains(&df))
            && (sx, sy) == (dx, dy)
            && logic_tile_coords.contains(&(sx, sy))
        {
            state.shared_control_pips.push(pip.clone());
            continue;
        }
        if let Some(fields) = pin_entry.get(pip) {
            for &(bit, value) in fields {
                if value {
                    state.sets.push(bit);
                } else {
                    state.clears.push(bit);
                }
            }
            state.mapped += 1;
            count(&mut provenance, "q32-pin21-clock-entry-witness", 1);
            continue;
        }
        let perimeter_input = sf == "InputMUX"
            && df == "RMUX"
            && (sy == 0 || sy == 13 || sx == 0 || sx == 22)
            && !ANALOG_OUTPUT_TILES.contains(&(sx, sy));
        if perimeter_input {
            let pad_key = (sx, sy, si, dx, dy, di);
            if let Some((_cfg, _selections, set_bits, clear_bits)) =
                physical_io.pad_input_edge.get(&pad_key)
            {
                pad_input_used.insert((pad_key, set_bits.clone(), clear_bits.clone()));
            } else if physical_io_enabled {
                bail!("perimeter pad-input route has no silicon-verified encoding: {pad_key:?}");
            }
        }
        // admitted_edge is empty on every supported admission surface (see select_admission_rows).
        if physical_io.physical_fixed_pip.contains(&edge) {
            state.mapped += 1;
            continue;
        }
        if let Some((cx, cy, cfg, selections, clear_scope)) = physical_io.physical_oe_pip.get(&edge)
        {
            let empty_field = IndexMap::new();
            let field_map = physical_io
                .io_cells
                .get(&(*cx, *cy, cfg.clone()))
                .unwrap_or(&empty_field);
            let field: Vec<Bit> = if clear_scope == "selector_group" {
                let groups: BTreeSet<i64> = selections.iter().map(|s| s.div_euclid(7)).collect();
                if groups.len() != 1 {
                    bail!(
                        "physical OE {cfg}{selections:?} at ({cx},{cy}) must name one nonempty seven-selector group, got {:?}",
                        groups.iter().collect::<Vec<_>>()
                    );
                }
                let group = *groups.iter().next().unwrap();
                field_map
                    .iter()
                    .filter(|(s, _)| s.div_euclid(7) == group)
                    .map(|(_, b)| *b)
                    .collect()
            } else {
                field_map.values().copied().collect()
            };
            let bits: Vec<Option<Bit>> = selections
                .iter()
                .map(|s| field_map.get(s).copied())
                .collect();
            if field.is_empty() || bits.iter().any(Option::is_none) {
                mark_unmapped!(pip);
            } else {
                state.clears.extend(field);
                state.sets.extend(bits.into_iter().flatten());
                state.mapped += 1;
            }
            continue;
        }
        if let Some((table, cfg, clear_selections, set_selections)) = mcu.exact_pips.get(&edge) {
            let lookup = |selection: i64| -> Option<Bit> {
                if table == "io" {
                    physical_io
                        .io_cells
                        .get(&(dx, dy, cfg.clone()))
                        .and_then(|f| f.get(&selection))
                        .copied()
                } else if table == "mcu" {
                    mcu_cells.get(&(dx, dy, cfg.clone(), selection)).copied()
                } else {
                    cell_get(cell, dx, dy, cfg, selection)
                }
            };
            let mut missing = false;
            let mut resolved_clears = Vec::new();
            let mut resolved_sets = Vec::new();
            for &s in clear_selections {
                match lookup(s) {
                    Some(bit) => resolved_clears.push(bit),
                    None => missing = true,
                }
            }
            for &s in set_selections {
                match lookup(s) {
                    Some(bit) => resolved_sets.push(bit),
                    None => missing = true,
                }
            }
            if missing {
                mark_unmapped!(pip);
            } else {
                state.clears.extend(resolved_clears);
                state.sets.extend(resolved_sets);
                state.mapped += 1;
            }
            continue;
        }

        if sf == "OMUX" && si % 3 != 2 && !passthrough.contains(&(sx, sy, si)) {
            present(&mut state, sx, sy, si)?;
        }
        let mut exact_pair = None;
        if is_bram_destination(dx, dy) && !tables.archival_legacy {
            exact_pair = clean
                .get(dx, dy, df, di, sf, sx, sy, si)
                .map(|(a, b)| (i64::from(a), i64::from(b)));
        }
        let vendor_key: VendorKey = (df.to_string(), dx, dy, di, sx, sy, sf.to_string(), si);
        if exact_pair.is_none()
            && is_bram_destination(dx, dy)
            && let Some(bits) = physical_io.vendor_exact.get(&vendor_key)
        {
            state.sets.extend(bits.iter().copied());
            state.mapped += 1;
            count(&mut provenance, "vendor-exact-position-observation", 1);
            continue;
        }
        let bram_mapped = bram.resolve_route(
            &source,
            &destination,
            cell,
            &mut state.sets,
            &mut state.clears,
            debug,
            exact_pair,
        )?;
        if let Some(mapped) = bram_mapped {
            if mapped {
                state.mapped += 1;
            } else {
                mark_unmapped!(pip);
            }
            continue;
        }

        if matches!(df, "BBMUXS" | "BBMUXE" | "BBMUXW") {
            let exit_key: ExitKey = (dx, dy, df.to_string(), di, sx, sy, sf.to_string(), si);
            let mut pair: Option<Vec<i64>> = mcu.exit_pairs.get(&exit_key).cloned();
            if pair.is_none() && sf == "RMUX" {
                if df == "BBMUXS" && !tables.ambiguous_bbmuxs.contains(&si) {
                    pair = pair_lookup(&BBMUXS_PAIR, si).map(|(a, b)| vec![a, b]);
                } else if df == "BBMUXE" && !tables.ambiguous_bbmuxe.contains(&si) {
                    pair = pair_lookup(&BBMUXE_PAIR, si).map(|(a, b)| vec![a, b]);
                }
            }
            let Some(pair) = pair else {
                mark_unmapped!(pip);
                continue;
            };
            let mux_name = format!("{df}{di}");
            state.clears.extend(
                mcu_cells
                    .iter()
                    .filter(|((x, y, mux, _), _)| (*x, *y) == (dx, dy) && *mux == mux_name)
                    .map(|(_, b)| *b),
            );
            let resolved: Vec<Option<Bit>> = pair
                .iter()
                .map(|&s| mcu_cells.get(&(dx, dy, mux_name.clone(), s)).copied())
                .collect();
            if resolved.iter().all(Option::is_some) {
                state.sets.extend(resolved.into_iter().flatten());
                state.mapped += 1;
            } else {
                mark_unmapped!(pip);
            }
            continue;
        }

        if perimeter_input {
            let pad_key = (sx, sy, si, dx, dy, di);
            match physical_io.pad_input_edge.get(&pad_key) {
                None => {
                    if physical_io_enabled {
                        bail!(
                            "perimeter pad-input route has no silicon-verified encoding: {pad_key:?}"
                        );
                    }
                    pad_input_used.insert((pad_key, vec![(97, 64)], vec![]));
                }
                Some((cfg, selections, set_bits, clear_bits)) => {
                    let mut found = 0;
                    for &s in selections {
                        if let Some(bit) = cell_get(cell, dx, dy, cfg, s) {
                            state.sets.push(bit);
                            found += 1;
                        }
                    }
                    if found != selections.len() {
                        bail!(
                            "pad-input config cells missing for {pad_key:?}: {cfg}{selections:?}"
                        );
                    }
                    pad_input_used.insert((pad_key, set_bits.clone(), clear_bits.clone()));
                    state.mapped += 1;
                    continue;
                }
            }
        }

        if sf == "InputMUX" && df == "RMUX" && !(sy == 0 || sy == 13 || sx == 0) {
            let clean_pair = if tables.archival_legacy {
                None
            } else {
                clean.get(dx, dy, "RMUX", di, "InputMUX", sx, sy, si)
            };
            let relative_pair = if tables.archival_legacy || clean_pair.is_some() {
                None
            } else {
                clean
                    .rel_key("RMUX", di, "InputMUX", si, dx - sx, dy - sy)
                    .and_then(|k| tables.relative_edge.map.get(&k).copied())
            };
            let label = format!("{df}{di} <- {sf}{si} @({dx},{dy})");
            let (entries, source_class, predicted) = resolve_mcu_inputmux_entry(
                q32_entries,
                dx,
                dy,
                di,
                sx,
                sy,
                si,
                clean_pair,
                relative_pair,
                &label,
            )?;
            if source_class == "conflict-free-physical-observation" {
                clean_count += 1;
            } else if source_class == "unanimous-relative-observation" {
                relative_count += 1;
            } else if predicted {
                state.predicted += 1;
            }
            count(&mut provenance, source_class, 1);
            let keys: Vec<(i64, i64, String, i64)> =
                entries.into_iter().map(|(c, s)| (dx, dy, c, s)).collect();
            state.sets.extend(resolve_selector_cells(
                cell,
                &keys,
                "pips_full.csv",
                &format!("MCU/InputMUX entry {df}{di} <- {sf}{si} @({dx},{dy})"),
            )?);
            state.mapped += 1;
            continue;
        }

        let same_tile = (sx, sy) == (dx, dy);
        if sf == "OMUX" && df == "OMUX" && same_tile && di == si - 1 {
            present(&mut state, dx, dy, di)?;
            state.mapped += 1;
            continue;
        }
        if sf == "OMUX" && df == "OMUX" && same_tile && si % 3 == 2 && di == si - 2 {
            present(&mut state, dx, dy, di)?;
            state.mapped += 1;
            continue;
        }
        if sf == "OMUX"
            && df == "IMUX"
            && same_tile
            && di % 4 == 2
            && (si == 3 * (di / 4) + 2
                || (left_vendor_slices.contains(&(sx, sy, di / 4)) && si == 3 * (di / 4) + 1))
        {
            let z = di / 4;
            match slice_config.get(&(dx, dy, format!("CFG_LUTCMUX[{}]", 2 * z))) {
                Some(&bit) => {
                    state.sets.push(bit);
                    state.mapped += 1;
                }
                None => mark_unmapped!(pip),
            }
            continue;
        }
        if sf == "OMUX" && df == "IMUX" && same_tile && si % 3 == 1 && di == 4 * (si / 3) + 3 {
            let z = di / 4;
            let selections = tables.mesh.resolve("IMUX", di, "OMUX", si, 0, 0)?;
            let mapped: Vec<Option<Bit>> = match selections {
                None => vec![],
                Some((lo, hi)) => [lo, hi]
                    .iter()
                    .map(|&s| cell_get(cell, dx, dy, &format!("CFG_IMUX{z}"), s))
                    .collect(),
            };
            let mode = slice_config.get(&(dx, dy, format!("CFG_LUTCMUX[{}]", 2 * z)));
            if let Some(&mode) = mode
                && !mapped.is_empty()
                && mapped.iter().all(Option::is_some)
            {
                state.sets.extend(mapped.into_iter().flatten());
                state.sets.push(mode);
                state.mapped += 1;
            } else {
                mark_unmapped!(pip);
            }
            continue;
        }
        if NOCFG.contains(&df) {
            continue;
        }
        let padfeed_key: PadfeedKey = (dx, dy, di, sx, sy, sf.to_string(), si);
        if let Some(bits) = physical_io.vendor_exact.get(&vendor_key) {
            state.sets.extend(bits.iter().copied());
            state.mapped += 1;
            count(&mut provenance, "vendor-exact-position-observation", 1);
            continue;
        }
        if df == "RMUX" && physical_io.padfeed_unowned.contains(&padfeed_key) {
            bail!(
                "pad-feed hop {df}{di} <- {sf}{si} @({dx},{dy}) is named in padfeed_L48_*.csv but has no harvested \
                 codeword there, no iomux_hop_vendor.csv record and no left-edge companion field. Emitting nothing \
                 gives a config-accepted image with a STATIC pin, so this fails closed instead. Harvest the hop \
                 codeword for this pad slot from a vendor build first."
            );
        }
        if df == "RMUX"
            && let Some(bits) = physical_io.padfeed_exact.get(&padfeed_key)
        {
            state.sets.extend(bits.iter().copied());
            state.mapped += 1;
            continue;
        }
        if df == "IOMUX" && physical_io.io_pad_hops.contains(&(dx, dy, di)) {
            state.mapped += 1;
            continue;
        }
        if bs(df).is_none() {
            mark_unmapped!(pip);
            continue;
        }
        general
            .entry((dx, dy, format!("CFG_{df}{}", di / npg(df)), df.to_string()))
            .or_default()
            .push((di, sf.to_string(), sx, sy, si));
    }

    let mut closed_form_count = 0i64;
    let closed_form_ok = options.raw("AGRV2K_ROUTING_ADMISSION") == Some("tiered");
    for ((dx, dy, cfg, df), edges) in &general {
        let (dx, dy, df) = (*dx, *dy, df.as_str());
        let relative_for = tables.relative_for(dx, dy);
        let rel = |sf: &str, di: i64, si: i64, sx: i64, sy: i64| -> Option<(u8, u8)> {
            clean
                .rel_key(df, di, sf, si, dx - sx, dy - sy)
                .and_then(|k| relative_for.map.get(&k).copied())
        };
        let all_block_clean = !tables.archival_legacy
            && edges.iter().all(|(di, sf, sx, sy, si)| {
                clean.contains(dx, dy, df, *di, sf, *sx, *sy, *si)
                    || rel(sf, *di, *si, *sx, *sy).is_some()
            });
        let legacy = if all_block_clean {
            None
        } else {
            Some(tables.legacy()?)
        };
        let group = legacy.and_then(|legacy| {
            let mut key_edges = edges.clone();
            key_edges.sort();
            key_edges.dedup();
            legacy.group_context.get(&(dx, dy, cfg.clone(), key_edges))
        });
        if let Some(group) = group {
            let keys: Vec<(i64, i64, String, i64)> =
                group.iter().map(|&s| (dx, dy, cfg.clone(), s)).collect();
            state.sets.extend(resolve_selector_cells(
                cell,
                &keys,
                "pips_full.csv",
                &format!("vendor-corpus context group {cfg} @({dx},{dy})"),
            )?);
            state.mapped += edges.len() as i64;
            exact_groups += 1;
            count(
                &mut provenance,
                "vendor-corpus-context-majority",
                edges.len() as i64,
            );
            continue;
        }
        for (di, sf, sx, sy, si) in edges {
            let (di, sf, sx, sy, si) = (*di, sf.as_str(), *sx, *sy, *si);
            let block = bs(df).unwrap() * di.rem_euclid(npg(df));
            let edge_tuple = (dx, dy, df.to_string(), di, sf.to_string(), sx, sy, si);
            let mut source_class = "";
            let to_i = |p: (u8, u8)| (i64::from(p.0), i64::from(p.1));
            let mut pair: Option<(i64, i64)> = if tables.archival_legacy {
                None
            } else {
                clean.get(dx, dy, df, di, sf, sx, sy, si).map(to_i)
            };
            if pair.is_some() {
                clean_count += 1;
                source_class = "conflict-free-physical-observation";
            } else {
                pair = if tables.archival_legacy {
                    None
                } else {
                    rel(sf, di, si, sx, sy).map(to_i)
                };
                if pair.is_some() {
                    relative_count += 1;
                    source_class = "unanimous-relative-observation";
                } else {
                    let conflict = tables.conflicted_edge.get(&edge_tuple).copied();
                    if let Some(c) = conflict {
                        pair = Some(c);
                        source_class = "vendor-corpus-conflicted-majority";
                    } else {
                        pair = legacy.and_then(|l| l.absolute.get(&edge_tuple).copied());
                    }
                    if pair.is_some() && conflict.is_none() {
                        absolute_count += 1;
                        source_class = "vendor-corpus-absolute-majority";
                    }
                }
            }
            if pair.is_none()
                && closed_form_ok
                && let Some(local) = closed_form_selector(df, di, sf, si, dx - sx, dy - sy)
                && tables.mesh.closed_form_is_legal_fanin(df, di, local)?
            {
                pair = Some(local);
                source_class = BASIS_CLOSED_FORM;
                closed_form_count += 1;
            }
            if pair.is_none()
                && mesh_template
                && let Some((lo, hi)) = tables.mesh.resolve(df, di, sf, si, dx - sx, dy - sy)?
            {
                pair = Some((lo - block, hi - block));
                source_class = "decoded-mesh-template-prediction";
            }
            if pair.is_none() {
                pair = predict_pair(tables, df, sf, di, si, dx - sx, dy - sy)?;
                if pair.is_some() {
                    source_class = "trained-selector-prediction";
                }
            }
            if pair.is_none() && df == "IMUX" && sf == "RMUX" && dx == sx && dy == sy {
                let index = (si.div_euclid(6) + 11).rem_euclid(27);
                pair = Some((index.rem_euclid(9), 9 + index.div_euclid(9)));
                source_class = "decoded-crossbar-closed-form";
            }
            if pair.is_none() && df == "RMUX" && sf == "RMUX" {
                let high = tables.dir_bank.get(&(dx - sx, dy - sy));
                let low = legacy.and_then(|l| l.geom_rmux.get(&(si, dx - sx, dy - sy)));
                if let (Some(&high), Some(&low)) = (high, low) {
                    pair = Some((low, high));
                    source_class = "vendor-corpus-geometric-majority";
                }
            }
            let Some(pair) = pair else {
                mark_unmapped!(format!("X{sx}Y{sy}_{sf}{si:02}.X{dx}Y{dy}_{df}{di:02}"));
                count(&mut provenance, "unresolved", 1);
                continue;
            };
            if !clean.contains(dx, dy, df, di, sf, sx, sy, si)
                && rel(sf, di, si, sx, sy).is_none()
                && !legacy.is_some_and(|l| l.absolute.contains_key(&edge_tuple))
                && source_class != BASIS_CLOSED_FORM
            {
                state.predicted += 1;
            }
            count(&mut provenance, source_class, 1);
            let keys = [
                (dx, dy, cfg.clone(), block + pair.0),
                (dx, dy, cfg.clone(), block + pair.1),
            ];
            state.sets.extend(resolve_selector_cells(
                cell,
                &keys,
                "pips_full.csv",
                &format!("{df}{di}@({dx},{dy}) <- {sf}{si}@({sx},{sy}) via {source_class}"),
            )?);
            state.mapped += 1;
        }
    }

    let closed_note = if closed_form_count != 0 {
        format!("{closed_form_count} closed-form, ")
    } else {
        String::new()
    };
    state.summary = format!(
        "data pips: {} total, {} mapped ({} groups exact, {} block-clean, {} relative-clean, {} legacy-abs, {}{} \
         predicted), {} unmapped -> {} bits",
        physical_io.pips.len(),
        state.mapped,
        exact_groups,
        clean_count,
        relative_count,
        absolute_count,
        closed_note,
        state.predicted,
        state.unmapped,
        state.sets.len()
    );
    state.provenance_counts = provenance;
    if state.unmapped != 0 && !options.enabled("AGRV2K_ALLOW_UNMAPPED") {
        bail!(
            "refusing to emit a partial bitstream: {} routed data PIP(s) have no exact encoding; set AGRV2K_DEBUG=1 \
             to identify them{}",
            state.unmapped,
            if unmapped_details.is_empty() {
                String::new()
            } else {
                format!("\nUnresolved PIPs:\n{}", unmapped_details.join("\n"))
            }
        );
    }
    if state.predicted != 0 && options.enabled("AGRV2K_CLEAN_SEL_GATE") {
        bail!(
            "refusing to emit a selector-uncertain bitstream: {} routed data PIP(s) needed a legacy or predicted \
             selector encoding",
            state.predicted
        );
    }
    Ok(state)
}

/// `sel_byteexact.predict_pair`.
fn predict_pair(
    tables: &RoutingSelectorTables,
    fam: &str,
    src_fam: &str,
    dst_idx: i64,
    src_idx: i64,
    dx: i64,
    dy: i64,
) -> Result<Option<(i64, i64)>> {
    if fam == "RMUX" && src_fam == "OMUX" {
        return Ok(Some((src_idx.div_euclid(3).rem_euclid(4), 7)));
    }
    Ok(tables
        .lut()?
        .get(&(
            fam.to_string(),
            src_fam.to_string(),
            dst_idx,
            src_idx,
            dx,
            dy,
        ))
        .copied())
}
