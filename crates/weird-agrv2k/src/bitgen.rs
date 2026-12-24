//! The phase-driven routed-JSON to bitstream driver (`bitgen.py`, `to_bin.py`).

use crate::canvas::Canvas;
use crate::cells::{Bit, CellMap};
use crate::clockbram::{bram, clocks};
use crate::data::Data;
use crate::io::{mcu_ahb, mcu_gpio, physical_io};
use crate::logic::{
    carry, core_logic, native_endpoint::Q32EndpointBels, route_through, shared_control_graph,
};
use crate::options::Options;
use crate::routing::{
    self, BramRouter, McuMetadata, PhysicalIoInputs, Q32Inputs, RoutingSelectorTables,
};
use crate::validate::{
    claims, clock_validate, retained, selector_injectivity, silicon_negatives, special_routes,
};
use crate::{lzw, parallel, pll, q32};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const RAW_IMAGE_BYTES: usize = 99936;
const CRC_PAYLOAD_BYTES: usize = 99932;
const CRC_POLYNOMIAL: u32 = 0x04C1_1DB7;
/// Header plus decoded payload.
pub const IMAGE_BYTES: usize = 8 + RAW_IMAGE_BYTES;

/// A generated configuration image.
pub struct Output {
    /// The 99,944-byte SRAM image: 8-byte header and decoded payload (`out.bin`).
    pub image: Vec<u8>,
    /// The LZW-compressed flash form (`out.bin.comp`).
    pub compressed: Vec<u8>,
    /// Q32 pad roles (`PIN_xx` → `in`/`out`/...), empty for other packages.
    pub q32_roles: Vec<(String, String)>,
    /// Progress lines the Python reference prints.
    pub log: Vec<String>,
}

/// Generate the image for `routed` with the data directory `data_root`.
pub fn generate(routed: &Path, data_root: &Path, options: &Options) -> Result<Output> {
    // The large design-independent tables load on worker threads. Each result is consumed where
    // the Python loads it, so a refusal still surfaces in the Python order.
    std::thread::scope(|scope| {
        let chipdb_override = options.env("AGRV2K_DATA");
        let fresh = move || Data::new(data_root, chipdb_override);
        let audit = parallel::spawn(scope, move || selector_injectivity::audit(&fresh().chipdb));
        let tables = parallel::spawn(scope, move || {
            RoutingSelectorTables::load(&fresh(), options)
        });
        let base = parallel::spawn(scope, move || {
            let mut feature_map = None;
            let base = base_image(&fresh(), options, &mut feature_map);
            (base, feature_map)
        });
        let hops = parallel::spawn(scope, move || q32::vendor_hops(&fresh()));
        generate_with(
            routed,
            fresh(),
            options,
            Workers {
                audit,
                tables,
                base,
                hops,
            },
        )
    })
}

type Worker<'scope, T> = parallel::Job<'scope, T>;

struct Workers<'scope> {
    audit: Worker<'scope, Result<Vec<selector_injectivity::Violation>>>,
    tables: Worker<'scope, Result<RoutingSelectorTables>>,
    base: Worker<'scope, (Result<(Vec<u8>, Vec<u8>)>, Option<q32::FeatureMap>)>,
    hops: Worker<'scope, Result<indexmap::IndexMap<String, q32::HopCode>>>,
}

