//! BRAM configuration, control codewords, narrow-write admission and BramTile routing tables,
//! carried over from the reference engine's `test_bram_*` and `test_initialized_x1_rom_admission` suites.

#![allow(clippy::type_complexity)]
use indexmap::IndexMap;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use weird_agrv2k::Options;
use weird_agrv2k::cells::{Bit, CellMap};
use weird_agrv2k::clockbram::bram::{self, BramState, PipKey, Resolver};
use weird_agrv2k::clockbram::bram_emit::{self, BramEmit};
use weird_agrv2k::clockbram::pint::{PInt, py_int};
use weird_agrv2k::csv::Table;
use weird_agrv2k::data::Data;
use weird_agrv2k::front::qin::{self, QinEnv};
use weird_agrv2k::routing::selectors::CleanEdges;

const X18: i64 = 0b00000;
const X9: i64 = 0b01000;
const X4: i64 = 0b01100;
const X2: i64 = 0b01110;
const X1: i64 = 0b01111;
const ADMITTED_TILES: [(i32, i32); 4] = [(13, 1), (13, 2), (13, 3), (13, 4)];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn chipdb() -> PathBuf {
    root().join("chipdb")
}

fn data() -> Data {
    Data::new(root(), None)
}

fn table(name: &str) -> Table {
    Table::read(&chipdb().join(name)).unwrap()
}

fn int(text: &str) -> i64 {
    text.parse().unwrap()
}

fn manifest() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/parity/bitstream/bram/bram_config_admission.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn manifest_text() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/parity/bitstream/bram/bram_config_admission.json");
    std::fs::read_to_string(path).unwrap()
}

fn emitter() -> BramEmit {
    BramEmit::load(&data()).unwrap()
}

fn cell(e: &BramEmit, x: i32, y: i32, mux: &str, sel: i32) -> Bit {
    e.cells[&(x, y, mux.to_string())][&sel]
}

fn mux_bits(e: &BramEmit, x: i32, y: i32, mux: &str) -> BTreeSet<Bit> {
    e.cells[&(x, y, mux.to_string())]
        .values()
        .copied()
        .collect()
}

fn pairs(items: &[(&str, i64)]) -> Vec<(String, i64)> {
    items.iter().map(|(n, v)| (n.to_string(), *v)).collect()
}

/// `bram_emit.emit` with keyword defaults spelled out.
#[allow(clippy::too_many_arguments)]
fn emit(
    e: &BramEmit,
    x: i32,
    y: i32,
    width: i64,
    clkmode: i64,
    init: &PInt,
    enables: &[(&str, i64)],
    width_b: i64,
    experimental: &[(&str, i64)],
    allow_experimental: bool,
    allow_board_proven: bool,
) -> anyhow::Result<BTreeSet<Bit>> {
    e.emit(
        x,
        y,
        width,
        clkmode,
        init,
        &pairs(enables),
        width_b,
        &pairs(experimental),
        allow_experimental,
        allow_board_proven,
    )
}

fn zero() -> PInt {
    PInt::from_i64(0)
}

fn err_text<T>(result: anyhow::Result<T>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(err) => format!("{err:#}"),
    }
}

fn bram_cells() -> CellMap {
    let mut map = CellMap::default();
    bram::load_selector_cells(&data(), &mut map).unwrap();
    map
}

