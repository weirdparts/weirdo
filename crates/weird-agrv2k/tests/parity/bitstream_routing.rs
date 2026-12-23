//! Behaviour carried over from the reference engine's routing-side bitstream tests: AGDB containers, typed crossbar and OMUX
//! output ownership, cross-net mux ownership, the general selector resolver, relative selector
//! inference and its withdrawals, the selector-table injectivity audit and the fail-closed
//! table-miss refusals.

use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use weird_agrv2k::Options;
use weird_agrv2k::cells::{Bit, CellMap};
use weird_agrv2k::clockbram::bram::{self, BramState, Resolver};
use weird_agrv2k::clockbram::bram_emit::{BramEmit, PORT_ENABLE_NAMES};
use weird_agrv2k::clockbram::pint::PInt;
use weird_agrv2k::csv::Table;
use weird_agrv2k::data::Data;
use weird_agrv2k::emit::routing::EdgeRow;
use weird_agrv2k::emit::routing::gates::SelectorCertainty;
use weird_agrv2k::io::{io_emit, mcu_ahb, physical_io};
use weird_agrv2k::logic::{carry, core_logic, route_through};
use weird_agrv2k::routing::mesh::Mesh;
use weird_agrv2k::routing::prepare::{
    MCU_ENTRY, SILICON_QUALIFIED_UNSCOPED_ENTRY, VENDOR_OBSERVED_EXACT_MCU_ENTRY,
    resolve_mcu_inputmux_entry, resolve_selector_cells,
};
use weird_agrv2k::routing::selectors::{
    CleanEdges, Relative, nonportable_translation, relative_edges, rmux_identity_conflicts,
};
use weird_agrv2k::routing::{
    self, BBMUXE_PAIR, BBMUXS_PAIR, BramRouter, McuMetadata, PadInputUse, PhysicalIoInputs,
    Q32Inputs, RoutingSelectorTables, RoutingState, Wire, agdb, parse_wire,
};
use weird_agrv2k::validate::selector_injectivity as si;

// ---------------------------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------------------------

fn data_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn chipdb() -> PathBuf {
    data_root().join("chipdb")
}

fn data() -> Data {
    Data::new(data_root(), None)
}

fn options(vars: &[(&str, &str)]) -> Options {
    let mut options = Options::new();
    for (name, value) in vars {
        options.set(*name, *value);
    }
    options
}

/// A scratch directory removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "parity-bitstream-routing-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of the shipped chipdb (symlinked) with some tables replaced.
fn overlay_chipdb(replace: &[(&str, &str)]) -> Scratch {
    let scratch = Scratch::new();
    for entry in std::fs::read_dir(chipdb()).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if replace.iter().any(|(n, _)| *n == name) {
            continue;
        }
        std::os::unix::fs::symlink(entry.path(), scratch.0.join(&name)).unwrap();
    }
    for (name, contents) in replace {
        scratch.write(name, contents);
    }
    scratch
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}

/// A zlib stream of stored (uncompressed) deflate blocks.
fn zlib_stored(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = if payload.is_empty() {
        vec![&[]]
    } else {
        payload.chunks(65535).collect()
    };
    for (i, chunk) in chunks.iter().enumerate() {
        out.push(u8::from(i + 1 == chunks.len()));
        let len = chunk.len() as u16;
        out.extend(len.to_le_bytes());
        out.extend((!len).to_le_bytes());
        out.extend(*chunk);
    }
    out.extend(adler32(payload).to_be_bytes());
    out
}

/// The AGDB container: magic, big-endian schema and uncompressed length, zlib payload.
fn agdb_bytes(schema: u16, length: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = b"AGDB\x00".to_vec();
    out.extend(schema.to_be_bytes());
    out.extend(length.to_be_bytes());
    out.extend(zlib_stored(payload));
    out
}

type Obs = (
    (i64, i64, &'static str, i64, &'static str, i64, i64, i64),
    (i64, i64),
);

/// A `clean_edge` table loaded from a synthetic `sel_edge_pairs.agdb`.
struct Clean {
    _dir: Scratch,
    path: PathBuf,
    edges: CleanEdges,
}

fn clean(rows: &[Obs]) -> Clean {
    let records: Vec<String> = rows
        .iter()
        .map(|((dx, dy, df, di, sf, sx, sy, si), (lo, hi))| {
            format!(r#"[["T",{dx},{dy},"{df}",{di},"{sf}",{sx},{sy},{si}],["T",{lo},{hi}]]"#)
        })
        .collect();
    let payload = format!(
        r#"{{"datasets":{{"clean_edge":[{}]}},"metadata":{{}},"schema":1}}"#,
        records.join(",")
    );
    let dir = Scratch::new();
    let path = dir.write(
        "sel_edge_pairs.agdb",
        agdb_bytes(1, payload.len() as u32, payload.as_bytes()),
    );
    let edges = CleanEdges::load(&dir.0).unwrap();
    Clean {
        _dir: dir,
        path,
        edges,
    }
}

impl Clean {
    fn has(&self, row: (i64, i64, &str, i64, &str, i64, i64, i64)) -> bool {
        let (dx, dy, df, di, sf, sx, sy, si) = row;
        self.edges.contains(dx, dy, df, di, sf, sx, sy, si)
    }

    fn relative(&self) -> Relative {
        relative_edges(&self.edges, false)
    }

    /// `nonportable_translation` with the identity conflicts derived from this table.
    fn nonportable(&self, source: &str, destination: &str) -> bool {
        let relative = self.relative();
        let conflicts = rmux_identity_conflicts(&self.edges, &relative);
        nonportable_translation(&self.edges, &conflicts, source, destination)
    }
}

/// `relative[key]`, if present.
fn rel_get(
    clean: &Clean,
    relative: &Relative,
    key: (&str, i64, &str, i64, i64, i64),
) -> Option<(i64, i64)> {
    let (df, di, sf, si, ox, oy) = key;
    clean
        .edges
        .rel_key(df, di, sf, si, ox, oy)
        .and_then(|k| relative.map.get(&k))
        .map(|&(a, b)| (i64::from(a), i64::from(b)))
}

fn rel_rejected(clean: &Clean, relative: &Relative, key: (&str, i64, &str, i64, i64, i64)) -> bool {
    let (df, di, sf, si, ox, oy) = key;
    clean
        .edges
        .rel_key(df, di, sf, si, ox, oy)
        .is_some_and(|k| relative.conflicts.contains(&k))
}

fn err<T>(result: anyhow::Result<T>) -> String {
    match result {
        Ok(_) => panic!("expected a refusal"),
        Err(error) => format!("{error:#}"),
    }
}

type CellRow<'a> = ((i32, i32, &'a str, i32), Bit);

fn cell_map(cells: &[CellRow]) -> CellMap {
    let mut map = CellMap::default();
    for &((x, y, mux, sel), bit) in cells {
        map.cells.insert((x, y, mux.to_string(), sel), bit);
    }
    map
}

/// A BRAM feature that owns no hop, or reports a fixed mapping for every hop.
struct FixedBram(Option<bool>);

impl BramRouter for FixedBram {
    fn resolve_route(
        &mut self,
        _source: &Wire,
        _destination: &Wire,
        _cell: &CellMap,
        _sets: &mut Vec<Bit>,
        _clears: &mut Vec<Bit>,
        _debug: bool,
        _exact_pair: Option<(i64, i64)>,
    ) -> anyhow::Result<Option<bool>> {
        Ok(self.0)
    }
}

#[derive(Default)]
struct Prepare<'a> {
    options: Options,
    cell: CellMap,
    physical: PhysicalIoInputs,
    pad_input_used: BTreeSet<PadInputUse>,
    mcu: McuMetadata,
    bram: Option<bool>,
    omux_sources: HashMap<(i64, i64, i64), bool>,
    withdrawn: HashSet<String>,
    tables: Option<&'a RoutingSelectorTables>,
}

impl Prepare<'_> {
    fn run(&mut self, pips: &[&str]) -> anyhow::Result<RoutingState> {
        let data = data();
        let owned;
        let tables = match self.tables {
            Some(tables) => tables,
            None => {
                owned = RoutingSelectorTables::load(&data, &self.options)?;
                &owned
            }
        };
        self.physical.pips = pips.iter().map(|p| p.to_string()).collect();
        routing::prepare(
            &data,
            &self.options,
            tables,
            &self.cell,
            &self.physical,
            &mut self.pad_input_used,
            &self.mcu,
            &IndexMap::new(),
            &mut FixedBram(self.bram),
            &HashMap::new(),
            &HashSet::new(),
            &HashMap::new(),
            &self.omux_sources,
            &self.withdrawn,
            &Q32Inputs::default(),
        )
    }
}

fn wire(text: &str) -> Wire {
    parse_wire(text).unwrap()
}

// ---------------------------------------------------------------------------------------------
// test_chipdb_schema.py
// ---------------------------------------------------------------------------------------------

/// From test_chipdb_schema.py::test_agdb_rejects_magic_schema_and_length_corruption
#[test]
fn agdb_container_rejects_bad_magic_schema_and_length() {
    let scratch = Scratch::new();
    let payload = br#"{"datasets":{"data":[]},"schema":1}"#;
    let good = scratch.write("good.agdb", agdb_bytes(1, payload.len() as u32, payload));
    assert_eq!(agdb::payload(&good).unwrap(), payload.to_vec());

    let magic = scratch.write("magic.agdb", b"pickle is not data");
    assert!(err(agdb::payload(&magic)).contains("not an AGDB"));
    let schema = scratch.write("schema.agdb", agdb_bytes(99, payload.len() as u32, payload));
    assert!(err(agdb::payload(&schema)).contains("unsupported AGDB schema"));
    let length = scratch.write("length.agdb", agdb_bytes(1, 1, payload));
    assert!(err(agdb::payload(&length)).contains("length mismatch"));
}

/// From test_chipdb_schema.py::test_shipped_runtime_databases_have_expected_schema
#[test]
fn shipped_clean_edge_table_has_its_pinned_size() {
    assert_eq!(CleanEdges::load(&chipdb()).unwrap().len(), 665_139);
}

// ---------------------------------------------------------------------------------------------
// test_crossbar_outputs.py
// ---------------------------------------------------------------------------------------------

fn typed_design(port: &str, pip: &str) -> Value {
    json!({"cells": {"source": {"type": "GENERIC_SLICE",
        "attributes": {"AGRV2K_SOURCE_TYPED_XBAR": "1", "NEXTPNR_BEL": "X14Y8_SLICE1"},
        "connections": {port: [20]}}},
        "netnames": {"data": {"bits": [20], "attributes": {"ROUTING": pip}}}})
}

/// From test_crossbar_outputs.py::test_direct_and_bridge_source_modes_follow_the_actual_output
#[test]
fn typed_source_mode_follows_the_actual_output() {
    for (port, expected) in [("F", 0), ("Q", 1)] {
        for pip in ["X14Y8_OMUX04.X14Y8_IMUX09", "X14Y8_OMUX05.X14Y8_OMUX04"] {
            let modes = routing::source_modes(&typed_design(port, pip)).unwrap();
            assert_eq!(
                modes,
                HashMap::from([((14, 8, 1), expected)]),
                "{port} {pip}"
            );
        }
    }
}

/// From test_crossbar_outputs.py::test_two_distinct_sources_cannot_select_one_lane_differently
#[test]
fn typed_lane_refuses_f_and_q_competing() {
    let mut module = typed_design("F", "X14Y8_OMUX04.X14Y8_IMUX09");
    module["cells"]["source"]["connections"]["Q"] = json!([21]);
    module["netnames"]["q"] =
        json!({"bits": [21], "attributes": {"ROUTING": "X14Y8_OMUX05.X14Y8_OMUX04"}});
    assert!(err(routing::source_modes(&module)).contains("F and Q compete"));
}

/// From test_crossbar_outputs.py::test_foreign_signal_cannot_claim_a_typed_presentation
#[test]
fn typed_lane_refuses_a_foreign_signal() {
    let mut module = typed_design("F", "X14Y8_OMUX04.X14Y8_IMUX09");
    module["netnames"]["data"]["bits"] = json!([999]);
    assert!(err(routing::source_modes(&module)).contains("matching typed source"));
}