fn join<T>(worker: Worker<'_, T>) -> T {
    worker
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn generate_with(routed: &Path, data: Data, options: &Options, workers: Workers) -> Result<Output> {
    let mut log = Vec::new();
    let chipdb = data.chipdb.clone();
    let snapshot = special_routes::load_validated_routed_json(
        routed,
        "bitgen",
        &chipdb,
        options,
        options.raw("AGRV2K_SPECIAL_ROUTE_DEVDB"),
    )?;
    let canonical = special_routes::canonical_routed_sha256(&snapshot.raw);
    let mut clock_validation = clock_validate::validate_routed_clock(
        &snapshot.document,
        &chipdb,
        options,
        Some(&canonical),
        true,
    )?;
    if let Some(expected) = options.raw("AGRV2K_VALIDATED_ROUTED_SHA256") {
        let expected = expected.to_lowercase();
        if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("validated routed snapshot SHA-256 is malformed");
        }
        if snapshot.sha256 != expected {
            bail!("validated routed snapshot SHA-256 mismatch; refusing emission");
        }
    }
    let decision = claims::evaluate_policy(options, &chipdb)?;

    // prepare_design
    let document = &snapshot.document;
    special_routes::physical_top_module(document)?;
    let module = &document["modules"]["top"];
    let device = options.env_or("AGRV2K_DEVICE", "");
    if decision.policy == "release-strict" && crate::emit::device::uses_large_package_pads(device) {
        let pcf = crate::front::package_outputs::from_options(device, options)?;
        crate::front::package_outputs::check_module(module, device, &pcf, true)?;
    }
    let module_map = module
        .as_object()
        .context("modules['top'] is not an object")?;
    if let Some(hash) = retained::authenticate_replay(options, routed, module_map, &chipdb)? {
        clock_validation.quarantined_bitstream_sha256 = Some(hash);
    }
    silicon_negatives::refuse_known_silicon_negative_design(module_map, options)?;
    let violations = join(workers.audit)?;
    selector_injectivity::enforce_audited(&violations)?;
    let mut cell_map = CellMap::load(&data)?;
    let mux_groups = cell_map.groups.clone();
    bram::load_selector_cells(&data, &mut cell_map)?;
    let tables = join(workers.tables)?;
    log.extend(tables.log.iter().cloned());
    let slice_config = carry::load_slice_config(&data)?;
    let mcu_cells = routing::load_mcu_cells(&data)?;
    routing::validate_mux_ownership(module)?;

    let q32_device = options.env("AGRV2K_DEVICE") == Some("AGRV2KQ32");
    let node_pinout = !crate::emit::device::uses_large_package_pads(device)
        && physical_io::uses_node_pinout(module);
    let gpio_fields = mcu_gpio::load_exact_pip_fields(&data)?;
    let io_fields;
    let mut supplemental = vec![&gpio_fields];
    if node_pinout {
        io_fields = physical_io::load_exact_pip_fields(&data)?;
        supplemental.push(&io_fields);
    }
    let ambiguous = selector_injectivity::ambiguous_exact_pips(&chipdb, &violations)?;
    let boundary_exit_pairs: Vec<_> = q32::tables::BOUNDARY_EXIT_PAIRS
        .iter()
        .map(|&((ex, ey, ef, ei, sx, sy, sf, si), (lo, hi))| {
            (
                ((ex, ey, ef.to_string(), ei), (sx, sy, sf.to_string(), si)),
                vec![lo, hi],
            )
        })
        .collect();
    let mcu_metadata = mcu_ahb::load_routing_metadata(
        &data,
        options,
        &supplemental,
        &ambiguous,
        q32_device.then_some(boundary_exit_pairs.as_slice()),
    )?;

    let carry_state = carry::prepare(module, &slice_config, &cell_map, &data, options)?;
    let endpoint_bels = if q32_device {
        let enabled = q32::enabled_bels();
        let mut output: Vec<String> = q32::output_bels().into_iter().collect();
        output.extend(enabled.iter().map(|row| row.bel.clone()));
        let mut input: Vec<String> = q32::input_bels().into_iter().collect();
        input.extend(
            enabled
                .iter()
                .filter(|row| row.kind == "IOB")
                .map(|row| row.bel.clone()),
        );
        Some(Q32EndpointBels { output, input })
    } else if crate::emit::device::uses_large_package_pads(device) {
        let mut output: Vec<_> = crate::emit::device::package_outputs(device)
            .values()
            .map(|pad| pad.bel())
            .collect();
        let mut input: Vec<_> = crate::emit::inputs::package_inputs(device)
            .values()
            .map(|pad| pad.bel())
            .collect();
        for pad in crate::emit::enables::package_enables(device).values() {
            output.extend([pad.bel(false), pad.bel(true)]);
            input.push(pad.bel(true));
        }
        Some(Q32EndpointBels { output, input })
    } else {
        None
    };
    let core_logic_state = core_logic::prepare(
        module,
        &cell_map,
        options,
        &data,
        &core_logic::CoreLogicInputs {
            node_pinout,
            retained_replay: retained::enabled(options)?,
            q32_endpoint_bels: endpoint_bels.as_ref(),
        },
    )?;
    let mut bram_state = bram::prepare(module, &data, options)?;
    let q32_tables = if q32_device {
        let hops = join(workers.hops)?;
        Some(physical_io::Q32PadTables {
            input_edges: q32::input_edges()
                .into_iter()
                .map(|(key, (cfg, selections))| (key, (cfg, selections, Vec::new(), Vec::new())))
                .collect(),
            feed_hop_codewords: q32::feed_hop_codewords(&cell_map)?,
            vendor_hop_codewords: q32::vendor_hop_codewords(&hops, &cell_map)?,
            fixed_hops: fixed_hops(),
            pad_terminals: q32::pad_terminals().into_iter().collect(),
        })
    } else {
        None
    };
    let mut physical_io_state = physical_io::prepare(
        &data,
        module,
        &cell_map,
        tables.archival_legacy,
        options,
        q32_tables.as_ref(),
    )?;
    let identity_conflicts =
        routing::selectors::rmux_identity_conflicts(&tables.clean_edge, &tables.relative_edge);
    let withdrawn: BTreeSet<String> = physical_io_state
        .pips
        .iter()
        .filter(|pip| {
            let (source, destination) = pip.split_once('.').unwrap_or((pip.as_str(), ""));
            routing::selectors::nonportable_translation(
                &tables.clean_edge,
                &identity_conflicts,
                source,
                destination,
            )
        })
        .cloned()
        .collect();
    let (retained_withdrawn, retained_hash) =
        retained::authenticate_routing(withdrawn, routed, module_map, options)?;
    if let Some(hash) = retained_hash {
        if let Some(existing) = &clock_validation.quarantined_bitstream_sha256
            && *existing != hash
        {
            bail!("retained routing and clock image identities disagree");
        }
        clock_validation.quarantined_bitstream_sha256 = Some(hash);
    }
    let mcu_gpio_state = mcu_gpio::prepare(
        module,
        |x, y, mux, sel| {
            mcu_cells
                .get(&(x as i64, y as i64, mux.to_string(), sel as i64))
                .copied()
        },
        Some(&mut physical_io_state),
    )?;

    let routing_inputs = routing_inputs(&physical_io_state);
    let mut pad_input_used: BTreeSet<routing::PadInputUse> = physical_io_state
        .pad_input_used
        .iter()
        .map(|(key, sets, clears)| (wide6(*key), sets.clone(), clears.clone()))
        .collect();
    let mcu = McuMetadata {
        exact_pips: mcu_metadata
            .exact_pips
            .iter()
            .map(|(key, (table, group, clears, sets))| {
                (
                    wide_key(key),
                    (
                        table.clone(),
                        group.clone(),
                        wide_vec(clears),
                        wide_vec(sets),
                    ),
                )
            })
            .collect(),
        exit_pairs: mcu_metadata
            .exit_pairs
            .iter()
            .map(|((e, s), selectors)| {
                (
                    (
                        e.0 as i64,
                        e.1 as i64,
                        e.2.clone(),
                        e.3 as i64,
                        s.0 as i64,
                        s.1 as i64,
                        s.2.clone(),
                        s.3 as i64,
                    ),
                    wide_vec(selectors),
                )
            })
            .collect(),
    };
    let q32_inputs = if q32_device {
        Q32Inputs {
            fixed_hops: fixed_hops(),
            mcu_entry_hops: q32::mcu_entry_hops()?
                .into_iter()
                .map(|(key, (cfg, selections))| (wide6(key), (cfg, wide_vec(&selections))))
                .collect(),
        }
    } else {
        Q32Inputs::default()
    };
    let left_vendor_slices: HashSet<(i64, i64, i64)> = core_logic_state
        .left_vendor_slices
        .iter()
        .copied()
        .collect();
    let output_modes = routing::source_modes(module)?;
    let omux_sources = routing::omux_output_sources(module)?;
    let withdrawn_pips: HashSet<String> = retained_withdrawn.iter().cloned().collect();
    let mut routing_state = routing::prepare(
        &data,
        options,
        &tables,
        &cell_map,
        &routing_inputs,
        &mut pad_input_used,
        &mcu,
        &mcu_cells,
        &mut BramRoutes(&mut bram_state),
        &slice_config,
        &left_vendor_slices,
        &output_modes,
        &omux_sources,
        &withdrawn_pips,
        &q32_inputs,
    )?;
    log.push(routing_state.summary.clone());
    physical_io_state.pad_input_used = pad_input_used
        .into_iter()
        .map(|(key, sets, clears)| (narrow6(key), sets, clears))
        .collect();
    let delegated: Vec<Bit> = core_logic_state
        .register_sets
        .iter()
        .chain(bram_state.sets.iter())
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    routing::delegate_bits(&mut routing_state, delegated);

    let slice_lines = shared_control_graph::slice_lines_from_module(module, options)?;
    let ordinary = shared_control_graph::ordinary_slice_sites_from_module(module)?;
    let shared_control_state = shared_control_graph::prepare(
        routing_state.shared_control_pips.iter().map(String::as_str),
        &cell_map,
        &data,
        &slice_lines,
        &ordinary,
    )?;
    let mut sorted_lines: Vec<((i32, i32, i32), i64)> = slice_lines
        .iter()
        .map(|(&(x, y, z), &line)| ((x as i32, y as i32, z as i32), line))
        .collect();
    sorted_lines.sort();
    let async_clear_tiles: BTreeSet<(i32, i32)> = shared_control_state
        .tile_lines
        .keys()
        .filter(|(_, _, family, line)| family == "async_clear" && *line == 1)
        .map(|&(x, y, _, _)| (x as i32, y as i32))
        .collect();
    let validated_clock = clocks::ValidatedClock {
        system_tiles: core_logic_state
            .system_tiles
            .iter()
            .map(|&(x, y)| (x as i32, y as i32))
            .collect(),
        owner_bit: clock_validation.owner_bit,
        source_profile: clock_validation.source_profile.clone(),
        source_class: clock_validation.source_class.clone(),
        clocked_tiles: clock_validation
            .clocked_tiles
            .iter()
            .map(|&(x, y)| (x as i32, y as i32))
            .collect(),
        active_slice_leaves: clock_validation.active_slice_leaves.clone(),
        bram_edges: clock_validation.bram_edges.clone(),
        quarantined_extra_leaves: clock_validation.quarantined_extra_leaves.clone(),
        quarantined_bitstream_sha256: clock_validation.quarantined_bitstream_sha256.clone(),
        catalog_sha256: clock_validation.catalog_sha256.clone(),
        topology_sha256: clock_validation.topology_sha256.clone(),
    };
    let narrow = |tiles: &BTreeSet<(i64, i64)>| -> BTreeSet<(i32, i32)> {
        tiles.iter().map(|&(x, y)| (x as i32, y as i32)).collect()
    };
    let mut clock_state = clocks::prepare(
        &narrow(&core_logic_state.clocked_tiles),
        &bram_state.cells,
        &cell_map,
        &data,
        options,
        &validated_clock,
        &sorted_lines,
        &async_clear_tiles,
        &narrow(&core_logic_state.core_tiles),
        !bram_state.core_clock_inputs.is_empty(),
    )?;
    clocks::exclude_ownership(
        &mut clock_state,
        physical_io::writable_bits(&physical_io_state),
    );
    use crate::clockbram::pin_entry;
    let bram_clock_bits = bram::assign_clocks(
        &mut bram_state,
        &cell_map,
        (validated_clock.source_class.as_deref() == Some("PIN_BUFFER0"))
            .then(|| pin_entry::Buffer::select(options.env(pin_entry::BUFFER_OPTION)))
            .transpose()?,
    )?;
    routing::delegate_bits(&mut routing_state, bram_clock_bits);
    let route_through_state = route_through::prepare(module, &data, options)?;
    routing::delegate_bits(
        &mut routing_state,
        route_through::writable_bits(&route_through_state),
    );

    // Policy/emitter routing admission binding.
    let policy_binding = decision.routing_binding().map(|item| {
        let mut binding = serde_json::Map::new();
        for key in [
            "routing_selector_admission_sha256",
            "routing_selector_row_identities",
        ] {
            binding.insert(
                key.to_string(),
                item.get(key).cloned().unwrap_or(Value::Null),
            );
        }
        Value::Object(binding)
    });
    if policy_binding != routing_state.admission_binding {
        bail!("routing selector policy/emitter admission binding mismatch; refusing emission");
    }

    // assemble_canvas
    let (base, feature_map) = join(workers.base);
    let (header, image) = base?;
    let mut canvas = Canvas::new(header, image);
    let ownership = &mut canvas.ownership;
    let w_core = ownership.bind(
        "core_logic",
        core_logic::writable_bits(&core_logic_state),
        &[],
    )?;
    let w_carry = ownership.bind("carry", carry::writable_bits(&carry_state), &[])?;
    let w_io = ownership.bind(
        "physical_io",
        physical_io::writable_bits(&physical_io_state),
        &[],
    )?;
    let w_routing = ownership.bind("routing", routing::writable_bits(&routing_state), &[])?;
    let w_bram = ownership.bind("bram", bram::writable_bits(&bram_state), &[])?;
    let w_gpio = ownership.bind("mcu_gpio", mcu_gpio::writable_bits(&mcu_gpio_state), &[])?;
    let w_clocks = ownership.bind(
        "clocks",
        clocks::writable_bits(&clock_state),
        &clocks::writable_byte_ranges(),
    )?;
    let w_through = ownership.bind(
        "route_through",
        route_through::writable_bits(&route_through_state),
        &[],
    )?;
    let w_shared = ownership.bind(
        "shared_control",
        shared_control_graph::writable_bits(&shared_control_state),
        &[],
    )?;

    // clear_baseline_phase
    clear_default_routing(&mut canvas, &cell_map, &mux_groups)?;
    core_logic::clear_bitstream(&mut canvas, &w_core.clearing(), &core_logic_state)?;
    carry::clear_bitstream(&mut canvas, &w_carry.clearing(), &carry_state)?;
    physical_io::clear_bitstream(&mut canvas, &w_io.clearing(), &physical_io_state)?;
    routing::clear_bitstream(&mut canvas, &w_routing.clearing(), &routing_state)?;
    bram::clear_bitstream(&mut canvas, &w_bram.clearing(), &bram_state)?;

    // emit_feature_phases
    routing::emit_bitstream(&mut canvas, &w_routing, &routing_state)?;
    shared_control_graph::emit_bitstream(&mut canvas, &w_shared, &shared_control_state)?;
    mcu_gpio::emit_bitstream(&mut canvas, &w_gpio, &mcu_gpio_state)?;
    core_logic::emit_bitstream(&mut canvas, &w_core, &core_logic_state)?;
    clocks::emit_bitstream(&mut canvas, &w_clocks, &clock_state)?;
    physical_io::emit_bitstream(&mut canvas, &w_io, &physical_io_state)?;
    core_logic::emit_register_modes(&mut canvas, &w_core, &core_logic_state)?;
    bram::emit_bitstream(&mut canvas, &w_bram, &bram_state)?;
    carry::emit_bitstream(&mut canvas, &w_carry, &carry_state)?;
    let count = route_through::emit_bitstream(&mut canvas, &w_through, &route_through_state)?;
    if count > 0 {
        log.push(format!("complete route-through footprint bytes: {count}"));
    }

    // emit_preamble_phase
    clocks::emit_global(&mut canvas, &w_clocks, &clock_state, options)?;
    physical_io::emit_pad_inputs(&mut canvas, &w_io, &physical_io_state)?;
    physical_io::emit_pad_electrical(&mut canvas, &w_io, &physical_io_state)?;

    let mut q32_roles = Vec::new();
    if options.raw("AGRV2K_DEVICE") == Some("AGRV2KQ32") {
        let by_feature = match feature_map {
            Some(map) => map,
            None => q32::load_feature_map(&data)?,
        };
        let roles = q32::apply(&mut canvas.image, document, &by_feature, options)?;
        let mut sorted: Vec<(String, String)> =
            roles.into_iter().map(|(k, v)| (k, v.to_string())).collect();
        sorted.sort();
        let text = sorted
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        log.push(format!(
            "Q32 pad state: {}",
            if text.is_empty() { "all parked" } else { &text }
        ));
        q32_roles = sorted;
    }

    // write_output
    carry::audit_bitstream(&canvas.image, &carry_state)?;
    let mut crc_input = canvas.header.clone();
    crc_input.extend_from_slice(&canvas.image[..CRC_PAYLOAD_BYTES]);
    let checksum = pll::crc32_bzip2(&crc_input, CRC_POLYNOMIAL);
    canvas.image[CRC_PAYLOAD_BYTES..CRC_PAYLOAD_BYTES + 4].copy_from_slice(&checksum.to_be_bytes());
    canvas
        .ownership
        .touch_bytes(CRC_PAYLOAD_BYTES, CRC_PAYLOAD_BYTES + 4, "integrity")?;
    let mut compressed = canvas.header.clone();
    compressed.extend(lzw::encode(&canvas.image));
    silicon_negatives::refuse_known_silicon_negative_image(&canvas.header, &canvas.image)?;
    let mut image = canvas.header.clone();
    image.extend_from_slice(&canvas.image);
    if let Some(expected) = &clock_state.quarantined_bitstream_sha256
        && crate::py::sha256_hex(&image) != *expected
    {
        bail!("legacy clock admission output hash mismatch; refusing changed emission");
    }
    if let Some(trace) = options.raw("AGRV2K_OWNERSHIP_TRACE") {
        write_ownership_trace(Path::new(trace), &canvas, routed, &image, &snapshot.sha256)?;
    }
    // to_bin: the image the FCB consumes is the decoded transport form.
    let mut full = compressed[..8].to_vec();
    full.extend(lzw::decode(&compressed[8..])?);
    if full.len() != IMAGE_BYTES {
        bail!("decompressed to {}B, expected {IMAGE_BYTES}", full.len());
    }
    Ok(Output {
        image: full,
        compressed,
        q32_roles,
        log,
    })
}