fn bram_cell_table() -> IndexMap<(i32, i32, String, i32), Bit> {
    table("bram_cell.csv")
        .rows()
        .map(|r| {
            (
                (
                    int(r.s("x")) as i32,
                    int(r.s("y")) as i32,
                    r.s("mux").to_string(),
                    int(r.s("sel")) as i32,
                ),
                (int(r.s("byte")) as usize, int(r.s("mask")) as u8),
            )
        })
        .collect()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!(
            "parity_bitstream_bram_{tag}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn options(vars: &[(&str, &str)]) -> Options {
    let mut options = Options::new();
    for (k, v) in vars {
        options.set(*k, *v);
    }
    options
}

// ---------------------------------------------------------------- ByteEn

/// From test_bram_byteen_emission.py::test_x13y4_byteen_cells_match_the_board_proven_bits
#[test]
fn byteen_gnd_ties_at_x13y4_are_the_board_proven_bits() {
    let e = emitter();
    let ties = |lo, hi| e.byteen_gnd_ties(13, 4, lo, hi).unwrap();
    assert_eq!(ties(true, false), BTreeSet::from([(65990, 2)]));
    assert_eq!(ties(false, true), BTreeSet::from([(66454, 2)]));
    assert_eq!(ties(true, true), BTreeSet::from([(65990, 2), (66454, 2)]));
    assert!(ties(false, false).is_empty());
}

/// From test_bram_byteen_emission.py::test_byteen_table_does_not_drift_from_the_device_db
#[test]
fn byteen_table_matches_the_device_db_kmux_lanes() {
    let e = emitter();
    let cells = bram_cell_table();
    for ((x, y), lanes) in &e.byteen_gnd_tie {
        assert_eq!(
            Some(&lanes[0]),
            cells.get(&(*x, *y, "CFG_KMUX".to_string(), 17))
        );
        assert_eq!(
            Some(&lanes[1]),
            cells.get(&(*x, *y, "CFG_KMUX".to_string(), 26))
        );
    }
    let tiles: BTreeSet<(i32, i32)> = e.byteen_gnd_tie.keys().copied().collect();
    assert_eq!(tiles, BTreeSet::from(ADMITTED_TILES));
    assert_eq!(bram_emit::BYTEEN_BOARD_PROVEN_TILES, [(13, 4)]);
}

/// From test_bram_byteen_emission.py::test_unmodeled_tile_fails_closed
#[test]
fn byteen_on_an_unmodelled_tile_fails_closed() {
    let text = err_text(emitter().byteen_gnd_ties(0, 0, true, false));
    assert!(
        text.contains("no decoded ByteEn gnd-tie for BramTILE X0Y0"),
        "{text}"
    );
}

fn stamp(byteen_a: Value, enabled: bool) -> Option<Value> {
    let mut design = json!({"modules": {"top": {"cells": {
        "mem": {"type": "ALTA_BRAM9K", "connections": {"ByteEnA": byteen_a}, "parameters": {}}
    }}}});
    let env = QinEnv {
        bram_byteen: enabled.then(|| "1".to_string()),
        ..Default::default()
    };
    qin::qin_pack(&mut design, &env).unwrap();
    design["modules"]["top"]["cells"]["mem"]["parameters"]
        .get("AGM_BYTEEN_A_MASK")
        .cloned()
}

/// From test_bram_byteen_emission.py::test_qin_pack_stamps_the_masked_lane_only_when_enabled
#[test]
fn qin_pack_stamps_the_grounded_byteen_lane() {
    assert_eq!(stamp(json!(["0", "1"]), true), Some(json!("LOW")));
    assert_eq!(stamp(json!(["1", "0"]), true), Some(json!("HIGH")));
    assert_eq!(stamp(json!(["0", "0"]), true), Some(json!("BOTH")));
    assert_eq!(stamp(json!(["1", "1"]), true), None);
    assert_eq!(stamp(json!([7, "1"]), true), None);
}

/// From test_bram_byteen_emission.py::test_qin_pack_stamp_is_gated_off_by_default
#[test]
fn qin_pack_byteen_stamp_is_off_by_default() {
    assert_eq!(stamp(json!(["0", "1"]), false), None);
}

// ---------------------------------------------------------------- config admission

/// From test_bram_config_admission.py::test_bram_config_metadata_retains_all_39_reviewed_rows
/// and test_bram_config_admission_scope.py::test_every_admitted_config_row_is_still_behaviourally_unexercised
#[test]
fn config_admission_metadata_retains_the_39_reviewed_rows() {
    let value = manifest();
    assert_eq!(value["schema"], "agrv2k.bram-config-encoding-metadata.v1");
    assert_eq!(value["claim"], "config-encoding-only");
    assert_eq!(
        value["source_admission_manifest_sha256"],
        "1c7f6edc86bf0caf8f6abfc1356d00770c34aae0f8e17c7962e3bd129ae6d628"
    );
    assert_eq!(
        value["accounting"],
        json!({"admitted_rows": 39, "execution_exclusions": 0, "preexisting_exceptions": 15})
    );
    assert_eq!(
        value["permission"],
        json!({"allowed": "experimental-strict", "default_selection": "denied", "release_strict": "denied"})
    );
    let rows = value["rows"].as_array().unwrap();
    let ids: HashSet<&str> = rows
        .iter()
        .map(|r| r["target_id"].as_str().unwrap())
        .collect();
    assert_eq!(rows.len(), 39);
    assert_eq!(ids.len(), 39);
    for row in rows {
        assert_eq!(row["registry_maturity"], "experimental");
        assert_eq!(row["evidence_tier"], "differentially_validated");
        assert_eq!(row["claim_domain"], "config-encoding");
        assert_eq!(row["strict_permission"], "experimental-strict");
        assert_eq!(row["scope"]["behavior"], "not-established");
        assert_eq!(row["scope"]["silicon"], "not-exercised");
    }
    assert!(!manifest_text().to_lowercase().contains("vendor"));
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// From test_bram_config_admission.py::test_bram_config_metadata_names_exact_population_and_selector_contracts
#[test]
fn config_admission_rows_carry_their_population_and_selector_digests() {
    let value = manifest();
    let mut populations: BTreeMap<String, usize> = BTreeMap::new();
    for row in value["rows"].as_array().unwrap() {
        *populations
            .entry(row["parameter"].as_str().unwrap().to_string())
            .or_default() += 1;
        if let Some(selectors) = row.get("physical_mux_selectors") {
            let encoded = serde_json::to_string(selectors).unwrap();
            assert_eq!(
                selectors.as_array().unwrap().len() as u64,
                row["selector_count"].as_u64().unwrap()
            );
            assert_eq!(
                sha256_hex(encoded.as_bytes()),
                row["selector_set_sha256"].as_str().unwrap()
            );
        } else {
            assert_eq!(row["parameter"], "INIT_VAL");
            assert_eq!(row["selector_representation"], "explicit-set-digest");
            assert_eq!(row["selector_count"], 4864);
        }
    }
    let expected: BTreeMap<String, usize> = [
        ("CLKMODE", 3),
        ("DLYTIME", 3),
        ("INIT_VAL", 9),
        ("PACKEDMODE", 1),
        ("PORTA_CLKIN_EN", 1),
        ("PORTA_CLKOUT_EN", 1),
        ("PORTA_OUTREG", 1),
        ("PORTA_RSTIN_EN", 1),
        ("PORTA_WIDTH", 5),
        ("PORTA_WRITETHRU", 1),
        ("PORTB_CLKIN_EN", 1),
        ("PORTB_CLKOUT_EN", 1),
        ("PORTB_OUTREG", 1),
        ("PORTB_RSTIN_EN", 1),
        ("PORTB_RSTOUT_EN", 1),
        ("PORTB_WIDTH", 5),
        ("PORTB_WRITETHRU", 1),
        ("RSEN_DLY", 2),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    assert_eq!(populations, expected);
}

const EXPERIMENTAL_FIELD_NAMES: [&str; 7] = [
    "PACKEDMODE",
    "DLYTIME",
    "PORTA_OUTREG",
    "PORTB_OUTREG",
    "PORTA_WRITETHRU",
    "PORTB_WRITETHRU",
    "RSEN_DLY",
];

static SELECTOR: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^([A-Z0-9_]+)\[(\d+)\]$").unwrap());

fn parse_selector(selector: &str) -> (String, i32) {
    let m = SELECTOR.captures(selector).expect(selector);
    (m[1].to_string(), m[2].parse().unwrap())
}

/// From test_bram_config_admission.py::test_executable_experimental_encodings_match_independent_admission_rows
#[test]
fn experimental_encodings_match_the_admission_rows() {
    let cases: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::from([
        (("PACKEDMODE", "1"), vec!["CFG_PACKEDMODE[0]"]),
        (("DLYTIME", "01"), vec!["CFG_DLYTIME[0]"]),
        (("DLYTIME", "10"), vec!["CFG_DLYTIME[1]"]),
        (("DLYTIME", "11"), vec!["CFG_DLYTIME[0]", "CFG_DLYTIME[1]"]),
        (("PORTA_OUTREG", "1"), vec!["CFG_SELOUT_A[0]"]),
        (("PORTB_OUTREG", "1"), vec!["CFG_SELOUT_B[0]"]),
        (("PORTA_WRITETHRU", "1"), vec!["CFG_SEL_WRITHU_A[0]"]),
        (("PORTB_WRITETHRU", "1"), vec!["CFG_SEL_WRITHU_B[0]"]),
        (("RSEN_DLY", "01"), vec!["CFG_RSEN_DLY[0]"]),
        (("RSEN_DLY", "10"), vec!["CFG_RSEN_DLY[1]"]),
        (("PORTA_WIDTH", "10000"), vec!["CFG_DWSEL_A[4]"]),
        (("PORTB_WIDTH", "10000"), vec!["CFG_DWSEL_B[4]"]),
    ]);
    let value = manifest();
    let mut admitted: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for row in value["rows"].as_array().unwrap() {
        let parameter = row["parameter"].as_str().unwrap();
        let legal = row["legal_value"].as_str().unwrap();
        if EXPERIMENTAL_FIELD_NAMES.contains(&parameter)
            || (matches!(parameter, "PORTA_WIDTH" | "PORTB_WIDTH") && legal == "10000")
        {
            let selectors = row["physical_mux_selectors"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect();
            admitted.insert((parameter.to_string(), legal.to_string()), selectors);
        }
    }
    let expected: BTreeMap<(String, String), Vec<String>> = cases
        .iter()
        .map(|((p, l), s)| {
            (
                (p.to_string(), l.to_string()),
                s.iter().map(|x| x.to_string()).collect(),
            )
        })
        .collect();
    assert_eq!(admitted, expected);
    assert!(!admitted.contains_key(&("RSEN_DLY".to_string(), "11".to_string())));

    let expected_legal: BTreeMap<&str, Vec<i64>> = BTreeMap::from([
        ("PACKEDMODE", vec![0, 1]),
        ("DLYTIME", vec![0, 1, 2, 3]),
        ("PORTA_OUTREG", vec![0, 1]),
        ("PORTB_OUTREG", vec![0, 1]),
        ("PORTA_WRITETHRU", vec![0, 1]),
        ("PORTB_WRITETHRU", vec![0, 1]),
        ("RSEN_DLY", vec![0, 1, 2]),
    ]);
    let actual_legal: BTreeMap<&str, Vec<i64>> = bram_emit::EXPERIMENTAL_FIELDS
        .iter()
        .map(|(name, _, _, legal)| (*name, legal.to_vec()))
        .collect();
    assert_eq!(actual_legal, expected_legal);
    assert_eq!(bram_emit::EXPERIMENTAL_DIRECT_WIDTH_CODES, [0b10000]);

    let e = emitter();
    for ((parameter, legal), selectors) in &cases {
        let value = i64::from_str_radix(legal, 2).unwrap();
        let width_a = if *parameter == "PORTA_WIDTH" {
            value
        } else {
            0
        };
        let width_b = if *parameter == "PORTB_WIDTH" {
            value
        } else {
            0
        };
        let fields: Vec<(&str, i64)> = if parameter.ends_with("_WIDTH") {
            vec![]
        } else {
            vec![(*parameter, value)]
        };
        let emitted = emit(
            &e,
            13,
            4,
            width_a,
            0,
            &zero(),
            &[],
            width_b,
            &fields,
            true,
            true,
        )
        .unwrap();
        let physical: BTreeSet<Bit> = selectors
            .iter()
            .map(|s| {
                let (mux, sel) = parse_selector(s);
                cell(&e, 13, 4, &mux, sel)
            })
            .collect();
        assert_eq!(emitted, physical, "{parameter}={legal}");
    }
}

/// From test_bram_config_admission.py::test_all_39_admission_rows_emit_from_independent_csv_at_all_four_sites
#[test]
fn all_39_admission_rows_emit_their_csv_cells_at_all_four_sites() {
    let pips = Table::read(&root().join("engine/pips_bram_pll.csv")).unwrap();
    let mut cells: HashMap<(i32, i32, String, i32), Bit> = HashMap::new();
    for r in pips.rows() {
        cells.insert(
            (
                int(r.s("x")) as i32,
                int(r.s("y")) as i32,
                r.s("mux").to_string(),
                int(r.s("sel")) as i32,
            ),
            (int(r.s("byte")) as usize, int(r.s("mask")) as u8),
        );
    }
    let mut marker_bits = vec![false; 9216];
    let mut marker_selectors = Vec::new();
    for word_index in 0..512usize {
        let word = (0x155usize << 9) | word_index;
        for bit in 0..18 {
            if (word >> bit) & 1 != 0 {
                marker_bits[18 * word_index + bit] = true;
                marker_selectors.push(format!("INIT_VAL[{}]", 18 * word_index + bit));
            }
        }
    }
    assert_eq!(marker_selectors.len(), 4864);
    assert_eq!(
        sha256_hex(serde_json::to_string(&marker_selectors).unwrap().as_bytes()),
        "aef41f27ae36fc94a85c8ed9597a9c1117e053c2e363ccbcb90635999a618508"
    );
    let marker_text: String = marker_bits
        .iter()
        .rev()
        .map(|b| if *b { '1' } else { '0' })
        .collect();
    let marker = py_int(&marker_text, 2).unwrap();

    let e = emitter();
    let mut checks = 0;
    for row in manifest()["rows"].as_array().unwrap() {
        let parameter = row["parameter"].as_str().unwrap();
        let legal = row["legal_value"].as_str().unwrap();
        let selectors: Vec<String> = if parameter == "INIT_VAL" {
            marker_selectors.clone()
        } else {
            row["physical_mux_selectors"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            selectors.len() as u64,
            row["selector_count"].as_u64().unwrap()
        );
        let value = i64::from_str_radix(legal, 2).unwrap_or(0);
        for y in 1..=4 {
            let width_a = if parameter == "PORTA_WIDTH" { value } else { 0 };
            let width_b = if parameter == "PORTB_WIDTH" { value } else { 0 };
            let clkmode = if parameter == "CLKMODE" { value } else { 0 };
            let init = if parameter == "INIT_VAL" {
                marker.clone()
            } else {
                zero()
            };
            let enables: Vec<(&str, i64)> =
                if parameter.starts_with("PORT") && parameter.ends_with("_EN") {
                    vec![(parameter, 1)]
                } else {
                    vec![]
                };
            let experimental: Vec<(&str, i64)> = if EXPERIMENTAL_FIELD_NAMES.contains(&parameter) {
                vec![(parameter, value)]
            } else {
                vec![]
            };
            let emitted = emit(
                &e,
                13,
                y,
                width_a,
                clkmode,
                &init,
                &enables,
                width_b,
                &experimental,
                true,
                true,
            )
            .unwrap();
            let expected: BTreeSet<Bit> = selectors
                .iter()
                .map(|s| {
                    let (mux, sel) = parse_selector(s);
                    cells[&(13, y, mux, sel)]
                })
                .collect();
            assert_eq!(emitted, expected, "{} at Y{y}", row["name"]);
            checks += 1;
        }
    }
    assert_eq!(checks, 39 * 4);
}

fn bram_module(site: &str, params: Value) -> Value {
    json!({"cells": {"bram": {
        "type": "ALTA_BRAM9K",
        "attributes": {"NEXTPNR_BEL": site},
        "parameters": params,
        "connections": {},
    }}})
}

fn prepare(module: &Value, opts: &[(&str, &str)]) -> anyhow::Result<BramState> {
    bram::prepare(module, &data(), &options(opts))
}

/// From test_bram_config_admission.py::test_runtime_experimental_policy_site_and_device_gates
#[test]
fn experimental_config_is_gated_by_flag_device_and_site() {
    let x36 = |site| bram_module(site, json!({"PORTA_WIDTH": "10000"}));
    let text = err_text(prepare(&x36("X13Y4_BRAM"), &[]));
    assert!(text.contains("AGRV2K_BRAM_EXPERIMENTAL_CONFIG"), "{text}");
    let text = err_text(prepare(
        &x36("X13Y4_BRAM"),
        &[
            ("AGRV2K_DEVICE", "AGRV2KL64"),
            ("AGRV2K_BRAM_EXPERIMENTAL_CONFIG", "1"),
        ],
    ));
    assert!(text.contains("AGRV2KL48/L48"), "{text}");
    let text = err_text(prepare(
        &x36("X12Y4_BRAM"),
        &[
            ("AGRV2K_DEVICE", "AGRV2KL48"),
            ("AGRV2K_BRAM_EXPERIMENTAL_CONFIG", "1"),
        ],
    ));
    assert!(text.contains("X13Y1..Y4"), "{text}");
    let accepted = prepare(
        &x36("X13Y4_BRAM"),
        &[
            ("AGRV2K_DEVICE", "AGRV2KL48"),
            ("AGRV2K_BRAM_EXPERIMENTAL_CONFIG", "1"),
        ],
    )
    .unwrap();
    assert_eq!(accepted.cells, vec![(13, 4, 0b10000, 0, 0)]);
}

/// From test_bram_config_admission.py::test_outreg_writethru_admitted_by_default_no_experimental_flag_needed
#[test]
fn outreg_writethru_are_admitted_without_the_experimental_flag() {
    for params in [
        json!({"PORTA_WIDTH": "0", "PORTA_OUTREG": "1"}),
        json!({"PORTA_WIDTH": "0", "PORTB_OUTREG": "1"}),
        json!({"PORTA_WIDTH": "0", "PORTA_WRITETHRU": "1"}),
        json!({"PORTA_WIDTH": "0", "PORTB_WRITETHRU": "1"}),
        json!({"PORTA_WIDTH": "0", "PORTA_OUTREG": "1", "PORTB_WRITETHRU": "1"}),
    ] {
        let accepted = prepare(&bram_module("X13Y4_BRAM", params.clone()), &[]).unwrap();
        assert_eq!(accepted.cells, vec![(13, 4, 0, 0, 0)], "{params}");
    }
}

/// From test_bram_config_admission.py::test_outreg_writethru_default_admission_still_scoped_to_agrv2kl48_x13
#[test]
fn outreg_writethru_default_admission_is_scoped_to_l48_x13() {
    let outreg = |site| bram_module(site, json!({"PORTA_WIDTH": "0", "PORTA_OUTREG": "1"}));
    let text = err_text(prepare(
        &outreg("X13Y4_BRAM"),
        &[("AGRV2K_DEVICE", "AGRV2KL64")],
    ));
    assert!(text.contains("AGRV2KL48/L48"), "{text}");
    let text = err_text(prepare(&outreg("X12Y4_BRAM"), &[]));
    assert!(text.contains("X13Y1..Y4"), "{text}");
}

/// From test_bram_config_admission.py::test_no_bram_outreg_writethru_kill_switch_requires_experimental_flag_again
#[test]
fn outreg_writethru_kill_switch_requires_the_experimental_flag() {
    let module = bram_module(
        "X13Y4_BRAM",
        json!({"PORTA_WIDTH": "0", "PORTA_OUTREG": "1"}),
    );
    let text = err_text(prepare(
        &module,
        &[("AGRV2K_NO_BRAM_OUTREG_WRITETHRU", "1")],
    ));
    assert!(text.contains("AGRV2K_BRAM_EXPERIMENTAL_CONFIG"), "{text}");
    let accepted = prepare(
        &module,
        &[
            ("AGRV2K_NO_BRAM_OUTREG_WRITETHRU", "1"),
            ("AGRV2K_BRAM_EXPERIMENTAL_CONFIG", "1"),
        ],
    )
    .unwrap();
    assert_eq!(accepted.cells, vec![(13, 4, 0, 0, 0)]);
}

// ---------------------------------------------------------------- config admission scope

/// From test_bram_config_admission_scope.py::test_the_config_surface_covers_every_admitted_tile
#[test]
fn config_surface_covers_every_admitted_tile() {
    let mut claimed = BTreeSet::new();
    for row in manifest()["rows"].as_array().unwrap() {
        let scope = &row["scope"];
        let ys: Vec<i64> = match scope["y"].as_array() {
            Some(list) => list.iter().map(|v| v.as_i64().unwrap()).collect(),
            None => vec![scope["y"].as_i64().unwrap()],
        };
        for y in ys {
            claimed.insert((scope["x"].as_i64().unwrap() as i32, y as i32));
        }
    }
    assert_eq!(claimed, BTreeSet::from(ADMITTED_TILES));
    let e = emitter();
    assert!(claimed.is_subset(&e.configurable_tiles));
    for (name, mux, width_bits, _) in bram_emit::EXPERIMENTAL_FIELDS {
        for (x, y) in ADMITTED_TILES {
            let cells = e.cells.get(&(x, y, mux.to_string()));
            for bit in 0..width_bits as i32 {
                assert!(
                    cells.is_some_and(|c| c.contains_key(&bit)),
                    "{name} has no cell for bit {bit} at X{x}Y{y}"
                );
            }
        }
    }
}

/// From test_bram_config_admission_scope.py::test_the_placement_surface_covers_all_four_observed_sites
#[test]
fn placement_surface_is_identical_at_all_four_sites() {
    let mut bels: BTreeMap<(i64, i64), BTreeSet<(String, i64, String)>> = BTreeMap::new();
    for r in table("bram9k_bel.csv").rows() {
        bels.entry((int(r.s("x")), int(r.s("y"))))
            .or_default()
            .insert((r.s("port").into(), int(r.s("bit")), r.s("res").into()));
    }
    let mut cells: BTreeMap<(i64, i64), BTreeSet<(String, i64)>> = BTreeMap::new();
    for r in table("bram_cell.csv").rows() {
        cells
            .entry((int(r.s("x")), int(r.s("y"))))
            .or_default()
            .insert((r.s("mux").into(), int(r.s("sel"))));
    }
    let tiles: BTreeSet<(i64, i64)> = ADMITTED_TILES
        .iter()
        .map(|(x, y)| (*x as i64, *y as i64))
        .collect();
    assert_eq!(bels.keys().copied().collect::<BTreeSet<_>>(), tiles);
    assert_eq!(cells.keys().copied().collect::<BTreeSet<_>>(), tiles);
    assert!(bels.values().all(|rows| rows.len() == 111));
    assert!(cells.values().all(|rows| rows.len() == 2137));
    assert_eq!(bels.values().collect::<HashSet<_>>().len(), 1);
    assert_eq!(cells.values().collect::<HashSet<_>>().len(), 1);
}

/// From test_bram_config_admission_scope.py::test_the_encodable_tile_emits_the_experimental_field
#[test]
fn encodable_tile_emits_the_experimental_outreg_field() {
    let e = emitter();
    let bits = emit(
        &e,
        13,
        4,
        0,
        0,
        &zero(),
        &[],
        0,
        &[("PORTA_OUTREG", 1)],
        true,
        true,
    )
    .unwrap();
    assert!(bits.contains(&cell(&e, 13, 4, "CFG_SELOUT_A", 0)));
}

/// From test_bram_config_admission_scope.py::test_a_config_field_with_no_cell_fails_closed
#[test]
fn config_field_without_a_cell_fails_closed() {
    let mut e = emitter();
    e.cells
        .shift_remove(&(13, 4, "CFG_SELOUT_A".to_string()))
        .unwrap();
    let text = err_text(emit(
        &e,
        13,
        4,
        0,
        0,
        &zero(),
        &[],
        0,
        &[("PORTA_OUTREG", 1)],
        true,
        true,
    ));
    assert!(text.contains("no decoded cell"), "{text}");
}

// ---------------------------------------------------------------- control codewords

fn control_state() -> BramState {
    let mut state = BramState::default();
    bram::load_control_codewords(&mut state, &data()).unwrap();
    state
}

/// From test_bram_control_codewords.py::test_source_codeword_replaces_only_its_field
#[test]
fn control_codeword_replaces_only_its_own_field() {
    let cells = bram_cells();
    for dual in [false, true] {
        for row in table("bram_control_codewords.csv").rows() {
            let mut state = control_state();
            state.dual_rw = dual;
            let (df, di, sf, si, ddx, ddy) = (
                row.s("dst_family"),
                int(row.s("dst_index")) as i32,
                row.s("src_family"),
                int(row.s("src_index")) as i32,
                int(row.s("ddx")) as i32,
                int(row.s("ddy")) as i32,
            );
            let (config, clear, sels) =
                state.exact_codewords[&(df.to_string(), di, sf.to_string(), si, ddx, ddy)].clone();
            let owned: BTreeSet<Bit> = clear
                .iter()
                .map(|s| cells.get(13, 4, &config, *s).unwrap())
                .collect();
            let neighbor = (999999, 1);
            state.sets = owned.iter().copied().chain([neighbor]).collect();
            let (mut sets, mut clears) = (Vec::new(), Vec::new());
            let ok = bram::resolve_route(
                &mut state,
                (13 - ddx, 4 - ddy, sf, si),
                (13, 4, df, di),
                &cells,
                &mut sets,
                Some(&mut clears),
                None,
            )
            .unwrap();
            assert_eq!(ok, Some(true));
            let sets: BTreeSet<Bit> = sets.into_iter().collect();
            assert_eq!(clears.into_iter().collect::<BTreeSet<_>>(), owned);
            let expected: BTreeSet<Bit> = sels
                .iter()
                .map(|s| cells.get(13, 4, &config, *s).unwrap())
                .collect();
            assert_eq!(sets, expected);
            assert_eq!(state.sets, vec![neighbor]);
            assert!(sets.is_subset(&owned));
        }
    }
}

/// From test_bram_control_codewords.py::test_unknown_source_cannot_fall_back_to_aggregate_or_dual_blob
#[test]
fn unknown_control_source_has_no_aggregate_fallback() {
    let cells = bram_cells();
    for dual in [false, true] {
        let mut state = control_state();
        state.dual_rw = dual;
        state.sets = vec![(123, 1)];
        let (mut sets, mut clears) = (Vec::new(), Vec::new());
        let ok = bram::resolve_route(
            &mut state,
            (13, 4, "TMUX", 1),
            (13, 4, "KMUX", 3),
            &cells,
            &mut sets,
            Some(&mut clears),
            None,
        )
        .unwrap();
        assert_eq!(ok, Some(false));
        assert_eq!(state.sets, vec![(123, 1)]);
        assert!(sets.is_empty() && clears.is_empty());
    }
}

/// From test_bram_control_codewords.py::test_second_source_for_same_control_field_is_rejected_atomically
#[test]
fn second_source_for_one_control_field_is_refused_atomically() {
    let cells = bram_cells();
    let mut state = control_state();
    let (mut sets, mut clears) = (Vec::new(), Vec::new());
    assert_eq!(
        bram::resolve_route(
            &mut state,
            (13, 4, "TMUX", 9),
            (13, 4, "KMUX", 4),
            &cells,
            &mut sets,
            Some(&mut clears),
            None,
        )
        .unwrap(),
        Some(true)
    );
    let before = (sets.clone(), clears.clone(), state.sets.clone());
    let text = err_text(bram::resolve_route(
        &mut state,
        (13, 4, "TMUX", 11),
        (13, 4, "KMUX", 4),
        &cells,
        &mut sets,
        Some(&mut clears),
        None,
    ));
    assert!(text.contains("conflicting BRAM control sources"), "{text}");
    assert_eq!((sets, clears, state.sets), before);
}

/// From test_bram_control_codewords.py::test_missing_field_cell_fails_before_mutation
#[test]
fn missing_control_field_cell_fails_before_mutation() {
    let mut cells = bram_cells();
    cells
        .cells
        .shift_remove(&(13, 4, "CFG_KMUX".to_string(), 27))
        .unwrap();
    let mut state = control_state();
    let (mut sets, mut clears) = (Vec::new(), Vec::new());
    let text = err_text(bram::resolve_route(
        &mut state,
        (13, 4, "TMUX", 13),
        (13, 4, "KMUX", 3),
        &cells,
        &mut sets,
        Some(&mut clears),
        None,
    ));
    assert!(text.contains("has no physical cell"), "{text}");
    assert!(sets.is_empty() && clears.is_empty() && state.control_owners.is_empty());
}

/// From test_bram_control_codewords.py::test_scoped_checkpoint_codeword_has_explicit_precedence
#[test]
fn scoped_checkpoint_codeword_takes_precedence_over_the_generic_row() {
    let mut state = BramState::default();
    let key = ("TMUX".to_string(), 9, "RMUX".to_string(), 86, -2, 0);
    let scoped = ("CFG_TMUX".to_string(), vec![76, 78, 91, 95], vec![76, 78]);
    state.exact_codewords.insert(key.clone(), scoped.clone());
    bram::load_control_codewords(&mut state, &data()).unwrap();
    assert_eq!(state.exact_codewords[&key], scoped);
}

/// From test_bram_control_codewords.py::test_source_position_changes_codeword
#[test]
fn source_position_selects_a_different_control_codeword() {
    let state = control_state();
    let key = |ddx| ("TMUX".to_string(), 13, "RMUX".to_string(), 20, ddx, 0);
    assert_eq!(state.exact_codewords[&key(-2)].2, vec![108, 110]);
    assert_eq!(state.exact_codewords[&key(-3)].2, vec![104, 111]);
    assert_eq!(table("bram_control_codewords.csv").len(), 26);
}

/// From test_bram_control_codewords.py::test_invalid_control_table_fails_closed
#[test]
fn malformed_control_codeword_table_fails_closed() {
    for (bad, diagnostic) in [
        (
            "KMUX,3,TMUX,13,0,0,29;40\n".to_string(),
            "outside its field",
        ),
        (
            "KMUX,3,TMUX,13,0,0,29;29\n".to_string(),
            "outside its field",
        ),
        ("KMUX,3,TMUX,13,0,0,29;34\n".repeat(2), "duplicate"),
        (
            "KMUX,10,TMUX,13,0,0,90;91\n".to_string(),
            "invalid BRAM control destination",
        ),
    ] {
        let dir = TempDir::new("control");
        std::fs::write(
            dir.0.join("bram_control_codewords.csv"),
            format!("dst_family,dst_index,src_family,src_index,ddx,ddy,set_selections\n{bad}"),
        )
        .unwrap();
        let data = Data::new(root(), Some(dir.0.to_str().unwrap()));
        let text = err_text(bram::load_control_codewords(
            &mut BramState::default(),
            &data,
        ));
        assert!(text.contains(diagnostic), "{bad}: {text}");
    }
}

// ---------------------------------------------------------------- exact-first and resolver tiers

fn resolver_state(l0: &[(&str, Vec<i64>)], l1: &[(&str, Vec<i64>)]) -> BramState {
    let to_map = |items: &[(&str, Vec<i64>)]| {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    };
    BramState {
        cells: vec![(13, 4, 0, 0, 0)],
        resolver: Some(Resolver {
            npi: HashMap::from([("RMUX".into(), 6), ("IMUX".into(), 4)]),
            bs: HashMap::from([("RMUX".into(), 10), ("IMUX".into(), 12)]),
            l0: to_map(l0),
            l1: to_map(l1),
        }),
        ..Default::default()
    }
}

fn route(
    state: &mut BramState,
    cells: &CellMap,
    source: (i32, i32, &str, i32),
    destination: (i32, i32, &str, i32),
    pair: Option<&[i64]>,
) -> (Option<bool>, BTreeSet<Bit>) {
    let (mut sets, mut clears) = (Vec::new(), Vec::new());
    let ok = bram::resolve_route(
        state,
        source,
        destination,
        cells,
        &mut sets,
        Some(&mut clears),
        pair,
    )
    .unwrap();
    (ok, sets.into_iter().collect())
}

fn sel_bits(cells: &CellMap, mux: &str, sels: &[i32]) -> BTreeSet<Bit> {
    sels.iter()
        .map(|s| cells.get(13, 4, mux, *s).unwrap())
        .collect()
}

fn exact_first_state() -> BramState {
    resolver_state(&[("RMUX|60|RMUX|86|-1|0", vec![0, 8])], &[])
}

/// From test_bram_exact_first.py::test_exact_observation_overrules_a_disagreeing_resolver_key
#[test]
fn exact_observation_overrules_a_disagreeing_resolver_key() {
    let cells = bram_cells();
    let mut state = exact_first_state();
    let (ok, sets) = route(
        &mut state,
        &cells,
        (14, 4, "RMUX", 86),
        (13, 4, "RMUX", 60),
        Some(&[5, 7]),
    );
    assert_eq!(ok, Some(true));
    assert_eq!(sets, sel_bits(&cells, "CFG_RMUX10", &[5, 7]));
    assert_eq!(state.overruled, 1);
}

/// From test_bram_exact_first.py::test_agreeing_exact_observation_is_silent_and_resolver_alone_still_works
#[test]
fn agreeing_exact_observation_is_silent_and_resolver_alone_still_resolves() {
    let cells = bram_cells();
    let mut state = exact_first_state();
    let (ok, sets) = route(
        &mut state,
        &cells,
        (14, 4, "RMUX", 86),
        (13, 4, "RMUX", 60),
        Some(&[0, 8]),
    );
    assert_eq!(ok, Some(true));
    assert_eq!(sets, sel_bits(&cells, "CFG_RMUX10", &[0, 8]));
    assert_eq!(state.overruled, 0);
    let mut state = exact_first_state();
    let (ok, sets) = route(
        &mut state,
        &cells,
        (14, 4, "RMUX", 86),
        (13, 4, "RMUX", 60),
        None,
    );
    assert_eq!(ok, Some(true));
    assert_eq!(sets, sel_bits(&cells, "CFG_RMUX10", &[0, 8]));
}

/// From test_bram_exact_first.py::test_exact_observation_alone_resolves_a_pip_the_resolver_cannot
#[test]
fn exact_observation_alone_resolves_a_pip_the_resolver_cannot() {
    let cells = bram_cells();
    let mut state = exact_first_state();
    let (ok, sets) = route(
        &mut state,
        &cells,
        (15, 4, "RMUX", 86),
        (13, 4, "RMUX", 60),
        Some(&[3, 9]),
    );
    assert_eq!(ok, Some(true));
    assert_eq!(sets, sel_bits(&cells, "CFG_RMUX10", &[3, 9]));
}

/// From test_bram_resolver_l2_inference.py::test_an_l2_only_key_names_no_codeword and
/// test_without_an_observation_the_pip_is_refused (the Rust resolver carries no L2 tier)
#[test]
fn l2_only_pip_without_an_observation_names_no_codeword() {
    let cells = bram_cells();
    let mut state = resolver_state(&[], &[]);
    let (ok, sets) = route(
        &mut state,
        &cells,
        (13, 4, "IMUX", 28),
        (13, 4, "IMUX", 27),
        None,
    );
    assert_eq!(ok, Some(false));
    assert!(sets.is_empty());
}

/// From test_bram_resolver_l2_inference.py::test_l0_and_l1_still_resolve
#[test]
fn l1_resolver_key_still_names_a_codeword() {
    let cells = bram_cells();
    let mut state = resolver_state(&[], &[("IMUX|3|IMUX|28|0|0", vec![5, 11])]);
    let (ok, sets) = route(
        &mut state,
        &cells,
        (13, 4, "IMUX", 28),
        (13, 4, "IMUX", 27),
        None,
    );
    assert_eq!(ok, Some(true));
    assert_eq!(sets, sel_bits(&cells, "CFG_IMUX6", &[36 + 5, 36 + 11]));
}

/// From test_bram_resolver_l2_inference.py::test_exact_observation_is_emitted_where_only_l2_would_have_answered
#[test]
fn exact_observation_is_emitted_where_only_l2_would_answer() {
    let cells = bram_cells();
    let mut state = resolver_state(&[], &[]);
    let (ok, sets) = route(
        &mut state,
        &cells,
        (13, 4, "IMUX", 28),
        (13, 4, "IMUX", 27),
        Some(&[5, 11]),
    );
    assert_eq!(ok, Some(true));
    let block = (27 % 4) * 12;
    assert_eq!(
        sets,
        sel_bits(&cells, "CFG_IMUX6", &[block + 5, block + 11])
    );
    assert_eq!(state.overruled, 0);
}

/// From test_bram_resolver_l2_inference.py::test_shipped_resolver_keeps_its_l2_keys_for_admission_only
#[test]
fn shipped_resolver_keeps_l2_keys_and_drops_the_contradicted_l0_key() {
    let resolver: Value =
        serde_json::from_slice(&std::fs::read(chipdb().join("bram_resolver.json")).unwrap())
            .unwrap();
    assert!(!resolver["L2"].as_object().unwrap().is_empty());
    assert!(resolver["L0"].get("RMUX|22|RMUX|25|0|-1").is_none());
}

// ---------------------------------------------------------------- narrow-write guard

const NET: &[i64] = &[12345];
const PROVEN: [(i64, bool); 2] = [(X4, true), (X1, false)];
const UNPROVEN: [(i64, bool); 4] = [(X9, false), (X9, true), (X4, false), (X1, true)];

fn net() -> Vec<Value> {
    NET.iter().map(|v| json!(v)).collect()
}

fn populated_datain(width: i64, drop: Option<usize>) -> Vec<Value> {
    let (w, windows) = bram::narrow_write_windows(width).unwrap();
    let mut needed: BTreeSet<usize> = windows
        .iter()
        .flat_map(|base| (0..w).map(move |j| base + j))
        .collect();
    if let Some(lane) = drop {
        needed.remove(&lane);
    }
    (0..18)
        .map(|i| {
            if needed.contains(&i) {
                json!(1000 + i)
            } else {
                json!("0")
            }
        })
        .collect()
}

fn wrong(
    width: i64,
    wea: Option<&Vec<Value>>,
    datain: Option<&Vec<Value>>,
    optin: bool,
    dual: bool,
) -> bool {
    bram::narrow_write_silently_wrong(width, wea, datain, optin, dual)
}

/// From test_bram_narrow_write_guard.py::test_qualified_writable_widths_are_exactly_x18_and_x2
#[test]
fn qualified_writable_widths_are_x18_and_x2() {
    let widths: BTreeSet<i64> = bram::QUALIFIED_WRITE_WIDTHS.into_iter().collect();
    assert_eq!(widths, BTreeSet::from([X18, X2]));
}

/// From test_bram_narrow_write_guard.py::test_x9_dynamic_write_without_replicated_windows_is_refused,
/// test_x4_and_x1_dynamic_write_without_replicated_windows_are_refused and
/// test_x2_and_x18_dynamic_write_are_admitted
#[test]
fn unreplicated_narrow_dynamic_writes_are_refused_but_x18_and_x2_dual_are_not() {
    let net = net();
    for width in [X9, X4, X1] {
        assert!(wrong(width, Some(&net), None, false, false), "{width:05b}");
    }
    assert!(!wrong(X2, Some(&net), None, false, true));
    assert!(!wrong(X18, Some(&net), None, false, false));
}

/// From test_bram_narrow_write_guard.py::test_read_only_narrow_bram_is_not_refused and
/// test_default_read_only_narrow_bram_still_not_refused
#[test]
fn read_only_narrow_bram_is_never_refused() {
    for width in [X9, X4, X2, X1, X18] {
        for wea in [
            Some(vec![]),
            None,
            Some(vec![json!("0")]),
            Some(vec![json!("1")]),
        ] {
            assert!(!wrong(width, wea.as_ref(), None, false, false));
        }
    }
    for width in [X9, X4, X2, X1] {
        for dual in [false, true] {
            let datain = populated_datain(width, None);
            assert!(!wrong(width, Some(&vec![]), Some(&datain), true, dual));
        }
    }
}

/// From test_bram_narrow_write_guard.py::test_window_map_matches_qin_pack_transform
#[test]
fn narrow_write_windows_match_the_qin_pack_transform() {
    for (code, w, bases) in qin::NARROW_WRITE_WINDOWS {
        assert_eq!(bram::narrow_write_windows(code as i64), Some((w, bases)));
    }
    let codes: BTreeSet<i64> = qin::NARROW_WRITE_WINDOWS
        .iter()
        .map(|(c, _, _)| *c as i64)
        .collect();
    for code in 0..32 {
        assert_eq!(
            bram::narrow_write_windows(code).is_some(),
            codes.contains(&code)
        );
    }
}

/// From test_bram_narrow_write_guard.py::test_default_admits_a_fully_replicated_board_proven_narrow_write
#[test]
fn fully_replicated_board_proven_narrow_write_is_admitted() {
    let net = net();
    for width in [X9, X4, X2, X1] {
        assert!(bram::narrow_write_windows_populated(
            width,
            Some(&populated_datain(width, None))
        ));
    }
    for (width, dual) in PROVEN {
        let datain = populated_datain(width, None);
        assert!(!wrong(width, Some(&net), Some(&datain), true, dual));
    }
    let datain = populated_datain(X2, None);
    assert!(!wrong(X2, Some(&net), Some(&datain), true, true));
}

/// From test_bram_narrow_write_guard.py::test_single_port_x2_write_is_refused_with_or_without_replication
#[test]
fn single_port_x2_write_is_refused() {
    let net = net();
    let populated = populated_datain(X2, None);
    for datain in [None, Some(&populated)] {
        for replication in [false, true] {
            assert!(wrong(X2, Some(&net), datain, replication, false));
        }
    }
    assert!(
        bram::narrow_write_refusal(X2, true, false).contains("x2 single-port is not board-proven")
    );
}

/// From test_bram_narrow_write_guard.py::test_default_refuses_the_modes_that_failed_on_the_board
#[test]
fn unproven_narrow_modes_are_refused_even_when_populated() {
    let net = net();
    for (width, dual) in UNPROVEN {
        assert!(!bram::narrow_write_board_proven(width, dual));
        let datain = populated_datain(width, None);
        assert!(wrong(width, Some(&net), Some(&datain), true, dual));
    }
}

/// From test_bram_narrow_write_guard.py::test_default_still_refuses_a_partially_replicated_narrow_write
#[test]
fn partially_replicated_narrow_write_is_refused() {
    let net = net();
    for (width, dual) in PROVEN {
        let (_, windows) = bram::narrow_write_windows(width).unwrap();
        let datain = populated_datain(width, Some(windows[1]));
        assert!(!bram::narrow_write_windows_populated(width, Some(&datain)));
        assert!(wrong(width, Some(&net), Some(&datain), true, dual));
    }
}

/// From test_bram_narrow_write_guard.py::test_kill_switch_refuses_even_populated_windows
#[test]
fn narrow_write_kill_switch_refuses_populated_windows() {
    let net = net();
    for (width, dual) in PROVEN {
        let datain = populated_datain(width, None);
        assert!(wrong(width, Some(&net), Some(&datain), false, dual));
    }
}

/// From test_bram_narrow_write_guard.py::test_board_proven_narrow_writes_are_pinned_to_the_evidence
#[test]
fn board_proven_narrow_writes_are_pinned() {
    let proven: BTreeSet<(i64, bool)> = bram::BOARD_PROVEN_NARROW_WRITES.into_iter().collect();
    assert_eq!(proven, BTreeSet::from(PROVEN));
    let widths: BTreeSet<i64> = proven.iter().map(|(w, _)| *w).collect();
    assert_eq!(widths, BTreeSet::from([X4, X1]));
}

/// From test_bram_narrow_write_guard.py::test_refusal_names_the_cause_and_the_proven_modes
#[test]
fn narrow_write_refusal_names_cause_and_proven_modes() {
    let off = bram::narrow_write_refusal(X9, false, false);
    assert!(off.contains("AGRV2K_NO_BRAM_NARROW_WRITE") && off.contains("x9"));
    assert!(off.contains("01000"));
    let unproven = bram::narrow_write_refusal(X9, true, false);
    assert!(unproven.contains("x9 single-port is not board-proven in the open flow"));
    let unpopulated = bram::narrow_write_refusal(X4, true, true);
    assert!(unpopulated.contains("does not drive every address-selected DataInA write window"));
    assert!(unpopulated.contains("x4"));
    for text in [&off, &unproven, &unpopulated] {
        assert!(text.contains("board-proven open modes: x4 dual-port, x1 single-port"));
        assert!(text.contains(
            "x18 (00000) and x2 dual-port (01110, the SERV register file) are always admitted"
        ));
    }
}

fn x1_write_module(outreg: bool, dual: bool, wea: Value) -> Value {
    let mut params = json!({"PORTA_WIDTH": "01111", "PORTB_WIDTH": "01111"});
    if outreg {
        params["PORTA_OUTREG"] = json!("1");
    }
    let mut module = json!({"cells": {"mem": {
        "type": "ALTA_BRAM9K",
        "attributes": {"NEXTPNR_BEL": "X13Y4_BRAM"},
        "parameters": params,
        "connections": {"WeA": wea, "DataInA": populated_datain(X1, None)},
    }}});
    if dual {
        module["cells"]["mem"]["connections"]["DataOutB"] = json!([500]);
        module["cells"]["sink"] =
            json!({"type": "GENERIC_SLICE", "parameters": {}, "connections": {"I[0]": [500]}});
    }
    module
}

/// From test_bram_narrow_write_guard.py::test_x1_single_port_write_requires_outreg
#[test]
fn x1_single_port_write_requires_porta_outreg() {
    assert!(bram::X1_UNREGISTERED_WRITE_REFUSAL.contains("PORTA_OUTREG"));
    assert!(bram::X1_UNREGISTERED_WRITE_REFUSAL.contains("0/64"));
    let text = err_text(prepare(&x1_write_module(false, false, json!([12345])), &[]));
    assert_eq!(text, bram::X1_UNREGISTERED_WRITE_REFUSAL);
    prepare(&x1_write_module(true, false, json!([12345])), &[]).unwrap();
    prepare(&x1_write_module(false, false, json!([])), &[]).unwrap();
    // x1 dual-port is gated by the narrow-write board-proven set, not the OUTREG rule.
    let text = err_text(prepare(&x1_write_module(false, true, json!([12345])), &[]));
    assert!(text.contains("x1 dual-port is not board-proven"), "{text}");
}

// ---------------------------------------------------------------- bram_pip_cfg consistency

fn row_key() -> PipKey {
    ("RMUX82".into(), "RMUX93".into(), -1, 0)
}

fn shipped_exact_pips() -> IndexMap<PipKey, Vec<Bit>> {
    let mut pips: IndexMap<PipKey, Vec<Bit>> = IndexMap::new();
    for r in table("bram_pip_cfg.csv").rows() {
        pips.entry((
            r.s("dst_res").into(),
            r.s("src_res").into(),
            int(r.s("ddx")) as i32,
            int(r.s("ddy")) as i32,
        ))
        .or_default()
        .push((int(r.s("byte")) as usize, int(r.s("mask")) as u8));
    }
    pips
}

fn inconsistent(pips: &[(PipKey, Vec<Bit>)]) -> Vec<(PipKey, Bit, Vec<(String, i32)>)> {
    let pips: IndexMap<PipKey, Vec<Bit>> = pips.iter().cloned().collect();
    bram::inconsistent_exact_pips(&pips, &bram_cell_table())
}

/// From test_bram_pip_cfg_consistency.py::test_every_shipped_row_writes_its_own_destination_node
#[test]
fn every_shipped_bram_pip_cfg_row_writes_its_own_destination() {
    let pips = shipped_exact_pips();
    assert!(!pips.contains_key(&row_key()));
    assert!(bram::inconsistent_exact_pips(&pips, &bram_cell_table()).is_empty());
}

/// From test_bram_pip_cfg_consistency.py::test_the_withdrawn_rows_are_named_with_their_true_owner
#[test]
fn withdrawn_bram_pip_cfg_rows_name_their_true_owner() {
    let rejected = inconsistent(&[(row_key(), vec![(71446, 32), (71562, 128)])]);
    assert_eq!(
        rejected,
        vec![
            (row_key(), (71446, 32), vec![("CFG_RMUX10".to_string(), 47)]),
            (
                row_key(),
                (71562, 128),
                vec![("CFG_RMUX10".to_string(), 45)]
            ),
        ]
    );
}

/// From test_bram_pip_cfg_consistency.py::test_the_observed_codeword_in_the_destinations_own_block_passes
#[test]
fn observed_codeword_in_the_destination_block_passes() {
    let cells = bram_cell_table();
    let bits = vec![
        cells[&(13, 4, "CFG_RMUX13".to_string(), 45)],
        cells[&(13, 4, "CFG_RMUX13".to_string(), 47)],
    ];
    assert!(inconsistent(&[(row_key(), bits)]).is_empty());
}

/// From test_bram_pip_cfg_consistency.py::test_a_bit_outside_every_bram_cell_is_rejected
#[test]
fn bit_outside_every_bram_cell_is_rejected() {
    assert_eq!(
        inconsistent(&[(row_key(), vec![(1, 1)])]),
        vec![(row_key(), (1, 1), vec![])]
    );
}

/// From test_bram_pip_cfg_consistency.py::test_bufmux_exit_rows_are_not_judged_by_the_bram_cell_table
/// and test_bufmux_rows_that_stay_inside_x13y4_are_judged
#[test]
fn bufmux_rows_are_judged_only_inside_x13y4() {
    let exit: PipKey = ("RMUX5".into(), "BufMUX3".into(), 1, 0);
    assert!(inconsistent(&[(exit, vec![(1, 1)])]).is_empty());
    let inside: PipKey = ("RMUX15".into(), "BufMUX17".into(), 0, 0);
    assert_eq!(
        inconsistent(&[(inside.clone(), vec![(1, 1)])]),
        vec![(inside, (1, 1), vec![])]
    );
}

/// From test_bram_pip_cfg_consistency.py::test_loading_a_table_on_the_wrong_node_refuses
#[test]
fn loading_a_pip_cfg_row_on_the_wrong_node_refuses() {
    let dir = TempDir::new("pipcfg");
    for name in [
        "bram_cell.csv",
        "bram_route_codewords.csv",
        "bram_control_codewords.csv",
        "bram_resolver.json",
    ] {
        std::fs::copy(chipdb().join(name), dir.0.join(name)).unwrap();
    }
    std::fs::write(
        dir.0.join("bram_pip_cfg.csv"),
        "dst_res,src_res,ddx,ddy,byte,mask\nRMUX82,RMUX93,-1,0,71446,32\nRMUX82,RMUX93,-1,0,71562,128\n",
    )
    .unwrap();
    let data = Data::new(root(), Some(dir.0.to_str().unwrap()));
    let text = err_text(bram::prepare(&json!({"cells": {}}), &data, &Options::new()));
    let re = regex::Regex::new(r"RMUX82 <- RMUX93 d=\(-1,0\).*CFG_RMUX10.*refusing").unwrap();
    assert!(re.is_match(&text), "{text}");
}

/// From test_bram_pip_cfg_consistency.py::test_loading_the_shipped_table_is_accepted
#[test]
fn loading_the_shipped_pip_cfg_table_is_accepted() {
    let state = prepare(&json!({"cells": {}}), &[]).unwrap();
    assert!(!state.exact_pips.is_empty());
}

// ---------------------------------------------------------------- precedence tables

fn sels(text: &str) -> Vec<i32> {
    text.split(';')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect()
}

/// From test_bram_precedence_tables_consistency.py::test_site_read_rows_write_their_own_destination
#[test]
fn site_read_rows_write_only_their_destination_block() {
    let bram_cells = bram_cell_table();
    let fabric = table("pips_full.csv");
    let fabric_cells: HashSet<(i32, i32, &str, i32)> = fabric
        .rows()
        .map(|r| {
            (
                int(r.s("x")) as i32,
                int(r.s("y")) as i32,
                r.s("mux"),
                int(r.s("sel")) as i32,
            )
        })
        .collect();
    let wire = regex::Regex::new(r"X(\d+)Y(\d+)_([A-Za-z]+?)(\d+)$").unwrap();
    let rows = table("bram_site_read_pip_cfg.csv");
    assert!(rows.len() >= 400);
    let mut violations = Vec::new();
    for row in rows.rows() {
        let dst = row.s("dst_wire");
        let m = wire.captures(dst).unwrap();
        let (x, y, family, index): (i32, i32, &str, i32) = (
            m[1].parse().unwrap(),
            m[2].parse().unwrap(),
            m.get(3).unwrap().as_str(),
            m[4].parse().unwrap(),
        );
        assert_eq!((x, y), (int(row.s("x")) as i32, int(row.s("y")) as i32));
        let (set, clear, config) = (
            sels(row.s("set_selectors")),
            sels(row.s("clear_selectors")),
            row.s("cfg_group"),
        );
        let npi_bs = match family {
            "RMUX" => Some((6, 10)),
            "IMUX" => Some((4, 12)),
            _ => None,
        };
        if let Some((npi, bs)) = npi_bs {
            let block = (index % npi) * bs;
            if config != format!("CFG_{family}{}", index / npi) {
                violations.push(format!("config group {dst} {config}"));
            }
            if set.len() != 2 || !set.iter().all(|s| block <= *s && *s < block + bs) {
                violations.push(format!("codeword outside block {dst} {set:?}"));
            }
            if !clear.is_empty()
                && clear.iter().copied().collect::<BTreeSet<_>>()
                    != (block..block + bs).collect::<BTreeSet<_>>()
            {
                violations.push(format!("clear list {dst} {clear:?}"));
            }
        }
        let alt = config.replace("CTRLMUX", "CtrlMUX");
        for sel in set.iter().chain(clear.iter()) {
            let found = if x == 13 && (1..=4).contains(&y) {
                bram_cells.contains_key(&(x, y, config.to_string(), *sel))
                    || bram_cells.contains_key(&(x, y, alt.clone(), *sel))
            } else {
                fabric_cells.contains(&(x, y, config, *sel))
                    || fabric_cells.contains(&(x, y, alt.as_str(), *sel))
            };
            if !found {
                violations.push(format!("no cell {dst} {config} {sel}"));
            }
        }
    }
    assert!(violations.is_empty(), "{violations:?}");
}

/// From test_bram_precedence_tables_consistency.py::test_site_read_table_has_one_codeword_per_source
#[test]
fn site_read_table_has_one_codeword_per_source() {
    let rows = table("bram_site_read_pip_cfg.csv");
    let keys: Vec<(&str, &str)> = rows
        .rows()
        .map(|r| (r.s("src_wire"), r.s("dst_wire")))
        .collect();
    assert_eq!(keys.len(), keys.iter().collect::<HashSet<_>>().len());
    let mut by_destination: BTreeMap<&str, BTreeMap<&str, BTreeSet<&str>>> = BTreeMap::new();
    for r in rows.rows() {
        if r.s("set_selectors").is_empty() {
            continue;
        }
        by_destination
            .entry(r.s("dst_wire"))
            .or_default()
            .entry(r.s("set_selectors"))
            .or_default()
            .insert(r.s("src_wire"));
    }
    let collisions: Vec<_> = by_destination
        .iter()
        .flat_map(|(dst, m)| {
            m.iter()
                .filter(|(_, srcs)| srcs.len() > 1)
                .map(move |(cw, srcs)| (dst, cw, srcs))
        })
        .collect();
    assert!(collisions.is_empty(), "{collisions:?}");
}

/// From test_bram_precedence_tables_consistency.py::test_route_codewords_exist_at_every_bram_site
#[test]
fn route_codewords_exist_at_every_bram_site() {
    let cells = bram_cell_table();
    let rows = table("bram_route_codewords.csv");
    assert!(!rows.is_empty());
    for row in rows.rows() {
        let all: BTreeSet<i32> = sels(row.s("clear_selections"))
            .into_iter()
            .chain(sels(row.s("set_selections")))
            .collect();
        assert!(!all.is_empty());
        let missing: Vec<(i32, i32)> = (1..=4)
            .flat_map(|y| all.iter().map(move |s| (y, *s)))
            .filter(|(y, s)| !cells.contains_key(&(13, *y, row.s("config").to_string(), *s)))
            .collect();
        assert!(
            missing.is_empty(),
            "{}{} {missing:?}",
            row.s("dst_family"),
            row.s("dst_index")
        );
    }
}

// ---------------------------------------------------------------- initialized x1/x18 ROM

fn rom_module(name: &str, contents: &str, width: i64) -> Value {
    let mut cells = serde_json::Map::new();
    cells.insert(
        name.to_string(),
        json!({
            "type": "ALTA_BRAM9K", "attributes": {"NEXTPNR_BEL": "X13Y4_BRAM"},
            "parameters": {"PORTA_WIDTH": format!("{width:05b}"), "PORTB_WIDTH": "00000",
                           "CLKMODE": "00", "PORTB_CLKIN_EN": "1",
                           "PORTB_CLKOUT_EN": "1", "INIT_VAL": contents},
            "connections": {"AddressA": (100..113).collect::<Vec<_>>(), "DataOutA": [17],
                            "DataOutB": [18], "Clk0": [2], "Clk1": [],
                            "ClkEn0": [3], "ClkEn1": [], "WeA": [], "WeB": [],
                            "ReA": [], "ReB": []}
        }),
    );
    cells.insert(
        "sink".into(),
        json!({"type": "GENERIC_SLICE", "parameters": {}, "connections": {"I[0]": [17]}}),
    );
    json!({
        "attributes": {"AGRV2K_CLOCK_SOURCE_PROFILE": "MCU_BUS_DEFAULT_V1",
                       "AGRV2K_CLOCK_CLASS": "GCLK0"},
        "cells": cells,
    })
}

/// From test_initialized_x1_rom_admission.py::test_supported_rom_is_not_name_or_content_bound
#[test]
fn initialized_rom_admission_is_not_bound_to_name_or_content() {
    let data = data();
    let alternating = "10".repeat(4608);
    let ones = "1".repeat(9216);
    for name in ["rom", "renamed_arbitrary_memory"] {
        for contents in ["1", "101001", alternating.as_str(), ones.as_str()] {
            for width in [15, 0] {
                let state =
                    bram::prepare(&rom_module(name, contents, width), &data, &Options::new())
                        .unwrap();
                assert_eq!(state.cells, vec![(13, 4, width, 0, 0)]);
                assert!(!state.dual_rw && !state.portb_read);
            }
        }
    }
}

/// From test_initialized_x1_rom_admission.py::test_unqualified_modes_stay_fenced
#[test]
fn unqualified_initialized_rom_modes_stay_fenced() {
    let data = data();
    let changes = [
        "site",
        "clock_mode",
        "clock_profile",
        "clock_class",
        "write_a",
        "write_b",
        "second_clock",
        "read_enable",
        "port_b_sink",
        "port_b_module_output",
        "multiple_memories",
        "outreg",
        "clock_enable_param",
        "missing_clock",
        "address_shape",
    ];
    for change in changes {
        for width in [15, 0] {
            let mut module = rom_module("memory", "10010110", width);
            let ram = &mut module["cells"]["memory"];
            match change {
                "site" => ram["attributes"]["NEXTPNR_BEL"] = json!("X13Y3_BRAM"),
                "clock_mode" => ram["parameters"]["CLKMODE"] = json!("01"),
                "write_a" => ram["connections"]["WeA"] = json!([19]),
                "write_b" => ram["connections"]["WeB"] = json!([19]),
                "second_clock" => ram["connections"]["Clk1"] = json!([2]),
                "read_enable" => ram["connections"]["ReA"] = json!([3]),
                "outreg" => ram["parameters"]["PORTA_OUTREG"] = json!("1"),
                "clock_enable_param" => ram["parameters"]["PORTA_CLKIN_EN"] = json!("1"),
                "missing_clock" => ram["connections"]["Clk0"] = json!([]),
                "address_shape" => ram["connections"]["AddressA"] = json!([100]),
                _ => {}
            }
            match change {
                "clock_profile" => {
                    module["attributes"]["AGRV2K_CLOCK_SOURCE_PROFILE"] = json!("OTHER")
                }
                "clock_class" => module["attributes"]["AGRV2K_CLOCK_CLASS"] = json!("GCLK1"),
                "port_b_sink" => module["cells"]["sink"]["connections"]["I[1]"] = json!([18]),
                "port_b_module_output" => {
                    module["ports"] = json!({"out": {"direction": "output", "bits": [18]}})
                }
                "multiple_memories" => {
                    module["cells"]["another"] = module["cells"]["memory"].clone()
                }
                _ => {}
            }
            let text = err_text(bram::prepare(&module, &data, &Options::new()));
            assert!(
                text.contains("VP-AGM-006"),
                "{change} width {width}: {text}"
            );
        }
    }
}

/// From test_initialized_x1_rom_admission.py::test_other_clock_package_contexts_stay_fenced
#[test]
fn initialized_rom_outside_the_qualified_context_stays_fenced() {
    let data = data();
    for (k, v) in [
        ("AGRV2K_SYSCLK", "20"),
        ("AGRV2K_HSE", "12"),
        ("AGRV2K_DEVICE", "AGRV2KQ48"),
        ("AGRV2K_BRAM_EXPERIMENTAL_CONFIG", "1"),
        ("AGRV2K_BRAM_SITE_READ_PATHS", "1"),
    ] {
        for width in [15, 0] {
            let text = err_text(bram::prepare(
                &rom_module("memory", "10010110", width),
                &data,
                &options(&[(k, v)]),
            ));
            assert!(text.contains("VP-AGM-006"), "{k}={v} width {width}: {text}");
        }
    }
}

#[test]
fn initialized_q32_writable_ram_accepts_only_the_full_word_profile() {
    let data = data();
    let q32 = options(&[("AGRV2K_DEVICE", "AGRV2KQ32")]);
    let mut module = rom_module("ram", &"01".repeat(4608), 0);
    let pins = &mut module["cells"]["ram"]["connections"];
    pins["WeA"] = json!([45]);
    pins["ClkEn0"] = json!([]);
    pins["DataOutA"] = json!((17..35).collect::<Vec<_>>());
    pins["DataOutB"] = json!([]);
    pins["DataInA"] = json!((50..68).collect::<Vec<_>>());
    pins["ByteEnA"] = json!([70, 71]);
    assert_eq!(
        bram::prepare(&module, &data, &q32).unwrap().cells,
        vec![(13, 4, 0, 0, 0)]
    );

    for (pointer, replacement) in [
        ("/cells/ram/attributes/NEXTPNR_BEL", json!("X13Y3_BRAM")),
        ("/cells/ram/parameters/PORTA_WIDTH", json!("01111")),
        ("/cells/ram/parameters/INIT_VAL", json!("101")),
        (
            "/cells/ram/parameters/INIT_VAL",
            json!(format!("x{}", "1".repeat(9215))),
        ),
        ("/cells/ram/connections/ByteEnA", json!(["0", "1"])),
        ("/cells/ram/connections/ByteEnA", json!([17, 71])),
        ("/cells/ram/connections/WeB", json!([73])),
        ("/cells/ram/connections/DataOutB", json!([17])),
    ] {
        let mut other = module.clone();
        *other.pointer_mut(pointer).unwrap() = replacement;
        assert!(
            err_text(bram::prepare(&other, &data, &q32)).contains("VP-AGM-006"),
            "{pointer}"
        );
    }
    let mut masked = module.clone();
    masked["ports"] = json!({"mask": {"direction": "input", "bits": [70]}});
    assert!(err_text(bram::prepare(&masked, &data, &q32)).contains("VP-AGM-006"));
    let mut masked = module.clone();
    masked["cells"]["ram"]["parameters"]["AGM_BYTEEN_A_MASK"] = json!("LOW");
    assert!(err_text(bram::prepare(&masked, &data, &q32)).contains("VP-AGM-006"));
    let mut dual = module.clone();
    dual["cells"]["second"] = module["cells"]["ram"].clone();
    assert!(err_text(bram::prepare(&dual, &data, &q32)).contains("VP-AGM-006"));
    let mhz20 = options(&[("AGRV2K_DEVICE", "AGRV2KQ32"), ("AGRV2K_SYSCLK", "20")]);
    assert_eq!(
        bram::prepare(&module, &data, &mhz20).unwrap().cells,
        vec![(13, 4, 0, 0, 0)]
    );
    let faster = options(&[("AGRV2K_DEVICE", "AGRV2KQ32"), ("AGRV2K_SYSCLK", "40")]);
    assert!(err_text(bram::prepare(&module, &data, &faster)).contains("VP-AGM-006"));
}

fn initialized_masked_a_module() -> Value {
    let mut m = rom_module("ram", &"01".repeat(4608), 0);
    let pins = &mut m["cells"]["ram"]["connections"];
    pins["WeA"] = json!([75]);
    pins["ClkEn0"] = json!([]);
    pins["DataOutA"] = json!((17..35).collect::<Vec<_>>());
    pins["DataOutB"] = json!([]);
    pins["AddressA"] = json!([100, 101, 102, 103, 70, 70, 70, 70, 70, 70, 70, 70, 70]);
    pins["DataInA"] = json!(vec![70; 18]);
    pins["ByteEnA"] = json!([70, 75]);
    m["cells"]["clock"] = json!({"type":"MCU_BUS_CLOCK","port_directions":{"CLK":"output"},"connections":{"CLK":[2]}});
    m["cells"]["ff"] = json!({"type":"GENERIC_SLICE","port_directions":{"Q":"output","CLK":"input"},
        "parameters":{"FF_USED":"1"},"connections":{"Q":[70],"CLK":[2]}});
    m["cells"]["gate"] = json!({"type":"GENERIC_SLICE","port_directions":{"F":"output","I":"input"},
        "parameters":{"FF_USED":"0","INIT":"1010101010101010"},"connections":{"F":[75],"I":[70,81,82,83]}});
    m
}

#[test]
fn initialized_masked_ram_rechecks_registered_sources_in_routed_snapshots() {
    let m = initialized_masked_a_module();
    let data = data();
    let q32 = options(&[("AGRV2K_DEVICE", "AGRV2KQ32")]);
    assert_eq!(
        bram::prepare(&m, &data, &q32).unwrap().cells,
        vec![(13, 4, 0, 0, 0)]
    );
    for (path, value) in [
        ("/cells/clock/type", json!("GENERIC_SLICE")),
        ("/cells/ff/connections/CLK", json!([4])),
        ("/cells/gate/connections/I", json!([75, 81, 82, 83])),
        ("/cells/gate/parameters/INIT", json!("1100110011001100")),
        ("/cells/ram/connections/AddressA/7", json!(84)),
        ("/cells/ram/connections/DataInA/0", json!(81)),
    ] {
        let mut changed = m.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(
            err_text(bram::prepare(&changed, &data, &q32)).contains("VP-AGM-006"),
            "{path}"
        );
    }
    let faster = options(&[("AGRV2K_DEVICE", "AGRV2KQ32"), ("AGRV2K_SYSCLK", "40")]);
    assert!(err_text(bram::prepare(&m, &data, &faster)).contains("VP-AGM-006"));
}

#[test]
fn initialized_port_b_requires_independent_staged_addresses_and_one_bus_clock() {
    let mut m = initialized_masked_a_module();
    let pins = &mut m["cells"]["ram"]["connections"];
    pins["AddressB"] = pins["AddressA"].clone();
    pins["DataInB"] = pins["DataInA"].clone();
    pins["DataInA"] = json!((200..218).collect::<Vec<_>>());
    pins["Clk1"] = pins["Clk0"].clone();
    pins["WeB"] = pins["WeA"].clone();
    pins["WeA"] = json!([]);
    pins["ByteEnB"] = pins["ByteEnA"].clone();
    pins["ByteEnA"] = json!([89, 90]);
    let data = data();
    let q32 = options(&[("AGRV2K_DEVICE", "AGRV2KQ32")]);
    assert_eq!(bram::prepare(&m, &data, &q32).unwrap().cells.len(), 1);
    for (port, index) in [
        ("AddressA", 4),
        ("AddressB", 12),
        ("DataInB", 0),
        ("WeB", 0),
        ("ByteEnB", 1),
        ("Clk1", 0),
    ] {
        let mut other = m.clone();
        other["cells"]["ram"]["connections"][port][index] = json!(81);
        assert!(
            err_text(bram::prepare(&other, &data, &q32)).contains("VP-AGM-006"),
            "{port}"
        );
    }
}

// ---------------------------------------------------------------- Port B and BRAM emitter

/// From test_bram_portb.py::test_portb_vendor_oracle_config_is_byte_exact
#[test]
fn portb_oracle_config_is_byte_exact() {
    let enables = [
        ("PORTB_CLKIN_EN", 1),
        ("PORTB_CLKOUT_EN", 1),
        ("PORTB_RSTIN_EN", 1),
        ("PORTB_RSTOUT_EN", 1),
    ];
    let emitted = emit(
        &emitter(),
        13,
        4,
        0,
        0b10,
        &zero(),
        &enables,
        0,
        &[],
        false,
        true,
    )
    .unwrap();
    assert_eq!(
        emitted,
        BTreeSet::from([
            (68078, 128),
            (69238, 128),
            (71558, 64),
            (72950, 128),
            (73414, 128),
        ])
    );
}

fn experimental_only_muxes() -> Vec<&'static str> {
    bram_emit::EXPERIMENTAL_FIELDS
        .iter()
        .filter(|f| !bram_emit::BOARD_PROVEN_CONFIG_FIELDS.contains(&f.0))
        .map(|f| f.1)
        .collect()
}

fn board_proven_muxes() -> Vec<&'static str> {
    bram_emit::EXPERIMENTAL_FIELDS
        .iter()
        .filter(|f| bram_emit::BOARD_PROVEN_CONFIG_FIELDS.contains(&f.0))
        .map(|f| f.1)
        .collect()
}

/// From test_bram_portb.py::test_bram_owned_surface_covers_emitted_fields_but_not_unknown_controls
#[test]
fn owned_surface_covers_emitted_fields_but_not_unknown_controls() {
    let e = emitter();
    let surface = e.owned_surface(13, 4, false, true);
    assert_eq!(surface.len(), 9240);
    for mux in bram_emit::OWNED_MUXES
        .iter()
        .chain(board_proven_muxes().iter())
    {
        assert!(mux_bits(&e, 13, 4, mux).is_subset(&surface), "{mux}");
    }
    for mux in ["CFG_PACKEDMODE", "CFG_DLYTIME", "CFG_RSEN_DLY"] {
        assert!(mux_bits(&e, 13, 4, mux).is_disjoint(&surface), "{mux}");
    }
}

/// From test_bram_portb.py::test_bram_owned_surface_board_proven_false_reproduces_pre_20260925_baseline
#[test]
fn owned_surface_without_board_proven_fields_is_the_old_baseline() {
    let e = emitter();
    let surface = e.owned_surface(13, 4, false, false);
    assert_eq!(surface.len(), 9236);
    for mux in bram_emit::OWNED_MUXES {
        assert!(mux_bits(&e, 13, 4, mux).is_subset(&surface), "{mux}");
    }
    for mux in
        board_proven_muxes()
            .into_iter()
            .chain(["CFG_PACKEDMODE", "CFG_DLYTIME", "CFG_RSEN_DLY"])
    {
        assert!(mux_bits(&e, 13, 4, mux).is_disjoint(&surface), "{mux}");
    }
}

/// From test_bram_portb.py::test_experimental_bram_surface_is_separate_and_complete
#[test]
fn experimental_surface_adds_exactly_the_experimental_fields() {
    let e = emitter();
    let release = e.owned_surface(13, 4, false, true);
    let experimental = e.owned_surface(13, 4, true, true);
    let added: BTreeSet<Bit> = experimental.difference(&release).copied().collect();
    assert_eq!(added.len(), 5);
    let expected: BTreeSet<Bit> = experimental_only_muxes()
        .iter()
        .flat_map(|mux| mux_bits(&e, 13, 4, mux))
        .collect();
    assert_eq!(added, expected);
    let proven = board_proven_muxes();
    assert!(
        experimental_only_muxes()
            .iter()
            .all(|m| !proven.contains(m))
    );
}

/// From test_bram_portb.py::test_portb_width_has_an_independent_encoding
#[test]
fn portb_width_has_an_independent_encoding() {
    let e = emitter();
    let x18 = emit(&e, 13, 4, 0, 0, &zero(), &[], 0, &[], false, true).unwrap();
    let x9 = emit(&e, 13, 4, 0, 0, &zero(), &[], X9, &[], false, true).unwrap();
    assert!(x18.is_empty());
    assert_eq!(x9, BTreeSet::from([(72254, 64)]));
}

/// From test_bram_portb.py::test_direct_bram_width_domain_accepts_only_lowered_modes
#[test]
fn direct_width_domain_accepts_the_lowered_modes() {
    let e = emitter();
    for code in [X18, X9, X4, X2, X1] {
        emit(&e, 13, 4, code, 0, &zero(), &[], code, &[], false, true).unwrap();
    }
}

/// From test_bram_portb.py::test_model_invalid_bram_width_fails_before_emission
#[test]
fn invalid_width_code_fails_before_emission() {
    let e = emitter();
    let text = err_text(emit(
        &e,
        13,
        4,
        0b00001,
        0,
        &zero(),
        &[],
        0,
        &[],
        false,
        true,
    ));
    assert!(text.contains("PORTA_WIDTH code 00001"), "{text}");
    let text = err_text(emit(
        &e,
        13,
        4,
        0,
        0,
        &zero(),
        &[],
        0b00001,
        &[],
        false,
        true,
    ));
    assert!(text.contains("PORTB_WIDTH code 00001"), "{text}");
}

/// From test_bram_portb.py::test_direct_x36_candidate_requires_experimental_gate and
/// test_experimental_bram_config_is_exact_and_opt_in
#[test]
fn experimental_config_is_exact_and_opt_in() {
    let e = emitter();
    let text = err_text(emit(
        &e,
        13,
        4,
        0b10000,
        0,
        &zero(),
        &[],
        0,
        &[],
        false,
        true,
    ));
    assert!(text.contains("AGRV2K_BRAM_EXPERIMENTAL_CONFIG"), "{text}");
    let fields = [("DLYTIME", 0b11)];
    let text = err_text(emit(&e, 13, 4, 0, 0, &zero(), &[], 0, &fields, false, true));
    assert!(text.contains("AGRV2K_BRAM_EXPERIMENTAL_CONFIG"), "{text}");
    let emitted = emit(&e, 13, 4, 0, 0, &zero(), &[], 0, &fields, true, true).unwrap();
    assert_eq!(
        emitted,
        BTreeSet::from([
            cell(&e, 13, 4, "CFG_DLYTIME", 0),
            cell(&e, 13, 4, "CFG_DLYTIME", 1)
        ])
    );
}

/// From test_bram_portb.py::test_experimental_bram_config_fails_closed_outside_admitted_scope
#[test]
fn experimental_config_fails_closed_outside_its_scope() {
    let e = emitter();
    let text = err_text(emit(
        &e,
        13,
        4,
        0,
        0,
        &zero(),
        &[],
        0,
        &[("RSEN_DLY", 3)],
        true,
        true,
    ));
    assert!(text.contains("RSEN_DLY"), "{text}");
    let text = err_text(emit(&e, 12, 4, 0, 0, &zero(), &[], 0, &[], true, true));
    assert!(text.contains("X13Y1..Y4"), "{text}");
}

/// From test_bram_portb.py::test_experimental_bram_config_rejects_unadmitted_compositions
#[test]
fn experimental_config_admits_at_most_one_row() {
    let e = emitter();
    let cases: [(i64, i64, Vec<(&str, i64)>); 3] = [
        (0b10000, 0b10000, vec![]),
        (0b10000, 0, vec![("PACKEDMODE", 1)]),
        (0, 0, vec![("PORTA_OUTREG", 1), ("DLYTIME", 1)]),
    ];
    for (width, width_b, fields) in cases {
        let text = err_text(emit(
            &e,
            13,
            4,
            width,
            0,
            &zero(),
            &[],
            width_b,
            &fields,
            true,
            true,
        ));
        assert!(
            text.contains("at most one B4 experimental config row"),
            "{text}"
        );
    }
}

/// From test_bram_portb.py::test_board_proven_outreg_writethru_admitted_by_default_no_flag_needed
#[test]
fn board_proven_outreg_writethru_combinations_emit_without_a_flag() {
    let e = emitter();
    let sets: [&[&str]; 7] = [
        &["PORTA_OUTREG"],
        &["PORTB_OUTREG"],
        &["PORTA_OUTREG", "PORTB_OUTREG"],
        &["PORTA_WRITETHRU"],
        &["PORTB_WRITETHRU"],
        &["PORTA_WRITETHRU", "PORTB_WRITETHRU"],
        &[
            "PORTA_OUTREG",
            "PORTB_OUTREG",
            "PORTA_WRITETHRU",
            "PORTB_WRITETHRU",
        ],
    ];
    for names in sets {
        let fields: Vec<(&str, i64)> = names.iter().map(|n| (*n, 1)).collect();
        let emitted = emit(&e, 13, 4, 0, 0, &zero(), &[], 0, &fields, false, true).unwrap();
        let expected: BTreeSet<Bit> = names
            .iter()
            .map(|n| {
                let mux = bram_emit::EXPERIMENTAL_FIELDS
                    .iter()
                    .find(|f| f.0 == *n)
                    .unwrap()
                    .1;
                cell(&e, 13, 4, mux, 0)
            })
            .collect();
        assert_eq!(emitted, expected, "{names:?}");
    }
}

/// From test_bram_portb.py::test_board_proven_outreg_writethru_still_scoped_to_x13_y1_y4
#[test]
fn board_proven_outreg_is_scoped_to_x13() {
    let text = err_text(emit(
        &emitter(),
        12,
        4,
        0,
        0,
        &zero(),
        &[],
        0,
        &[("PORTA_OUTREG", 1)],
        false,
        true,
    ));
    assert!(text.contains("X13Y1..Y4"), "{text}");
}

/// From test_bram_portb.py::test_board_proven_outreg_writethru_cannot_combine_with_a_true_experimental_field
#[test]
fn board_proven_field_with_an_experimental_one_still_needs_the_flag() {
    let e = emitter();
    let fields = [("PORTA_OUTREG", 1), ("PACKEDMODE", 1)];
    let text = err_text(emit(&e, 13, 4, 0, 0, &zero(), &[], 0, &fields, false, true));
    assert!(text.contains("AGRV2K_BRAM_EXPERIMENTAL_CONFIG"), "{text}");
    let text = err_text(emit(&e, 13, 4, 0, 0, &zero(), &[], 0, &fields, true, true));
    assert!(
        text.contains("at most one B4 experimental config row"),
        "{text}"
    );
}

/// From test_bram_portb.py::test_no_bram_outreg_writethru_kill_switch_restores_fail_closed
#[test]
fn board_proven_kill_switch_restores_the_flag_requirement() {
    let e = emitter();
    let fields = [("PORTA_OUTREG", 1)];
    let text = err_text(emit(
        &e,
        13,
        4,
        0,
        0,
        &zero(),
        &[],
        0,
        &fields,
        false,
        false,
    ));
    assert!(text.contains("AGRV2K_BRAM_EXPERIMENTAL_CONFIG"), "{text}");
    let emitted = emit(&e, 13, 4, 0, 0, &zero(), &[], 0, &fields, true, false).unwrap();
    assert_eq!(
        emitted,
        BTreeSet::from([cell(&e, 13, 4, "CFG_SELOUT_A", 0)])
    );
}

/// From test_bram_portb.py::test_portb_bel_has_every_recovered_routable_pin
#[test]
fn portb_bel_has_every_recovered_routable_pin() {
    let rows = table("bram9k_bel.csv");
    let pins: HashMap<(String, i64), String> = rows
        .rows()
        .map(|r| {
            (
                (r.s("port").to_string(), int(r.s("bit"))),
                r.s("res").to_string(),
            )
        })
        .collect();
    let pin = |port: &str, bit: i64| pins[&(port.to_string(), bit)].clone();
    assert_eq!(
        (0..13).map(|b| pin("AddressB", b)).collect::<Vec<_>>(),
        (51..64).map(|b| format!("IMUX{b:02}")).collect::<Vec<_>>()
    );
    assert_eq!(
        (0..18).map(|b| pin("DataInB", b)).collect::<Vec<_>>(),
        (33..51).map(|b| format!("IMUX{b:02}")).collect::<Vec<_>>()
    );
    let out: Vec<i64> = (16..24).chain([34]).chain(24..32).chain([35]).collect();
    assert_eq!(
        (0..18).map(|b| pin("DataOutB", b)).collect::<Vec<_>>(),
        out.iter()
            .map(|b| format!("BufMUX{b:02}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(pin("ByteEnB", 0), "KMUX08");
    assert_eq!(pin("ByteEnB", 1), "KMUX09");
    assert_eq!(pin("WeB", 0), "KMUX00");
    assert_eq!(pin("ReB", 0), "KMUX07");
    assert_eq!(pin("ClkEn1", 0), "TileClkEnMUX01");
}

/// From test_bram_portb.py::test_portb_vendor_approach_edges_are_exact_and_conducting
#[test]
fn portb_approach_edges_are_exact_and_conducting() {
    let expected: BTreeMap<(i64, i64, i64, i64, i64, i64), (i64, i64)> = BTreeMap::from([
        ((14, 8, 50, 14, 4, 18), (6, 9)),
        ((14, 8, 44, 14, 4, 90), (6, 9)),
        ((14, 7, 50, 14, 4, 12), (5, 9)),
        ((14, 7, 80, 14, 4, 42), (5, 9)),
    ]);
    let rmux = |res: &str| res.strip_prefix("RMUX").map(int);
    let mut observed = BTreeMap::new();
    for r in table("rrg_edges_full.csv").rows() {
        let (Some(si), Some(di)) = (rmux(r.s("src_res")), rmux(r.s("dst_res"))) else {
            continue;
        };
        let key = (
            int(r.s("src_x")),
            int(r.s("src_y")),
            si,
            int(r.s("dst_x")),
            int(r.s("dst_y")),
            di,
        );
        if expected.contains_key(&key) {
            let cfg = r.s("cfg");
            let inner = cfg.split('[').nth(1).unwrap().trim_end_matches(']');
            let mut it = inner.split(',').map(|v| int(v.trim()));
            observed.insert(key, (it.next().unwrap(), it.next().unwrap()));
            assert_eq!(r.s("source"), "observed");
        }
    }
    assert_eq!(observed, expected);
    let conducting: HashSet<_> = table("master_conduction.csv")
        .rows()
        .filter_map(|r| {
            Some((
                int(r.s("src_x")),
                int(r.s("src_y")),
                rmux(r.s("src_res"))?,
                int(r.s("dst_x")),
                int(r.s("dst_y")),
                rmux(r.s("dst_res"))?,
            ))
        })
        .collect();
    assert!(expected.keys().all(|k| conducting.contains(k)));
    let clean = CleanEdges::load(&chipdb()).unwrap();
    let clean_keys = [(14, 8, 50, 14, 4, 18), (14, 8, 44, 14, 4, 90)];
    for (&(sx, sy, si, dx, dy, di), &(lo, hi)) in &expected {
        let found = clean.get(dx, dy, "RMUX", di, "RMUX", sx, sy, si);
        if clean_keys.contains(&(sx, sy, si, dx, dy, di)) {
            assert_eq!(found, Some((lo as u8, hi as u8)));
        } else {
            assert_eq!(found, None);
        }
    }
}

fn split_res(res: &str) -> (String, i64) {
    let digits = res.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let family = &res[..res.len() - digits.len()];
    (family.to_string(), int(digits))
}

/// From test_bram_portb.py::test_portb_silicon_corridors_have_exact_edges_and_selector_bits
#[test]
fn portb_corridors_have_exact_edges_and_selector_bits() {
    let corridors = table("bram_portb_corridors.csv");
    assert_eq!(
        corridors
            .rows()
            .filter(|r| r.s("port") == "AddressB")
            .count(),
        13
    );
    let dataout: BTreeSet<&str> = corridors
        .rows()
        .filter(|r| r.s("port") == "DataOutB")
        .map(|r| r.s("bit"))
        .collect();
    assert_eq!(dataout, BTreeSet::from(["1", "2"]));
    let evidence: BTreeSet<&str> = corridors.rows().map(|r| r.s("evidence")).collect();
    assert_eq!(
        evidence,
        BTreeSet::from([
            "vendor-internal-counter-x2-silicon",
            "vendor-independent-fabric-portb-bus-route",
        ])
    );
    let cols = [
        "src_tile", "src_x", "src_y", "src_res", "dst_tile", "dst_x", "dst_y", "dst_res",
    ];
    let edges_table = table("bram9k_edges.csv");
    let edges: HashSet<Vec<&str>> = edges_table
        .rows()
        .map(|r| cols.iter().map(|c| r.s(c)).collect())
        .collect();
    let cfg_table = table("bram_pip_cfg.csv");
    let cfg: HashSet<(&str, &str, i64, i64)> = cfg_table
        .rows()
        .map(|r| {
            (
                r.s("dst_res"),
                r.s("src_res"),
                int(r.s("ddx")),
                int(r.s("ddy")),
            )
        })
        .collect();
    let resolver: Value =
        serde_json::from_slice(&std::fs::read(chipdb().join("bram_resolver.json")).unwrap())
            .unwrap();
    for row in corridors.rows() {
        let edge: Vec<&str> = cols.iter().map(|c| row.s(c)).collect();
        assert!(edges.contains(&edge), "{edge:?}");
        let (df, di) = split_res(row.s("dst_res"));
        let (sf, si) = split_res(row.s("src_res"));
        let ddx = int(row.s("dst_x")) - int(row.s("src_x"));
        let ddy = int(row.s("dst_y")) - int(row.s("src_y"));
        let dst = format!("{df}{di}");
        let src = format!("{sf}{si}");
        let in_cfg = cfg.contains(&(dst.as_str(), src.as_str(), ddx, ddy));
        let resolvable = match resolver["NPI"].get(&df).and_then(Value::as_i64) {
            Some(npi) => {
                let go = di % npi;
                resolver["L0"]
                    .get(format!("{df}|{di}|{sf}|{si}|{ddx}|{ddy}"))
                    .is_some()
                    || resolver["L1"]
                        .get(format!("{df}|{go}|{sf}|{si}|{ddx}|{ddy}"))
                        .is_some()
                    || resolver["L2"]
                        .get(format!("{df}|{sf}|{ddx}|{ddy}|{}", si % 16))
                        .is_some()
            }
            None => false,
        };
        assert!(in_cfg || resolvable, "{edge:?}");
        if row.s("port") == "AddressB"
            || (row.s("port") == "DataOutB" && matches!(row.s("bit"), "1" | "2"))
        {
            assert!(in_cfg, "{edge:?}");
        }
    }
}

fn plain_edges() -> HashSet<(String, String, String, String, String, String)> {
    table("bram9k_edges.csv")
        .rows()
        .map(|r| {
            (
                r.s("src_x").into(),
                r.s("src_y").into(),
                r.s("src_res").into(),
                r.s("dst_x").into(),
                r.s("dst_y").into(),
                r.s("dst_res").into(),
            )
        })
        .collect()
}

fn edge(
    a: &str,
    b: &str,
    c: &str,
    d: &str,
    e: &str,
    f: &str,
) -> (String, String, String, String, String, String) {
    (a.into(), b.into(), c.into(), d.into(), e.into(), f.into())
}

fn pip_cfg_bits(dst: &str, src: &str, ddx: &str, ddy: &str) -> BTreeSet<Bit> {
    table("bram_pip_cfg.csv")
        .rows()
        .filter(|r| {
            r.s("dst_res") == dst && r.s("src_res") == src && r.s("ddx") == ddx && r.s("ddy") == ddy
        })
        .map(|r| (int(r.s("byte")) as usize, int(r.s("mask")) as u8))
        .collect()
}

fn wire_path(name: &str) -> Vec<(String, String)> {
    table(name)
        .rows()
        .map(|r| (r.s("src_wire").to_string(), r.s("dst_wire").to_string()))
        .collect()
}

fn owned_path(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// From test_bram_portb.py::test_x9_data5_uses_the_silicon_qualified_direct_corridor
#[test]
fn x9_data5_uses_the_silicon_qualified_direct_corridor() {
    let edges = plain_edges();
    assert!(edges.contains(&edge("13", "4", "BufMUX13", "14", "4", "RMUX92")));
    assert!(!edges.contains(&edge("13", "4", "BufMUX13", "14", "4", "RMUX75")));
    assert_eq!(
        pip_cfg_bits("RMUX92", "BufMUX13", "1", "0"),
        BTreeSet::from([(73510, 4), (73626, 64)])
    );
    assert!(pip_cfg_bits("RMUX75", "BufMUX13", "1", "0").is_empty());
    let conduction: HashSet<Vec<String>> = table("master_conduction.csv")
        .rows()
        .map(|r| {
            ["src_res", "src_x", "src_y", "dst_res", "dst_x", "dst_y"]
                .iter()
                .map(|c| r.s(c).to_string())
                .collect()
        })
        .collect();
    let row = |v: [&str; 6]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(conduction.contains(&row(["RMUX92", "14", "4", "RMUX75", "14", "8"])));
    assert!(conduction.contains(&row(["RMUX75", "14", "8", "RMUX20", "14", "12"])));
    assert_eq!(
        wire_path("bram_x9_data5_paths.csv"),
        owned_path(&[
            ("X13Y4_BufMUX13", "X14Y4_RMUX92"),
            ("X14Y4_RMUX92", "X14Y8_RMUX75"),
            ("X14Y8_RMUX75", "X14Y12_RMUX20"),
            ("X14Y12_RMUX20", "X13Y12_BBMUXE07"),
            ("X13Y12_BBMUXE07", "X0Y5_SinkMUXPseudo07"),
        ])
    );
    let fields: Vec<(String, String)> = table("bram_x9_data5_pip_cfg.csv")
        .rows()
        .map(|r| (r.s("cfg_group").into(), r.s("set_selectors").into()))
        .collect();
    assert_eq!(
        fields,
        owned_path(&[("CFG_RMUX12", "32;39"), ("CFG_RMUX3", "22;29")])
    );
    let exit = table("bram_x9_data5_mcu_exit.csv");
    let r = exit.row(0);
    assert_eq!(
        (r.s("src_res"), r.s("edge_res"), r.s("selectors")),
        ("RMUX20", "BBMUXE07", "2;6")
    );
}

/// From test_bram_portb.py::test_x9_dataina2_vendor_conflict_route_is_exact_and_reserved
#[test]
fn x9_dataina2_conflict_route_uses_rmux82_own_codeword() {
    let edges = plain_edges();
    assert!(edges.contains(&edge("14", "4", "RMUX93", "13", "4", "RMUX82")));
    assert!(edges.contains(&edge("13", "4", "RMUX82", "13", "4", "IMUX28")));
    assert_eq!(
        pip_cfg_bits("IMUX28", "RMUX82", "0", "0"),
        BTreeSet::from([(69239, 1), (69240, 64)])
    );
    assert!(pip_cfg_bits("RMUX82", "RMUX93", "-1", "0").is_empty());
    let clean = CleanEdges::load(&chipdb()).unwrap();
    assert_eq!(
        clean.get(13, 4, "RMUX", 82, "RMUX", 14, 4, 93),
        Some((5, 7))
    );
    let cells = bram_cell_table();
    let own = BTreeSet::from([
        cells[&(13, 4, "CFG_RMUX13".to_string(), 45)],
        cells[&(13, 4, "CFG_RMUX13".to_string(), 47)],
    ]);
    assert_ne!(own, BTreeSet::from([(71446, 32), (71562, 128)]));
}

/// From test_bram_portb.py::test_release_arch_requires_exact_bram_bufmux_exit_encoding
/// (behavioural form: the encoder refuses a BufMUX exit without an exact row)
#[test]
fn bufmux_exit_without_an_exact_row_is_not_encoded() {
    let cells = bram_cells();
    let mut state = prepare(&json!({"cells": {}}), &[]).unwrap();
    let (ok, sets) = route(
        &mut state,
        &cells,
        (13, 4, "BufMUX", 13),
        (14, 4, "RMUX", 75),
        None,
    );
    assert_eq!(ok, Some(false));
    assert!(sets.is_empty());
    let (ok, sets) = route(
        &mut state,
        &cells,
        (13, 4, "BufMUX", 13),
        (14, 4, "RMUX", 92),
        None,
    );
    assert_eq!(ok, Some(true));
    assert_eq!(sets, BTreeSet::from([(73510, 4), (73626, 64)]));
}

/// From test_bram_portb.py::test_x9_data4_simultaneous_alternate_has_complete_exact_footprint
#[test]
fn x9_data4_alternate_has_a_complete_exact_footprint() {
    assert!(plain_edges().contains(&edge("13", "4", "BufMUX12", "14", "4", "RMUX75")));
    assert_eq!(
        pip_cfg_bits("RMUX75", "BufMUX12", "1", "0"),
        BTreeSet::from([(71886, 2), (72003, 64), (72814, 2), (72815, 32)])
    );
    let exit = table("bram_x9_data4_mcu_exit.csv");
    let r = exit.row(0);
    assert_eq!(
        (r.s("src_res"), r.s("edge_res"), r.s("selectors")),
        ("RMUX43", "BBMUXE06", "1;6")
    );
    assert_eq!(
        wire_path("bram_x9_data4_simultaneous_paths.csv"),
        owned_path(&[
            ("X13Y4_BufMUX12", "X14Y4_RMUX75"),
            ("X14Y4_RMUX75", "X14Y8_RMUX15"),
            ("X14Y8_RMUX15", "X15Y8_RMUX62"),
            ("X15Y8_RMUX62", "X15Y12_RMUX56"),
            ("X15Y12_RMUX56", "X14Y12_RMUX43"),
            ("X14Y12_RMUX43", "X13Y12_BBMUXE06"),
            ("X13Y12_BBMUXE06", "X0Y5_SinkMUXPseudo06"),
        ])
    );
}

/// From test_bram_portb.py::test_x9_data5_complementary_source_corridor_is_experiment_gated
#[test]
fn x9_data5_alternate_corridor_is_experiment_gated() {
    assert_eq!(
        wire_path("bram_x9_data5_alt_candidate_paths.csv"),
        owned_path(&[
            ("X13Y4_BufMUX13", "X14Y4_RMUX75"),
            ("X14Y4_RMUX75", "X14Y8_RMUX15"),
            ("X14Y8_RMUX15", "X15Y8_RMUX69"),
            ("X15Y8_RMUX69", "X15Y12_RMUX93"),
            ("X15Y12_RMUX93", "X14Y12_RMUX86"),
            ("X14Y12_RMUX86", "X13Y12_BBMUXE07"),
            ("X13Y12_BBMUXE07", "X0Y5_SinkMUXPseudo07"),
        ])
    );
    let evidence: BTreeSet<String> = table("bram_x9_data5_alt_candidate_paths.csv")
        .rows()
        .map(|r| r.s("evidence").to_string())
        .collect();
    assert_eq!(
        evidence,
        BTreeSet::from(["vendor-routed-source-plus-corpus-downstream-not-qualified".to_string()])
    );
    let alt: Vec<Bit> = table("bram_x9_data5_alt_candidate_pip_cfg.csv")
        .rows()
        .map(|r| (int(r.s("byte")) as usize, int(r.s("mask")) as u8))
        .collect();
    assert_eq!(alt, vec![(71886, 2), (72003, 64), (72814, 2), (72931, 32)]);
    let key: PipKey = ("RMUX75".into(), "BufMUX13".into(), 1, 0);
    let off = prepare(&json!({"cells": {}}), &[]).unwrap();
    assert!(!off.exact_pips.contains_key(&key));
    let on = prepare(
        &json!({"cells": {}}),
        &[("AGRV2K_X9_Q5_ALT_EXPERIMENT", "1")],
    )
    .unwrap();
    assert_eq!(on.exact_pips[&key], alt);
}

/// From test_bram_portb.py::test_serv_write_ingress_is_an_atomic_qualified_footprint
#[test]
fn serv_write_ingress_paths_are_the_qualified_footprint() {
    let mut paths: BTreeMap<String, Vec<(i64, String, String)>> = BTreeMap::new();
    for r in table("bram_serv_write_paths.csv").rows() {
        assert_eq!(r.s("evidence"), "qualified-serv-dependent-store");
        paths.entry(r.s("port").into()).or_default().push((
            int(r.s("step")),
            r.s("src_wire").into(),
            r.s("dst_wire").into(),
        ));
    }
    let steps = |items: &[(&str, &str)]| -> Vec<(i64, String, String)> {
        items
            .iter()
            .enumerate()
            .map(|(i, (a, b))| (i as i64, a.to_string(), b.to_string()))
            .collect()
    };
    let expected = BTreeMap::from([
        (
            "DataInA[0]".to_string(),
            steps(&[
                ("X14Y4_OMUX14", "X14Y4_RMUX32"),
                ("X14Y4_RMUX32", "X14Y7_RMUX27"),
                ("X14Y7_RMUX27", "X14Y4_RMUX15"),
                ("X14Y4_RMUX15", "X15Y4_RMUX63"),
                ("X15Y4_RMUX63", "X13Y4_RMUX52"),
                ("X13Y4_RMUX52", "X13Y4_IMUX30"),
            ]),
        ),
        (
            "DataInA[1]".to_string(),
            steps(&[
                ("X14Y4_OMUX41", "X14Y4_RMUX74"),
                ("X14Y4_RMUX74", "X15Y4_RMUX03"),
                ("X15Y4_RMUX03", "X13Y4_RMUX05"),
                ("X13Y4_RMUX05", "X13Y4_IMUX29"),
            ]),
        ),
        (
            "WeA".to_string(),
            steps(&[
                ("X15Y4_OMUX02", "X15Y4_RMUX02"),
                ("X15Y4_RMUX02", "X15Y5_RMUX08"),
                ("X15Y5_RMUX08", "X16Y5_RMUX27"),
                ("X16Y5_RMUX27", "X16Y4_RMUX20"),
                ("X16Y4_RMUX20", "X13Y4_TMUX13"),
                ("X13Y4_TMUX13", "X13Y4_KMUX03"),
            ]),
        ),
    ]);
    assert_eq!(paths, expected);
}