/// From test_crossbar_outputs.py::test_native_string_marker_keeps_source_typed_encoding and
/// test_other_markers_do_not_enable_the_model
#[test]
fn typed_model_marker_is_exactly_one() {
    let mut module = typed_design("F", "X14Y8_OMUX04.X14Y8_IMUX09");
    module["cells"]["source"]["attributes"]["AGRV2K_SOURCE_TYPED_XBAR"] = json!("1 ");
    assert_eq!(
        routing::source_modes(&module).unwrap(),
        HashMap::from([((14, 8, 1), 0)])
    );
    for marker in ["0", "0 ", "10", "true", ""] {
        module["cells"]["source"]["attributes"]["AGRV2K_SOURCE_TYPED_XBAR"] = json!(marker);
        assert!(
            routing::source_modes(&module).unwrap().is_empty(),
            "{marker:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// test_routed_mux_ownership.py
// ---------------------------------------------------------------------------------------------

fn net(bit: Value, route: &str) -> Value {
    json!({"bits": [bit], "attributes": {"ROUTING": route}})
}

fn conflicting_nets() -> Value {
    json!({
        "addr_b9_zero": net(json!(9), "X14Y4_OMUX32;;1;X14Y4_RMUX60;X14Y4_OMUX32.X14Y4_RMUX60;5"),
        "addr_b11_zero": net(json!(11), "X14Y4_OMUX44;;1;X14Y4_RMUX84;X14Y4_OMUX44.X14Y4_RMUX84;5"),
        "write_controls": net(json!(20), "X15Y4_OMUX02;;1;X14Y4_RMUX60;X17Y8_RMUX03.X14Y4_RMUX60;5;\
            X14Y4_RMUX84;X14Y7_RMUX44.X14Y4_RMUX84;5"),
    })
}

/// From test_routed_mux_ownership.py::test_rejects_two_exact_routes_that_own_the_same_physical_muxes
#[test]
fn mux_ownership_refuses_two_nets_on_one_physical_mux() {
    let message = err(routing::validate_mux_ownership(
        &json!({"netnames": conflicting_nets()}),
    ));
    assert!(message.contains("cross-net physical mux ownership conflict"));
    assert!(message.contains("X14Y4_RMUX60=addr_b9_zero,write_controls"));
    assert!(message.contains("X14Y4_RMUX84=addr_b11_zero,write_controls"));
}

/// From test_routed_mux_ownership.py::test_allows_fanout_and_aliases_of_one_logical_net
#[test]
fn mux_ownership_allows_fanout_and_aliases_of_one_net() {
    let route = "X14Y4_OMUX17;;1;X14Y4_RMUX30;X14Y4_OMUX17.X14Y4_RMUX30;5;\
                 X14Y4_RMUX30;X14Y4_OMUX17.X14Y4_RMUX30;5";
    let module =
        json!({"netnames": {"ren": net(json!(20), route), "ren_alias": net(json!(20), route)}});
    assert_eq!(routing::validate_mux_ownership(&module).unwrap(), 2);
}

/// From test_routed_mux_ownership.py::test_constant_presentations_are_not_treated_as_signal_aliases
#[test]
fn mux_ownership_does_not_alias_constant_nets() {
    let module = json!({"netnames": {
        "zero_a": net(json!("0"), "X1Y1_OMUX00;;1;X1Y1_RMUX01;a;5"),
        "zero_b": net(json!("0"), "X1Y1_OMUX02;;1;X1Y1_RMUX01;b;5"),
    }});
    assert!(err(routing::validate_mux_ownership(&module)).contains("X1Y1_RMUX01=zero_a,zero_b"));
}

/// From test_routed_mux_ownership.py::test_prepare_design_fails_closed_on_cross_net_mux_ownership
#[test]
fn bitgen_refuses_cross_net_mux_ownership() {
    let scratch = Scratch::new();
    let routed =
        json!({"modules": {"top": {"netnames": conflicting_nets(), "cells": {}, "ports": {}}}});
    let path = scratch.write("conflicting-routed.json", routed.to_string());
    let message = err(weird_agrv2k::bitgen::generate(
        &path,
        &data_root(),
        &Options::new(),
    ));
    assert!(
        message.contains("cross-net physical mux ownership conflict"),
        "{message}"
    );
    assert!(message.contains("X14Y4_RMUX60=addr_b9_zero,write_controls"));
    assert!(message.contains("X14Y4_RMUX84=addr_b11_zero,write_controls"));
}

// ---------------------------------------------------------------------------------------------
// test_omux_output_selection.py
// ---------------------------------------------------------------------------------------------

fn omux_module(port: &str, offset: i64, ff_used: i64) -> Value {
    let wire = format!("X4Y5_OMUX{}", 6 + offset);
    json!({"cells": {"slice": {
        "type": "GENERIC_SLICE", "parameters": {"FF_USED": ff_used.to_string()},
        "attributes": {"NEXTPNR_BEL": "X4Y5_SLICE2"},
        "connections": {port: [10]},
    }}, "netnames": {"signal": {"bits": [10], "attributes": {
        "ROUTING": format!("{wire};X4Y5_OMUX8.{wire};1;X4Y5_OMUX8;;1")}}}})
}

fn omux_cells() -> CellMap {
    cell_map(&[
        ((4, 5, "CFG_OMUX2", 0), (100, 1)),
        ((4, 5, "CFG_OMUX2", 1), (100, 2)),
        ((4, 5, "CFG_OMUX2", 2), (100, 4)),
    ])
}

/// From test_omux_output_selection.py::test_secondary_alias_selects_actual_output and
/// test_secondary_exit_selects_actual_output
#[test]
fn omux_secondary_output_follows_explicit_ownership() {
    let tables = RoutingSelectorTables::load(&data(), &Options::new()).unwrap();
    for offset in [0, 1] {
        for (port, ff_used) in [("F", 0), ("F", 1), ("Q", 1)] {
            let sources =
                routing::omux_output_sources(&omux_module(port, offset, ff_used)).unwrap();
            let expected: Vec<Bit> = if port == "Q" {
                vec![(100, 1 << offset)]
            } else {
                vec![]
            };
            let alias = format!("X4Y5_OMUX8.X4Y5_OMUX{}", 6 + offset);
            let state = Prepare {
                cell: omux_cells(),
                omux_sources: sources.clone(),
                tables: Some(&tables),
                ..Default::default()
            }
            .run(&[&alias])
            .unwrap();
            assert_eq!((state.mapped, state.unmapped), (1, 0));
            assert_eq!(state.sets, expected, "alias {port} {ff_used} {offset}");

            let exit = format!("X4Y5_OMUX{}.X13Y4_RMUX0", 6 + offset);
            let state = Prepare {
                cell: omux_cells(),
                omux_sources: sources,
                bram: Some(true),
                tables: Some(&tables),
                ..Default::default()
            }
            .run(&[&exit])
            .unwrap();
            assert_eq!(state.sets, expected, "exit {port} {ff_used} {offset}");
        }
    }
}

/// From test_omux_output_selection.py::test_mixed_f_and_q_are_not_inferred_from_ff_used
#[test]
fn omux_mixed_f_and_q_come_from_connections_not_ff_used() {
    let mut doc = omux_module("F", 0, 1);
    doc["cells"]["slice"]["connections"]["Q"] = json!([11]);
    doc["netnames"]["signal"]["attributes"]["ROUTING"] = json!("X4Y5_OMUX6;;1");
    doc["netnames"]["q"] = json!({"bits": [11], "attributes": {"ROUTING": "X4Y5_OMUX7;;1"}});
    let expected = HashMap::from([((4, 5, 6), false), ((4, 5, 7), true)]);
    assert_eq!(routing::omux_output_sources(&doc).unwrap(), expected);
    doc["netnames"]["alias"] = doc["netnames"]["signal"].clone();
    assert_eq!(routing::omux_output_sources(&doc).unwrap(), expected);
}

/// From test_omux_output_selection.py::test_missing_or_ambiguous_ownership_rejected
#[test]
fn omux_missing_or_ambiguous_ownership_is_refused() {
    for corruption in ["missing", "both_ports", "inactive_q", "foreign_net"] {
        let mut doc = omux_module("F", 0, 0);
        match corruption {
            "missing" => doc["cells"]["slice"]["connections"] = json!({}),
            "both_ports" => doc["cells"]["slice"]["connections"]["Q"] = json!([10]),
            "inactive_q" => doc["cells"]["slice"]["connections"] = json!({"Q": [10]}),
            _ => doc["netnames"]["signal"]["bits"] = json!([99]),
        }
        let message = err(routing::omux_output_sources(&doc));
        assert!(
            message.contains("OMUX output ownership"),
            "{corruption}: {message}"
        );
    }
}

/// From test_omux_output_selection.py::test_setter_requires_explicit_ownership_and_complete_field
#[test]
fn omux_setter_requires_ownership_and_a_complete_field() {
    let tables = RoutingSelectorTables::load(&data(), &Options::new()).unwrap();
    let message = err(Prepare {
        cell: omux_cells(),
        tables: Some(&tables),
        ..Default::default()
    }
    .run(&["X4Y5_OMUX8.X4Y5_OMUX6"]));
    assert!(message.contains("ownership missing"), "{message}");
    let message = err(Prepare {
        omux_sources: HashMap::from([((4, 5, 6), false)]),
        tables: Some(&tables),
        ..Default::default()
    }
    .run(&["X4Y5_OMUX8.X4Y5_OMUX6"]));
    assert!(message.contains("no config cell"), "{message}");
}

// ---------------------------------------------------------------------------------------------
// test_pad_input_exact_route.py
// ---------------------------------------------------------------------------------------------

fn pad_input_prepare(
    physical: PhysicalIoInputs,
) -> (anyhow::Result<RoutingState>, Prepare<'static>) {
    let mut run = Prepare {
        options: options(&[("AGRV2K_PHYSICAL_IO", "1")]),
        cell: cell_map(&[
            ((18, 9, "CFG_RMUX9", 26), (300, 1)),
            ((18, 9, "CFG_RMUX9", 29), (301, 2)),
        ]),
        physical,
        ..Default::default()
    };
    run.mcu.exact_pips.insert(
        (wire("X18Y13_InputMUX07"), wire("X18Y9_RMUX56")),
        ("logic".into(), "CFG_RMUX9".into(), vec![], vec![26, 29]),
    );
    let result = run.run(&["X18Y13_InputMUX07.X18Y9_RMUX56"]);
    (result, run)
}

/// From test_pad_input_exact_route.py::test_exact_first_hop_keeps_selector_and_pad_enable_codewords
#[test]
fn exact_pad_input_first_hop_keeps_selector_and_pad_enable() {
    let key = (18, 13, 7, 18, 9, 56);
    let mut physical = PhysicalIoInputs::default();
    physical.pad_input_edge.insert(
        key,
        ("CFG_RMUX9".into(), vec![26, 29], vec![(92, 64)], vec![]),
    );
    let (result, run) = pad_input_prepare(physical);
    let state = result.unwrap();
    assert_eq!((state.mapped, state.unmapped), (1, 0));
    assert_eq!(state.sets, vec![(300, 1), (301, 2)]);
    assert_eq!(
        run.pad_input_used,
        BTreeSet::from([(key, vec![(92, 64)], vec![])])
    );
}

/// From test_pad_input_exact_route.py::test_exact_selector_cannot_bypass_missing_pad_activation_metadata
#[test]
fn exact_pad_input_selector_needs_pad_activation_metadata() {
    let (result, _) = pad_input_prepare(PhysicalIoInputs::default());
    assert!(err(result).contains("perimeter pad-input route has no silicon-verified encoding"));
}

// ---------------------------------------------------------------------------------------------
// test_positioned_selector_exclusions.py
// ---------------------------------------------------------------------------------------------

/// From test_positioned_selector_exclusions.py::test_direct_pack_rejects_unsupported_selector_before_fallback
#[test]
fn unsupported_positioned_selector_is_refused_before_any_fallback() {
    // AGRV2K_RESEARCH_UNSAFE is not exercised: it needs selector_conflict_atlas.agdb,
    // which is not shipped.
    for environment in [
        vec![],
        vec![("AGRV2K_ROUTING_ADMISSION", "tiered")],
        vec![("AGRV2K_ALLOW_UNMAPPED", "1")],
    ] {
        let opts = options(&environment);
        let tables = RoutingSelectorTables::load(&data(), &opts).unwrap();
        for pip in [
            "X11Y4_RMUX09.X11Y4_RMUX38",
            "X11Y4_RMUX9.X11Y4_RMUX38",
            "X15Y3_RMUX14.X15Y4_RMUX61",
        ] {
            let message = err(Prepare {
                options: opts.clone(),
                withdrawn: HashSet::from([pip.to_string()]),
                tables: Some(&tables),
                ..Default::default()
            }
            .run(&[pip]));
            assert!(
                message.contains(&format!("unsupported positioned selector: {pip}")),
                "{environment:?}: {message}"
            );
        }
    }
}

fn strict_graph_pips(extra: &[(&str, &str)]) -> HashSet<String> {
    let mut opts = options(&[
        ("AGRV2K_CONDUCTION_GATE", "1"),
        ("AGRV2K_HW_CARRY", "1"),
        ("AGRV2K_LEDPADS", "1"),
        ("AGRV2K_STRICT_GATE", "1"),
        ("AGRV2K_XBAR_CONDUCT", "1"),
        ("AGRV2K_CLEAN_SEL_GATE", "1"),
    ]);
    for (name, value) in extra {
        opts.set(*name, *value);
    }
    let arch = weird_agrv2k::emit::build(opts, &data_root()).unwrap();
    arch.rec.pips.iter().map(|p| p.name.clone()).collect()
}

fn assert_positioned_exclusions(pips: &HashSet<String>) {
    assert!(!pips.contains("X11Y4_RMUX09.X11Y4_RMUX38"));
    assert!(!pips.contains("X15Y3_RMUX14.X15Y4_RMUX61"));
    let neighbors: [(&str, &[&str]); 2] = [
        (
            "X11Y4_RMUX38",
            &[
                "X12Y4_RMUX33",
                "X11Y1_RMUX09",
                "X11Y2_RMUX09",
                "X11Y3_RMUX09",
                "X7Y4_RMUX81",
                "X9Y4_RMUX81",
                "X10Y4_RMUX81",
            ],
        ),
        (
            "X15Y4_RMUX61",
            &[
                "X11Y4_RMUX38",
                "X12Y4_RMUX38",
                "X13Y4_RMUX38",
                "X14Y4_RMUX38",
                "X16Y4_RMUX86",
                "X17Y4_RMUX86",
                "X15Y1_RMUX62",
                "X15Y2_RMUX62",
                "X15Y3_RMUX62",
                "X15Y5_RMUX14",
                "X15Y6_RMUX14",
                "X15Y7_RMUX14",
                "X15Y8_RMUX14",
            ],
        ),
    ];
    let missing: Vec<String> = neighbors
        .iter()
        .flat_map(|(destination, sources)| {
            sources.iter().map(move |s| format!("{s}.{destination}"))
        })
        .filter(|pip| !pips.contains(pip))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// From test_positioned_selector_exclusions.py::test_unresolved_inputs_are_excluded_without_removing_calibrated_neighbors[strict]
#[test]
fn strict_graph_excludes_unresolved_inputs_but_keeps_calibrated_neighbors() {
    assert_positioned_exclusions(&strict_graph_pips(&[]));
}

/// From test_positioned_selector_exclusions.py::test_unresolved_inputs_are_excluded_without_removing_calibrated_neighbors[tiered]
#[test]
fn tiered_graph_excludes_unresolved_inputs_but_keeps_calibrated_neighbors() {
    assert_positioned_exclusions(&strict_graph_pips(&[(
        "AGRV2K_ROUTING_ADMISSION",
        "tiered",
    )]));
}

// ---------------------------------------------------------------------------------------------
// test_mcu_entry_selector.py
// ---------------------------------------------------------------------------------------------

type EntryResult = anyhow::Result<(Vec<(String, i64)>, &'static str, bool)>;

fn mcu_entry(
    (dx, dy, di, sx, sy, si): (i64, i64, i64, i64, i64, i64),
    clean_pair: Option<(u8, u8)>,
    relative_pair: Option<(u8, u8)>,
) -> EntryResult {
    resolve_mcu_inputmux_entry(
        &HashMap::new(),
        dx,
        dy,
        di,
        sx,
        sy,
        si,
        clean_pair,
        relative_pair,
        "label",
    )
}

fn entries(list: &[(&str, i64)]) -> Vec<(String, i64)> {
    list.iter().map(|(c, s)| (c.to_string(), *s)).collect()
}

/// From test_mcu_entry_selector.py::test_mcu_entry_pair_literal_values_unchanged and
/// test_vendor_observed_exact_mcu_entry_literals
#[test]
fn curated_mcu_entry_tables_are_pinned() {
    assert_eq!(
        MCU_ENTRY,
        [
            ((14, 10, 14), [("CFG_RMUX2", 22), ("CFG_RMUX2", 28)]),
            ((14, 12, 73), [("CFG_RMUX12", 12), ("CFG_RMUX12", 18)]),
            ((14, 12, 21), [("CFG_RMUX3", 32), ("CFG_RMUX3", 38)]),
        ]
    );
    assert_eq!(
        VENDOR_OBSERVED_EXACT_MCU_ENTRY,
        [
            ((15, 10, 92, 13, 10, 11), ("CFG_RMUX15", [23, 28])),
            ((14, 10, 34, 13, 10, 5), ("CFG_RMUX5", [42, 48])),
        ]
    );
    assert_eq!(
        SILICON_QUALIFIED_UNSCOPED_ENTRY,
        ((11, 4, 93), ("CFG_RMUX15", [33, 39]))
    );
}

/// From test_mcu_entry_selector.py::test_mcu_entry_pair_matches_curated_ground_truth,
/// test_mcu_entry_pair_is_a_fixed_offset_from_the_rmux_block and the formula half of
/// test_vendor_observed_exact_mcu_entry_literals
#[test]
fn x13_entry_formula_is_block_plus_two_and_eight_and_matches_curated_rows() {
    // At a destination with no curated row the formula answers; it must agree with each
    // curated row for the same RMUX index.
    for ((_, _, di), expected) in MCU_ENTRY {
        let (got, class, predicted) = mcu_entry((17, 9, di, 13, 9, 0), None, None).unwrap();
        assert_eq!(class, "mcu-entry-inputmux-x13-formula");
        assert!(predicted);
        assert_eq!(got, entries(&expected), "RMUX{di}");
        let block = 10 * (di % 6);
        assert_eq!((got[0].1 - block, got[1].1 - block), (2, 8));
    }
    let formula = |di| mcu_entry((17, 9, di, 13, 9, 0), None, None).unwrap().0;
    assert_eq!(
        formula(92),
        entries(&[("CFG_RMUX15", 22), ("CFG_RMUX15", 28)])
    );
    assert_eq!(
        formula(34),
        entries(&[("CFG_RMUX5", 42), ("CFG_RMUX5", 48)])
    );
}

/// From test_mcu_entry_selector.py::test_resolve_uses_exact_vendor_observation_before_formula
#[test]
fn mcu_entry_uses_exact_vendor_observation_before_formula() {
    for (key, expected) in [
        (
            (15, 10, 92, 13, 10, 11),
            [("CFG_RMUX15", 23), ("CFG_RMUX15", 28)],
        ),
        (
            (14, 10, 34, 13, 10, 5),
            [("CFG_RMUX5", 42), ("CFG_RMUX5", 48)],
        ),
    ] {
        let (got, class, predicted) = mcu_entry(key, None, None).unwrap();
        assert_eq!(got, entries(&expected));
        assert_eq!(class, "mcu-entry-vendor-observed-exact");
        assert!(!predicted);
    }
}

/// From test_mcu_entry_selector.py::test_resolve_prefers_clean_edge_observation_over_the_formula
#[test]
fn mcu_entry_prefers_clean_edge_observation() {
    let (got, class, predicted) = mcu_entry((14, 10, 14, 13, 10, 0), Some((1, 7)), None).unwrap();
    assert_eq!(class, "conflict-free-physical-observation");
    assert!(!predicted);
    let block = 10 * (14 % 6);
    assert_eq!(
        got,
        entries(&[("CFG_RMUX2", block + 1), ("CFG_RMUX2", block + 7)])
    );
}

/// From test_mcu_entry_selector.py::test_resolve_prefers_relative_edge_observation_over_the_formula
#[test]
fn mcu_entry_prefers_relative_edge_observation() {
    let (got, class, predicted) = mcu_entry((14, 10, 14, 13, 10, 0), None, Some((0, 6))).unwrap();
    assert_eq!(class, "unanimous-relative-observation");
    assert!(!predicted);
    let block = 10 * (14 % 6);
    assert_eq!(
        got,
        entries(&[("CFG_RMUX2", block), ("CFG_RMUX2", block + 6)])
    );
}

/// From test_mcu_entry_selector.py::test_resolve_prefers_curated_mcu_entry_over_the_formula
#[test]
fn mcu_entry_prefers_curated_row() {
    let (got, class, predicted) = mcu_entry((14, 10, 14, 13, 10, 0), None, None).unwrap();
    assert_eq!(class, "mcu-entry-curated-observation");
    assert!(!predicted);
    assert_eq!(got, entries(&MCU_ENTRY[0].1));
}

/// From test_mcu_entry_selector.py::test_resolve_uses_only_the_pinned_silicon_qualified_interior_entry
#[test]
fn mcu_entry_uses_the_pinned_silicon_qualified_interior_entry() {
    let (got, class, predicted) = mcu_entry((11, 4, 93, 11, 4, 11), None, None).unwrap();
    assert_eq!(class, "mcu-entry-silicon-qualified-interior");
    assert!(!predicted);
    assert_eq!(got, entries(&[("CFG_RMUX15", 33), ("CFG_RMUX15", 39)]));
}

/// From test_mcu_entry_selector.py::test_resolve_falls_back_to_the_formula_only_at_sx_13
#[test]
fn mcu_entry_formula_fires_at_source_x13() {
    let (got, class, predicted) = mcu_entry((17, 9, 7, 13, 9, 0), None, None).unwrap();
    assert_eq!(class, "mcu-entry-inputmux-x13-formula");
    assert!(predicted);
    assert_eq!(got, entries(&[("CFG_RMUX1", 12), ("CFG_RMUX1", 18)]));
}

/// From test_mcu_entry_selector.py::test_resolve_fails_closed_outside_inputmux_at_x13
#[test]
fn mcu_entry_refuses_sources_off_x13() {
    for sx in [0, 1, 12, 14, 17, 20] {
        let message = err(mcu_entry((17, 9, 7, sx, 9, 0), None, None));
        assert!(message.contains("InputMUX-at-x13"), "{sx}: {message}");
    }
}

// ---------------------------------------------------------------------------------------------
// test_routing_selectors.py
// ---------------------------------------------------------------------------------------------

/// From test_routing_selectors.py::test_inference_yields_to_exact_source_identity_at_the_destination
#[test]
fn inferred_translation_yields_to_exact_source_identity() {
    type Case = (
        i64,
        i64,
        (i64, i64),
        &'static [(i64, i64)],
        (i64, i64, i64, i64, i64, (i64, i64)),
    );
    let cases: [Case; 3] = [
        (
            95,
            19,
            (0, -1),
            &[(5, 2), (14, 10)],
            (16, 4, 16, 8, 67, (6, 9)),
        ),
        (
            34,
            57,
            (0, 1),
            &[(2, 3), (14, 3)],
            (16, 5, 16, 1, 9, (2, 9)),
        ),
        (11, 17, (1, 0), &[(3, 5), (7, 8)], (9, 6, 9, 2, 23, (1, 7))),
    ];
    for (destination, source, (ox, oy), support, (dx, dy, sx, sy, si, pair)) in cases {
        let mut rows: Vec<Obs> = support
            .iter()
            .map(|&(x, y)| {
                (
                    (x, y, "RMUX", destination, "RMUX", x - ox, y - oy, source),
                    pair,
                )
            })
            .collect();
        let observed = (dx, dy, "RMUX", destination, "RMUX", sx, sy, si);
        let proposed = (
            dx,
            dy,
            "RMUX",
            destination,
            "RMUX",
            dx - ox,
            dy - oy,
            source,
        );
        rows.push((observed, pair));
        let table = clean(&rows);
        let relative = table.relative();
        assert_eq!(
            rel_get(
                &table,
                &relative,
                ("RMUX", destination, "RMUX", source, ox, oy)
            ),
            Some(pair)
        );
        let conflicts = rmux_identity_conflicts(&table.edges, &relative);
        let key = |e: (i64, i64, &str, i64, &str, i64, i64, i64)| {
            table
                .edges
                .key(e.0, e.1, e.2, e.3, e.4, e.5, e.6, e.7)
                .unwrap()
        };
        assert!(conflicts.contains(&key(proposed)));
        assert!(!conflicts.contains(&key(observed)));
        assert!(nonportable_translation(
            &table.edges,
            &conflicts,
            &format!("X{}Y{}_RMUX{source:02}", dx - ox, dy - oy),
            &format!("X{dx}Y{dy}_RMUX{destination:02}"),
        ));
        assert!(!table.nonportable(
            &format!("X{sx}Y{sy}_RMUX{si:02}"),
            &format!("X{dx}Y{dy}_RMUX{destination:02}"),
        ));
        assert!(table.has(observed) && !table.has(proposed));

        // An explicitly observed alias is evidence, not an inferred second source.
        rows.push((proposed, pair));
        let aliased = clean(&rows);
        let conflicts = rmux_identity_conflicts(&aliased.edges, &aliased.relative());
        let k = aliased
            .edges
            .key(
                proposed.0, proposed.1, proposed.2, proposed.3, proposed.4, proposed.5, proposed.6,
                proposed.7,
            )
            .unwrap();
        assert!(!conflicts.contains(&k));
    }
}

/// From test_routing_selectors.py::test_source_identity_guard_does_not_invent_cross_family_alias_rules
#[test]
fn source_identity_guard_does_not_invent_cross_family_aliases() {
    let table = clean(&[
        ((3, 5, "RMUX", 11, "RMUX", 2, 5, 17), (1, 7)),
        ((9, 6, "RMUX", 11, "IMUX", 9, 6, 23), (1, 7)),
        ((10, 6, "RMUX", 11, "RMUX", 10, 2, 23), (2, 7)),
    ]);
    let conflicts = rmux_identity_conflicts(&table.edges, &table.relative());
    let proposed = table.edges.key(9, 6, "RMUX", 11, "RMUX", 8, 6, 17).unwrap();
    assert!(!conflicts.contains(&proposed));
    assert!(!table.nonportable("X8Y6_RMUX17", "X9Y6_RMUX11"));
}

/// Builds the table, asserts the relative key is rejected and the table is unchanged, then
/// checks the nonportable verdict for each `(source, destination, expected)`.
fn assert_withdrawn(
    rows: &[Obs],
    key: (&str, i64, &str, i64, i64, i64),
    verdicts: &[(&str, &str, bool)],
) {
    let table = clean(rows);
    let relative = table.relative();
    assert!(rel_rejected(&table, &relative, key), "{key:?} not rejected");
    assert_eq!(
        rel_get(&table, &relative, key),
        None,
        "{key:?} still relative"
    );
    for row in rows {
        assert!(table.has(row.0), "exact row {:?} lost", row.0);
    }
    assert_eq!(
        table.edges.len(),
        rows.iter().map(|r| r.0).collect::<HashSet<_>>().len()
    );
    for (source, destination, expected) in verdicts {
        assert_eq!(
            table.nonportable(source, destination),
            *expected,
            "{source} -> {destination}"
        );
    }
}

/// From test_routing_selectors.py::test_fifo_boundary_observations_preserve_exact_edges_without_translation
#[test]
fn fifo_boundary_observations_stay_exact_without_translation() {
    type Case = (i64, i64, (i64, i64), &'static [(i64, i64)], Obs);
    let cases: [Case; 2] = [
        (
            58,
            39,
            (0, -1),
            &[(5, 2), (14, 10), (20, 10)],
            ((15, 6, "RMUX", 58, "RMUX", 15, 10, 87), (6, 9)),
        ),
        (
            85,
            68,
            (-1, 0),
            &[(19, 1), (19, 6), (19, 11)],
            ((14, 6, "RMUX", 85, "RMUX", 18, 6, 20), (1, 8)),
        ),
    ];
    for (destination, source, (ox, oy), support, alternative) in cases {
        let pair = alternative.1;
        let mut rows: Vec<Obs> = support
            .iter()
            .map(|&(x, y)| {
                (
                    (x, y, "RMUX", destination, "RMUX", x - ox, y - oy, source),
                    pair,
                )
            })
            .collect();
        rows.push(alternative);
        let mut verdicts: Vec<(String, String, bool)> = support
            .iter()
            .map(|&(x, y)| {
                (
                    format!("X{}Y{}_RMUX{source:02}", x - ox, y - oy),
                    format!("X{x}Y{y}_RMUX{destination:02}"),
                    false,
                )
            })
            .collect();
        for (x, y) in [(14, 6), (16, 7), (18, 8)] {
            verdicts.push((
                format!("X{}Y{}_RMUX{source:02}", x - ox, y - oy),
                format!("X{x}Y{y}_RMUX{destination:02}"),
                true,
            ));
        }
        let (dx, dy, df, di, sf, sx, sy, si) = alternative.0;
        verdicts.push((
            format!("X{sx}Y{sy}_{sf}{si:02}"),
            format!("X{dx}Y{dy}_{df}{di:02}"),
            false,
        ));
        let borrowed: Vec<(&str, &str, bool)> = verdicts
            .iter()
            .map(|(s, d, e)| (s.as_str(), d.as_str(), *e))
            .collect();
        assert_withdrawn(
            &rows,
            ("RMUX", destination, "RMUX", source, ox, oy),
            &borrowed,
        );
        let table = clean(&rows);
        let relative = table.relative();
        assert_eq!(
            rel_get(&table, &relative, (df, di, sf, si, dx - sx, dy - sy)),
            Some(pair)
        );
    }
}

/// From test_routing_selectors.py::test_row_one_rmux27_boundary_observations_do_not_translate_to_interior
#[test]
fn row_one_rmux27_boundary_observations_do_not_translate() {
    let rows = [
        ((13, 4, "RMUX", 20, "RMUX", 13, 1, 27), (2, 9)),
        ((21, 4, "RMUX", 20, "RMUX", 21, 1, 27), (2, 9)),
        ((18, 5, "RMUX", 20, "RMUX", 18, 1, 75), (2, 9)),
    ];
    assert_withdrawn(
        &rows,
        ("RMUX", 20, "RMUX", 27, 0, 3),
        &[
            ("X18Y2_RMUX27", "X18Y5_RMUX20", true),
            ("X13Y1_RMUX27", "X13Y4_RMUX20", false),
            ("X21Y1_RMUX27", "X21Y4_RMUX20", false),
            ("X18Y1_RMUX75", "X18Y5_RMUX20", false),
        ],
    );
    let table = clean(&rows);
    assert_eq!(
        rel_get(&table, &table.relative(), ("RMUX", 20, "RMUX", 75, 0, 4)),
        Some((2, 9))
    );
}

/// From test_routing_selectors.py::test_boundary_only_rmux_turnback_is_not_exported_to_interior
#[test]
fn boundary_only_rmux69_turnback_is_not_exported() {
    let mut rows: Vec<Obs> = (1..11)
        .map(|y| ((20, y, "RMUX", 69, "RMUX", 20, y, 15), (0, 8)))
        .collect();
    rows.push(((14, 7, "RMUX", 69, "RMUX", 15, 7, 63), (5, 7)));
    assert_withdrawn(
        &rows,
        ("RMUX", 69, "RMUX", 15, 0, 0),
        &[
            ("X14Y7_RMUX15", "X14Y7_RMUX69", true),
            ("X15Y7_RMUX63", "X14Y7_RMUX69", false),
            ("X20Y7_RMUX15", "X20Y7_RMUX69", false),
        ],
    );
    let table = clean(&rows);
    assert_eq!(
        rel_get(&table, &table.relative(), ("RMUX", 69, "RMUX", 63, -1, 0)),
        Some((5, 7))
    );
}

/// From test_routing_selectors.py::test_row_three_rmux_feedback_observation_is_not_exported
#[test]
fn row_three_rmux7_feedback_observation_is_not_exported() {
    let mut rows: Vec<Obs> = [2, 3, 4, 10, 14, 20]
        .iter()
        .map(|&x| ((x, 3, "RMUX", 46, "RMUX", x, 2, 7), (2, 9)))
        .collect();
    rows.push(((14, 12, "RMUX", 46, "RMUX", 14, 8, 55), (2, 9)));
    assert_withdrawn(&rows, ("RMUX", 46, "RMUX", 7, 0, 1), &[]);
    let table = clean(&rows);
    assert_eq!(
        rel_get(&table, &table.relative(), ("RMUX", 46, "RMUX", 55, 0, 4)),
        Some((2, 9))
    );
}

/// From test_routing_selectors.py::test_supplemental_paths_cannot_restore_withdrawn_translations
#[test]
fn supplemental_paths_cannot_restore_withdrawn_translations() {
    let table = clean(&[((14, 3, "RMUX", 46, "RMUX", 14, 2, 7), (2, 9))]);
    assert!(table.nonportable("X14Y11_RMUX07", "X14Y12_RMUX46"));
    assert!(!table.nonportable("X14Y2_RMUX7", "X14Y3_RMUX46"));
    assert!(!table.nonportable("X14Y12_RMUX46", "X14Y12_IMUX00"));
    assert!(!table.nonportable("special", "X14Y12_IMUX00"));
}

/// From test_routing_selectors.py::test_row_three_rmux87_alu_target_translation_is_not_exported
#[test]
fn row_three_rmux87_alu_target_translation_is_not_exported() {
    let mut rows: Vec<Obs> = [2, 3, 4, 10, 14, 20]
        .iter()
        .map(|&x| ((x, 3, "RMUX", 59, "RMUX", x, 2, 87), (2, 9)))
        .collect();
    rows.push(((14, 12, "RMUX", 59, "RMUX", 14, 8, 39), (2, 9)));
    assert_withdrawn(
        &rows,
        ("RMUX", 59, "RMUX", 87, 0, 1),
        &[
            ("X14Y11_RMUX87", "X14Y12_RMUX59", true),
            ("X14Y2_RMUX87", "X14Y3_RMUX59", false),
            ("X14Y8_RMUX39", "X14Y12_RMUX59", false),
        ],
    );
    let table = clean(&rows);
    assert_eq!(
        rel_get(&table, &table.relative(), ("RMUX", 59, "RMUX", 39, 0, 4)),
        Some((2, 9))
    );
}

/// From test_routing_selectors.py::test_relative_selector_promotion_is_unanimous_and_fail_closed
#[test]
fn relative_promotion_is_unanimous_and_fail_closed() {
    let table = clean(&[
        ((10, 5, "RMUX", 3, "OMUX", 9, 5, 7), (1, 7)),
        ((11, 6, "RMUX", 3, "OMUX", 10, 6, 7), (1, 7)),
        ((12, 7, "RMUX", 3, "OMUX", 11, 7, 7), (2, 8)),
        ((20, 4, "IMUX", 1, "RMUX", 20, 4, 9), (0, 6)),
    ]);
    let relative = table.relative();
    assert_eq!(
        rel_get(&table, &relative, ("RMUX", 3, "OMUX", 7, 1, 0)),
        None
    );
    assert!(rel_rejected(
        &table,
        &relative,
        ("RMUX", 3, "OMUX", 7, 1, 0)
    ));
    assert_eq!(
        rel_get(&table, &relative, ("IMUX", 1, "RMUX", 9, 0, 0)),
        Some((0, 6))
    );
}

/// From test_routing_selectors.py::test_column_sixteen_rmux03_turnback_does_not_translate_east
#[test]
fn column_sixteen_rmux03_turnback_does_not_translate_east() {
    let mut rows: Vec<Obs> = (5..13)
        .map(|y| ((16, y, "RMUX", 14, "RMUX", 15, y, 3), (5, 8)))
        .collect();
    rows.push(((20, 12, "RMUX", 14, "RMUX", 16, 12, 51), (5, 8)));
    rows.push(((20, 12, "RMUX", 14, "RMUX", 18, 12, 51), (3, 8)));
    assert_withdrawn(
        &rows,
        ("RMUX", 14, "RMUX", 3, 1, 0),
        &[
            ("X19Y12_RMUX03", "X20Y12_RMUX14", true),
            ("X15Y12_RMUX03", "X16Y12_RMUX14", false),
            ("X18Y12_RMUX51", "X20Y12_RMUX14", false),
        ],
    );
}

/// From test_routing_selectors.py::test_row_three_rmux50_turnback_does_not_translate_to_interior
#[test]
fn row_three_rmux50_turnback_does_not_translate() {
    let mut rows: Vec<Obs> = [3, 4, 6, 7, 8, 9, 10, 11, 12, 15, 16, 17, 18]
        .iter()
        .map(|&x| ((x, 3, "RMUX", 8, "RMUX", x, 2, 50), (2, 9)))
        .collect();
    rows.push(((13, 2, "RMUX", 8, "RMUX", 13, 1, 50), (0, 9)));
    rows.push(((17, 10, "RMUX", 8, "RMUX", 17, 6, 2), (2, 9)));
    rows.push(((17, 10, "RMUX", 8, "RMUX", 17, 11, 50), (3, 9)));
    assert_withdrawn(
        &rows,
        ("RMUX", 8, "RMUX", 50, 0, 1),
        &[
            ("X17Y9_RMUX50", "X17Y10_RMUX08", true),
            ("X17Y2_RMUX50", "X17Y3_RMUX08", false),
            ("X13Y1_RMUX50", "X13Y2_RMUX08", false),
            ("X17Y11_RMUX50", "X17Y10_RMUX08", false),
        ],
    );
}

/// From test_routing_selectors.py::test_row_three_same_tile_rmux69_turnback_does_not_translate_to_interior
#[test]
fn row_three_same_tile_rmux69_turnback_does_not_translate() {
    let mut rows: Vec<Obs> = [4, 5, 8, 9, 10, 11, 12, 13]
        .iter()
        .map(|&x| ((x, 3, "RMUX", 86, "RMUX", x, 3, 69), (5, 9)))
        .collect();
    rows.push(((13, 4, "RMUX", 86, "RMUX", 13, 4, 69), (3, 9)));
    rows.push(((17, 10, "RMUX", 86, "RMUX", 16, 10, 45), (2, 8)));
    assert_withdrawn(
        &rows,
        ("RMUX", 86, "RMUX", 69, 0, 0),
        &[
            ("X17Y10_RMUX69", "X17Y10_RMUX86", true),
            ("X12Y3_RMUX69", "X12Y3_RMUX86", false),
            ("X13Y4_RMUX69", "X13Y4_RMUX86", false),
            ("X16Y10_RMUX45", "X17Y10_RMUX86", false),
        ],
    );
}

/// From test_routing_selectors.py::test_boundary_rmux86_to_rmux57_does_not_translate_to_interior
#[test]
fn boundary_rmux86_to_rmux57_does_not_translate() {
    let mut rows: Vec<Obs> = (5..13)
        .map(|y| ((15, y, "RMUX", 57, "RMUX", 15, y, 86), (4, 8)))
        .collect();
    rows.push(((2, 3, "RMUX", 57, "RMUX", 2, 3, 86), (4, 8)));
    rows.push(((17, 10, "RMUX", 57, "RMUX", 14, 10, 38), (4, 8)));
    rows.push(((17, 10, "RMUX", 57, "RMUX", 16, 10, 38), (2, 8)));
    assert_withdrawn(
        &rows,
        ("RMUX", 57, "RMUX", 86, 0, 0),
        &[
            ("X17Y10_RMUX86", "X17Y10_RMUX57", true),
            ("X15Y10_RMUX86", "X15Y10_RMUX57", false),
            ("X2Y3_RMUX86", "X2Y3_RMUX57", false),
            ("X16Y10_RMUX38", "X17Y10_RMUX57", false),
        ],
    );
}

/// From test_routing_selectors.py::test_bottom_row_rmux87_turnback_does_not_translate_to_interior
#[test]
fn bottom_row_rmux87_turnback_does_not_translate() {
    let mut rows: Vec<Obs> = (2..18)
        .map(|x| ((x, 2, "RMUX", 68, "RMUX", x, 2, 87), (1, 9)))
        .collect();
    rows.push(((13, 1, "RMUX", 68, "RMUX", 13, 1, 87), (1, 9)));
    rows.push(((15, 9, "RMUX", 68, "RMUX", 15, 6, 39), (1, 9)));
    rows.push(((15, 9, "RMUX", 68, "RMUX", 15, 5, 39), (2, 9)));
    assert_withdrawn(
        &rows,
        ("RMUX", 68, "RMUX", 87, 0, 0),
        &[
            ("X15Y9_RMUX87", "X15Y9_RMUX68", true),
            ("X15Y2_RMUX87", "X15Y2_RMUX68", false),
            ("X13Y1_RMUX87", "X13Y1_RMUX68", false),
            ("X15Y5_RMUX39", "X15Y9_RMUX68", false),
        ],
    );
}

/// From test_routing_selectors.py::test_rmux92_downward_turnback_preserves_only_exact_observations
#[test]
fn rmux92_downward_turnback_preserves_only_exact_observations() {
    let mut rows: Vec<Obs> = [
        (1, 2),
        (5, 3),
        (6, 3),
        (7, 3),
        (8, 3),
        (9, 3),
        (10, 3),
        (11, 3),
        (12, 3),
        (13, 3),
    ]
    .iter()
    .map(|&(x, y)| ((x, y, "RMUX", 74, "RMUX", x, y + 1, 92), (6, 9)))
    .collect();
    rows.push(((19, 11, "RMUX", 74, "RMUX", 19, 8, 92), (1, 9)));
    assert_withdrawn(
        &rows,
        ("RMUX", 74, "RMUX", 92, 0, -1),
        &[
            ("X19Y12_RMUX92", "X19Y11_RMUX74", true),
            ("X5Y4_RMUX92", "X5Y3_RMUX74", false),
            ("X1Y3_RMUX92", "X1Y2_RMUX74", false),
            ("X19Y8_RMUX92", "X19Y11_RMUX74", false),
        ],
    );
}

/// From test_routing_selectors.py::test_rmux93_rightward_turnback_preserves_exact_observations
#[test]
fn rmux93_rightward_turnback_preserves_exact_observations() {
    let mut rows: Vec<Obs> = (5..13)
        .map(|y| ((16, y, "RMUX", 87, "RMUX", 15, y, 93), (5, 8)))
        .collect();
    rows.extend([3, 4].map(|y| ((3, y, "RMUX", 87, "RMUX", 2, y, 93), (5, 8))));
    rows.push(((19, 10, "RMUX", 87, "RMUX", 17, 10, 45), (3, 8)));
    assert_withdrawn(
        &rows,
        ("RMUX", 87, "RMUX", 93, 1, 0),
        &[
            ("X18Y10_RMUX93", "X19Y10_RMUX87", true),
            ("X15Y10_RMUX93", "X16Y10_RMUX87", false),
            ("X2Y3_RMUX93", "X3Y3_RMUX87", false),
            ("X17Y10_RMUX45", "X19Y10_RMUX87", false),
        ],
    );
}

/// From test_routing_selectors.py::test_same_tile_rmux69_to_rmux87_preserves_only_exact_observations
#[test]
fn same_tile_rmux69_to_rmux87_preserves_only_exact_observations() {
    let mut rows: Vec<Obs> = [(6, 3), (8, 3), (13, 4), (20, 11)]
        .iter()
        .map(|&(x, y)| ((x, y, "RMUX", 87, "RMUX", x, y, 69), (5, 9)))
        .collect();
    rows.push(((17, 10, "RMUX", 87, "RMUX", 15, 10, 45), (3, 8)));
    assert_withdrawn(
        &rows,
        ("RMUX", 87, "RMUX", 69, 0, 0),
        &[
            ("X17Y10_RMUX69", "X17Y10_RMUX87", true),
            ("X6Y3_RMUX69", "X6Y3_RMUX87", false),
            ("X8Y3_RMUX69", "X8Y3_RMUX87", false),
            ("X13Y4_RMUX69", "X13Y4_RMUX87", false),
            ("X20Y11_RMUX69", "X20Y11_RMUX87", false),
            ("X15Y10_RMUX45", "X17Y10_RMUX87", false),
        ],
    );
}

/// From test_routing_selectors.py::test_rmux33_rightward_turnback_preserves_exact_observations
#[test]
fn rmux33_rightward_turnback_preserves_exact_observations() {
    let mut rows: Vec<Obs> = [5, 9, 11]
        .iter()
        .map(|&y| ((16, y, "RMUX", 39, "RMUX", 15, y, 33), (5, 8)))
        .collect();
    rows.push(((3, 2, "RMUX", 39, "RMUX", 2, 2, 33), (5, 8)));
    rows.push(((18, 9, "RMUX", 39, "RMUX", 19, 9, 33), (5, 7)));
    assert_withdrawn(
        &rows,
        ("RMUX", 39, "RMUX", 33, 1, 0),
        &[
            ("X17Y9_RMUX33", "X18Y9_RMUX39", true),
            ("X15Y9_RMUX33", "X16Y9_RMUX39", false),
            ("X2Y2_RMUX33", "X3Y2_RMUX39", false),
            ("X19Y9_RMUX33", "X18Y9_RMUX39", false),
        ],
    );
}

/// From test_routing_selectors.py::test_rmux69_downward_turnback_to_rmux83_preserves_exact_observations
#[test]
fn rmux69_downward_turnback_to_rmux83_preserves_exact_observations() {
    let mut rows: Vec<Obs> = [(2, 2), (8, 3), (20, 10)]
        .iter()
        .map(|&(x, y)| ((x, y, "RMUX", 83, "RMUX", x, y + 1, 69), (6, 9)))
        .collect();
    rows.push(((18, 9, "RMUX", 83, "RMUX", 16, 9, 45), (3, 8)));
    assert_withdrawn(
        &rows,
        ("RMUX", 83, "RMUX", 69, 0, -1),
        &[
            ("X18Y10_RMUX69", "X18Y9_RMUX83", true),
            ("X2Y3_RMUX69", "X2Y2_RMUX83", false),
            ("X8Y4_RMUX69", "X8Y3_RMUX83", false),
            ("X20Y11_RMUX69", "X20Y10_RMUX83", false),
            ("X16Y9_RMUX45", "X18Y9_RMUX83", false),
        ],
    );
}

/// From test_routing_selectors.py::test_rmux85_downward_turnback_to_rmux65_preserves_exact_observations
#[test]
fn rmux85_downward_turnback_to_rmux65_preserves_exact_observations() {
    let mut rows: Vec<Obs> = [(2, 2), (8, 3), (20, 10)]
        .iter()
        .map(|&(x, y)| ((x, y, "RMUX", 65, "RMUX", x, y + 1, 85), (6, 9)))
        .collect();
    rows.push(((18, 9, "RMUX", 65, "RMUX", 18, 11, 37), (4, 9)));
    assert_withdrawn(
        &rows,
        ("RMUX", 65, "RMUX", 85, 0, -1),
        &[
            ("X18Y10_RMUX85", "X18Y9_RMUX65", true),
            ("X2Y3_RMUX85", "X2Y2_RMUX65", false),
            ("X8Y4_RMUX85", "X8Y3_RMUX65", false),
            ("X20Y11_RMUX85", "X20Y10_RMUX65", false),
            ("X18Y11_RMUX37", "X18Y9_RMUX65", false),
        ],
    );
}

/// From test_routing_selectors.py::test_rmux61_leftward_turnback_to_rmux54_preserves_exact_observations
#[test]
fn rmux61_leftward_turnback_to_rmux54_preserves_exact_observations() {
    let mut rows: Vec<Obs> = [1, 5, 10, 11]
        .iter()
        .map(|&y| ((19, y, "RMUX", 54, "RMUX", 20, y, 61), (1, 8)))
        .collect();
    rows.push(((18, 10, "RMUX", 54, "RMUX", 18, 12, 37), (4, 9)));
    let mut verdicts = vec![
        (
            "X19Y10_RMUX61".to_string(),
            "X18Y10_RMUX54".to_string(),
            true,
        ),
        (
            "X18Y12_RMUX37".to_string(),
            "X18Y10_RMUX54".to_string(),
            false,
        ),
    ];
    for y in [1, 5, 10, 11] {
        verdicts.push((format!("X20Y{y}_RMUX61"), format!("X19Y{y}_RMUX54"), false));
    }
    let borrowed: Vec<(&str, &str, bool)> = verdicts
        .iter()
        .map(|(s, d, e)| (s.as_str(), d.as_str(), *e))
        .collect();
    assert_withdrawn(&rows, ("RMUX", 54, "RMUX", 61, -1, 0), &borrowed);
}

/// From test_routing_selectors.py::test_rmux31_leftward_turnback_to_rmux25_is_not_portable
#[test]
fn rmux31_leftward_turnback_to_rmux25_is_not_portable() {
    let rows: Vec<Obs> = [1, 5, 10, 11]
        .iter()
        .map(|&y| ((19, y, "RMUX", 25, "RMUX", 20, y, 31), (1, 8)))
        .collect();
    let mut verdicts = vec![("X19Y8_RMUX31".to_string(), "X18Y8_RMUX25".to_string(), true)];
    for y in [1, 5, 10, 11] {
        verdicts.push((format!("X20Y{y}_RMUX31"), format!("X19Y{y}_RMUX25"), false));
    }
    let borrowed: Vec<(&str, &str, bool)> = verdicts
        .iter()
        .map(|(s, d, e)| (s.as_str(), d.as_str(), *e))
        .collect();
    assert_withdrawn(&rows, ("RMUX", 25, "RMUX", 31, -1, 0), &borrowed);
}

/// From test_routing_selectors.py::test_rmux25_native_coordinate_preserves_only_the_controlled_connection
#[test]
fn shipped_rmux25_native_coordinate_is_exact_only() {
    let edges = CleanEdges::load(&chipdb()).unwrap();
    assert_eq!(
        edges.get(19, 11, "RMUX", 25, "RMUX", 20, 11, 31),
        Some((1, 8))
    );
    assert!(!edges.contains(18, 8, "RMUX", 25, "RMUX", 19, 8, 31));
    let conflicts = rmux_identity_conflicts(&edges, &relative_edges(&edges, false));
    assert!(!nonportable_translation(
        &edges,
        &conflicts,
        "X20Y11_RMUX31",
        "X19Y11_RMUX25"
    ));
    assert!(nonportable_translation(
        &edges,
        &conflicts,
        "X19Y8_RMUX31",
        "X18Y8_RMUX25"
    ));
}

/// From test_routing_selectors.py::test_rmux49_same_tile_to_rmux07_is_not_portable
#[test]
fn rmux49_same_tile_to_rmux07_is_not_portable() {
    let mut rows: Vec<Obs> = [(2, 4), (15, 5), (15, 6), (15, 12)]
        .iter()
        .map(|&(x, y)| ((x, y, "RMUX", 7, "RMUX", x, y, 49), (4, 8)))
        .collect();
    rows.push(((17, 9, "RMUX", 7, "RMUX", 20, 9, 49), (0, 8)));
    assert_withdrawn(
        &rows,
        ("RMUX", 7, "RMUX", 49, 0, 0),
        &[
            ("X20Y9_RMUX49", "X20Y9_RMUX07", true),
            ("X2Y4_RMUX49", "X2Y4_RMUX07", false),
            ("X15Y5_RMUX49", "X15Y5_RMUX07", false),
            ("X15Y6_RMUX49", "X15Y6_RMUX07", false),
            ("X15Y12_RMUX49", "X15Y12_RMUX07", false),
            ("X20Y9_RMUX49", "X17Y9_RMUX07", false),
        ],
    );
}

/// From test_routing_selectors.py::test_rmux92_downward_to_rmux81_requires_exact_observation
#[test]
fn rmux92_downward_to_rmux81_requires_exact_observation() {
    let mut rows: Vec<Obs> = [(2, 2), (3, 3), (19, 10)]
        .iter()
        .map(|&(x, y)| ((x, y, "RMUX", 81, "RMUX", x, y + 1, 92), (6, 9)))
        .collect();
    rows.push(((17, 11, "RMUX", 81, "RMUX", 17, 10, 92), (6, 8)));
    rows.push(((17, 9, "RMUX", 81, "RMUX", 14, 9, 68), (4, 8)));
    assert_withdrawn(
        &rows,
        ("RMUX", 81, "RMUX", 92, 0, -1),
        &[
            ("X17Y10_RMUX92", "X17Y9_RMUX81", true),
            ("X2Y3_RMUX92", "X2Y2_RMUX81", false),
            ("X3Y4_RMUX92", "X3Y3_RMUX81", false),
            ("X19Y11_RMUX92", "X19Y10_RMUX81", false),
            ("X17Y10_RMUX92", "X17Y11_RMUX81", false),
            ("X14Y9_RMUX68", "X17Y9_RMUX81", false),
        ],
    );
}

// ---------------------------------------------------------------------------------------------
// test_tile_typed_relative.py
// ---------------------------------------------------------------------------------------------

const TYPED_KEY: (&str, i64, &str, i64, i64, i64) = ("RMUX", 85, "RMUX", 92, 0, 1);

fn logic_obs() -> Vec<Obs> {
    [2, 5, 9, 14, 20]
        .iter()
        .map(|&x| ((x, 7, "RMUX", 85, "RMUX", x, 6, 92), (5, 9)))
        .collect()
}

fn bram_obs() -> Vec<Obs> {
    vec![
        ((13, 2, "RMUX", 85, "RMUX", 13, 1, 92), (6, 9)),
        ((13, 3, "RMUX", 85, "RMUX", 13, 2, 92), (6, 9)),
    ]
}

/// From test_tile_typed_relative.py::test_bram_table_is_built_from_bram_destinations_only_and_needs_two_tiles
#[test]
fn bram_relative_table_uses_bram_destinations_and_needs_two_tiles() {
    let mut rows = logic_obs();
    rows.extend(bram_obs());
    let table = clean(&rows);
    assert_eq!(rel_get(&table, &table.relative(), TYPED_KEY), Some((5, 9)));
    let bram = relative_edges(&table.edges, true);
    assert_eq!(bram.map.len(), 1);
    assert_eq!(rel_get(&table, &bram, TYPED_KEY), Some((6, 9)));
    assert!(bram.conflicts.is_empty());

    let mut single = logic_obs();
    single.push(bram_obs()[0]);
    let single = clean(&single);
    let bram = relative_edges(&single.edges, true);
    assert!(bram.map.is_empty() && bram.conflicts.is_empty());
}

/// From test_tile_typed_relative.py::test_conflicting_bram_observations_are_withdrawn_not_averaged
#[test]
fn conflicting_bram_observations_are_withdrawn() {
    let mut rows = bram_obs();
    rows.push(((13, 4, "RMUX", 85, "RMUX", 13, 3, 92), (4, 9)));
    let table = clean(&rows);
    let bram = relative_edges(&table.edges, true);
    assert_eq!(rel_get(&table, &bram, TYPED_KEY), None);
    assert!(rel_rejected(&table, &bram, TYPED_KEY));
}

/// From test_tile_typed_relative.py::test_nonportable_keys_stay_withdrawn_in_the_bram_table
#[test]
fn nonportable_keys_stay_withdrawn_in_the_bram_table() {
    let rows: Vec<Obs> = [2, 3]
        .iter()
        .map(|&y| ((13, y, "RMUX", 59, "RMUX", 13, y - 1, 87), (2, 9)))
        .collect();
    let table = clean(&rows);
    let bram = relative_edges(&table.edges, true);
    assert!(rel_rejected(&table, &bram, ("RMUX", 59, "RMUX", 87, 0, 1)));
    assert!(bram.map.is_empty());
}

/// From test_tile_typed_relative.py::test_relative_table_for_switches_only_bram_destinations_when_typed
/// and test_tile_typed_flag_reads_the_environment
#[test]
fn tile_typed_relative_table_switches_only_bram_destinations() {
    let typed =
        RoutingSelectorTables::load(&data(), &options(&[("AGRV2K_TILE_TYPED_RELATIVE", "1")]))
            .unwrap();
    assert!(typed.tile_typed);
    let bram = typed.relative_edge_bram.as_ref().unwrap();
    assert!(std::ptr::eq(typed.relative_for(13, 4), bram));
    assert!(std::ptr::eq(
        typed.relative_for(13, 9),
        &typed.relative_edge
    ));
    assert!(std::ptr::eq(
        typed.relative_for(14, 4),
        &typed.relative_edge
    ));

    for environment in [vec![], vec![("AGRV2K_TILE_TYPED_RELATIVE", "0")]] {
        let off = RoutingSelectorTables::load(&data(), &options(&environment)).unwrap();
        assert!(!off.tile_typed, "{environment:?}");
        assert!(std::ptr::eq(off.relative_for(13, 4), &off.relative_edge));
    }
}

fn typed_row<'a>(dx: &'a str, dy: &'a str, sy: &'a str) -> EdgeRow<'a> {
    EdgeRow {
        dst_res: "RMUX85",
        dst_x: dx,
        dst_y: dy,
        src_res: "RMUX92",
        src_x: dx,
        src_y: sy,
    }
}

/// From test_tile_typed_relative.py::test_classifier_refuses_logic_key_at_bram_when_typed_and_admits_bram_key
#[test]
fn classifier_refuses_logic_keys_at_bram_when_typed() {
    let logic = clean(&logic_obs());
    let logic_rel = logic.relative();
    let empty = Relative {
        map: Default::default(),
        conflicts: Default::default(),
    };
    let mesh = || Mesh::new(&data_root());
    let sel = |certainty: &SelectorCertainty, row: &EdgeRow| {
        certainty
            .classify(&logic.edges, row)
            .unwrap()
            .map(|basis| basis.sel)
    };
    let off = SelectorCertainty::new(
        &logic.edges,
        &logic.path,
        &logic_rel,
        &empty,
        false,
        false,
        false,
        mesh(),
    )
    .unwrap();
    assert_eq!(sel(&off, &typed_row("13", "4", "3")), Some((5, 9)));
    let on = SelectorCertainty::new(
        &logic.edges,
        &logic.path,
        &logic_rel,
        &empty,
        false,
        false,
        true,
        mesh(),
    )
    .unwrap();
    assert_eq!(sel(&on, &typed_row("13", "4", "3")), None);
    assert_eq!(sel(&on, &typed_row("14", "7", "6")), Some((5, 9)));
    let bram_table = clean(&bram_obs());
    let bram = relative_edges(&bram_table.edges, true);
    let on_with = SelectorCertainty::new(
        &logic.edges,
        &logic.path,
        &logic_rel,
        &bram,
        false,
        false,
        true,
        mesh(),
    )
    .unwrap();
    assert_eq!(sel(&on_with, &typed_row("13", "4", "3")), Some((6, 9)));
}

// ---------------------------------------------------------------------------------------------
// test_selector_injectivity.py
// ---------------------------------------------------------------------------------------------

const KNOWN_DEFECTS: [&str; 4] = [
    "duplicate-codeword|bram_site_read_pip_cfg.csv+corridor merge|X14Y12_RMUX49/fabric/CFG_RMUX8|12;19|X14Y11_RMUX37,X14Y8_RMUX85",
    "family-collision|bbmuxe_fanin.csv|BBMUXE|(0, 4)|RMUX25,RMUX49",
    "family-collision|bbmuxe_fanin.csv|BBMUXE|(2, 6)|RMUX20,RMUX92",
    "fanin-membership|bbmuxe_fanin.csv|BBMUXE|-|RMUX25,RMUX92",
];

/// From test_selector_injectivity.py::test_the_audit_finds_exactly_the_enumerated_known_defects,
/// test_enforce_accepts_the_shipped_chipdb and test_the_source_law_and_group_masks_ship_clean
#[test]
fn shipped_audit_finds_exactly_the_known_defects() {
    let violations = si::audit(&chipdb()).unwrap();
    let found: BTreeSet<String> = violations.iter().map(|v| v.signature()).collect();
    let known: BTreeSet<String> = KNOWN_DEFECTS.iter().map(|s| s.to_string()).collect();
    assert_eq!(found, known);
    assert_eq!(si::enforce(&chipdb()).unwrap().len(), KNOWN_DEFECTS.len());
    assert!(
        violations
            .iter()
            .all(|v| v.kind != "source-law" && v.kind != "inconsistent-group-mask")
    );
}

/// From test_selector_injectivity.py::test_each_ambiguous_pip_is_actually_dropped_from_the_loaded_map
#[test]
fn ambiguous_exact_pips_are_dropped_from_the_loaded_map() {
    let violations = si::audit(&chipdb()).unwrap();
    let refused = si::ambiguous_exact_pips(&chipdb(), &violations).unwrap();
    assert!(!refused.is_empty());
    let opts = options(&[("AGRV2K_BRAM_SITE_READ_PATHS", "1")]);
    let metadata = mcu_ahb::load_routing_metadata(&data(), &opts, &[], &refused, None).unwrap();
    let narrow = |w: Wire| (w.0 as i32, w.1 as i32, w.2, w.3 as i32);
    for (source, destination) in refused.keys() {
        let key = (narrow(wire(source)), narrow(wire(destination)));
        assert!(
            !metadata.exact_pips.contains_key(&key),
            "{source} -> {destination} still resolves"
        );
    }
}

/// From test_selector_injectivity.py::test_the_arbitration_keeps_the_corroborated_member and
/// the refusal half of test_the_adc_synthetic_alias_is_not_refused
#[test]
fn arbitration_withdraws_only_the_uncorroborated_member() {
    let violations = si::audit(&chipdb()).unwrap();
    let refused = si::ambiguous_exact_pips(&chipdb(), &violations).unwrap();
    let has = |s: &str, d: &str| refused.contains_key(&(s.to_string(), d.to_string()));
    assert!(has("X14Y11_RMUX37", "X14Y12_RMUX49"));
    assert!(!has("X14Y8_RMUX85", "X14Y12_RMUX49"));
    assert!(!has("X14Y4_RMUX84", "X13Y4_CtrlMUX02"));
    assert!(!has("X14Y4_RMUX00", "X13Y4_CtrlMUX02"));
    assert!(!has("X22Y7_InputMUX100", "X18Y7_RMUX03"));
    assert!(!has("X22Y7_InputMUX101", "X18Y7_RMUX03"));
}

/// From test_selector_injectivity.py::test_the_device_graph_names_the_bank_the_misfiled_rows_came_from
#[test]
fn misfiled_bbmuxe_rows_belong_to_bbmuxs() {
    let violations = si::audit(&chipdb()).unwrap();
    let misfiled: Vec<_> = violations
        .iter()
        .filter(|v| v.kind == "fanin-membership")
        .collect();
    assert_eq!(misfiled.len(), 1);
    assert_eq!(misfiled[0].destination, "BBMUXE");
    assert_eq!(misfiled[0].sources, vec!["RMUX25", "RMUX92"]);
    assert_eq!(misfiled[0].rows, vec!["belongs to BBMUXS"]);
}

/// From test_selector_injectivity.py::test_the_secondary_routing_refusal_agrees_when_it_is_present
#[test]
fn routing_withdraws_the_misfiled_bbmuxe_sources() {
    let tables = RoutingSelectorTables::load(&data(), &Options::new()).unwrap();
    assert!(tables.ambiguous_bbmuxe.contains(&25));
    assert!(tables.ambiguous_bbmuxe.contains(&92));
}

fn rrg_text() -> String {
    std::fs::read_to_string(chipdb().join("rrg_edges_full.csv")).unwrap()
}

/// From test_selector_injectivity.py::test_the_device_graph_pins_the_bbmuxe_fanin_to_twelve_sources
#[test]
fn device_graph_pins_the_bbmuxe_fanin_to_twelve_sources() {
    let fanin = si::boundary_fanin(Some(&rrg_text())).unwrap();
    assert_eq!(
        fanin["BBMUXE"],
        BTreeSet::from([3, 13, 20, 26, 33, 43, 49, 56, 63, 79, 86, 93])
    );
}

/// `(dst_x, dst_y, family, index, src_x, src_y, src RMUX) -> pair` from the RMUX -> BBMUX*
/// rows of `rrg_edges_full.csv`.
type BoundaryKey = (i64, i64, String, i64, i64, i64, i64);

fn boundary_graph_law() -> HashMap<BoundaryKey, (i64, i64)> {
    let boundary = regex::Regex::new(r"^(BBMUX[A-Z]+)0*([0-9]+)$").unwrap();
    let rmux = regex::Regex::new(r"^RMUX0*([0-9]+)$").unwrap();
    let pair = regex::Regex::new(r"\[(\d+),(\d+)\]").unwrap();
    let text = rrg_text();
    let mut lines = text.lines();
    let mut filtered = format!("{}\n", lines.next().unwrap());
    for line in lines.filter(|l| l.contains("BBMUX")) {
        filtered.push_str(line);
        filtered.push('\n');
    }
    let table = Table::parse(&filtered);
    let mut law = HashMap::new();
    for row in table.rows() {
        let (Some(edge), Some(source), Some(cw)) = (
            boundary.captures(row.s("dst_res")),
            rmux.captures(row.s("src_res")),
            pair.captures(row.s("cfg")),
        ) else {
            continue;
        };
        let int = |s: &str| s.parse::<i64>().unwrap();
        law.insert(
            (
                int(row.s("dst_x")),
                int(row.s("dst_y")),
                edge[1].to_string(),
                int(&edge[2]),
                int(row.s("src_x")),
                int(row.s("src_y")),
                int(&source[1]),
            ),
            (int(&cw[1]), int(&cw[2])),
        );
    }
    law
}

/// From test_selector_injectivity.py::test_the_hand_written_boundary_fallbacks_match_the_device_graph
#[test]
fn hand_written_boundary_fallbacks_match_the_device_graph() {
    let mut law: HashMap<(String, i64), (i64, i64)> = HashMap::new();
    for ((_, _, family, _, _, _, source), pair) in boundary_graph_law() {
        law.insert((family, source), pair);
    }
    let mut compared = 0;
    for (family, table) in [("BBMUXE", &BBMUXE_PAIR[..]), ("BBMUXS", &BBMUXS_PAIR[..])] {
        for &(source, pair) in table {
            if let Some(&witness) = law.get(&(family.to_string(), source)) {
                compared += 1;
                assert_eq!(pair, witness, "{family} RMUX{source:02}");
            }
        }
    }
    assert!(compared >= 13, "compared only {compared} entries");
}

/// From test_selector_injectivity.py::test_every_exit_pair_codeword_agrees_with_the_device_graph
#[test]
fn every_exit_pair_codeword_agrees_with_the_device_graph() {
    let law = boundary_graph_law();
    let metadata =
        mcu_ahb::load_routing_metadata(&data(), &Options::new(), &[], &Default::default(), None)
            .unwrap();
    let mut compared = 0;
    for ((edge, source), selectors) in &metadata.exit_pairs {
        if source.2 != "RMUX" {
            continue;
        }
        let key = (
            i64::from(edge.0),
            i64::from(edge.1),
            edge.2.clone(),
            i64::from(edge.3),
            i64::from(source.0),
            i64::from(source.1),
            i64::from(source.3),
        );
        let Some(&(lo, hi)) = law.get(&key) else {
            continue;
        };
        compared += 1;
        assert_eq!(selectors, &vec![lo as i32, hi as i32], "{key:?}");
    }
    assert!(compared >= 90, "compared only {compared} exit pairs");
}

/// From test_selector_injectivity.py::test_the_audit_covers_every_pip_cfg_table_the_loaders_read
/// and test_selector_tables_are_chosen_by_shape_not_by_filename
#[test]
fn audit_covers_every_selector_table_by_shape() {
    let tables: BTreeSet<String> =
        si::selector_tables(&chipdb(), &["src_wire", "dst_wire", "set_selectors"])
            .unwrap()
            .into_iter()
            .collect();
    let missing: Vec<&str> = mcu_ahb::EXACT_PIP_CFG_FILES
        .iter()
        .chain(mcu_ahb::CORRIDOR_PIP_CFG_FILES.iter())
        .copied()
        .filter(|name| chipdb().join(name).exists() && !tables.contains(*name))
        .collect();
    assert!(missing.is_empty(), "loaded but never audited: {missing:?}");
    assert!(tables.contains("pad_input_L48_left_corridors.csv"));
    assert!(tables.contains("pad_oe_L48_left_corridors.csv"));
    assert!(tables.iter().any(|name| !name.ends_with("_pip_cfg.csv")));
}

const PIP_CFG_HEADER: &str =
    "src_wire,dst_wire,cell_table,x,y,cfg_group,clear_selectors,set_selectors,evidence\n";

/// From test_selector_injectivity.py::test_enforce_refuses_a_fresh_duplicate_codeword
#[test]
fn enforce_refuses_a_duplicate_codeword() {
    let dir = Scratch::new();
    dir.write(
        "synthetic_pip_cfg.csv",
        format!(
            "{PIP_CFG_HEADER}X14Y8_RMUX01,X13Y8_CtrlMUX00,fabric,13,8,CFG_CTRLMUX,24;25;26;27,24;26,synthetic\n\
             X14Y8_RMUX02,X13Y8_CtrlMUX00,fabric,13,8,CFG_CTRLMUX,24;25;26;27,24;26,synthetic\n"
        ),
    );
    let message = err(si::enforce(&dir.0));
    assert!(message.contains("duplicate-codeword"), "{message}");
    assert!(message.contains("X14Y8_RMUX02"));
}

/// From test_selector_injectivity.py::test_enforce_refuses_one_pip_carrying_two_codewords
#[test]
fn enforce_refuses_one_pip_with_two_codewords() {
    let dir = Scratch::new();
    dir.write(
        "synthetic_pip_cfg.csv",
        format!(
            "{PIP_CFG_HEADER}X14Y8_RMUX01,X13Y8_CtrlMUX00,fabric,13,8,CFG_CTRLMUX,24;25;26;27,24;26,synthetic\n\
             X14Y8_RMUX01,X13Y8_CtrlMUX00,fabric,13,8,CFG_CTRLMUX,24;25;26;27,25;27,synthetic\n"
        ),
    );
    assert!(err(si::enforce(&dir.0)).contains("ambiguous-codeword"));
}

/// From test_selector_injectivity.py::test_enforce_refuses_a_broken_source_law
#[test]
fn enforce_refuses_a_broken_source_law() {
    let dir = Scratch::new();
    let mut rrg =
        String::from("src_tile,src_x,src_y,src_res,dst_tile,dst_x,dst_y,dst_res,cfg,source,tier\n");
    for y in [8, 9] {
        rrg.push_str(&format!(
            "LogicTILE,14,{y},RMUX01,LogicTILE,15,{y},RMUX09,CFG_RMUX1,observed,fanin\n"
        ));
    }
    dir.write("rrg_edges_full.csv", rrg);
    dir.write(
        "synthetic_pip_cfg.csv",
        format!(
            "{PIP_CFG_HEADER}X14Y8_RMUX01,X15Y8_RMUX09,fabric,15,8,CFG_RMUX1,10;11;12;13,10;12,synthetic\n\
             X14Y9_RMUX01,X15Y9_RMUX09,fabric,15,9,CFG_RMUX1,10;11;12;13,11;13,synthetic\n"
        ),
    );
    assert!(err(si::enforce(&dir.0)).contains("source-law"));
}

/// From test_selector_injectivity.py::test_an_empty_chipdb_directory_is_not_silently_clean
#[test]
fn empty_chipdb_directory_audits_empty() {
    let dir = Scratch::new();
    assert!(si::audit(&dir.0).unwrap().is_empty());
    assert!(si::enforce(&dir.0).unwrap().is_empty());
    assert!(si::boundary_fanin(None).unwrap().is_empty());
}

/// From test_selector_injectivity.py::test_a_short_row_is_refused_as_data_rather_than_mis_parsed
#[test]
fn enforce_refuses_a_short_row() {
    let dir = Scratch::new();
    dir.write(
        "synthetic_pip_cfg.csv",
        format!(
            "{PIP_CFG_HEADER}X14Y8_RMUX01,X13Y8_CtrlMUX00,fabric,13,8,CFG_CTRLMUX,24;25,24,ok\n\
             X14Y8_RMUX02,X13Y8_CtrlMUX00,,,,,,short-row\n"
        ),
    );
    assert!(err(si::enforce(&dir.0)).contains("malformed-row"));
}

// ---------------------------------------------------------------------------------------------
// test_silent_table_miss_fail_closed.py
// ---------------------------------------------------------------------------------------------

/// From test_silent_table_miss_fail_closed.py::test_a_partial_mesh_selector_codeword_is_refused
/// and test_a_codeword_with_no_cells_at_all_is_refused_too
#[test]
fn partial_mesh_selector_codeword_is_refused() {
    let lookup = cell_map(&[((14, 8, "CFG_RMUX0", 3), (100, 1))]);
    let key = |sel: i64| (14, 8, "CFG_RMUX0".to_string(), sel);
    assert_eq!(
        resolve_selector_cells(&lookup, &[key(3)], "pips_full.csv", "a complete codeword").unwrap(),
        vec![(100, 1)]
    );
    let message = err(resolve_selector_cells(
        &lookup,
        &[key(3), key(9)],
        "pips_full.csv",
        "RMUX0 <- RMUX3 @(14,8)",
    ));
    assert!(message.contains("pips_full.csv"));
    assert!(message.contains("RMUX0 <- RMUX3 @(14,8)"));
    assert!(message.contains("(14, 8, 'CFG_RMUX0', 9)"), "{message}");
    assert!(
        resolve_selector_cells(
            &CellMap::default(),
            &[(0, 0, "CFG_RMUX0".to_string(), 0)],
            "pips_full.csv",
            "an absent codeword"
        )
        .is_err()
    );
}

/// From test_silent_table_miss_fail_closed.py::test_a_wire_name_keyed_edge_can_be_matched_against_the_ban
#[test]
fn wire_names_translate_to_ban_endpoints() {
    use weird_agrv2k::emit::routing::wire_endpoint;
    assert_eq!(wire_endpoint("X14Y8_RMUX21"), Some(("RMUX21", "14", "8")));
    assert_eq!(wire_endpoint("X14Y4_RMUX93"), Some(("RMUX93", "14", "4")));
    assert_eq!(
        wire_endpoint("X0Y5_SinkMUXPseudo143").unwrap().0,
        "SinkMUXPseudo143"
    );
    assert_eq!(wire_endpoint("X13Y12_BBMUXW00").unwrap().0, "BBMUXW00");
    assert_eq!(wire_endpoint("X-1Y-1_RMUX00"), Some(("RMUX00", "-1", "-1")));
    assert_eq!(wire_endpoint("GCLK0"), None);
    assert_eq!(wire_endpoint(""), None);
}

fn norm_res(res: &str) -> String {
    let re = regex::Regex::new(r"^([A-Za-z]+)0*(\d+)$").unwrap();
    match re.captures(res) {
        Some(c) => format!("{}{}", &c[1], c[2].parse::<i64>().unwrap()),
        None => res.to_string(),
    }
}

/// From test_silent_table_miss_fail_closed.py::test_the_reported_repro_edge_now_matches_its_ban_after_translation
#[test]
fn repro_haddr_edge_matches_its_ban_after_translation() {
    use weird_agrv2k::emit::routing::wire_endpoint;
    let table = Table::read(&chipdb().join("bram_x9_haddr_paths.csv")).unwrap();
    assert!(
        table
            .rows()
            .any(|r| (r.s("src_wire"), r.s("dst_wire")) == ("X14Y8_RMUX21", "X14Y4_RMUX93"))
    );
    let ban = regex::Regex::new(r"^(\w+)@(-?\d+),(-?\d+)\s*->\s*(\w+)@(-?\d+),(-?\d+)$")
        .unwrap()
        .captures("RMUX21@14,8->RMUX93@14,4")
        .unwrap();
    let norm = |sr: &str, sx: &str, sy: &str, dr: &str, dx: &str, dy: &str| {
        let n = |s: &str| s.parse::<i64>().unwrap();
        (norm_res(sr), n(sx), n(sy), norm_res(dr), n(dx), n(dy))
    };
    let s = wire_endpoint("X14Y8_RMUX21").unwrap();
    let d = wire_endpoint("X14Y4_RMUX93").unwrap();
    assert_eq!(
        norm(s.0, s.1, s.2, d.0, d.1, d.2),
        norm(&ban[1], &ban[2], &ban[3], &ban[4], &ban[5], &ban[6])
    );
}

/// From test_silent_table_miss_fail_closed.py::test_every_wire_keyed_chipdb_row_can_be_matched_against_the_ban
#[test]
fn every_wire_keyed_chipdb_row_translates_to_a_ban_endpoint() {
    use weird_agrv2k::emit::routing::wire_endpoint;
    let mut names: Vec<PathBuf> = std::fs::read_dir(chipdb())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "csv"))
        .collect();
    names.sort();
    let (mut checked, mut unparsed) = (0, Vec::new());
    for path in names {
        let table = Table::read(&path).unwrap();
        if table.is_empty()
            || table.column("src_wire").is_none()
            || table.column("dst_wire").is_none()
        {
            continue;
        }
        for row in table.rows() {
            checked += 1;
            for column in ["src_wire", "dst_wire"] {
                if wire_endpoint(row.s(column)).is_none() {
                    unparsed.push((
                        path.file_name().unwrap().to_owned(),
                        row.s(column).to_string(),
                    ));
                }
            }
        }
    }
    assert!(checked > 2000, "the wire-keyed table sweep went vacuous");
    assert!(
        unparsed.is_empty(),
        "{:?}",
        &unparsed[..unparsed.len().min(10)]
    );
}

/// From test_silent_table_miss_fail_closed.py::test_the_fan_in_guard_cannot_be_switched_off_by_its_own_table_miss
#[test]
fn mesh_fan_in_guard_fails_closed_on_its_own_miss() {
    let mesh = Mesh::new(&data_root());
    for family in ["RMUX", "IMUX"] {
        assert!(!mesh.legal_sels(family, 15).unwrap().is_empty(), "{family}");
    }
    // IMUX396 is instance 99, which no template row describes.
    let message = err(mesh.resolve("IMUX", 396, "OMUX", 1, 0, 0));
    assert!(message.contains("fan-in"), "{message}");
}

/// From test_silent_table_miss_fail_closed.py::test_bram_emit_refuses_a_tile_with_no_decoded_surface
#[test]
fn bram_emit_refuses_a_tile_with_no_decoded_surface() {
    let emitter = BramEmit::load(&data()).unwrap();
    let enables = [("PORTA_CLKIN_EN".to_string(), 1)];
    let emit = |x, y| {
        emitter.emit(
            x,
            y,
            0b01000,
            0,
            &PInt::from_i64(0),
            &enables,
            0,
            &[],
            false,
            false,
        )
    };
    assert!(!emit(13, 4).unwrap().is_empty());
    assert!(emitter.cells.keys().any(|(x, y, _)| (*x, *y) == (22, 5)));
    assert!(!emitter.configurable_tiles.contains(&(22, 5)));
    for (x, y) in [(22, 5), (14, 4)] {
        assert!(err(emit(x, y)).contains("pips_bram_pll.csv"), "X{x}Y{y}");
    }
}

/// From test_silent_table_miss_fail_closed.py::test_bram_emit_refuses_an_unknown_port_enable_name
#[test]
fn bram_emit_refuses_an_unknown_port_enable_name() {
    let emitter = BramEmit::load(&data()).unwrap();
    let emit = |enables: &[(String, i64)]| {
        emitter.emit(
            13,
            4,
            0,
            0,
            &PInt::from_i64(0),
            enables,
            0,
            &[],
            false,
            false,
        )
    };
    assert!(err(emit(&[("PORTA_WE_EN".into(), 1)])).contains("PORTA_WE_EN"));
    let expected: BTreeSet<String> = ["PORTA", "PORTB"]
        .iter()
        .flat_map(|p| {
            ["CLKIN", "CLKOUT", "RSTIN", "RSTOUT"]
                .iter()
                .map(move |s| format!("{p}_{s}_EN"))
        })
        .collect();
    let names: BTreeSet<String> = PORT_ENABLE_NAMES.iter().map(|s| s.to_string()).collect();
    assert_eq!(names, expected);
    let all: Vec<(String, i64)> = PORT_ENABLE_NAMES
        .iter()
        .map(|n| (n.to_string(), 1))
        .collect();
    emit(&all).unwrap();
}

/// From test_silent_table_miss_fail_closed.py::test_bram_routing_selector_refuses_a_partial_bramtile_codeword
#[test]
fn bram_routing_selector_refuses_a_partial_codeword() {
    let mut state = BramState {
        resolver: Some(Resolver {
            npi: HashMap::from([("IMUX".to_string(), 4)]),
            bs: HashMap::from([("IMUX".to_string(), 12)]),
            l0: HashMap::from([("IMUX|3|RMUX|9|0|0".to_string(), vec![1, 5])]),
            l1: HashMap::new(),
        }),
        ..Default::default()
    };
    let source = (13, 4, "RMUX", 9);
    let destination = (13, 4, "IMUX", 3);
    let complete = cell_map(&[
        ((13, 4, "CFG_IMUX0", 37), (700, 2)),
        ((13, 4, "CFG_IMUX0", 41), (700, 4)),
    ]);
    let mut sets = Vec::new();
    let mapped = bram::resolve_route(
        &mut state,
        source,
        destination,
        &complete,
        &mut sets,
        None,
        None,
    );
    assert_eq!(mapped.unwrap(), Some(true));
    sets.sort();
    assert_eq!(sets, vec![(700, 2), (700, 4)]);

    let partial = cell_map(&[((13, 4, "CFG_IMUX0", 37), (700, 2))]);
    let message = err(bram::resolve_route(
        &mut state,
        source,
        destination,
        &partial,
        &mut Vec::new(),
        None,
        None,
    ));
    assert!(
        message.contains("CFG_IMUX0") && message.contains("41"),
        "{message}"
    );

    let none = bram::resolve_route(
        &mut state,
        source,
        destination,
        &CellMap::default(),
        &mut Vec::new(),
        None,
        None,
    );
    assert_eq!(none.unwrap(), Some(false));
}

/// From test_silent_table_miss_fail_closed.py::test_ring_pad_emitters_refuse_a_missing_cell[slot_config_bits]
#[test]
fn ring_pad_slot_config_refuses_a_missing_cell() {
    let cells = io_emit::load_io_cells(&data()).unwrap();
    assert!(err(io_emit::slot_config_bits(&cells, 5, 5, &[(0, 8)])).contains("config tile"));
}

/// From test_silent_table_miss_fail_closed.py::test_a_slice_output_that_cannot_be_presented_is_refused
#[test]
fn unpresentable_slice_output_is_refused() {
    let message = err(core_logic::require_omux(&CellMap::default(), 3, 7, 2, 2));
    assert!(
        message.contains("pips_full.csv")
            && message.contains("CFG_OMUX2")
            && message.contains("X3Y7")
    );
}

/// From test_silent_table_miss_fail_closed.py::test_a_carry_slice_with_no_slice_config_cell_is_refused
#[test]
fn carry_slice_without_its_config_cell_is_refused() {
    let message = err(carry::require(&HashMap::new(), 4, 9, 1, "CFG_LUTCMUX[3]"));
    assert!(message.contains("slice_cfg.csv") && message.contains("CFG_LUTCMUX[3]"));
}

fn padfeed_state(data: &Data) -> anyhow::Result<physical_io::PhysicalIoState> {
    physical_io::prepare(
        data,
        &json!({}),
        &CellMap::default(),
        false,
        &Options::new(),
        None,
    )
}

/// From test_silent_table_miss_fail_closed.py::test_an_unharvested_padfeed_row_does_not_erase_a_harvested_codeword
#[test]
fn unharvested_padfeed_row_does_not_erase_a_harvested_codeword() {
    let table = Table::read(&chipdb().join("padfeed_L48_top.csv")).unwrap();
    let rows: Vec<_> = table
        .rows()
        .filter(|r| {
            (
                r.s("padtile_x"),
                r.s("padfeed_rmux"),
                r.s("src_res"),
                r.s("src_x"),
                r.s("src_y"),
            ) == ("19", "0", "RMUX25", "19", "12")
        })
        .collect();
    assert!(rows.len() > 1, "the colliding padfeed rows are gone");
    assert!(rows.iter().any(|r| r.s("codeword_bytes").is_empty()));
    let harvested: Vec<_> = rows
        .iter()
        .filter(|r| !r.s("codeword_bytes").is_empty())
        .collect();
    assert_eq!(harvested.len(), 1);
    let ints = |s: &str| -> Vec<i64> {
        s.split(',')
            .filter(|v| !v.is_empty())
            .map(|v| v.parse().unwrap())
            .collect()
    };
    let expected: Vec<Bit> = ints(harvested[0].s("codeword_bytes"))
        .into_iter()
        .zip(ints(harvested[0].s("codeword_masks")))
        .map(|(b, m)| (b as usize, m as u8))
        .collect();
    let state = padfeed_state(&data()).unwrap();
    assert_eq!(
        state.padfeed_exact[&(19, 13, 0, 19, 12, "RMUX".to_string(), 25)],
        expected
    );
}

/// From test_silent_table_miss_fail_closed.py::test_a_padfeed_row_with_no_codeword_and_no_owner_is_marked_unowned
#[test]
fn padfeed_row_with_no_codeword_and_no_owner_is_unowned() {
    let state = padfeed_state(&data()).unwrap();
    assert!(!state.padfeed_unowned.is_empty());
    for key in &state.padfeed_unowned {
        assert!(state.padfeed_exact[key].is_empty(), "{key:?}");
    }
    let left_pin25 = (0, 4, 30, 4, 4, "RMUX".to_string(), 20);
    let top_pin16 = (19, 13, 24, 19, 12, "RMUX".to_string(), 19);
    for key in [left_pin25, top_pin16] {
        assert!(
            state.padfeed_exact.get(&key).is_some_and(Vec::is_empty),
            "{key:?}"
        );
        assert!(!state.padfeed_unowned.contains(&key), "{key:?}");
    }
    assert!(
        state
            .padfeed_unowned
            .contains(&(20, 13, 28, 20, 12, "RMUX".to_string(), 69))
    );
}

/// From test_silent_table_miss_fail_closed.py::test_the_padfeed_key_names_a_pad_TILE_not_a_pad_COLUMN
#[test]
fn padfeed_key_names_a_pad_tile() {
    let state = padfeed_state(&data()).unwrap();
    assert!(!state.padfeed_exact.is_empty());
    for key in state.padfeed_exact.keys() {
        assert!((key.0, key.1) == (0, 4) || key.1 == 13, "{key:?}");
    }
    assert_eq!(
        state.padfeed_exact[&(19, 13, 0, 19, 12, "RMUX".to_string(), 25)],
        vec![(409, 64), (409, 16)]
    );
    for y in [9, 11, 12] {
        assert!(
            !state
                .padfeed_exact
                .contains_key(&(19, y, 0, 19, 12, "RMUX".to_string(), 25))
        );
    }
}

const PADFEED_HEADER: &str = "padtile_x,padtile_y,iomux_z,padfeed_rmux,cfg_group,src_res,\
                              src_x,src_y,dy,codeword_sels,codeword_bytes,codeword_masks\n";

/// From test_silent_table_miss_fail_closed.py::test_conflicting_padfeed_codewords_are_refused
#[test]
fn conflicting_padfeed_codewords_are_refused() {
    let top = format!(
        "{PADFEED_HEADER}19,13,0,0,CFG_RMUX0,RMUX25,19,12,1,\"0,3\",\"409,409\",\"64,16\"\n\
         19,13,2,0,CFG_RMUX0,RMUX25,19,12,1,\"1,4\",\"525,525\",\"64,32\"\n"
    );
    let overlay = overlay_chipdb(&[("padfeed_L48_top.csv", &top)]);
    let data = Data::new(data_root(), overlay.0.to_str());
    assert!(err(padfeed_state(&data)).contains("conflicting pad-feed codewords"));
}

/// From test_silent_table_miss_fail_closed.py::test_a_truncated_padfeed_codeword_is_refused
#[test]
fn truncated_padfeed_codeword_is_refused() {
    let top = format!(
        "{PADFEED_HEADER}19,13,0,0,CFG_RMUX0,RMUX25,19,12,1,\"0,3\",\"409,409,410\",\"64,16\"\n"
    );
    let overlay = overlay_chipdb(&[("padfeed_L48_top.csv", &top)]);
    let data = Data::new(data_root(), overlay.0.to_str());
    assert!(err(padfeed_state(&data)).contains("truncate"));
}

const FOOTPRINT_HEADER: &str =
    "x,y,z,init,source_wire,dest_wire,byte,value,write_mask,selector_mask,sparse_policy\n";

fn footprint_rows(edit: impl Fn(String) -> String) -> String {
    let mut text = FOOTPRINT_HEADER.to_string();
    for byte in 0..4 {
        text.push_str(&edit(format!(
            "1,2,3,0,X1Y2_OMUX02,X1Y2_IMUX03,{byte},1,255,1,fail_closed\n"
        )));
    }
    text
}

fn policy_error(result: anyhow::Result<route_through::Footprints>) -> String {
    let error = result.expect_err("expected a policy refusal");
    let policy = error
        .downcast_ref::<route_through::RouteThroughPolicyError>()
        .expect("not a RouteThroughPolicyError");
    policy.0.clone()
}

/// From test_silent_table_miss_fail_closed.py::test_the_control_footprint_loads_so_the_two_tests_below_isolate_one_column,
/// test_a_blank_write_mask_is_refused_rather_than_becoming_a_full_byte and
/// test_a_blank_sparse_policy_is_refused_rather_than_becoming_permissive
#[test]
fn blank_footprint_policy_columns_are_refused() {
    let dir = Scratch::new();
    let data = data();
    let control = dir.write("control.csv", footprint_rows(|r| r));
    assert!(
        !route_through::load_footprints(&data, &control)
            .unwrap()
            .is_empty()
    );
    let mask = dir.write("mask.csv", footprint_rows(|r| r.replace(",255,", ",,")));
    assert!(policy_error(route_through::load_footprints(&data, &mask)).contains("write_mask"));
    let policy = dir.write(
        "policy.csv",
        footprint_rows(|r| r.replace(",fail_closed", ",")),
    );
    assert!(policy_error(route_through::load_footprints(&data, &policy)).contains("sparse_policy"));
}

/// From test_silent_table_miss_fail_closed.py::test_the_shipped_footprint_table_still_loads
#[test]
fn shipped_footprint_table_loads() {
    let footprints =
        route_through::load_footprints(&data(), &chipdb().join("route_through_footprints.csv"))
            .unwrap();
    assert!(!footprints.is_empty());
    assert!(
        footprints
            .values()
            .flatten()
            .any(|entry| entry.sparse_policy == "fail_closed")
    );
}

/// From test_silent_table_miss_fail_closed.py::test_every_mcu_edge_row_names_its_bit_and_resolves_to_a_real_wire
/// (the data half)
#[test]
fn every_mcu_edge_row_names_its_bit_and_a_real_wire() {
    let wires_table = Table::read(&chipdb().join("wires.csv")).unwrap();
    let wires: HashSet<String> = wires_table
        .rows()
        .map(|r| format!("X{}Y{}_{}", r.s("x"), r.s("y"), r.s("resource")))
        .collect();
    let table = Table::read(&chipdb().join("pips_mcuedge_routing.csv")).unwrap();
    assert!(!table.is_empty());
    for row in table.rows() {
        assert!(!row.get("bit").unwrap_or("").trim().is_empty());
        for (prefix, other) in [("src", "dst"), ("dst", "src")] {
            if row.s(&format!("{prefix}_res")).starts_with("alta_rv") {
                let wire = format!(
                    "X{}Y{}_{}",
                    row.s(&format!("{other}_x")),
                    row.s(&format!("{other}_y")),
                    row.s(&format!("{other}_res"))
                );
                assert!(wires.contains(&wire), "{wire} is absent from wires.csv");
            }
        }
    }
}