/// `to_bin.py`: write `out` (decoded image) and `out.comp` (compressed), never leaving a stale
/// image behind on failure.
pub fn to_bin(routed: &Path, out: &Path, data_root: &Path, options: &Options) -> Result<Output> {
    let comp = PathBuf::from(format!("{}.comp", out.display()));
    let trace = options
        .raw("AGRV2K_OWNERSHIP_TRACE")
        .filter(|t| !t.is_empty())
        .map(PathBuf::from);
    let products: Vec<&Path> = [Some(out), Some(comp.as_path()), trace.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    for product in &products {
        if aliases(product, routed) {
            bail!(
                "to_bin emission product aliases routed input: {}",
                product.display()
            );
        }
    }
    for (index, first) in products.iter().enumerate() {
        for second in &products[index + 1..] {
            if aliases(first, second) {
                bail!("to_bin emission products alias one another");
            }
        }
    }
    for product in &products {
        match std::fs::remove_file(product) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => bail!(
                "cannot clear stale emission product {}: {error}",
                product.display()
            ),
        }
    }
    let result = generate(routed, data_root, options).and_then(|output| {
        std::fs::write(&comp, &output.compressed)?;
        std::fs::write(out, &output.image)?;
        Ok(output)
    });
    if result.is_err() {
        for product in &products {
            let _ = std::fs::remove_file(product);
        }
    }
    result
}

