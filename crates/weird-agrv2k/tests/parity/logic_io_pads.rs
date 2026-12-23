//! Behaviour carried over from the reference engine's pad, preamble, PLL, physmap and Q32 pad tests.

use indexmap::IndexMap;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;
use weird_agrv2k::canvas::Canvas;
use weird_agrv2k::cells::CellMap;
use weird_agrv2k::data::Data;
use weird_agrv2k::io::{io_emit, mcu_ahb, physical_io};
use weird_agrv2k::logic::physmap::init_bit_pos;
use weird_agrv2k::options::Options;
use weird_agrv2k::pll;
use weird_agrv2k::q32::{self, FeatureMap, tables::*};

fn data() -> Data {
    Data::new(concat!(env!("CARGO_MANIFEST_DIR"), "/data"), None)
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/parity/logic_io/pads/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn err<T>(result: anyhow::Result<T>) -> String {
    match result {
        Ok(_) => panic!("expected a refusal"),
        Err(error) => format!("{error:#}"),
    }
}

// ---------------------------------------------------------------- physmap

/// From test_physmap.py::test_lut_map_retains_odd_column_half_byte_phase
#[test]
fn lut_map_odd_column_keeps_half_byte_phase() {
    let got: Vec<_> = (0..8).map(|b| init_bit_pos(19, 12, 0, b)).collect();
    assert_eq!(
        got,
        [
            (2725, 0x04),
            (2726, 0x80),
            (2725, 0x02),
            (2725, 0x01),
            (2841, 0x02),
            (2841, 0x01),
            (2841, 0x04),
            (2842, 0x80),
        ]
    );
}

/// From test_physmap.py::test_lut_map_even_column_remains_byte_aligned
#[test]
fn lut_map_even_column_is_byte_aligned() {
    let got: Vec<_> = (0..4).map(|b| init_bit_pos(20, 12, 0, b)).collect();
    assert_eq!(
        got,
        [(2721, 0x40), (2721, 0x08), (2721, 0x20), (2721, 0x10)]
    );
}

// ---------------------------------------------------------------- io electrical

const NO_EFFECT_PADS: [&str; 11] = [
    "PIN_2", "PIN_10", "PIN_11", "PIN_12", "PIN_21", "PIN_32", "PIN_33", "PIN_34", "PIN_35",
    "PIN_45", "PIN_46",
];

fn electrical(vars: &[(&str, &str)]) -> anyhow::Result<physical_io::PhysicalIoState> {
    let mut state = physical_io::PhysicalIoState::default();
    let options = Options::from_vars(vars.iter().copied());
    physical_io::prepare_electrical(&mut state, &data(), &options)?;
    Ok(state)
}

/// From test_io_electrical.py::test_table_covers_the_measured_pads_only
#[test]
fn electrical_table_covers_only_measured_pads() {
    let d = data();
    let table = d.chipdb_table("io_pad_electrical_L48.csv").unwrap();
    let mut pullups = HashSet::new();
    let mut open_drain = HashSet::new();
    let mut silicon = HashSet::new();
    for row in table.rows() {
        let (pin, field) = (row.s("pin"), row.s("field"));
        match field {
            "CFG_PULL_UP" => pullups.insert(pin.to_string()),
            "CFG_OPEN_DRAIN" => open_drain.insert(pin.to_string()),
            other => panic!("unexpected field {other}"),
        };
        if row.s("witness") == "silicon" {
            silicon.insert((pin.to_string(), field.to_string()));
        }
        let byte: usize = row.s("raw_byte").parse().unwrap();
        assert!(byte < pll::PREAMBLE_LENGTH);
        assert!(row.s("bit").parse::<u8>().unwrap() <= 7);
    }
    assert_eq!(pullups.len(), 22);
    assert!(NO_EFFECT_PADS.iter().all(|pin| !pullups.contains(*pin)));
    assert_eq!(open_drain, HashSet::from(["PIN_26".to_string()]));
    assert_eq!(
        silicon,
        HashSet::from([
            ("PIN_16".to_string(), "CFG_PULL_UP".to_string()),
            ("PIN_26".to_string(), "CFG_OPEN_DRAIN".to_string()),
        ])
    );
}

/// From test_io_electrical.py::test_measured_anchors_match_the_silicon_witnesses
#[test]
fn electrical_anchors_match_silicon_witnesses() {
    let d = data();
    let table = d.chipdb_table("io_pad_electrical_L48.csv").unwrap();
    let by_key: HashMap<(String, String), (i64, i64)> = table
        .rows()
        .map(|row| {
            (
                (row.s("pin").to_string(), row.s("field").to_string()),
                (
                    row.s("raw_byte").parse().unwrap(),
                    row.s("bit").parse().unwrap(),
                ),
            )
        })
        .collect();
    let key = |pin: &str, field: &str| by_key[&(pin.to_string(), field.to_string())];
    assert_eq!(key("PIN_16", "CFG_PULL_UP"), (90, 1));
    assert_eq!(key("PIN_26", "CFG_OPEN_DRAIN"), (10, 7));
    let (pu_byte, pu_bit) = key("PIN_26", "CFG_PULL_UP");
    let (od_byte, od_bit) = key("PIN_26", "CFG_OPEN_DRAIN");
    assert_eq!(od_byte * 8 + od_bit, pu_byte * 8 + pu_bit + 2);
}

/// From test_io_electrical.py::test_requests_resolve_to_exactly_the_measured_bits
#[test]
fn electrical_requests_resolve_to_measured_bits() {
    let state = electrical(&[
        ("AGRV2K_IO_PULLUP", "PIN_16,PIN_25"),
        ("AGRV2K_IO_OPEN_DRAIN", "PIN_26"),
    ])
    .unwrap();
    let bits: HashMap<(&str, &str), (usize, u8)> = state
        .electrical_used
        .iter()
        .map(|(pin, field, byte, mask)| ((pin.as_str(), field.as_str()), (*byte, *mask)))
        .collect();
    assert_eq!(
        bits.keys().copied().collect::<HashSet<_>>(),
        HashSet::from([
            ("PIN_16", "CFG_PULL_UP"),
            ("PIN_25", "CFG_PULL_UP"),
            ("PIN_26", "CFG_OPEN_DRAIN"),
        ])
    );
    assert_eq!(bits[&("PIN_16", "CFG_PULL_UP")], (90, 1 << 1));
    assert_eq!(bits[&("PIN_26", "CFG_OPEN_DRAIN")], (10, 1 << 7));
    assert!(physical_io::writable_bits(&state).contains(&(90, 1 << 1)));
}

/// From test_io_electrical.py::test_unmeasured_pads_fail_closed
#[test]
fn electrical_unmeasured_pads_fail_closed() {
    for pin in NO_EFFECT_PADS {
        let message = err(electrical(&[("AGRV2K_IO_PULLUP", pin)]));
        assert!(
            message.contains(&format!("{pin} has no measured CFG_PULL_UP cell")),
            "{message}"
        );
    }
}

/// From test_io_electrical.py::test_no_request_emits_nothing
#[test]
fn electrical_no_request_emits_nothing() {
    assert!(electrical(&[]).unwrap().electrical_used.is_empty());
}

/// From test_io_electrical.py::test_emission_sets_the_bit_over_the_regenerated_preamble
#[test]
fn electrical_bit_is_set_over_the_regenerated_preamble() {
    let state = electrical(&[("AGRV2K_IO_PULLUP", "PIN_16")]).unwrap();
    let idle = pll::idle_profile();
    let mut image = vec![0u8; q32::frame::RAW_LEN];
    image[..pll::PREAMBLE_LENGTH].copy_from_slice(&idle);
    let mut canvas = Canvas::new(q32::header(), image);
    let writer = canvas
        .ownership
        .bind("physical_io", physical_io::writable_bits(&state), &[])
        .unwrap();
    assert_eq!(
        physical_io::emit_pad_electrical(&mut canvas, &writer, &state).unwrap(),
        1
    );
    assert_eq!(canvas.image[90], idle[90] | 0x02);
    assert_ne!(canvas.image[90], idle[90]);
}

// ---------------------------------------------------------------- pad iomux slot sets

fn parse_pairs(field: &str) -> BTreeSet<(i32, i32)> {
    field
        .split(';')
        .filter(|item| !item.is_empty())
        .map(|item| {
            let (a, b) = item.split_once('.').unwrap();
            (a.parse().unwrap(), b.parse().unwrap())
        })
        .collect()
}

fn ints(field: &str) -> Vec<i32> {
    field.split('|').map(|v| v.parse().unwrap()).collect()
}

/// From test_pad_iomux_slotset.py::test_the_corpus_covers_every_non_empty_slot_set and
/// test_every_measured_set_has_both_iomux_indices_of_each_slot
#[test]
fn slotset_corpus_covers_every_non_empty_slot_set_with_both_indices() {
    let d = data();
    let table = d.chipdb_table("pad_iomux_slotset_L48.csv").unwrap();
    assert_eq!(table.len(), 15);
    let mut observed = HashSet::new();
    for row in table.rows() {
        let slots = ints(row.s("active_z"));
        let mut indices = ints(row.s("iomux_indices"));
        indices.sort();
        let expected: BTreeSet<i32> = slots.iter().flat_map(|&z| [z, z + 4]).collect();
        assert_eq!(indices, expected.into_iter().collect::<Vec<_>>());
        observed.insert(slots);
    }
    let expected: HashSet<Vec<i32>> = (1..16)
        .map(|mask: i32| (0..4).filter(|z| mask >> z & 1 != 0).collect())
        .collect();
    assert_eq!(observed, expected);
}

/// From test_pad_iomux_slotset.py::test_the_rule_reproduces_the_vendor_measurement_exactly
#[test]
fn slotset_rule_reproduces_every_vendor_measurement() {
    let d = data();
    let table = d.chipdb_table("pad_iomux_slotset_L48.csv").unwrap();
    for row in table.rows() {
        let feeders: IndexMap<i32, i32> = row
            .s("feeders")
            .split('|')
            .map(|item| {
                let (index, rmux) = item.split_once(':').unwrap();
                (index.parse().unwrap(), rmux.parse().unwrap())
            })
            .collect();
        let (sets, clears) = io_emit::index_config(&feeders);
        assert_eq!(
            sets,
            parse_pairs(row.s("set_bits")),
            "{}",
            row.s("active_z")
        );
        assert_eq!(
            clears,
            parse_pairs(row.s("clear_bits")),
            "{}",
            row.s("active_z")
        );
    }
}

/// From test_pad_iomux_slotset.py::test_the_rule_reproduces_the_silicon_proven_pin18_slot_zero_case
#[test]
fn slotset_pin18_slot_zero_matches_silicon() {
    let (sets, clears) = io_emit::slot_config(&[(0, 28)]);
    assert_eq!(sets, BTreeSet::from([(0, 3), (0, 5)]));
    assert_eq!(
        clears,
        BTreeSet::from([(0, 0), (0, 1), (0, 2), (0, 4), (0, 6), (0, 34)])
    );
    // The legacy ENABLE[{0}] pattern parks every block except blocks 0 and 4 of bank 0.
    let park_clears: BTreeSet<_> = clears.iter().filter(|p| p.1 % 7 == 6).copied().collect();
    assert_eq!(park_clears, BTreeSet::from([(0, 6), (0, 34)]));
}

/// From test_pad_iomux_slotset.py::test_active_data_block_replaces_stale_selector_state
#[test]
fn slotset_active_data_block_replaces_stale_selectors() {
    let d = data();
    let cells = io_emit::load_io_cells(&d).unwrap();
    let block = &cells[&(19, 13, "CFG_IOMUX0".to_string())];
    let selected = |raw: &[u8]| -> HashSet<i32> {
        block
            .iter()
            .filter(|(_, (byte, mask))| raw[*byte] & mask != 0)
            .map(|(sel, _)| *sel)
            .collect()
    };
    let cases: [(i32, i32, &[i32], &[i32]); 3] = [
        (1, 8, &[8, 12], &[9, 11]),
        (2, 4, &[17, 19], &[15, 18]),
        (3, 0, &[], &[21, 25]),
    ];
    for (z, rmux, stale, chosen) in cases {
        let mut raw = BASE.1.clone();
        let window: HashSet<i32> = (7 * z..7 * z + 6).collect();
        let before: HashSet<i32> = selected(&raw).intersection(&window).copied().collect();
        assert_eq!(before, stale.iter().copied().collect());
        let (sets, clears) = io_emit::slot_config_bits(&cells, 19, 13, &[(z, rmux)]).unwrap();
        for (byte, mask) in clears {
            raw[byte] &= !mask;
        }
        for (byte, mask) in sets {
            raw[byte] |= mask;
        }
        let after = selected(&raw);
        let got: HashSet<i32> = after.intersection(&window).copied().collect();
        assert_eq!(got, chosen.iter().copied().collect(), "z={z}");
        assert!(!after.contains(&(7 * z + 6)));
    }
}

/// From test_pad_iomux_slotset.py::test_an_index_past_the_first_bank_lands_in_the_right_bank
#[test]
fn slotset_index_past_first_bank_lands_in_right_bank() {
    let (sets, clears) = io_emit::slot_config(&[(3, 8)]);
    assert!(clears.contains(&(1, 7 + 6)));
    assert!(clears.contains(&(0, 7 * 3 + 6)));
    assert!(sets.iter().all(|(bank, _)| *bank == 0));
}

// ---------------------------------------------------------------- PLL

const BASELINE_144_150: &str = "fd010052490000";

const SWEEP_144_150: [((i64, i64), &str); 55] = [
    ((177, 8), "fd00800d7a8000"),
    ((199, 8), "fd008063518000"),
    ((100, 8), "fd010052490000"),
    ((50, 8), "fc804052490000"),
    ((25, 8), "fd40a052490000"),
    ((10, 8), "fce07052490000"),
    ((60, 8), "fc818052490000"),
    ((100, 16), "fd010052491008"),
    ((100, 12), "fd010052491010"),
    ((4, 8), "fd492452490000"),
    ((5, 8), "fd70b852490000"),
    ((6, 8), "fc301852490000"),
    ((8, 8), "fc904852290000"),
    ((12, 8), "fc61d052490000"),
    ((14, 8), "fca05032690000"),
    ((15, 8), "fd209052490000"),
    ((16, 8), "fd211052290000"),
    ((20, 8), "fdc16052490000"),
    ((24, 8), "fcc1a032190000"),
    ((30, 8), "fc402052490000"),
    ((32, 8), "fc402072390000"),
    ((36, 8), "fc41c00a790000"),
    ((40, 8), "fd80c072390000"),
    ((45, 8), "fd80c01a0d0000"),
    ((48, 8), "fd81404a250000"),
    ((55, 8), "fd80c0361b0000"),
    ((64, 8), "fc818072390000"),
    ((70, 8), "fc804016730000"),
    ((72, 8), "fc81801a0d0000"),
    ((75, 8), "fd008052490000"),
    ((80, 8), "fd008072390000"),
    ((84, 8), "fd00804a250000"),
    ((90, 8), "fd00801a0d0000"),
    ((96, 8), "fd00807a3d0000"),
    ((110, 8), "fd0080361b0000"),
    ((120, 8), "fd01001a0d0000"),
    ((125, 8), "fd00803e6f0000"),
    ((133, 8), "fd008021608000"),
    ((140, 8), "fd010016730000"),
    ((150, 8), "fc000052490000"),
    ((160, 8), "fc000072390000"),
    ((168, 8), "fc00004a250000"),
    ((180, 8), "fc00001a0d0000"),
    ((200, 8), "fc000046230000"),
    ((220, 8), "fc0000361b0000"),
    ((240, 8), "fc00006e370000"),
    ((248, 8), "fc00005e2f0000"),
    ((72, 12), "fc81801a0d1010"),
    ((48, 16), "fd81404a251008"),
    ((64, 16), "fc818072391008"),
    ((80, 16), "fd008072391008"),
    ((50, 25), "fc804062310804"),
    ((100, 25), "fd010062310804"),
    ((75, 24), "fd008052490804"),
    ((48, 12), "fd81404a251010"),
];

const PROFILE_RATIOS: [(i64, i64); 7] = [
    (100, 8),
    (25, 8),
    (100, 16),
    (50, 8),
    (10, 8),
    (60, 8),
    (100, 12),
];

fn sweep(ratio: (i64, i64)) -> &'static str {
    SWEEP_144_150.iter().find(|(r, _)| *r == ratio).unwrap().1
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn pll_canvas() -> Vec<u8> {
    let mut raw = vec![0u8; q32::frame::RAW_LEN];
    raw[144..151].copy_from_slice(&pll::hex(BASELINE_144_150));
    raw
}

/// From test_pll_emit.py::test_closed_form_reproduces_every_vendor_sweep_divider_encoding
#[test]
fn pll_closed_form_reproduces_every_vendor_sweep_point() {
    for ((sysclk, hse), expected) in SWEEP_144_150 {
        let mut raw = vec![0u8; 200];
        raw[144..151].copy_from_slice(&pll::hex(BASELINE_144_150));
        let (fields, _) = pll::divider_fields(sysclk, 0, hse).unwrap();
        pll::apply_fields(&mut raw, &fields).unwrap();
        assert_eq!(hex(&raw[144..151]), expected, "{sysclk}/{hse}");
    }
    for ratio in PROFILE_RATIOS {
        assert!(SWEEP_144_150.iter().any(|(r, _)| *r == ratio));
    }
}

/// From test_pll_emit.py::test_supported_ratios_are_explicit_and_fully_representable
#[test]
fn pll_supported_ratios_are_explicit_and_representable() {
    let ratios = pll::supported_ratios();
    assert_eq!(ratios.len(), 47);
    let off8: HashSet<_> = ratios.iter().filter(|r| r.1 != 8).copied().collect();
    assert_eq!(off8, HashSet::from([(100, 16), (100, 12)]));
    for &ratio in &PROFILE_RATIOS {
        assert!(ratios.contains(&ratio));
    }
    let options = Options::new();
    for &(sysclk, hse) in &ratios {
        let mut raw = pll_canvas();
        pll::apply_ratio(&mut raw, sysclk, hse, &options).unwrap();
        assert_eq!(hex(&raw[144..151]), sweep((sysclk, hse)), "{sysclk}/{hse}");
    }
    let mut raw = pll_canvas();
    pll::apply_ratio(&mut raw, 10, 8, &options).unwrap();
    assert_eq!(raw[144..147], [0xFC, 0xE0, 0x70]);
}

/// From test_pll_emit.py::test_75_8_is_promoted_from_rejected_to_silicon_qualified
#[test]
fn pll_75_8_is_silicon_qualified() {
    assert!(pll::supported_ratios().contains(&(75, 8)));
    let mut raw = pll_canvas();
    pll::apply_ratio(&mut raw, 75, 8, &Options::new()).unwrap();
    assert_eq!(hex(&raw[144..151]), sweep((75, 8)));
}

/// From test_pll_emit.py::test_rejects_unvalidated_ratio_outside_the_hse8_general_model
#[test]
fn pll_rejects_non_hse8_ratio_outside_the_table() {
    for (sysclk, hse) in [(72, 12), (50, 25), (25, 16)] {
        assert!(pll::check_pll(sysclk, hse).unwrap().clkout_div[0] > 0);
        let message = err(pll::require_supported_ratio(sysclk, hse, &Options::new()));
        assert!(
            message.contains(&format!(
                "unsupported PLL ratio SYSCLK/HSE={sysclk}/{hse} MHz"
            )),
            "{message}"
        );
        assert!(message.contains("100/8") && message.contains("50/8"));
    }
}

/// From test_pll_emit.py::test_general_ratio_model_admits_any_legal_hse8_ratio_not_already_in_the_table
#[test]
fn pll_general_model_admits_legal_hse8_ratios() {
    let ratios = pll::supported_ratios();
    for sysclk in [7, 9, 11, 13, 17, 33, 35, 65, 77, 99] {
        assert!(!ratios.contains(&(sysclk, 8)));
        pll::require_supported_ratio(sysclk, 8, &Options::new()).unwrap();
        let (fields, c) = pll::divider_fields(sysclk, 0, 8).unwrap();
        assert!(c.vco < 600.0);
        let mut raw = pll_canvas();
        pll::apply_fields(&mut raw, &fields).unwrap();
    }
}

/// From test_pll_emit.py::test_general_ratio_model_covers_every_hse8_table_entry_too
#[test]
fn pll_general_model_admits_every_hse8_table_entry() {
    for (sysclk, hse) in pll::supported_ratios() {
        if hse == 8 {
            pll::require_supported_ratio(sysclk, hse, &Options::new()).unwrap();
            assert!(pll::check_pll(sysclk, hse).unwrap().clkout_div[0] > 0);
        }
    }
}

/// From test_pll_emit.py::test_general_ratio_model_refuses_loudly_naming_the_limit
#[test]
fn pll_general_model_refusals_name_the_limit() {
    let options = Options::new();
    let refuse = |sysclk, hse| err(pll::require_supported_ratio(sysclk, hse, &options));
    assert!(refuse(313, 8).contains("no legal PLL solution"));
    assert!(refuse(1000, 8).contains("needs CLKOUT0_DIV=1 (BYP=1)"));
    assert!(refuse(300, 8).contains("needs CLKOUT0_DIV=1 (BYP=1)"));
    // The Python reaches the range refusal through evaluate_general_ratio(75, 300); the Rust only
    // evaluates the general model for HSE=8, so an HSE=8 ratio that overflows a field stands in.
    assert!(refuse(2, 8).contains("outside the recovered legal range"));
}

#[test]
fn pll_high_vco_post_divider_preserves_other_control_bits() {
    for (mhz, vco) in [(177, 708.0), (199, 796.0), (251, 1004.0)] {
        let options = Options::new();
        pll::require_supported_ratio(mhz, 8, &options).unwrap();
        let (_, c) = pll::divider_fields(mhz, 0, 8).unwrap();
        assert_eq!(c.vco, vco);
        assert_eq!(c.post_div, 0);
        let mut raw = pll_canvas();
        raw[152] = 0xff;
        pll::apply_ratio(&mut raw, mhz, 8, &options).unwrap();
        assert_eq!(raw[152], 0xfb);
        // Switching back must restore the low-VCO bit, even in a reused image.
        pll::apply_ratio(&mut raw, 100, 8, &options).unwrap();
        assert_eq!(raw[152], 0xff);
    }
}

#[test]
fn pll_high_vco_chain_matches_independent_vendor_images() {
    for (mhz, chain) in [
        (
            177,
            "294000002000000000000001feff7fbfdfeff7fbfd00800d7a80000102a4",
        ),
        (
            199,
            "294000002000000000000001feff7fbfdfeff7fbfd0080635180000102a4",
        ),
    ] {
        let raw = pll::build_preamble(true, mhz, 8, &Options::new()).unwrap();
        assert_eq!(hex(&raw[124..154]), chain);
    }
}

/// From test_pll_emit.py::test_general_ratio_model_kill_switch_reverts_hse8_to_the_enumerated_table_only
#[test]
fn pll_kill_switch_reverts_hse8_to_the_table() {
    let mut options = Options::new();
    pll::require_supported_ratio(33, 8, &options).unwrap();
    options.set("AGRV2K_NO_PLL_RATIO_MODEL", "1");
    assert!(!pll::supported_ratios().contains(&(33, 8)));
    let message = err(pll::require_supported_ratio(33, 8, &options));
    assert!(message.contains("AGRV2K_NO_PLL_RATIO_MODEL"), "{message}");
    pll::require_supported_ratio(100, 8, &options).unwrap();
}

/// From test_pll_emit.py::test_divider_legal_range_matches_brute_force_search
#[test]
fn pll_divider_legal_range_matches_brute_force() {
    let brute_max = |bits: u32| {
        let mut best = 0;
        for d in 2..4096 {
            let (divh, divl, _, _) = pll::get_pll_div(d);
            if divh < 1 << bits && divl < 1 << bits {
                best = d;
            }
        }
        best
    };
    // The Rust refusal hard-codes CLKIN [2,8], CLKOUT0 [2,128], CLKFB [2,256].
    assert_eq!(brute_max(2), 8);
    assert_eq!(brute_max(6), 128);
    assert_eq!(brute_max(7), 256);
}

/// From test_pll_emit.py::test_matched_controls_disentangle_output_input_and_feedback_divider_fields
#[test]
fn pll_field_map_is_exact() {
    let expected: [&[(usize, u8)]; 9] = [
        &[(146, 7), (146, 6), (146, 5), (146, 4), (146, 3), (146, 2)],
        &[(144, 0), (145, 7), (145, 6), (145, 5), (145, 4), (145, 3)],
        &[(145, 0)],
        &[
            (148, 5),
            (148, 4),
            (148, 3),
            (148, 2),
            (148, 1),
            (148, 0),
            (149, 7),
        ],
        &[
            (147, 6),
            (147, 5),
            (147, 4),
            (147, 3),
            (147, 2),
            (147, 1),
            (147, 0),
        ],
        &[(148, 6)],
        &[(150, 3), (150, 2)],
        &[(149, 4), (149, 3)],
        &[(150, 4)],
    ];
    // Probe the private MAP one bit at a time.
    for (field, bits) in expected.iter().enumerate() {
        for (i, &(byte, bit)) in bits.iter().enumerate() {
            let mut fields = [0i64; 9];
            fields[field] = 1 << i;
            let mut raw = vec![0u8; 200];
            pll::apply_fields(&mut raw, &fields).unwrap();
            let mut want = vec![0u8; 200];
            want[byte] = 1 << bit;
            assert_eq!(raw, want, "field {field} bit {i}");
        }
        let mut fields = [0i64; 9];
        fields[field] = 1 << bits.len();
        assert!(err(pll::apply_fields(&mut [0u8; 200], &fields)).contains("mapped bits"));
    }
    let options = Options::new();
    for (ratio, want) in [
        ((60, 8), "fc818052490000"),
        ((133, 8), "fd008021608000"),
        ((100, 12), "fd010052491010"),
    ] {
        let mut raw = pll_canvas();
        pll::apply_ratio(&mut raw, ratio.0, ratio.1, &options).unwrap();
        assert_eq!(hex(&raw[144..151]), want);
    }
}

/// From test_pll_emit.py::test_field_overlay_fails_atomically_when_encoding_is_incomplete
#[test]
fn pll_field_overlay_fails_atomically() {
    let (fields, _) = pll::divider_fields(100, 0, 8).unwrap();
    // The Python also drops a field from its dict; the Rust array cannot, so a negative value
    // stands in for the missing one.
    for (index, value) in [(0usize, 64i64), (7, -1)] {
        let mut edited = fields;
        edited[index] = value;
        let mut raw = vec![0xA5u8; q32::frame::RAW_LEN];
        let before = raw.clone();
        assert!(err(pll::apply_fields(&mut raw, &edited)).contains("incomplete PLL encoding"));
        assert_eq!(raw, before);
    }
}

// ---------------------------------------------------------------- preamble

/// From test_preamble.py::test_idle_profile_reconstructs_every_baseline_preamble_byte
#[test]
fn preamble_idle_profile_is_the_baseline_preamble() {
    let bin = fixture("fabric_default.bin");
    let raw = if bin.len() - 8 == q32::frame::RAW_LEN {
        bin[8..].to_vec()
    } else {
        weird_agrv2k::lzw::decode(&bin[8..]).unwrap()
    };
    assert_eq!(pll::idle_profile(), raw[..pll::PREAMBLE_LENGTH]);
}

/// From test_preamble.py::test_supported_clock_profiles_are_complete_and_recognized
#[test]
fn preamble_supported_clock_profiles_are_complete() {
    for (sysclk, hse) in pll::supported_ratios() {
        let built = pll::build_preamble(true, sysclk, hse, &Options::new()).unwrap();
        assert_eq!(built.len(), 164);
        assert_eq!(built[83..86], [0x84, 0x20, 0x42]);
    }
}

/// From test_preamble.py::test_supported_clock_profiles_match_pinned_vendor_preambles
#[test]
fn preamble_profiles_match_pinned_vendor_preambles() {
    let manifest: Value = serde_json::from_slice(&fixture("pll_profile_manifest.json")).unwrap();
    let profiles = manifest["profiles"].as_array().unwrap();
    let ratios: HashSet<(i64, i64)> = profiles
        .iter()
        .map(|r| {
            (
                r["sysclk_mhz"].as_i64().unwrap(),
                r["hse_mhz"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(ratios, PROFILE_RATIOS.into_iter().collect());
    let supported = pll::supported_ratios();
    for record in profiles {
        let (sysclk, hse) = (
            record["sysclk_mhz"].as_i64().unwrap(),
            record["hse_mhz"].as_i64().unwrap(),
        );
        assert!(supported.contains(&(sysclk, hse)));
        let built = pll::build_preamble(true, sysclk, hse, &Options::new()).unwrap();
        assert_eq!(
            hex(&Sha256::digest(&built)),
            record["vendor_preamble_sha256"].as_str().unwrap()
        );
        assert_eq!(
            hex(&built[144..151]),
            record["pll_divider_bytes_144_150_hex"].as_str().unwrap()
        );
        assert_eq!(record["vendor_bin_sha256"].as_str().unwrap().len(), 64);
    }
}

/// From test_preamble.py::test_apply_discards_inherited_preamble
#[test]
fn preamble_apply_discards_inherited_preamble() {
    let mut raw = vec![0x5Au8; q32::frame::RAW_LEN];
    let tail = raw[164..200].to_vec();
    pll::apply_preamble(&mut raw, false, 100, 8, &Options::new()).unwrap();
    assert_eq!(raw[..164], pll::idle_profile()[..]);
    assert_eq!(raw[164..200], tail[..]);
}

// ---------------------------------------------------------------- Q32 pads

/// `(feature map, default_frame.build())`, built once.
static BASE: LazyLock<(FeatureMap, Vec<u8>)> = LazyLock::new(|| {
    let d = data();
    let map = q32::load_feature_map(&d).unwrap();
    let image = q32::build_frame(&d, &Options::new(), &map).unwrap();
    (map, image)
});

fn park(slots: i32, z: i32, k: i32) -> String {
    let group = z + slots * k;
    format!("CFG_IOMUX{}[{}]", group / 6, 7 * (group % 6) + 6)
}

fn selects(slots: i32, z: i32, k: i32) -> Vec<String> {
    let group = z + slots * k;
    (0..6)
        .map(|bit| format!("CFG_IOMUX{}[{}]", group / 6, 7 * (group % 6) + bit))
        .collect()
}

fn document(bels: &[&str], pips: &[&str]) -> Value {
    let cells: serde_json::Map<String, Value> = bels
        .iter()
        .enumerate()
        .map(|(i, bel)| {
            (
                format!("io{i}"),
                json!({"type": "GENERIC_IOB", "attributes": {"NEXTPNR_BEL": bel}}),
            )
        })
        .collect();
    let routing = pips
        .iter()
        .enumerate()
        .map(|(i, pip)| format!("wire{i};{pip};1"))
        .collect::<Vec<_>>()
        .join(";");
    json!({"modules": {"top": {"cells": cells, "netnames": {"n": {"attributes": {"ROUTING": routing}}}}}})
}

struct Applied {
    roles: Vec<(String, String)>,
    image: Vec<u8>,
}

impl Applied {
    fn is_set(&self, x: i32, y: i32, feature: &str) -> bool {
        let (byte, mask) = BASE
            .0
            .get(x, y, feature)
            .unwrap_or_else(|| panic!("no cell ({x},{y},{feature})"));
        self.image[byte] & mask != 0
    }

    fn roles(&self) -> Vec<(&str, &str)> {
        self.roles
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect()
    }
}

fn try_apply_with(bels: &[&str], pips: &[&str], options: &Options) -> anyhow::Result<Applied> {
    let mut image = BASE.1.clone();
    let roles = q32::apply(&mut image, &document(bels, pips), &BASE.0, options)?;
    Ok(Applied {
        roles: roles.into_iter().map(|(k, v)| (k, v.to_string())).collect(),
        image,
    })
}

fn apply(bels: &[&str], pips: &[&str]) -> Applied {
    try_apply_with(bels, pips, &Options::new()).unwrap()
}

fn refused(bels: &[&str], pips: &[&str]) -> String {
    err(try_apply_with(bels, pips, &Options::new()))
}

fn pad(pin: &str) -> &'static q32::Pad {
    &PADS.iter().find(|(name, _)| *name == pin).unwrap().1
}

fn lane(name: &str) -> (i32, Option<&'static str>, Option<&'static str>) {
    MCU_LANES.iter().find(|(n, _)| *n == name).unwrap().1
}

/// From test_q32_pads.py::test_unused_bonded_pads_are_parked_and_not_driven
#[test]
fn q32_unused_pads_are_parked_and_not_driven() {
    let a = apply(&[], &[]);
    assert!(a.roles.is_empty());
    for slot in 1..4 {
        for k in 0..4 {
            assert!(a.is_set(19, 13, &park(4, slot, k)));
        }
    }
    for feature in [
        "CFG_IOMUX0[8]",
        "CFG_IOMUX0[12]",
        "CFG_IOMUX0[17]",
        "CFG_IOMUX0[19]",
    ] {
        assert!(!a.is_set(19, 13, feature));
    }
    assert_eq!(a.image[..113], *NEUTRAL_PAD_CELLS);
}

/// From test_q32_pads.py::test_input_keeps_the_driver_parked_and_sets_its_enable_bit
#[test]
fn q32_input_keeps_driver_parked_and_sets_enable() {
    let a = apply(&["X20Y13_IPAD2"], &[]);
    assert_eq!(a.roles(), [("PIN_8", "in")]);
    let parks: Vec<bool> = (0..4).map(|k| a.is_set(19, 13, &park(4, 2, k))).collect();
    assert_eq!(parks, [true, true, false, false]);
    let (byte, bit) = pad("PIN_8").enable;
    assert_eq!(a.image[byte], NEUTRAL_PAD_CELLS[byte] | 1 << bit);
}

/// From test_q32_pads.py::test_output_unparks_every_group_and_is_not_inverted
#[test]
fn q32_output_unparks_every_group() {
    let a = apply(&["X0Y4_OPAD2"], &["X0Y4_RMUX18.X0Y4_IOMUX02"]);
    assert_eq!(a.roles(), [("PIN_18", "out")]);
    let sel: Vec<bool> = (0..6)
        .map(|b| a.is_set(0, 4, &format!("CFG_IOMUX0[{}]", 14 + b)))
        .collect();
    assert_eq!(sel, [false, false, false, true, true, false]);
    assert!((0..4).all(|k| !a.is_set(0, 4, &park(6, 2, k))));
    assert!([4, 5].iter().all(|&k| a.is_set(0, 4, &park(6, 2, k))));
    assert_eq!(a.image[..113], *NEUTRAL_PAD_CELLS);
}

fn output_select(bel: &str, pip: &str, x: i32, y: i32, base: i32) -> Vec<bool> {
    let a = apply(&[bel], &[pip]);
    (0..6)
        .map(|b| a.is_set(x, y, &format!("CFG_IOMUX0[{}]", base + b)))
        .collect()
}

/// From test_q32_pads.py::test_top_edge_output_select_uses_a_step_of_four
#[test]
fn q32_top_edge_output_select_steps_by_four() {
    assert_eq!(
        output_select("X20Y13_OPAD1", "X20Y13_RMUX08.X20Y13_IOMUX01", 19, 13, 7),
        [false, false, true, false, true, false]
    );
}

/// From test_q32_pads.py::test_bottom_edge_output_select
#[test]
fn q32_bottom_edge_output_select() {
    assert_eq!(
        output_select("X19Y0_OPAD3", "X19Y0_RMUX04.X19Y0_IOMUX03", 18, 0, 21),
        [false, true, false, false, true, false]
    );
}

/// From test_q32_pads.py::test_right_edge_output_select_uses_a_step_of_six
#[test]
fn q32_right_edge_output_select_steps_by_six() {
    assert_eq!(
        output_select("X22Y2_OPAD3", "X22Y2_RMUX18.X22Y2_IOMUX03", 22, 2, 21),
        [false, false, false, true, true, false]
    );
}

/// From test_q32_pads.py::test_output_without_a_feeder_is_refused
#[test]
fn q32_output_without_feeder_is_refused() {
    assert!(refused(&["X20Y13_OPAD1"], &[]).contains("PIN_7 has no pad-tile RMUX for its data"));
}

/// From test_q32_pads.py::test_clock_input_select_is_left_alone
#[test]
fn q32_clock_input_select_is_left_alone() {
    let a = apply(
        &["X20Y13_OPAD1", "X20Y13_IPAD3"],
        &["X20Y13_RMUX08.X20Y13_IOMUX01"],
    );
    for feature in ["CFG_IOMUX0[2]", "CFG_IOMUX0[7]", "CFG_IOMUX1[9]"] {
        let (byte, mask) = BASE.0.get(22, 4, feature).unwrap();
        assert_eq!(a.image[byte] & mask, BASE.1[byte] & mask);
    }
}

/// From test_q32_pads.py::test_uncharacterized_and_bidirectional_pads_are_refused
#[test]
fn q32_uncharacterized_and_bidirectional_pads_are_refused() {
    assert!(refused(&["X1Y0_OPAD1"], &[]).contains("PIN_26 is not fed by its characterized RMUX"));
    assert!(refused(&["X20Y13_IOB1"], &[]).contains("PIN_7"));
    assert!(
        refused(
            &["X20Y13_IPAD1", "X20Y13_OPAD1"],
            &["X20Y13_RMUX08.X20Y13_IOMUX01"]
        )
        .contains("used as both input and output")
    );
}

/// From test_q32_pads.py::test_only_silicon_verified_pads_are_added_to_the_output_whitelist
#[test]
fn q32_output_whitelist_is_exact() {
    let expected: HashSet<String> = [
        "X22Y2_OPAD3",
        "X22Y3_OPAD1",
        "X0Y4_OPAD4",
        "X1Y0_OPAD1",
        "X17Y0_OPAD0",
        "X17Y0_OPAD1",
        "X17Y0_OPAD2",
        "X19Y0_OPAD3",
        "X0Y2_OPAD5",
        "X0Y1_OPAD0",
    ]
    .map(String::from)
    .into();
    assert_eq!(q32::output_bels(), expected);
    let new: Vec<String> = q32::new_output_bels().into_iter().map(|b| b.0).collect();
    assert_eq!(
        new,
        ["X22Y2_OPAD3", "X22Y3_OPAD1", "X0Y1_OPAD0", "X1Y0_OPAD1"]
    );
}

/// `CFG_RMUX*` (and optionally `CFG_IMUX*`) cells of the feature map as a selector cell map.
fn feature_cells(imux: bool) -> CellMap {
    let mut map = CellMap::default();
    for ((x, y, feature), &cell) in &BASE.0.by_feature {
        if !(feature.starts_with("CFG_RMUX") || imux && feature.starts_with("CFG_IMUX"))
            || !feature.ends_with(']')
        {
            continue;
        }
        let open = feature.find('[').unwrap();
        let sel: i32 = feature[open + 1..feature.len() - 1].parse().unwrap();
        map.cells
            .insert((*x, *y, feature[..open].to_string(), sel), cell);
    }
    map
}

/// From test_q32_pads.py::test_feed_hops_resolve_to_selector_cells
#[test]
fn q32_feed_hops_resolve_to_selector_cells() {
    let hops = q32::feed_hop_codewords(&feature_cells(false)).unwrap();
    assert_eq!(hops.len(), FEED_HOPS.len() + 2);
    assert!(hops.values().all(|cells| cells.len() == 2));
    let f = |x, y, feature| BASE.0.get(x, y, feature).unwrap();
    let key = |dx, dy, di, sx, sy, sf: &str, si| (dx, dy, di, sx, sy, sf.to_string(), si);
    assert_eq!(
        hops[&key(17, 0, 4, 17, 4, "RMUX", 27)],
        [f(16, 0, "CFG_RMUX0[26]"), f(16, 0, "CFG_RMUX0[28]")]
    );
    assert_eq!(
        hops[&key(22, 2, 18, 20, 2, "RMUX", 61)],
        [f(22, 2, "CFG_RMUX2[15]"), f(22, 2, "CFG_RMUX2[18]")]
    );
    assert_eq!(
        hops[&key(1, 0, 0, 1, 3, "RMUX", 73)],
        [(99688, 0x10), (99688, 0x20)]
    );
    assert_eq!(
        hops[&key(1, 0, 8, 1, 4, "RMUX", 7)],
        [(99688, 0x80), (99571, 0x01)]
    );
    let mut fed: HashSet<String> = FEED_HOPS
        .iter()
        .map(|(pip, _)| pip.split('.').nth(1).unwrap().to_string())
        .collect();
    for (_, corner) in CORNER_PADS {
        fed.insert(corner.feed_pip.split('.').nth(1).unwrap().to_string());
        fed.insert(corner.oe_feed_pip.split('.').nth(1).unwrap().to_string());
    }
    let hops = q32::vendor_hops(&data()).unwrap();
    let terminals = q32::extra_pips(&hops)
        .into_iter()
        .chain(q32::terminal_pips());
    for (src, dst) in terminals {
        if dst.contains("IOMUX") {
            assert!(fed.contains(&src), "{src}");
        }
    }
}

fn corner_state(image: &[u8]) -> (Vec<bool>, Vec<bool>) {
    let pad = &CORNER_PADS[0].1;
    let cells = |group: &[(usize, u8)]| -> Vec<bool> {
        group.iter().map(|&(b, m)| image[b] & m != 0).collect()
    };
    let mut drive = cells(pad.select);
    drive.extend(cells(pad.feed));
    (cells(pad.park), drive)
}

/// From test_q32_pads.py::test_corner_pad_states
#[test]
fn q32_corner_pad_states() {
    let corner = &CORNER_PADS[0].1;
    assert_eq!(CORNER_PADS[0].0, "PIN_26");
    let a = apply(&[], &[]);
    assert_eq!(corner_state(&a.image), (vec![true; 4], vec![false; 4]));
    let a = apply(&["X1Y0_IPAD1"], &[]);
    assert_eq!(a.roles(), [("PIN_26", "in")]);
    assert_eq!(
        corner_state(&a.image),
        (vec![true, true, false, false], vec![false; 4])
    );
    let (byte, bit) = corner.enable;
    assert_eq!(a.image[byte], NEUTRAL_PAD_CELLS[byte] | 1 << bit);
    let a = apply(&["X1Y0_OPAD1"], &["X1Y0_RMUX00.X1Y0_IOMUX01"]);
    assert_eq!(a.roles(), [("PIN_26", "out")]);
    assert_eq!(corner_state(&a.image), (vec![false; 4], vec![true; 4]));
    let enable: Vec<(usize, u8)> = corner
        .oe_select
        .iter()
        .chain(corner.oe_feed)
        .copied()
        .collect();
    assert!(enable.iter().all(|&(b, m)| a.image[b] & m == 0));
    let a = apply(
        &["X1Y0_IOB1"],
        &["X1Y0_RMUX00.X1Y0_IOMUX01", "X1Y0_RMUX08.X1Y0_IOMUX05"],
    );
    assert_eq!(a.roles(), [("PIN_26", "io")]);
    assert!(enable.iter().all(|&(b, m)| a.image[b] & m != 0));
    assert!(
        refused(&["X1Y0_OPAD1"], &["X1Y0_RMUX12.X1Y0_IOMUX01"])
            .contains("PIN_26 is not fed by its characterized RMUX")
    );
}

/// From test_q32_pads.py::test_extra_input_hops
#[test]
fn q32_extra_input_hops() {
    let expected: HashSet<String> = [
        "X19Y13_IPAD3",
        "X19Y13_IPAD2",
        "X22Y2_IPAD3",
        "X22Y3_IPAD1",
        "X0Y4_IPAD2",
        "X0Y4_IPAD4",
        "X1Y0_IPAD1",
        "X17Y0_IPAD0",
        "X17Y0_IPAD1",
        "X17Y0_IPAD2",
        "X19Y0_IPAD3",
        "X0Y2_IPAD5",
        "X0Y1_IPAD0",
    ]
    .map(String::from)
    .into();
    assert_eq!(q32::input_bels(), expected);
    let edges = q32::input_edges();
    assert_eq!(edges.len(), 14);
    let pin26: HashSet<_> = edges
        .keys()
        .filter(|k| (k.0, k.1, k.2) == (1, 0, 2))
        .map(|k| (k.3, k.4, k.5))
        .collect();
    assert_eq!(pin26, HashSet::from([(1, 1, 15), (1, 4, 15)]));
    assert!(
        q32::new_input_pips().contains(&("X1Y0_InputMUX02".to_string(), "X1Y4_RMUX15".to_string()))
    );
    for (&(_, pad_y, _, _, dst_y, dst_rmux), (cfg, selections)) in &edges {
        assert_eq!(*cfg, format!("CFG_RMUX{}", dst_rmux / 6));
        assert!(selections.iter().all(|s| s / 10 == dst_rmux % 6));
        if pad_y == 13 {
            let rows = pad_y - dst_y;
            assert_eq!(
                *selections,
                [10 * (dst_rmux % 6) + 2 + rows, 10 * (dst_rmux % 6) + 9]
            );
        }
    }
}

/// From test_q32_pads.py::test_new_input_pads_get_a_bel_and_a_first_pip
#[test]
fn q32_new_input_pads_get_a_bel_and_first_pip() {
    let bels = q32::new_input_bels();
    let pips = q32::new_input_pips();
    let names: Vec<&str> = bels.iter().map(|b| b.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "X22Y2_IPAD3",
            "X22Y3_IPAD1",
            "X0Y4_IPAD2",
            "X0Y4_IPAD4",
            "X0Y2_IPAD5",
            "X0Y1_IPAD0",
            "X1Y0_IPAD1",
            "X17Y0_IPAD0",
            "X17Y0_IPAD1",
            "X17Y0_IPAD2",
            "X19Y0_IPAD3",
        ]
    );
    let pip = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert!(pips.contains(&pip("X22Y3_InputMUX02", "X21Y3_RMUX09")));
    assert!(pips.contains(&pip("X1Y0_InputMUX02", "X1Y1_RMUX15")));
    for ((_, x, y, _, resource), (source, _)) in bels.iter().zip(&pips) {
        assert_eq!(*source, format!("X{x}Y{y}_{resource}"));
    }
}

/// From test_q32_pads.py::test_unverified_feed_hops_into_opened_pad_tiles_are_banned
#[test]
fn q32_unverified_feed_hops_into_pad_tiles_are_banned() {
    const BOARD_BANS: [&str; 1] = ["RMUX07@19,12->RMUX25@19,12"];
    let tile = |w: &str| -> (String, String, String) {
        let (xy, res) = w.split_once('_').unwrap();
        let (x, y) = xy[1..].split_once('Y').unwrap();
        (x.to_string(), y.to_string(), res.to_string())
    };
    let encoded: HashSet<String> = FEED_HOPS
        .iter()
        .map(|(pip, _)| {
            let (src, dst) = pip.split_once('.').unwrap();
            let (sx, sy, sr) = tile(src);
            let (dx, dy, dr) = tile(dst);
            format!("{sr}@{sx},{sy}->{dr}@{dx},{dy}")
        })
        .collect();
    let pad_tiles: HashSet<(i32, i32)> = PADS.iter().map(|(_, p)| (p.x, p.y)).collect();
    for edge in BANNED_EDGES {
        assert!(!encoded.contains(*edge), "{edge}");
        if BOARD_BANS.contains(edge) {
            continue;
        }
        let (dx, dy) = edge.split('@').nth(2).unwrap().split_once(',').unwrap();
        assert!(pad_tiles.contains(&(dx.parse().unwrap(), dy.parse().unwrap())));
    }
}

fn boundary_bits(
    a: &Applied,
    x: i32,
    y: i32,
    family: &str,
    muxes: std::ops::Range<i32>,
    bit: i32,
) -> Vec<bool> {
    muxes
        .map(|m| a.is_set(x, y, &format!("{family}{m}[{bit}]")))
        .collect()
}

/// From test_q32_pads.py::test_processor_exit_tile_idles_its_other_boundary_muxes
#[test]
fn q32_processor_exit_tile_idles_other_boundary_muxes() {
    let a = apply(&[], &["X8Y4_RMUX85.X8Y5_BBMUXS01"]);
    assert_eq!(
        boundary_bits(&a, 8, 5, "BBMUXS", 0..8, 8),
        [true, false, true, true, true, true, true, true]
    );
    let a = apply(&[], &[]);
    assert!(!boundary_bits(&a, 8, 5, "BBMUXS", 0..8, 8).contains(&true));
}

/// From test_q32_pads.py::test_uart0_receive_approaches_carry_the_vendor_selectors
#[test]
fn q32_uart0_receive_approaches_carry_vendor_selectors() {
    let hops = q32::feed_hops();
    let extra = q32::extra_pips(&q32::vendor_hops(&data()).unwrap());
    for (pip, selections) in [
        ("X12Y4_RMUX33.X8Y4_RMUX39", [31, 38]),
        ("X4Y4_RMUX68.X8Y4_RMUX85", [15, 18]),
        ("X12Y4_RMUX20.X8Y4_RMUX85", [11, 18]),
        ("X8Y3_RMUX69.X8Y4_RMUX92", [26, 28]),
        ("X12Y4_RMUX93.X8Y4_RMUX92", [21, 28]),
    ] {
        let (a, b) = pip.split_once('.').unwrap();
        assert!(extra.contains(&(a.to_string(), b.to_string())));
        let (x, y, cfg, found) = &hops[pip];
        assert_eq!((*x, *y), (8, 4));
        let index: i32 = pip.rsplit_once("RMUX").unwrap().1.parse().unwrap();
        assert_eq!(*cfg, format!("CFG_RMUX{}", index / 6));
        assert_eq!(*found, selections);
    }
}

/// From test_q32_pads.py::test_processor_lanes_are_typed_cells_with_boundary_pips
#[test]
fn q32_processor_lanes_are_typed_cells_with_boundary_pips() {
    let prims = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/data/synth/prims.v"))
        .unwrap();
    let indices: Vec<i32> = MCU_LANES.iter().map(|(_, l)| l.0).collect();
    assert_eq!(indices.iter().collect::<HashSet<_>>().len(), indices.len());
    assert_eq!(*indices.iter().min().unwrap(), 297);
    let mut ends: HashSet<&str> = MCU_LANE_PIPS.iter().flat_map(|(a, b)| [*a, *b]).collect();
    ends.extend(
        FEED_HOPS
            .iter()
            .map(|(pip, _)| pip.split('.').next().unwrap()),
    );
    for (name, (_, entry, leave)) in MCU_LANES {
        assert!(entry.is_none() != leave.is_none(), "{name}");
        assert!(ends.contains(entry.or(*leave).unwrap()), "{name}");
        let declaration = if entry.is_some() {
            format!("(* blackbox *) module {name} (output DIN)")
        } else {
            format!("(* blackbox, keep *) module {name} (input DOUT)")
        };
        assert!(prims.contains(&declaration), "{declaration}");
    }
    assert_eq!(lane("MCU_UART0_TXD"), (297, Some("X6Y5_BufMUX05"), None));
    assert_eq!(lane("MCU_IRQ3"), (312, None, Some("X0Y5_SinkMUXPseudo218")));
    let analog_blocks = [(22, 11), (22, 7), (22, 12), (22, 10), (22, 8), (22, 9)];
    let idle: HashSet<(i32, i32)> = BOUNDARY_IDLE
        .iter()
        .map(|(t, _)| *t)
        .chain(analog_blocks)
        .collect();
    for (_, destination) in MCU_LANE_PIPS {
        if destination.contains("BBMUX") {
            let (x, y) = destination[1..]
                .split_once('_')
                .unwrap()
                .0
                .split_once('Y')
                .unwrap();
            assert!(idle.contains(&(x.parse().unwrap(), y.parse().unwrap())));
        }
    }
}

/// From test_q32_pads.py::test_idle_boundary_muxes_follow_the_tile
#[test]
fn q32_idle_boundary_muxes_follow_the_tile() {
    let a = apply(&[], &["X1Y4_RMUX55.X1Y5_BBMUXS03"]);
    assert_eq!(
        boundary_bits(&a, 1, 5, "BBMUXS", 0..8, 8),
        [true, true, true, false, false, false, false, false]
    );
    let a = apply(&[], &["X14Y5_RMUX49.X13Y5_BBMUXE01"]);
    assert_eq!(
        boundary_bits(&a, 13, 5, "BBMUXE", 0..8, 8),
        [true, false, true, true, true, true, true, true]
    );
    let a = apply(&[], &["X14Y5_RMUX33.X13Y5_BBMUXE08"]);
    assert!(!boundary_bits(&a, 13, 5, "BBMUXE", 0..8, 8).contains(&true));
    assert_eq!(
        boundary_bits(&a, 13, 5, "BBMUXE", 8..12, 8),
        [false, true, true, true]
    );
    assert!(
        boundary_bits(&a, 13, 5, "BBMUXW", 0..4, 9)
            .iter()
            .all(|b| *b)
    );
    let a = apply(&[], &["X12Y4_RMUX69.X12Y5_BBMUXS00"]);
    assert_eq!(
        boundary_bits(&a, 12, 5, "BBMUXS", 0..8, 8),
        [false, true, true, true, true, true, true, true]
    );
}

/// From test_q32_pads.py::test_a_feed_hop_may_start_at_an_inputmux
#[test]
fn q32_feed_hop_may_start_at_an_inputmux() {
    let hops = q32::feed_hop_codewords(&feature_cells(false)).unwrap();
    let key = |dx, dy, di, sx, sy, sf: &str, si| (dx, dy, di, sx, sy, sf.to_string(), si);
    assert_eq!(hops[&key(14, 7, 68, 13, 7, "InputMUX", 8)].len(), 2);
    assert_eq!(hops[&key(14, 7, 9, 13, 7, "BufMUX", 12)].len(), 2);
}

/// From test_q32_pads.py::test_every_lane_exit_into_an_rmux_has_a_codeword
#[test]
fn q32_every_lane_exit_into_an_rmux_has_a_codeword() {
    let feed: HashSet<&str> = FEED_HOPS.iter().map(|(p, _)| *p).collect();
    let missing: HashSet<(&str, &str)> = MCU_LANE_PIPS
        .iter()
        .filter(|(s, d)| {
            d.contains("_RMUX")
                && (s.contains("InputMUX") || s.contains("BufMUX"))
                && !feed.contains(format!("{s}.{d}").as_str())
        })
        .copied()
        .collect();
    assert_eq!(missing, HashSet::from([("X6Y5_InputMUX04", "X6Y2_RMUX43")]));
}

/// From test_q32_pads.py::test_header_uart_pins_follow_the_left_edge_rule
#[test]
fn q32_header_uart_pins_follow_left_edge_rule() {
    let a = apply(&["X0Y2_OPAD5", "X0Y1_IPAD0"], &["X0Y2_RMUX06.X0Y2_IOMUX05"]);
    let mut roles = a.roles();
    roles.sort();
    assert_eq!(roles, [("PIN_20", "out"), ("PIN_21", "in")]);
    assert!([1, 2, 3].iter().all(|&k| !a.is_set(0, 2, &park(6, 5, k))));
    let sel: Vec<bool> = selects(6, 5, 0).iter().map(|f| a.is_set(0, 2, f)).collect();
    assert_eq!(sel, [false, true, false, false, true, false]);
    let parks: Vec<bool> = (0..4).map(|k| a.is_set(0, 1, &park(6, 0, k))).collect();
    assert_eq!(parks, [true, true, false, false]);
    assert_eq!(pad("PIN_20").enable, (30, 4));
    assert_eq!(pad("PIN_21").enable, (31, 2));
    assert!(a.image[31] & 1 << 2 != 0 && a.image[30] & 1 << 4 == 0);
}

/// From test_q32_pads.py::test_output_enable_is_the_second_mux_of_the_slot
#[test]
fn q32_output_enable_is_the_second_mux_of_the_slot() {
    let pips = [
        "X19Y13_RMUX24.X19Y13_IOMUX00",
        "X19Y13_RMUX08.X19Y13_IOMUX04",
    ];
    let sel = |a: &Applied, k| -> Vec<bool> {
        selects(4, 0, k)
            .iter()
            .map(|f| a.is_set(18, 13, f))
            .collect()
    };
    let a = apply(&["X19Y13_OEPAD0"], &pips);
    assert_eq!(a.roles(), [("PIN_13", "tri")]);
    assert_eq!(sel(&a, 0), [false, false, true, false, false, true]);
    assert_eq!(sel(&a, 1), [false, false, true, false, true, false]);
    assert!((0..4).all(|k| !a.is_set(18, 13, &park(4, 0, k))));
    let (byte, bit) = pad("PIN_13").enable;
    assert_eq!(a.image[byte] & 1 << bit, 0);
    let a = apply(&["X19Y13_IOB0"], &pips);
    assert_eq!(a.roles(), [("PIN_13", "io")]);
    assert_ne!(a.image[byte] & 1 << bit, 0);
    let a = apply(&["X19Y13_OPAD0"], &pips[..1]);
    assert!(!sel(&a, 1).contains(&true));
    assert!(
        refused(&["X19Y13_OEPAD0"], &pips[..1])
            .contains("PIN_13 has no pad-tile RMUX for its output enable")
    );
    let a = apply(
        &["X0Y4_OEPAD4"],
        &["X0Y4_RMUX12.X0Y4_IOMUX04", "X0Y4_RMUX31.X0Y4_IOMUX10"],
    );
    let got: Vec<bool> = selects(6, 4, 1).iter().map(|f| a.is_set(0, 4, f)).collect();
    assert_eq!(got, [false, true, false, false, false, true]);
}

/// From test_q32_pads.py::test_every_pad_has_enabled_bels_and_two_feeders
#[test]
fn q32_every_pad_has_enabled_bels_and_two_feeders() {
    let bels = q32::enabled_bels();
    assert_eq!(bels.len(), 2 * 19);
    assert!(bels.iter().any(|b| b.kind == "IOB"
        && b.bel == "X22Y3_IOB1"
        && (b.x, b.y, b.z) == (22, 3, 1)
        && b.input == "X22Y3_InputMUX02"
        && b.data == "X22Y3_IOMUX01"
        && b.enable == "X22Y3_IOMUX07"));
    for bel in &bels {
        let feeders = FEEDERS
            .iter()
            .find(|(t, _)| *t == (bel.x, bel.y))
            .unwrap()
            .1;
        assert!(feeders.len() >= 2);
    }
}

/// From test_q32_pads.py::test_pull_up_is_the_cell_after_the_input_enable
#[test]
fn q32_pull_up_is_the_cell_after_the_input_enable() {
    assert_eq!(q32::pull_up_cell("PIN_13"), (90, 1));
    assert_eq!(q32::pull_up_cell("PIN_26"), (39, 4));
    assert_eq!(q32::pull_up_cell("PIN_27"), (57, 0));
    let mut options = Options::new();
    options.set("AGRV2K_Q32_PULLUP", "PIN_13, pin_27");
    let a = try_apply_with(&[], &[], &options).unwrap();
    assert_eq!(a.image[90], NEUTRAL_PAD_CELLS[90] | 2);
    assert_eq!(a.image[57], NEUTRAL_PAD_CELLS[57] | 1);
    options.set("AGRV2K_Q32_PULLUP", "PIN_2");
    assert!(err(try_apply_with(&[], &[], &options)).contains("no pad cells are known for PIN_2"));
}

/// From test_q32_pads.py::test_lane_inputmux_selects_the_odd_bufmux_when_set
#[test]
fn q32_lane_inputmux_selects_the_odd_bufmux() {
    let a = apply(
        &[],
        &[
            "X10Y5_BufMUX02.X10Y5_InputMUX03",
            "X10Y5_BufMUX03.X10Y5_InputMUX02",
        ],
    );
    assert!(a.is_set(10, 5, "CFG_INPUTMUX[2]") && !a.is_set(10, 5, "CFG_INPUTMUX[3]"));
    let a = apply(&[], &["X6Y5_BufMUX05.X6Y5_InputMUX04"]);
    assert!(a.is_set(6, 5, "CFG_INPUTMUX[4]"));
}

/// From test_q32_pads.py::test_usb_clock_fields_match_the_vendor_bytes
#[test]
fn q32_usb_clock_fields_match_vendor_bytes() {
    let mut options = Options::new();
    options.set("AGRV2K_Q32_USB_DIVIDER", "5");
    let mut image = vec![0u8; 100000];
    image[142..145].copy_from_slice(&[0xf7, 0xfb, 0xfc]);
    q32::usb_clock(&mut image, &options).unwrap();
    assert_eq!(image[142..145], [0xf2, 0x06, 0x00]);
    assert_eq!(image[129], 1);
    for (byte, mask) in [(64306, 0x80), (64421, 0x40), (67330, 0x10), (68489, 0x04)] {
        assert_ne!(image[byte] & mask, 0);
    }
    assert_eq!((image[32], image[33], image[34]), (0x01, 0x08, 0x18));
    options.set("AGRV2K_Q32_USB_DIVIDER", "19");
    image[142..145].copy_from_slice(&[0xf7, 0xfb, 0xfc]);
    q32::usb_clock(&mut image, &options).unwrap();
    assert_eq!(image[142..145], [0xf4, 0x84, 0x40]);
    let mut image = vec![0u8; 100000];
    q32::usb_clock(&mut image, &Options::new()).unwrap();
    assert!(image.iter().all(|b| *b == 0));
}

/// From test_q32_pads.py::test_west_boundary_codewords_follow_the_witnessed_rule
#[test]
fn q32_west_boundary_codewords_follow_witnessed_rule() {
    let rule = |index: i32| (index / 6 % 4, 4 + index / 24);
    let d = data();
    let mut witnessed = 0;
    for filename in mcu_ahb::EXIT_PAIR_FILES {
        for row in d.chipdb_table(filename).unwrap().rows() {
            if row.s("edge_res").starts_with("BBMUXW") {
                let index: i32 = row.s("src_res")[4..].parse().unwrap();
                let sel: Vec<i32> = row
                    .s("selectors")
                    .split(';')
                    .map(|v| v.parse().unwrap())
                    .collect();
                assert_eq!(sel, [rule(index).0, rule(index).1]);
                witnessed += 1;
            }
        }
    }
    assert!(witnessed >= 11);
    for (key, selectors) in BOUNDARY_EXIT_PAIRS {
        if (key.0, key.1) == (13, 5) && key.2 == "BBMUXW" {
            assert_eq!(*selectors, rule(key.7));
        }
    }
}

/// From test_q32_pads.py::test_dac0_inputs_enter_its_boundary_muxes
#[test]
fn q32_dac0_inputs_enter_its_boundary_muxes() {
    let dac0 = MCU_LANES.iter().filter(|(n, _)| n.contains("DAC0")).count();
    assert_eq!(dac0, 13);
    assert_eq!(lane("MCU_DAC0_ENB"), (373, None, Some("X22Y11_BBMUXW00")));
    assert_eq!(lane("MCU_DAC0_DIN9").2, Some("X22Y11_BBMUXW11"));
    assert_eq!(lane("MCU_DAC0_STOP"), (385, None, Some("X22Y11_BBMUXE00")));
    let pair = |key: (i32, i32, &str, i32, i32, i32, &str, i32)| {
        BOUNDARY_EXIT_PAIRS
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
    };
    let feeders = [
        (1, (0, 4)),
        (8, (0, 5)),
        (15, (0, 6)),
        (31, (3, 4)),
        (38, (3, 5)),
        (45, (3, 6)),
        (51, (2, 4)),
        (61, (2, 5)),
        (68, (2, 6)),
        (74, (1, 4)),
        (81, (1, 5)),
        (91, (1, 6)),
    ];
    for mux in 0..12 {
        for (feeder, code) in feeders {
            assert_eq!(
                pair((22, 11, "BBMUXW", mux, 21, 11, "RMUX", feeder)),
                Some(code)
            );
        }
    }
    let fixed: HashSet<(&str, &str)> = FIXED_HOPS.iter().copied().collect();
    for (omux, rmux, code) in [
        (1, 10, (1, 4)),
        (4, 28, (0, 5)),
        (9, 58, (1, 6)),
        (13, 82, (1, 7)),
    ] {
        let hop = (
            format!("X21Y11_RMUX{rmux:02}"),
            format!("X21Y11_OMUX{omux:02}"),
        );
        assert!(fixed.contains(&(hop.0.as_str(), hop.1.as_str())));
        assert_eq!(
            pair((22, 11, "BBMUXE", 0, 21, 11, "OMUX", omux)),
            Some(code)
        );
    }
    let extra: HashSet<(String, String)> = q32::extra_pips(&q32::vendor_hops(&data()).unwrap())
        .into_iter()
        .collect();
    for (a, b) in FIXED_HOPS {
        assert!(extra.contains(&(a.to_string(), b.to_string())), "{a}.{b}");
    }
    let feed: HashSet<&str> = FEED_HOPS.iter().map(|(p, _)| *p).collect();
    for pip in ANALOG_HOPS {
        assert!(feed.contains(pip), "{pip}");
    }
}

/// `q32_pads.ANALOG_HOPS`, which the Rust merges into `FEED_HOPS`.
const ANALOG_HOPS: [&str; 10] = [
    "X13Y2_RMUX68.X17Y2_RMUX74",
    "X13Y4_RMUX68.X17Y4_RMUX74",
    "X14Y10_RMUX15.X18Y10_RMUX68",
    "X17Y10_RMUX14.X17Y8_RMUX57",
    "X17Y10_RMUX31.X21Y10_RMUX31",
    "X17Y10_RMUX45.X21Y10_RMUX77",
    "X22Y9_InputMUX11.X19Y9_RMUX82",
    "X22Y9_InputMUX11.X20Y9_RMUX76",
    "X22Y9_InputMUX11.X20Y9_RMUX82",
    "X9Y4_RMUX15.X13Y4_RMUX68",
];

/// From test_q32_pads.py::test_adc0_lanes_cross_its_tile
#[test]
fn q32_adc0_lanes_cross_its_tile() {
    let adc0 = MCU_LANES.iter().filter(|(n, _)| n.contains("ADC0")).count();
    assert_eq!(adc0, 21);
    assert_eq!(lane("MCU_ADC0_ENB"), (386, None, Some("X22Y7_BBMUXW00")));
    assert_eq!(lane("MCU_ADC0_STOP").2, Some("X22Y7_BBMUXW07"));
    assert_eq!(lane("MCU_ADC0_DB11").1, Some("X22Y7_InputMUX11"));
    assert_eq!(lane("MCU_ADC0_EOC"), (406, Some("X21Y7_BufMUX00"), None));
    // The Python reads these sources from ANALOG_HOPS; the Rust keeps every hop in FEED_HOPS.
    let sources: HashSet<&str> = FEED_HOPS
        .iter()
        .map(|(p, _)| p.split('.').next().unwrap())
        .collect();
    for bit in 0..12 {
        assert!(sources.contains(format!("X22Y7_InputMUX{bit:02}").as_str()));
    }
    assert!(sources.contains("X21Y7_BufMUX00"));
}

/// From test_q32_pads.py::test_dac1_and_cmp0_lanes
#[test]
fn q32_dac1_and_cmp0_lanes() {
    assert_eq!(lane("MCU_DAC1_ENB").2, Some("X22Y12_BBMUXW00"));
    assert_eq!(lane("MCU_DAC1_STOP").2, Some("X22Y12_BBMUXE00"));
    assert_eq!(lane("MCU_CMP0_IPSEL2_1").2, Some("X22Y10_BBMUXW11"));
    assert_eq!(lane("MCU_CMP0_STOP").2, Some("X22Y10_BBMUXE04"));
    assert_eq!(lane("MCU_CMP0_OUT1").1, Some("X22Y10_InputMUX01"));
    let select = |w: &str| {
        ANALOG_OUTPUT_SELECTS
            .iter()
            .find(|(n, _)| *n == w)
            .unwrap()
            .1
    };
    assert_eq!(select("X22Y10_InputMUX01"), 0);
    assert_eq!(select("X22Y7_InputMUX03"), 1);
    assert_eq!(
        ANALOG_OUTPUT_TILES.iter().copied().collect::<HashSet<_>>(),
        HashSet::from([(22, 7), (22, 8), (22, 9), (22, 10)])
    );
    assert_eq!(lane("MCU_ADC1_STOP").2, Some("X22Y8_BBMUXW07"));
    assert_eq!(lane("MCU_ADC2_DB11").1, Some("X22Y9_InputMUX11"));
    assert_eq!(lane("MCU_ADC2_EOC").1, Some("X21Y9_BufMUX00"));
    let sources: HashSet<&str> = FEED_HOPS
        .iter()
        .map(|(p, _)| p.split('.').next().unwrap())
        .collect();
    assert!(sources.contains("X22Y10_InputMUX00") && sources.contains("X22Y10_InputMUX01"));
    let sites = q32::lane_sites();
    assert_eq!(sites[&lane("MCU_ADC1_ENB").0], (22, 8));
    assert_eq!(sites[&lane("MCU_CMP0_OUT2").0], (22, 10));
    assert_eq!(sites[&lane("MCU_ADC0_EOC").0], (22, 7));
}

/// From test_q32_pads.py::test_analog_hops_have_no_pad_inputs
#[test]
fn q32_analog_hops_have_no_pad_inputs() {
    for pip in ANALOG_HOPS {
        let source = pip.split('.').next().unwrap();
        if source.contains("_InputMUX") {
            let (x, y) = source[1..]
                .split_once('_')
                .unwrap()
                .0
                .split_once('Y')
                .unwrap();
            let (x, y): (i32, i32) = (x.parse().unwrap(), y.parse().unwrap());
            assert!(
                !(y == 0 || y == 13 || x == 0 || x == 22) || ANALOG_OUTPUT_TILES.contains(&(x, y)),
                "{pip}"
            );
        }
    }
}

/// From test_q32_pads.py::test_vendor_hops_have_one_codeword_per_destination
#[test]
fn q32_vendor_hops_have_one_codeword_per_destination() {
    let d = data();
    let hops = q32::vendor_hops(&d).unwrap();
    let codewords = q32::vendor_hop_codewords(&hops, &feature_cells(true)).unwrap();
    assert!(!hops.is_empty());
    assert_eq!(codewords.len(), hops.len());
    let mut seen = HashSet::new();
    for ((family, dx, dy, di, ..), bits) in &codewords {
        assert!(family == "RMUX" || family == "IMUX");
        assert!(!bits.is_empty());
        let mut sorted = bits.clone();
        sorted.sort();
        assert!(seen.insert((family.clone(), *dx, *dy, *di, sorted)));
    }
    let text = std::fs::read_to_string(d.chipdb_path("congestion_marginal_edges.csv")).unwrap();
    let edge = regex::Regex::new(r"(\w+)@(\d+),(\d+)->(\w+)@(\d+),(\d+)").unwrap();
    for c in edge.captures_iter(&text) {
        let pip = format!(
            "X{}Y{}_{}.X{}Y{}_{}",
            &c[2], &c[3], &c[1], &c[5], &c[6], &c[4]
        );
        assert!(!hops.contains_key(&pip), "{pip}");
    }
}

/// From test_q32_pads.py::test_vendor_hops_avoid_withdrawn_translations
#[test]
fn q32_vendor_hops_avoid_withdrawn_translations() {
    use weird_agrv2k::routing::selectors;
    let d = data();
    let clean = selectors::CleanEdges::load(&d.chipdb).unwrap();
    let relative = selectors::relative_edges(&clean, false);
    let conflicts = selectors::rmux_identity_conflicts(&clean, &relative);
    for pip in q32::vendor_hops(&d).unwrap().keys() {
        let (src, dst) = pip.split_once('.').unwrap();
        assert!(
            !selectors::nonportable_translation(&clean, &conflicts, src, dst),
            "{pip}"
        );
    }
}

/// From test_q32_pads.py::test_vendor_hops_into_the_bram_column_have_cells
#[test]
fn q32_vendor_hops_into_the_bram_column_have_cells() {
    let d = data();
    let mut cells = CellMap::load(&d).unwrap();
    weird_agrv2k::clockbram::bram::load_selector_cells(&d, &mut cells).unwrap();
    let codewords = q32::vendor_hop_codewords(&q32::vendor_hops(&d).unwrap(), &cells).unwrap();
    let bram: Vec<_> = codewords.iter().filter(|(k, _)| k.1 == 13).collect();
    assert!(!bram.is_empty());
    assert!(bram.iter().all(|(_, bits)| !bits.is_empty()));
}

/// From test_q32_pads.py::test_pll_from_oscillator_matches_vendor_image
#[test]
fn q32_pll_from_oscillator_matches_vendor_image() {
    let mut options = Options::new();
    options.set("AGRV2K_Q32_PLL_OSC", "72");
    let mut image = vec![0u8; 200];
    q32::pll_from_oscillator(&mut image, &options).unwrap();
    assert_eq!((image[60], image[61], image[125]), (0x00, 0x26, 0x80));
}