fn aliases(first: &Path, second: &Path) -> bool {
    let resolve = |path: &Path| {
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| std::path::absolute(path).unwrap_or_default())
    };
    resolve(first) == resolve(second)
}

/// `base_image`: the design-neutral (header, payload) the overlay is painted onto.
pub fn base_image(
    data: &Data,
    options: &Options,
    feature_map: &mut Option<q32::FeatureMap>,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let baseline = options
        .raw("AGRV2K_BASELINE")
        .filter(|path| !path.is_empty());
    match baseline {
        Some(path) if !options.enabled("AGRV2K_FROM_SCRATCH_BASE") => {
            let raw =
                std::fs::read(path).with_context(|| format!("cannot read baseline {path}"))?;
            if raw.len() < 8 {
                bail!("baseline {path} is shorter than its header");
            }
            let payload = &raw[8..];
            let image = if payload.len() == RAW_IMAGE_BYTES {
                payload.to_vec()
            } else {
                lzw::decode(payload)?
            };
            Ok((raw[..8].to_vec(), image))
        }
        _ => {
            let map = feature_map.insert(q32::load_feature_map(data)?);
            Ok((q32::header(), q32::build_frame(data, options, map)?))
        }
    }
}

/// The default-routing half of `clear_baseline_phase`: clear every RMUX/IMUX selector whose mux
/// is not saturated (all selections set) in the base.
fn clear_default_routing(
    canvas: &mut Canvas,
    cell_map: &CellMap,
    mux_groups: &indexmap::IndexMap<
        crate::cells::GroupKey,
        indexmap::IndexMap<i32, Bit>,
        crate::cells::FastHash,
    >,
) -> Result<()> {
    let length = canvas.image.len();
    let mut active: HashMap<(i32, i32, &str), HashSet<i32>> = HashMap::new();
    for ((x, y, mux, sel), &(byte, mask)) in &cell_map.cells {
        if byte < length && canvas.image[byte] & mask != 0 {
            active
                .entry((*x, *y, mux.as_str()))
                .or_default()
                .insert(*sel);
        }
    }
    let saturated: HashSet<(i32, i32, &str)> = active
        .into_iter()
        .filter(|((x, y, mux), selectors)| {
            mux_groups
                .get(&(*x, *y, mux.to_string()))
                .is_some_and(|group| {
                    !group.is_empty()
                        && group.len() == selectors.len()
                        && group.keys().all(|sel| selectors.contains(sel))
                })
        })
        .map(|(key, _)| key)
        .collect();
    for ((x, y, mux, _), &(byte, mask)) in &cell_map.cells {
        let family = crate::py::strip_digits(mux);
        if (family == "CFG_RMUX" || family == "CFG_IMUX")
            && !saturated.contains(&(*x, *y, mux.as_str()))
            && byte < length
        {
            canvas.image[byte] &= !mask;
            canvas.ownership.touch(byte, mask, "default")?;
        }
    }
    Ok(())
}

struct BramRoutes<'a>(&'a mut bram::BramState);

impl BramRouter for BramRoutes<'_> {
    fn resolve_route(
        &mut self,
        source: &routing::Wire,
        destination: &routing::Wire,
        cell: &CellMap,
        sets: &mut Vec<Bit>,
        clears: &mut Vec<Bit>,
        _debug: bool,
        exact_pair: Option<(i64, i64)>,
    ) -> Result<Option<bool>> {
        let pair = exact_pair.map(|(a, b)| [a, b]);
        bram::resolve_route(
            self.0,
            (source.0 as i32, source.1 as i32, &source.2, source.3 as i32),
            (
                destination.0 as i32,
                destination.1 as i32,
                &destination.2,
                destination.3 as i32,
            ),
            cell,
            sets,
            Some(clears),
            pair.as_ref().map(|p| &p[..]),
        )
    }
}

fn fixed_hops() -> Vec<(String, String)> {
    q32::tables::FIXED_HOPS
        .iter()
        .map(|&(s, d)| (s.to_string(), d.to_string()))
        .collect()
}

fn wide_vec(values: &[i32]) -> Vec<i64> {
    values.iter().map(|&v| v as i64).collect()
}

fn wide6(k: (i32, i32, i32, i32, i32, i32)) -> (i64, i64, i64, i64, i64, i64) {
    (
        k.0 as i64, k.1 as i64, k.2 as i64, k.3 as i64, k.4 as i64, k.5 as i64,
    )
}

fn narrow6(k: (i64, i64, i64, i64, i64, i64)) -> (i32, i32, i32, i32, i32, i32) {
    (
        k.0 as i32, k.1 as i32, k.2 as i32, k.3 as i32, k.4 as i32, k.5 as i32,
    )
}

fn wide_wire(w: &crate::io::Wire) -> routing::Wire {
    (w.0 as i64, w.1 as i64, w.2.clone(), w.3 as i64)
}

fn wide_key(key: &crate::io::PipKey) -> routing::Edge {
    (wide_wire(&key.0), wide_wire(&key.1))
}

/// The physical_io state fields routing reads, in routing's integer width.
fn routing_inputs(state: &physical_io::PhysicalIoState) -> PhysicalIoInputs {
    let padfeed = |k: &physical_io::PadfeedKey| -> routing::PadfeedKey {
        (
            k.0 as i64,
            k.1 as i64,
            k.2 as i64,
            k.3 as i64,
            k.4 as i64,
            k.5.clone(),
            k.6 as i64,
        )
    };
    PhysicalIoInputs {
        pips: state.pips.clone(),
        pad_input_edge: state
            .pad_input_edge
            .iter()
            .map(|(key, (cfg, selections, sets, clears))| {
                (
                    wide6(*key),
                    (
                        cfg.clone(),
                        wide_vec(selections),
                        sets.clone(),
                        clears.clone(),
                    ),
                )
            })
            .collect(),
        physical_fixed_pip: state.physical_fixed_pip.iter().map(wide_key).collect(),
        physical_oe_pip: state
            .physical_oe_pip
            .iter()
            .map(|(key, oe)| {
                (
                    wide_key(key),
                    (
                        oe.cfg_x as i64,
                        oe.cfg_y as i64,
                        oe.oe_cfg.clone(),
                        wide_vec(&oe.oe_sels),
                        oe.clear_scope.clone(),
                    ),
                )
            })
            .collect(),
        io_cells: state
            .io_cells
            .iter()
            .map(|((x, y, cfg), cells)| {
                (
                    (*x as i64, *y as i64, cfg.clone()),
                    cells.iter().map(|(&sel, &bit)| (sel as i64, bit)).collect(),
                )
            })
            .collect(),
        vendor_exact: state
            .vendor_exact
            .iter()
            .map(|(k, bits)| {
                (
                    (
                        k.0.clone(),
                        k.1 as i64,
                        k.2 as i64,
                        k.3 as i64,
                        k.4 as i64,
                        k.5 as i64,
                        k.6.clone(),
                        k.7 as i64,
                    ),
                    bits.clone(),
                )
            })
            .collect(),
        padfeed_unowned: state.padfeed_unowned.iter().map(padfeed).collect(),
        padfeed_exact: state
            .padfeed_exact
            .iter()
            .map(|(k, bits)| (padfeed(k), bits.clone()))
            .collect(),
        io_pad_hops: state
            .io_pad_hops
            .iter()
            .map(|&(x, y, z)| (x as i64, y as i64, z as i64))
            .collect(),
    }
}

fn write_ownership_trace(
    path: &Path,
    canvas: &Canvas,
    routed: &Path,
    image: &[u8],
    routed_sha256: &str,
) -> Result<()> {
    let (runs, counts) = canvas.ownership.runs();
    let mut report = serde_json::Map::new();
    report.insert(
        "bit_numbering".into(),
        "payload byte offset * 8 + LSB bit index".into(),
    );
    report.insert("output_sha256".into(), crate::py::sha256_hex(image).into());
    report.insert(
        "owner_bit_counts".into(),
        Value::Object(
            counts
                .into_iter()
                .map(|(owner, count)| (owner.to_string(), count.into()))
                .collect(),
        ),
    );
    report.insert("payload_bytes".into(), canvas.image.len().into());
    report.insert(
        "payload_sha256".into(),
        crate::py::sha256_hex(&canvas.image).into(),
    );
    report.insert("routed_sha256".into(), routed_sha256.to_lowercase().into());
    report.insert(
        "runs".into(),
        Value::Array(
            runs.into_iter()
                .map(|(start, end, owner)| serde_json::json!([start, end, owner]))
                .collect(),
        ),
    );
    report.insert("schema".into(), 1.into());
    report.insert(
        "source".into(),
        routed.display().to_string().replace('\\', "/").into(),
    );
    let sorted: BTreeMap<String, Value> = report.into_iter().collect();
    let mut text = serde_json::to_string_pretty(&sorted)?;
    text.push('\n');
    std::fs::write(path, text)?;
    Ok(())
}
