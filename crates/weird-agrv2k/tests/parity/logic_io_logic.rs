//! Behaviour carried over from the reference engine's core-logic admission tests: BRAM OMUX hints
//! (`test_bram_combinational_output_selection.py`), native fixed I/O endpoints
//! (`test_native_endpoint_legality.py`, strict validator only), typed register inputs
//! (`test_register_input_modes.py`) and route-through footprints
//! (`test_route_through_footprints.py`).

use regex::Regex;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use weird_agrv2k::Options;
use weird_agrv2k::cells::CellMap;
use weird_agrv2k::data::Data;
use weird_agrv2k::logic::core_logic::{self, CoreLogicInputs, CoreLogicState};
use weird_agrv2k::logic::native_endpoint::{
    qualified_input_endpoint_bels, validate_module_native_endpoints,
};
use weird_agrv2k::logic::register_input::validate_module_register_inputs;
use weird_agrv2k::logic::route_through::{
    self, Footprints, RouteThroughPolicyError, complete_footprint_for_cell, load_footprints,
    routed_nets,
};
use weird_agrv2k::routing::{RoutingState, delegate_bits};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data");

fn data() -> Data {
    Data::new(DATA, None)
}

fn message(err: &anyhow::Error) -> String {
    format!("{err:#}")
}

#[track_caller]
fn assert_err<T: std::fmt::Debug>(result: anyhow::Result<T>, pattern: &str) -> anyhow::Error {
    let err = result.expect_err(&format!("expected an error matching {pattern:?}"));
    let text = message(&err);
    assert!(
        Regex::new(pattern).unwrap().is_match(&text),
        "error {text:?} does not match {pattern:?}"
    );
    err
}

fn selectors(entries: impl IntoIterator<Item = ((i32, i32, String, i32), (usize, u8))>) -> CellMap {
    let mut map = CellMap::default();
    for (key, bit) in entries {
        map.cells.insert(key, bit);
    }
    map
}

fn core_prepare(
    module: &Value,
    cells: &CellMap,
    options: &Options,
) -> anyhow::Result<CoreLogicState> {
    core_logic::prepare(
        module,
        cells,
        options,
        &data(),
        &CoreLogicInputs {
            node_pinout: false,
            retained_replay: false,
            q32_endpoint_bels: None,
        },
    )
}

fn options(vars: &[(&str, &str)]) -> Options {
    let mut options = Options::new();
    for (k, v) in vars {
        options.set(*k, *v);
    }
    options
}

fn bin(value: i64, width: usize) -> String {
    format!("{value:0width$b}")
}

// ---------------------------------------------------------------------------
// test_bram_combinational_output_selection.py

fn bram_prepare(
    selection: i64,
    registered: bool,
    init: i64,
    fields: bool,
    routed_outputs: &[i64],
    f_outputs: &[i64],
) -> anyhow::Result<CoreLogicState> {
    let mut cell = json!({
        "type": "GENERIC_SLICE",
        "parameters": {"K": "100", "INIT": bin(init, 16), "FF_USED": if registered {"1"} else {"0"}},
        "attributes": {"NEXTPNR_BEL": "X14Y4_SLICE9", "AGRV2K_OMUX_SEL": bin(selection, 32)},
        "connections": {
            "I": [10, "x", "x", "x"],
            "F": if registered { json!([]) } else { json!([11]) },
            "Q": if registered { json!([12]) } else { json!([]) },
            "CLK": if registered { json!([13]) } else { json!([]) },
        },
    });
    let mut netnames = serde_json::Map::new();
    for bit in 10..14 {
        netnames.insert(format!("n{bit}"), json!({"bits": [bit]}));
    }
    let output = if registered { 12 } else { 11 };
    let routing = routed_outputs
        .iter()
        .map(|i| format!("X14Y4_RMUX{i};X14Y4_OMUX{}.X14Y4_RMUX{i};1", 27 + i))
        .collect::<Vec<_>>()
        .join(";");
    netnames[&format!("n{output}")]["attributes"] = json!({"ROUTING": routing});
    if !f_outputs.is_empty() {
        cell["connections"]["F"] = json!([11]);
        let routing = f_outputs
            .iter()
            .map(|i| format!("X14Y4_OMUX{};;1", 27 + i))
            .collect::<Vec<_>>()
            .join(";");
        netnames["n11"]["attributes"] = json!({"ROUTING": routing});
    }
    let module = json!({"cells": {"driver": cell}, "ports": {}, "netnames": netnames});
    let cells = if fields {
        selectors((0..3).map(|i| ((14, 4, "CFG_OMUX9".to_string(), i), (200, 1u8 << i))))
    } else {
        CellMap::default()
    };
    core_prepare(&module, &cells, &Options::new())
}

fn set_of(bits: &[(usize, u8)]) -> BTreeSet<(usize, u8)> {
    bits.iter().copied().collect()
}

/// From test_bram_combinational_output_selection.py::test_combinational_bram_hint_does_not_select_register
#[test]
fn bram_hint_on_combinational_slice_selects_no_register() {
    for selection in 0..3 {
        for init in [0, 0xaaaa, 0xffff] {
            let state = bram_prepare(selection, false, init, true, &[], &[]).unwrap();
            assert_eq!(
                state.register_sets,
                vec![],
                "sel {selection} init {init:#x}"
            );
        }
    }
}

/// From test_bram_combinational_output_selection.py::test_registered_bram_hint_preserves_requested_register_selection
#[test]
fn bram_hint_on_registered_slice_keeps_requested_selection() {
    for selection in 0..3 {
        let state = bram_prepare(selection, true, 0xaaaa, true, &[], &[]).unwrap();
        assert_eq!(state.register_sets, vec![(200, 1 << selection)]);
    }
}

/// From test_bram_combinational_output_selection.py::test_unused_register_selection_needs_no_register_field
#[test]
fn unused_register_selection_needs_no_omux_field() {
    let state = bram_prepare(2, false, 0xaaaa, false, &[], &[]).unwrap();
    assert_eq!(state.register_sets, vec![]);
}

/// From test_bram_combinational_output_selection.py::test_live_register_selection_still_requires_its_field
#[test]
fn live_register_selection_requires_its_omux_field() {
    assert_err(bram_prepare(2, true, 0xaaaa, false, &[], &[]), "CFG_OMUX9");
}

/// From test_bram_combinational_output_selection.py::test_bram_hint_preserves_every_routed_register_output
#[test]
fn bram_hint_keeps_every_routed_register_output() {
    for hint in 0..3 {
        for fanout in [&[0, 2][..], &[1, 2], &[0, 1, 2]] {
            let state = bram_prepare(hint, true, 0xaaaa, true, fanout, &[]).unwrap();
            let mut expected: BTreeSet<i64> = fanout.iter().copied().collect();
            expected.insert(hint);
            let expected: BTreeSet<(usize, u8)> =
                expected.into_iter().map(|i| (200, 1u8 << i)).collect();
            assert_eq!(
                set_of(&state.register_sets),
                expected,
                "hint {hint} fanout {fanout:?}"
            );
        }
    }
}

/// From test_bram_combinational_output_selection.py::test_bram_fanout_does_not_select_an_inactive_register
#[test]
fn bram_fanout_on_unregistered_slice_selects_no_register() {
    for hint in 0..3 {
        let state = bram_prepare(hint, false, 0xaaaa, true, &[0, 1, 2], &[]).unwrap();
        assert_eq!(state.register_sets, vec![]);
    }
}

/// From test_bram_combinational_output_selection.py::test_bram_register_fanout_does_not_claim_independent_lut_output
#[test]
fn bram_register_fanout_leaves_the_lut_output_lane_alone() {
    let state = bram_prepare(0, true, 0x5555, true, &[0, 2], &[1]).unwrap();
    assert_eq!(
        set_of(&state.register_sets),
        BTreeSet::from([(200, 1), (200, 4)])
    );
}

/// From test_bram_combinational_output_selection.py::test_hint_on_lut_output_does_not_redirect_it_to_the_active_register
#[test]
fn bram_hint_on_a_lut_output_lane_does_not_redirect_it() {
    let state = bram_prepare(0, true, 0x5555, true, &[2], &[0]).unwrap();
    assert_eq!(state.register_sets, vec![(200, 4)]);
}

// ---------------------------------------------------------------------------
// test_register_input_modes.py

#[derive(Clone)]
struct RegCell<'a> {
    mode: &'a str,
    base: i64,
    init: i64,
    ff_used: i64,
    inputs: &'a [usize],
    tags: &'a [&'a str],
    f_used: bool,
    carry: bool,
    own_q_i3: bool,
}

impl<'a> RegCell<'a> {
    fn new(mode: &'a str, base: i64) -> Self {
        RegCell {
            mode,
            base,
            init: 0xAAAA,
            ff_used: 1,
            inputs: &[0],
            tags: &[],
            f_used: false,
            carry: false,
            own_q_i3: false,
        }
    }

    fn build(&self) -> (Value, BTreeMap<i64, String>) {
        let base = self.base;
        let (q, clk, f) = (base, base + 1, base + 2);
        let mut input_bits: Vec<i64> = (0..4).map(|i| base + 20 + i).collect();
        let dummy: Vec<i64> = (0..4).map(|i| base + 100 + i).collect();
        let mut connected: BTreeSet<usize> = self.inputs.iter().copied().collect();
        if self.own_q_i3 {
            input_bits[3] = q;
            connected.insert(3);
        }
        let i: Vec<i64> = (0..4)
            .map(|k| {
                if connected.contains(&k) {
                    input_bits[k]
                } else {
                    dummy[k]
                }
            })
            .collect();
        let mut connections = json!({
            "I": i,
            "CLK": if self.ff_used != 0 { json!([clk]) } else { json!([]) },
            "Q": if self.ff_used != 0 { json!([q]) } else { json!([]) },
            "F": if self.f_used { json!([f]) } else { json!([]) },
        });
        if self.carry {
            connections["CIN"] = json!([base + 10]);
            connections["COUT"] = json!([base + 11]);
        }
        let mut attributes = json!({"AGRV2K_REGISTER_INPUT_MODE": self.mode});
        for tag in self.tags {
            attributes[*tag] = json!("1");
        }
        let cell = json!({
            "type": "GENERIC_SLICE",
            "parameters": {
                "FF_USED": bin(self.ff_used, 32),
                "INIT": bin(self.init, 16),
                "K": bin(4, 32),
            },
            "attributes": attributes,
            "connections": connections,
        });
        let mut live = BTreeMap::from([(q, "q".to_string()), (clk, "clock".to_string())]);
        if self.f_used {
            live.insert(f, "f".into());
        }
        for &k in &connected {
            live.insert(input_bits[k], format!("i{k}"));
        }
        if self.carry {
            live.insert(base + 10, "cin".into());
            live.insert(base + 11, "cout".into());
        }
        (cell, live)
    }
}

/// A cell and its live bits (`bit -> net suffix`).
type LiveCell = (Value, BTreeMap<i64, String>);

fn reg_module(items: Vec<(&str, LiveCell)>) -> Value {
    let mut cells = serde_json::Map::new();
    let mut netnames = serde_json::Map::new();
    for (name, (cell, live)) in items {
        cells.insert(name.to_string(), cell);
        for (bit, suffix) in live {
            netnames.insert(format!("{name}_{suffix}"), json!({"bits": [bit]}));
        }
    }
    json!({"cells": cells, "netnames": netnames, "ports": {}})
}

fn feedthrough(base: i64) -> (Value, BTreeMap<i64, String>) {
    RegCell::new("LUT_FEEDTHROUGH_I0", base).build()
}

fn modes(module: &Value) -> anyhow::Result<BTreeMap<String, (String, bool)>> {
    Ok(validate_module_register_inputs(module)?
        .into_iter()
        .map(|(name, r)| (name, (r.mode, r.legacy_derived)))
        .collect())
}

/// From test_register_input_modes.py::test_combinational_carry_uses_cin_without_ordinary_i2
#[test]
fn combinational_carry_uses_cin_instead_of_ordinary_i2() {
    for missing in [None, Some("cin"), Some("a"), Some("selector")] {
        let inputs: Vec<usize> = [0, 1, 3]
            .into_iter()
            .filter(|&i| {
                (missing != Some("a") || i != 0) && (missing != Some("selector") || i != 3)
            })
            .collect();
        let (mut cell, live) = RegCell {
            init: 0x96E8,
            ff_used: 0,
            inputs: &inputs,
            carry: true,
            f_used: true,
            ..RegCell::new("NONE", 100)
        }
        .build();
        if missing == Some("cin") {
            cell["connections"]["CIN"] = json!([]);
        }
        let module = reg_module(vec![("carry", (cell, live))]);
        if missing.is_none() {
            assert_eq!(modes(&module).unwrap()["carry"].0, "NONE");
        } else {
            assert_err(modes(&module), "INIT depends on unconnected");
        }
    }
}

/// From test_register_input_modes.py::test_ordinary_combinational_lut_cannot_borrow_carry_exception
#[test]
fn ordinary_lut_cannot_borrow_the_carry_cin_exception() {
    let module = reg_module(vec![(
        "plain",
        RegCell {
            init: 0x96E8,
            ff_used: 0,
            inputs: &[0, 1, 3],
            f_used: true,
            ..RegCell::new("NONE", 100)
        }
        .build(),
    )]);
    assert_err(modes(&module), r"unconnected I\[2\]");
}

/// From test_register_input_modes.py::test_carry_seed_checks_only_active_cout_cofactor
#[test]
fn carry_seed_checks_only_the_active_cout_cofactor() {
    for (init, inputs) in [(0x0000, &[][..]), (0x00ff, &[]), (0x00aa, &[0])] {
        let (mut cell, live) = RegCell {
            init,
            ff_used: 0,
            inputs,
            carry: true,
            ..RegCell::new("NONE", 100)
        }
        .build();
        cell["connections"].as_object_mut().unwrap().remove("CIN");
        let module = reg_module(vec![("seed", (cell, live))]);
        assert_eq!(modes(&module).unwrap()["seed"].0, "NONE", "init {init:#x}");
    }
}

/// From test_register_input_modes.py::test_carry_seed_cannot_hide_required_active_inputs
#[test]
fn carry_seed_cannot_hide_required_active_inputs() {
    for (active_f, missing_a) in [(true, false), (false, true)] {
        let (mut cell, live) = RegCell {
            init: 0x00aa,
            ff_used: 0,
            inputs: if missing_a { &[] } else { &[0] },
            carry: true,
            f_used: active_f,
            ..RegCell::new("NONE", 100)
        }
        .build();
        cell["connections"].as_object_mut().unwrap().remove("CIN");
        let module = reg_module(vec![("seed", (cell, live))]);
        assert_err(modes(&module), "INIT depends on unconnected");
    }
}

/// From test_register_input_modes.py::test_typed_raw_dff_shape_is_exact_and_name_invariant
#[test]
fn typed_raw_dff_is_an_explicit_i0_feedthrough_under_any_name() {
    for name in ["raw_state", "renamed_without_semantic_hint"] {
        let result = modes(&reg_module(vec![(name, feedthrough(100))])).unwrap();
        assert_eq!(result[name], ("LUT_FEEDTHROUGH_I0".to_string(), false));
    }
}

/// From test_register_input_modes.py::test_two_same_clock_feedthroughs_compose
#[test]
fn two_same_clock_feedthroughs_compose() {
    let (left, left_live) = feedthrough(100);
    let (mut right, mut right_live) = feedthrough(1000);
    right["connections"]["CLK"] = left["connections"]["CLK"].clone();
    right_live.remove(&1001);
    right_live.insert(101, "clock".into());
    let result = modes(&reg_module(vec![
        ("left", (left, left_live)),
        ("right", (right, right_live)),
    ]))
    .unwrap();
    let set: BTreeSet<&str> = result.values().map(|(m, _)| m.as_str()).collect();
    assert_eq!(set, BTreeSet::from(["LUT_FEEDTHROUGH_I0"]));
}

/// From test_register_input_modes.py::test_feedthrough_composes_with_lut_fused_ff_and_carry_adjacency
#[test]
fn feedthrough_composes_with_lut_fused_ff_and_carry() {
    let module = reg_module(vec![
        ("feed", feedthrough(100)),
        (
            "lut",
            RegCell {
                ff_used: 0,
                init: 0x6996,
                inputs: &[0, 1, 2, 3],
                f_used: true,
                ..RegCell::new("NONE", 1000)
            }
            .build(),
        ),
        (
            "fused",
            RegCell {
                init: 0xCCCC,
                inputs: &[1],
                ..RegCell::new("LUT_COMPUTE_TO_FF", 2000)
            }
            .build(),
        ),
        (
            "carry",
            RegCell {
                init: 0x96E8,
                inputs: &[0, 1, 3],
                carry: true,
                ..RegCell::new("CARRY_SUM_TO_FF", 3000)
            }
            .build(),
        ),
    ]);
    let result = modes(&module).unwrap();
    let got: Vec<&str> = ["feed", "lut", "fused", "carry"]
        .iter()
        .map(|n| result[*n].0.as_str())
        .collect();
    assert_eq!(
        got,
        [
            "LUT_FEEDTHROUGH_I0",
            "NONE",
            "LUT_COMPUTE_TO_FF",
            "CARRY_SUM_TO_FF"
        ]
    );
}

/// From test_register_input_modes.py::test_unknown_or_forged_mode_fails_closed
#[test]
fn unknown_or_forged_register_input_mode_fails_closed() {
    for token in ["UNKNOWN", "MALFORMED", "FORGED_MODE"] {
        let (mut cell, live) = feedthrough(100);
        cell["attributes"]["AGRV2K_REGISTER_INPUT_MODE"] = json!(token);
        assert_err(
            modes(&reg_module(vec![("bad", (cell, live))])),
            "register input",
        );
    }
}

/// From test_register_input_modes.py::test_feedthrough_metadata_shape_mismatches_fail_closed
#[test]
fn feedthrough_shape_mismatches_fail_closed() {
    type Mutation = fn(&mut Value, &mut BTreeMap<i64, String>);
    let cases: [(Mutation, &str); 4] = [
        (
            |cell, _| cell["parameters"]["FF_USED"] = json!("0"),
            "FF_USED=1",
        ),
        (
            |cell, _| cell["parameters"]["INIT"] = json!(bin(0xCCCC, 16)),
            "INIT=0xAAAA",
        ),
        (
            |cell, live| {
                let i0 = cell["connections"]["I"][0].as_i64().unwrap();
                live.remove(&i0);
                cell["connections"]["I"][3] = json!(150);
                live.insert(150, "wrong_i3".into());
            },
            r"I\[0\] only",
        ),
        (
            |cell, live| {
                cell["connections"]["F"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(102));
                live.insert(102, "forged_f".into());
            },
            "unused F",
        ),
    ];
    for (mutation, reason) in cases {
        let (mut cell, mut live) = feedthrough(100);
        mutation(&mut cell, &mut live);
        assert_err(modes(&reg_module(vec![("bad", (cell, live))])), reason);
    }
}

/// From test_register_input_modes.py::test_i0_feedthrough_cannot_inherit_i3_direct_or_carry_support
#[test]
fn i0_feedthrough_cannot_inherit_i3_direct_d_or_carry_support() {
    for special in [
        "agrv2k_registered_pad_input",
        "agrv2k_direct_d_feedback",
        "carry",
    ] {
        let (mut cell, mut live) = feedthrough(100);
        if special == "carry" {
            cell["connections"]["CIN"] = json!([180]);
            cell["connections"]["COUT"] = json!([181]);
            live.insert(180, "cin".into());
            live.insert(181, "cout".into());
        } else {
            cell["attributes"][special] = json!("1");
        }
        assert_err(
            modes(&reg_module(vec![("bad", (cell, live))])),
            "cannot inherit|conflicting",
        );
    }
}

/// From test_register_input_modes.py::test_one_bad_member_rejects_the_whole_composition
#[test]
fn one_bad_register_member_rejects_the_whole_composition() {
    let (mut bad, bad_live) = feedthrough(1000);
    bad["attributes"]["AGRV2K_REGISTER_INPUT_MODE"] = json!("FORGED_MODE");
    assert_err(
        modes(&reg_module(vec![
            ("good", feedthrough(100)),
            ("bad", (bad, bad_live)),
        ])),
        "cell 'bad'",
    );
}

fn direct_module(bel: &str, explicit: bool, tag: bool) -> Value {
    let (mut cell, live) = RegCell {
        init: 0x00FF,
        inputs: &[],
        tags: if tag {
            &["agrv2k_direct_d_feedback"]
        } else {
            &[]
        },
        own_q_i3: true,
        ..RegCell::new("DIRECT_D_I3", 100)
    }
    .build();
    if !explicit {
        cell["attributes"]
            .as_object_mut()
            .unwrap()
            .remove("AGRV2K_REGISTER_INPUT_MODE");
    }
    cell["attributes"]["NEXTPNR_BEL"] = json!(bel);
    reg_module(vec![("state", (cell, live))])
}

fn native_direct_module(bels: &[&str], declared: Option<usize>) -> Value {
    let declared = declared.unwrap_or(bels.len());
    let names: Vec<String> = (0..bels.len()).map(|i| format!("state{i}")).collect();
    let mut items = Vec::new();
    for (index, bel) in bels.iter().enumerate() {
        let (mut cell, live) = RegCell {
            init: 0x00FF,
            inputs: &[],
            tags: &["agrv2k_direct_d_feedback"],
            own_q_i3: true,
            ..RegCell::new("DIRECT_D_I3", 100 + 1000 * index as i64)
        }
        .build();
        let attributes = cell["attributes"].as_object_mut().unwrap();
        attributes.insert(
            "agrv2k_direct_d_origin".into(),
            json!("qin-pack-inferred-own-q"),
        );
        attributes.insert(
            "AGRV2K_NATIVE_DIRECT_D_POOL".into(),
            json!("X14Y11_SLICE4_7_V1"),
        );
        attributes.insert(
            "AGRV2K_NATIVE_DIRECT_D_COUNT".into(),
            json!(declared.to_string()),
        );
        attributes.insert("NEXTPNR_BEL".into(), json!(bel));
        items.push((cell, live));
    }
    reg_module(names.iter().map(String::as_str).zip(items).collect())
}

/// From test_register_input_modes.py::test_strict_emitter_direct_d_site_policy_matches_presentation_set
#[test]
fn strict_emitter_direct_d_admits_only_presentation_sites() {
    let cells = selectors((0..2).map(|s| {
        (
            (14, 11, "CFG_OMUX4".to_string(), s),
            (81000 + s as usize, 1),
        )
    }));
    let direct = options(&[("AGRV2K_DIRECT_D", "1")]);
    let state = core_prepare(
        &direct_module("X14Y11_SLICE4", true, false),
        &cells,
        &direct,
    )
    .unwrap();
    assert_eq!(state.slices, vec![(14, 11, 4)]);
    assert_eq!(state.register_sets.len(), 2);
    assert_err(
        core_prepare(
            &direct_module("X14Y8_SLICE0", true, false),
            &CellMap::default(),
            &direct,
        ),
        "outside _direct_d_sites",
    );
}

/// From test_register_input_modes.py::test_strict_register_input_accepts_distinct_native_direct_d_compositions
#[test]
fn native_direct_d_compositions_of_one_to_three_are_accepted() {
    let all = ["X14Y11_SLICE4", "X14Y11_SLICE5", "X14Y11_SLICE6"];
    for count in 1..=3 {
        let result = modes(&native_direct_module(&all[..count], None)).unwrap();
        assert_eq!(result.len(), count);
        assert!(result.values().all(|(m, _)| m == "DIRECT_D_I3"));
    }
}

/// From test_register_input_modes.py::test_strict_native_direct_d_allows_external_f_observation
#[test]
fn native_direct_d_allows_external_f_observation() {
    let all = ["X14Y11_SLICE4", "X14Y11_SLICE5", "X14Y11_SLICE6"];
    for count in 1..=3 {
        let mut module = native_direct_module(&all[..count], None);
        let mut f_bits = Vec::new();
        for index in 0..count {
            let f_bit = 102 + 1000 * index as i64;
            module["cells"][format!("state{index}")]["connections"]["F"] = json!([f_bit]);
            module["netnames"][format!("state{index}_f")] = json!({"bits": [f_bit]});
            f_bits.push(f_bit);
        }
        module["cells"]["observer"] = json!({
            "type": "HARD_OBSERVER", "attributes": {},
            "port_directions": {"DIN": "input"}, "connections": {"DIN": f_bits},
        });
        let result = modes(&module).unwrap();
        assert_eq!(
            result.values().filter(|(m, _)| m == "DIRECT_D_I3").count(),
            count
        );
    }
}

/// From test_register_input_modes.py::test_strict_native_direct_d_rejects_external_registered_q_consumer
#[test]
fn native_direct_d_rejects_an_external_registered_q_consumer() {
    for kind in [
        "ordinary",
        "hard",
        "hard_missing_direction",
        "hard_wrong_direction",
    ] {
        let mut module = native_direct_module(&["X14Y11_SLICE4"], None);
        if kind.starts_with("hard") {
            let directions = match kind {
                "hard_missing_direction" => json!({}),
                "hard_wrong_direction" => json!({"DIN": "output"}),
                _ => json!({"DIN": "input"}),
            };
            module["cells"]["observer"] = json!({
                "type": "HARD_OBSERVER", "attributes": {},
                "port_directions": directions, "connections": {"DIN": [100]},
            });
        } else {
            let (mut observer, _) = RegCell {
                ff_used: 0,
                ..RegCell::new("NONE", 5000)
            }
            .build();
            observer["connections"]["I"][0] = json!(100);
            module["cells"]["observer"] = observer;
        }
        assert_err(modes(&module), "registered Q to be local-only");
    }
}

/// From test_register_input_modes.py::test_strict_native_direct_d_rejects_registered_q_top_port
#[test]
fn native_direct_d_rejects_a_registered_q_top_port() {
    for direction in [Some("input"), Some("output"), Some("inout"), None] {
        let mut module = native_direct_module(&["X14Y11_SLICE4"], None);
        module["ports"]["observed_q"] = json!({"bits": [100]});
        if let Some(direction) = direction {
            module["ports"]["observed_q"]["direction"] = json!(direction);
        }
        assert_err(modes(&module), "registered Q to be local-only");
        module["ports"]["observed_q"]["bits"] = json!([102]);
        module["cells"]["state0"]["connections"]["F"] = json!([102]);
        module["netnames"]["state0_f"] = json!({"bits": [102]});
        modes(&module).unwrap();
    }
}

/// From test_register_input_modes.py::test_strict_emitter_accepts_native_direct_d_composition_with_legacy_parity
#[test]
fn strict_emitter_accepts_a_native_direct_d_pair() {
    let cells = selectors([4usize, 5].into_iter().flat_map(|z| {
        (0..2).map(move |s| {
            (
                (14, 11, format!("CFG_OMUX{z}"), s),
                (83000 + z * 10 + s as usize, 1),
            )
        })
    }));
    let state = core_prepare(
        &native_direct_module(&["X14Y11_SLICE4", "X14Y11_SLICE5"], None),
        &cells,
        &options(&[("AGRV2K_DIRECT_D", "1")]),
    )
    .unwrap();
    assert_eq!(state.slices, vec![(14, 11, 4), (14, 11, 5)]);
    assert_eq!(state.register_sets.len(), 4);
}

/// From test_register_input_modes.py::test_strict_register_input_rejects_bad_native_direct_d_compositions
#[test]
fn bad_native_direct_d_compositions_are_refused() {
    let cases: [(&[&str], usize, &str); 4] = [
        (&["X14Y11_SLICE4", "X14Y11_SLICE4"], 2, "duplicates site"),
        (&["X14Y11_SLICE4", "X14Y8_SLICE0"], 2, "outside X14Y11"),
        (&["X14Y11_SLICE4", "X14Y11_SLICE5"], 3, "declares 3"),
        (
            &[
                "X14Y11_SLICE4",
                "X14Y11_SLICE5",
                "X14Y11_SLICE6",
                "X14Y11_SLICE7",
            ],
            3,
            "only exact 1..3",
        ),
    ];
    for (bels, declared, reason) in cases {
        assert_err(modes(&native_direct_module(bels, Some(declared))), reason);
    }
}

/// From test_register_input_modes.py::test_direct_d_attribute_and_legacy_tag_precedence_fails_closed
#[test]
fn direct_d_attribute_and_legacy_tag_precedence() {
    let explicit = modes(&direct_module("X14Y11_SLICE4", true, false)).unwrap();
    assert_eq!(explicit["state"], ("DIRECT_D_I3".to_string(), false));
    let tagged = modes(&direct_module("X14Y11_SLICE4", false, true)).unwrap();
    assert_eq!(tagged["state"], ("DIRECT_D_I3".to_string(), true));
    let mut stale = direct_module("X14Y11_SLICE4", true, true);
    stale["cells"]["state"]["attributes"]["AGRV2K_REGISTER_INPUT_MODE"] =
        json!("LUT_COMPUTE_TO_FF");
    assert_err(
        modes(&stale),
        "cannot inherit I3, direct-D, or carry support",
    );
}

/// From test_register_input_modes.py::test_vendor_presentation_cannot_upgrade_legacy_compute_to_direct_d
#[test]
fn vendor_presentation_keeps_legacy_own_q_compute_as_compute() {
    let module = direct_module("X14Y8_SLICE0", false, false);
    assert_eq!(
        modes(&module).unwrap()["state"],
        ("LUT_COMPUTE_TO_FF".to_string(), true)
    );
    let cells =
        selectors((0..2).map(|s| ((14, 8, "CFG_OMUX0".to_string(), s), (82000 + s as usize, 1))));
    let state = core_prepare(
        &module,
        &cells,
        &options(&[("AGRV2K_VENDOR_OUT_SLICE", "14,8,0")]),
    )
    .unwrap();
    assert_eq!(state.slices, vec![(14, 8, 0)]);
}

// ---------------------------------------------------------------------------
// test_route_through_footprints.py

fn footprints() -> Footprints {
    let data = data();
    load_footprints(&data, &data.chipdb_path("route_through_footprints.csv")).unwrap()
}

fn rt_cell(site: &str, init: &str, ff_used: &str, requested: Option<&str>) -> Value {
    let mut attributes = json!({"NEXTPNR_BEL": site});
    if let Some(requested) = requested {
        attributes["AGRV2K_ROUTE_THROUGH"] = json!(requested);
    }
    let inputs = if i64::from_str_radix(init, 2).unwrap() == 0xFF00 {
        json!(["0", "0", "0", 17])
    } else {
        json!([17])
    };
    json!({
        "type": "GENERIC_SLICE",
        "attributes": attributes,
        "parameters": {"INIT": init, "FF_USED": ff_used},
        "connections": {"I": inputs},
    })
}

const AAAA: &str = "1010101010101010";
const FF00: &str = "1111111100000000";

fn rt_nets(edge: &str) -> route_through::RoutedNets {
    routed_nets(&json!({"netnames": {
        "identity": {"bits": [17], "attributes": {"ROUTING": format!("other.edge;{edge}")}}
    }}))
}

fn bvm(entries: &[route_through::Footprint]) -> Vec<(usize, i64, i64)> {
    entries
        .iter()
        .map(|e| (e.byte, e.value, e.write_mask))
        .collect()
}

/// From test_route_through_footprints.py::test_extracted_table_is_four_disjoint_complete_footprints
#[test]
fn route_through_table_is_four_disjoint_complete_footprints() {
    let footprints = footprints();
    let sites: BTreeSet<_> = footprints.keys().copied().collect();
    assert_eq!(
        sites,
        BTreeSet::from([(14, 4, 0), (14, 4, 5), (14, 7, 3), (14, 8, 8)])
    );
    let sizes: Vec<usize> = sites.iter().map(|s| footprints[s].len()).collect();
    assert_eq!(sizes, [8, 6, 4, 7]);
    let bytes: HashSet<usize> = footprints.values().flatten().map(|e| e.byte).collect();
    assert_eq!(bytes.len(), 25);
    let policy = |s| -> BTreeSet<&str> {
        footprints[&s]
            .iter()
            .map(|e| e.sparse_policy.as_str())
            .collect()
    };
    assert_eq!(policy((14, 8, 8)), BTreeSet::from(["fail_closed"]));
    assert_eq!(policy((14, 4, 5)), BTreeSet::from(["allow"]));
}

/// From test_route_through_footprints.py::test_exact_identity_and_final_edge_select_complete_footprint_automatically
#[test]
fn exact_identity_on_its_final_edge_selects_the_complete_footprint() {
    let selected = complete_footprint_for_cell(
        &rt_cell("X14Y4_SLICE5", AAAA, "0", None),
        &rt_nets("X14Y4_RMUX22.X14Y4_IMUX20"),
        &footprints(),
    )
    .unwrap();
    let got: Vec<(i64, i64)> = selected.iter().map(|e| (e.value, e.write_mask)).collect();
    assert_eq!(
        got,
        [
            (120, 255),
            (120, 255),
            (2, 255),
            (0, 255),
            (64, 64),
            (68, 68)
        ]
    );
}

/// From test_route_through_footprints.py::test_silicon_minimized_readback_terminal_masks_are_site_bounded
#[test]
fn readback_terminal_masks_are_site_bounded() {
    let footprints = footprints();
    assert_eq!(
        bvm(&footprints[&(14, 4, 5)][4..]),
        [(68521, 0x40, 0x40), (71190, 0x44, 0x44)]
    );
    assert_eq!(
        bvm(&footprints[&(14, 8, 8)][4..]),
        [
            (38825, 0x40, 0x40),
            (36855, 0x08, 0x08),
            (36971, 0x02, 0x02)
        ]
    );
}

/// From test_route_through_footprints.py::test_working_x9_vendor_i3_route_through_is_exact_and_zero_coded
#[test]
fn x9_vendor_i3_route_through_is_exact_and_zero_coded() {
    let selected = complete_footprint_for_cell(
        &rt_cell("X14Y4_SLICE0", FF00, "0", Some("1")),
        &rt_nets("X14Y4_RMUX71.X14Y4_IMUX03"),
        &footprints(),
    )
    .unwrap();
    let inits: BTreeSet<i64> = selected.iter().map(|e| e.init).collect();
    assert_eq!(inits, BTreeSet::from([0xFF00]));
    assert_eq!(
        bvm(&selected),
        [
            (65852, 0x78, 0xFF),
            (65968, 0x78, 0xFF),
            (66084, 0x01, 0xFF),
            (66200, 0, 0xFF),
            (65853, 0, 0x02),
            (65969, 0, 0x08),
            (65855, 0x02, 0x02),
            (65971, 0x02, 0x02),
        ]
    );
}

/// From test_route_through_footprints.py::test_explicit_route_through_has_exclusive_lut_ownership
#[test]
fn explicit_route_through_owns_its_lut_exclusively() {
    let module = json!({
        "cells": {"buffer": rt_cell("X14Y4_SLICE0", FF00, "0", Some("1"))},
        "netnames": {"identity": {"bits": [17]}},
    });
    let state = core_prepare(&module, &CellMap::default(), &Options::new()).unwrap();
    assert_eq!(state.route_through_slices, HashSet::from([(14, 4, 0)]));
    assert_eq!(state.lut_sets, vec![]);
    assert_eq!(core_logic::writable_bits(&state), vec![]);
}

/// From test_route_through_footprints.py::test_untagged_exact_footprint_defers_to_route_through_ownership
#[test]
fn untagged_exact_footprint_defers_to_route_through_ownership() {
    let module = json!({
        "cells": {"$agrv2k$feedback_buffer$0_LC": rt_cell("X14Y4_SLICE0", FF00, "0", None)},
        "netnames": {"identity": {"bits": [17], "attributes": {"ROUTING": "X14Y4_RMUX71.X14Y4_IMUX03"}}},
    });
    let state = core_prepare(&module, &CellMap::default(), &Options::new()).unwrap();
    assert_eq!(state.route_through_slices, HashSet::from([(14, 4, 0)]));
    assert_eq!(state.lut_sets, vec![]);
    assert_eq!(core_logic::writable_bits(&state), vec![]);
}

/// From test_route_through_footprints.py::test_route_through_mask_takes_selector_ownership_from_routing
#[test]
fn route_through_mask_takes_selector_ownership_from_routing() {
    let mut state = RoutingState {
        sets: vec![(66084, 0x01), (66084, 0x04), (9, 0x08)],
        ..Default::default()
    };
    assert_eq!(delegate_bits(&mut state, [(66084, 0x03)]), 1);
    assert_eq!(state.sets, vec![(66084, 0x04), (9, 0x08)]);
}

/// From test_route_through_footprints.py::test_working_x9_haddr11_split_route_through_is_exact
#[test]
fn x9_haddr11_split_route_through_is_exact() {
    let selected = complete_footprint_for_cell(
        &rt_cell("X14Y7_SLICE3", FF00, "0", Some("1")),
        &rt_nets("X14Y7_RMUX47.X14Y7_IMUX15"),
        &footprints(),
    )
    .unwrap();
    assert_eq!(
        bvm(&selected),
        [
            (43580, 0x78, 0xFF),
            (43696, 0x78, 0xFF),
            (43812, 0x04, 0xFF),
            (43928, 0, 0xFF),
        ]
    );
}

fn csv_rows(name: &str) -> Vec<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(Path::new(DATA).join("chipdb").join(name)).unwrap();
    let mut records = weird_agrv2k::csv::parse_records(&text).into_iter();
    let header = records.next().unwrap();
    records
        .filter(|r| !r.is_empty())
        .map(|r| header.iter().cloned().zip(r).collect())
        .collect()
}

/// From test_route_through_footprints.py::test_x9_data3_vendor_mcu_exit_codeword_is_bounded_and_exact
#[test]
fn x9_data3_mcu_exit_codeword_is_one_exact_row() {
    let rows = csv_rows("bram_x9_data3_mcu_exit.csv");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["src_res"], "RMUX03");
    assert_eq!(rows[0]["edge_res"], "BBMUXE05");
    assert_eq!(rows[0]["sink_res"], "SinkMUXPseudo05");
    assert_eq!(rows[0]["selectors"], "2;4");
}

/// From test_route_through_footprints.py::test_explicit_route_through_requests_fail_closed
#[test]
fn explicit_route_through_requests_fail_closed() {
    let footprints = footprints();
    let right = "X14Y4_RMUX22.X14Y4_IMUX20";
    let cases = [
        (
            rt_cell("X14Y4_SLICE4", AAAA, "0", Some("1")),
            right,
            "no characterized",
        ),
        (
            rt_cell("X14Y4_SLICE5", "0", "0", Some("1")),
            right,
            "requires combinational INIT=0xAAAA",
        ),
        (
            rt_cell("X14Y4_SLICE5", AAAA, "1", Some("1")),
            right,
            "requires combinational INIT=0xAAAA",
        ),
        (
            rt_cell("X14Y4_SLICE5", AAAA, "0", Some("1")),
            "wrong.edge",
            "lacks characterized final edge",
        ),
    ];
    for (cell, edge, reason) in cases {
        let err = assert_err(
            complete_footprint_for_cell(&cell, &rt_nets(edge), &footprints),
            reason,
        );
        assert!(err.downcast_ref::<RouteThroughPolicyError>().is_some());
    }
}

/// From test_route_through_footprints.py::test_unannotated_non_identity_does_not_change_emission
#[test]
fn unannotated_non_identity_selects_nothing() {
    let selected = complete_footprint_for_cell(
        &rt_cell("X14Y4_SLICE5", "0", "0", None),
        &rt_nets("X14Y4_RMUX22.X14Y4_IMUX20"),
        &footprints(),
    )
    .unwrap();
    assert!(selected.is_empty());
}

/// From test_route_through_footprints.py::test_unannotated_identity_at_characterized_site_fails_closed_on_wrong_edge
#[test]
fn unannotated_identity_at_fail_closed_site_refuses_the_wrong_edge() {
    let err = assert_err(
        complete_footprint_for_cell(
            &rt_cell("X14Y8_SLICE8", AAAA, "0", None),
            &rt_nets("X14Y8_RMUX76.X14Y8_IMUX32"),
            &footprints(),
        ),
        "sparse identity emission is unsafe",
    );
    assert!(err.downcast_ref::<RouteThroughPolicyError>().is_some());
}

/// From test_route_through_footprints.py::test_unannotated_identity_at_unclassified_site_preserves_working_sparse_path
#[test]
fn unannotated_identity_at_allow_site_keeps_the_sparse_path() {
    let selected = complete_footprint_for_cell(
        &rt_cell("X14Y4_SLICE5", AAAA, "0", None),
        &rt_nets("X14Y4_RMUX40.X14Y4_IMUX20"),
        &footprints(),
    )
    .unwrap();
    assert!(selected.is_empty());
}

/// From test_route_through_footprints.py::test_implicit_address_buffer_is_opt_in_and_exact
#[test]
fn implicit_address_buffer_is_opt_in_and_exact() {
    let module = json!({
        "cells": {},
        "netnames": {"address3": {"bits": [23], "attributes": {
            "ROUTING": "X14Y8_RMUX71.X14Y8_IMUX39;X14Y8_IMUX39.X14Y8_alta_slice09"
        }}},
    });
    let data = data();
    let off = route_through::prepare(&module, &data, &Options::new()).unwrap();
    assert!(off.writes.is_empty());
    let on = route_through::prepare(
        &module,
        &data,
        &options(&[("AGRV2K_BRAM_SITE_READ_PATHS", "1")]),
    )
    .unwrap();
    assert_eq!(
        bvm(&on.writes),
        [
            (38940, 0x78, 0xFF),
            (39056, 0x78, 0xFF),
            (39172, 0x01, 0xFF),
            (39288, 0x00, 0xFF),
        ]
    );
}

/// From test_route_through_footprints.py::test_qualified_x18_bram_address_gnd_terminals_are_complete_exact_fields
#[test]
fn x18_bram_address_gnd_terminals_are_complete_exact_fields() {
    let rows = csv_rows("bram_address_gnd_terminal_pip_cfg.csv");
    let pairs: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| (r["src_wire"].as_str(), r["dst_wire"].as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("X14Y4_RMUX54", "X13Y4_IMUX03"),
            ("X13Y4_RMUX28", "X13Y4_IMUX04")
        ]
    );
    let join = |r: std::ops::Range<i32>| r.map(|i| i.to_string()).collect::<Vec<_>>().join(";");
    assert_eq!(rows[0]["clear_selectors"], join(36..48));
    assert_eq!(rows[0]["set_selectors"], "42;45");
    assert_eq!(rows[1]["clear_selectors"], join(0..12));
    assert_eq!(rows[1]["set_selectors"], "5;10");
}

// ---------------------------------------------------------------------------
// test_native_endpoint_legality.py (strict validator; the nextpnr runs are in
// parity_logic_io_logic_pnr.rs where the Rust place-and-route covers them)

fn ne_slice(bel: Option<&str>, mode: Option<&str>, output_bit: i64) -> Value {
    let mut attrs = json!({"AGRV2K_REGISTER_INPUT_MODE": "NONE"});
    if let Some(bel) = bel {
        attrs["NEXTPNR_BEL"] = json!(bel);
        attrs["BEL_STRENGTH"] = json!(bin(5, 32));
    }
    if let Some(mode) = mode {
        attrs["AGRV2K_NATIVE_ENDPOINT_MODE"] = json!(mode);
    }
    json!({
        "hide_name": 0,
        "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": bin(0, 32), "INIT": bin(0xAAAA, 16), "K": bin(4, 32)},
        "attributes": attrs,
        "port_directions": {"I": "input", "F": "output", "Q": "output"},
        "connections": {"I": [3, "x", "x", "x"], "F": [output_bit], "Q": []},
    })
}

struct Iob<'a> {
    name: &'a str,
    bel: &'a str,
    bit: i64,
    pad_bit: i64,
    port: &'a str,
    direction: &'a str,
    cell_type: &'a str,
}

impl Iob<'_> {
    fn output() -> Self {
        Iob {
            name: "pad_iob",
            bel: "X19Y13_OPAD0",
            bit: 2,
            pad_bit: 10,
            port: "I",
            direction: "input",
            cell_type: "GENERIC_IOB",
        }
    }

    fn input() -> Self {
        Iob {
            bel: "X19Y13_IO22",
            port: "O",
            direction: "output",
            ..Iob::output()
        }
    }

    fn cell(&self) -> (String, Value) {
        let mut directions = json!({"PAD": "inout"});
        directions[self.port] = json!(self.direction);
        let mut connections = json!({"PAD": [self.pad_bit]});
        connections[self.port] = json!([self.bit]);
        (
            self.name.to_string(),
            json!({
                "hide_name": 0,
                "type": self.cell_type,
                "parameters": {},
                "attributes": {"NEXTPNR_BEL": self.bel, "BEL_STRENGTH": bin(5, 32)},
                "port_directions": directions,
                "connections": connections,
            }),
        )
    }
}

fn ne_design(
    driver_bel: Option<&str>,
    mode: Option<&str>,
    endpoints: Option<Vec<(String, Value)>>,
) -> Value {
    let mut cells = serde_json::Map::new();
    cells.insert("driver".into(), ne_slice(driver_bel, mode, 2));
    for (name, cell) in endpoints.unwrap_or_else(|| vec![Iob::output().cell()]) {
        cells.insert(name, cell);
    }
    json!({
        "attributes": {"top": 1},
        "ports": {"pad": {"direction": "output", "bits": [10]}},
        "cells": cells,
        "netnames": {
            "data": {"hide_name": 0, "bits": [3], "attributes": {}},
            "driver_to_pad": {"hide_name": 0, "bits": [2], "attributes": {}},
            "pad": {"hide_name": 0, "bits": [10], "attributes": {}},
        },
    })
}

/// `None` is the default input IOB, `Some(None)` no endpoint.
type Endpoint = Option<Option<(String, Value)>>;

fn ne_input_design(
    consumer_bel: Option<&str>,
    mode: Option<&str>,
    ff_used: i64,
    endpoint: Endpoint,
    special_attr: Option<&str>,
) -> Value {
    let mut consumer = ne_slice(consumer_bel, mode, 3);
    consumer["parameters"]["FF_USED"] = json!(bin(ff_used, 32));
    consumer["connections"] = json!({"I": [2, "x", "x", "x"], "F": [], "Q": []});
    if let Some(attr) = special_attr {
        consumer["attributes"][attr] = json!(if attr == "agrv2k_pad_sync_stage" {
            "stage1"
        } else {
            "1"
        });
    }
    let mut cells = serde_json::Map::new();
    cells.insert("consumer".into(), consumer);
    if let Some((name, cell)) = endpoint.unwrap_or_else(|| Some(Iob::input().cell())) {
        cells.insert(name, cell);
    }
    json!({
        "attributes": {"top": 1},
        "ports": {"pad": {"direction": "input", "bits": [10]}},
        "cells": cells,
        "netnames": {
            "pad": {"hide_name": 0, "bits": [10], "attributes": {}},
            "pad_to_consumer": {"hide_name": 0, "bits": [2], "attributes": {}},
        },
    })
}

fn ne_identity_design(endpoint_bel: &str) -> Value {
    let mut module = ne_input_design(Some("X19Y12_SLICE4"), Some("IOB_INPUT"), 0, None, None);
    module["cells"]["pad_iob"]["attributes"]["NEXTPNR_BEL"] = json!(endpoint_bel);
    let identity = &mut module["cells"]["consumer"];
    identity["attributes"]["AGRV2K_PAD_INPUT_IDENTITY"] = json!(bin(1, 32));
    identity["connections"]["F"] = json!([3]);
    let mut fabric = ne_slice(None, None, 4);
    fabric["connections"] = json!({"I": [3, "x", "x", "x"], "F": [], "Q": []});
    module["cells"]["fabric"] = fabric;
    module["netnames"]["identity_to_fabric"] =
        json!({"hide_name": 0, "bits": [3], "attributes": {}});
    module
}

fn validate(module: &Value) -> anyhow::Result<BTreeMap<String, (String, Vec<String>)>> {
    Ok(validate_module_native_endpoints(module, &data(), None)?
        .into_iter()
        .map(|(name, r)| (name, (r.mode, r.fixed_endpoints)))
        .collect())
}

fn endpoints_of(module: &Value, cell: &str) -> Vec<String> {
    validate(module).unwrap()[cell].1.clone()
}

/// From test_native_endpoint_legality.py::test_strict_validator_accepts_characterized_physical_ipad_identity
#[test]
fn characterized_physical_ipad_identity_is_accepted() {
    for bel in ["X20Y13_IPAD1", "X19Y13_IPAD1", "X0Y4_IPAD0"] {
        assert_eq!(
            endpoints_of(&ne_identity_design(bel), "consumer"),
            ["pad_iob"]
        );
    }
}

/// From test_native_endpoint_legality.py::test_strict_validator_rejects_uncharacterized_physical_ipad
#[test]
fn uncharacterized_physical_ipad_is_refused() {
    for bel in ["X20Y13_IPAD0", "X19Y13_IPAD3", "X22Y2_IPAD3"] {
        assert_err(
            validate(&ne_identity_design(bel)),
            "unqualified fixed input",
        );
    }
}

/// From test_native_endpoint_legality.py::test_characterized_ipad_does_not_bypass_identity_shape
#[test]
fn characterized_ipad_does_not_bypass_the_identity_shape() {
    let mut module = ne_identity_design("X20Y13_IPAD1");
    module["cells"]["consumer"]["parameters"]["INIT"] = json!(bin(0x5555, 16));
    assert_err(validate(&module), "exact INIT");
}

struct TempChipdb(PathBuf);

impl TempChipdb {
    fn new(tag: &str, files: &[(&str, &str)]) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "parity-logic-io-logic-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        TempChipdb(dir)
    }

    fn input_bels(&self) -> anyhow::Result<HashSet<String>> {
        let data = Data::new(DATA, Some(self.0.to_str().unwrap()));
        qualified_input_endpoint_bels(&data, None)
    }
}

impl Drop for TempChipdb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const EMPTY_RRG: &str = "src_x,src_y,src_res,dst_x,dst_y,dst_res\n";

/// From test_native_endpoint_legality.py::test_characterized_ipad_requires_unique_matching_bond
#[test]
fn characterized_ipad_requires_one_matching_bond() {
    let bonds = [
        "",
        "PIN_10,19,13,1,TOP\n",
        "PIN_10,20,13,9,TOP\n",
        "PIN_10,20,13,invalid,TOP\n",
        "PIN_10,20,13,1,TOP\nPIN_10,20,13,1,TOP\n",
    ];
    for (i, bond) in bonds.iter().enumerate() {
        let bondmap = format!("pin,x,y,z,edge\n{bond}");
        let db = TempChipdb::new(
            &format!("bond{i}"),
            &[
                ("rrg_edges_full.csv", EMPTY_RRG),
                ("physical_iob_L48.csv", "x,y,z\n"),
                ("bondmap_L48.csv", &bondmap),
                (
                    "pad_input_L48.csv",
                    "pad_x,pad_y,verified_pin\n20,13,PIN_10\n",
                ),
            ],
        );
        assert_err(db.input_bels(), "bond");
    }
}

/// From test_native_endpoint_legality.py::test_characterized_ipad_allows_multiple_paths_for_same_bond
#[test]
fn characterized_ipad_allows_several_paths_for_one_bond() {
    let db = TempChipdb::new(
        "multipath",
        &[
            ("rrg_edges_full.csv", EMPTY_RRG),
            ("physical_iob_L48.csv", "x,y,z\n"),
            ("bondmap_L48.csv", "pin,x,y,z,edge\nPIN_10,20,13,1,TOP\n"),
            (
                "pad_input_L48.csv",
                "pad_x,pad_y,verified_pin,inputmux,dst_rmux\n20,13,PIN_10,2,20\n20,13,PIN_10,2,15\n",
            ),
        ],
    );
    assert_eq!(
        db.input_bels().unwrap(),
        HashSet::from(["X20Y13_IPAD1".to_string()])
    );
}

/// From test_native_endpoint_legality.py::test_strict_validator_accepts_one_or_more_genuine_fixed_iob_outputs
#[test]
fn one_or_more_genuine_fixed_iob_outputs_are_accepted() {
    let one = ne_design(Some("X19Y12_SLICE8"), Some("IOB_OUTPUT"), None);
    assert_eq!(endpoints_of(&one, "driver"), ["pad_iob"]);
    let second = Iob {
        name: "second_pad",
        bel: "X18Y13_OPAD0",
        ..Iob::output()
    };
    let many = ne_design(
        Some("X19Y12_SLICE8"),
        Some("IOB_OUTPUT"),
        Some(vec![Iob::output().cell(), second.cell()]),
    );
    assert_eq!(endpoints_of(&many, "driver"), ["pad_iob", "second_pad"]);
}

fn registered_feedback(mode: &str) -> Value {
    let mut module = ne_design(Some("X19Y12_SLICE8"), Some(mode), None);
    let driver = &mut module["cells"]["driver"];
    driver["parameters"]["FF_USED"] = json!(bin(1, 32));
    driver["connections"] = json!({"I": [2, "x", "x", "x"], "F": [], "Q": [2]});
    module
}

/// From test_native_endpoint_legality.py::test_strict_validator_accepts_registered_output_with_q_feedback
#[test]
fn registered_output_with_q_feedback_is_accepted() {
    let result = validate(&registered_feedback("IOB_OUTPUT")).unwrap();
    assert_eq!(
        result["driver"],
        ("IOB_OUTPUT".to_string(), vec!["pad_iob".to_string()])
    );
}

/// From test_native_endpoint_legality.py::test_strict_validator_does_not_infer_iob_input_from_self_driven_feedback
#[test]
fn self_driven_feedback_is_not_an_iob_input() {
    assert_err(
        validate(&registered_feedback("IOB_INPUT")),
        "one or more genuine fixed GENERIC_IOB.O",
    );
}

/// From test_native_endpoint_legality.py::test_strict_validator_rejects_untrusted_feedback_port_directions
#[test]
fn untrusted_feedback_port_directions_are_refused() {
    let cases = [
        Some(json!({"I": "output", "F": "output", "Q": "input"})),
        Some(json!({"I": "input", "F": "output"})),
        Some(json!({"I": "input", "F": "output", "Q": null})),
        Some(json!({"I": "input", "F": "output", "Q": "unknown"})),
        None,
    ];
    for directions in cases {
        let mut module = registered_feedback("IOB_OUTPUT");
        let driver = &mut module["cells"]["driver"];
        match directions {
            Some(d) => driver["port_directions"] = d,
            None => {
                driver.as_object_mut().unwrap().remove("port_directions");
            }
        }
        assert_err(validate(&module), "direction");
    }
}

/// From test_native_endpoint_legality.py::test_strict_validator_accepts_genuine_fixed_generic_iob_input
#[test]
fn genuine_fixed_generic_iob_input_is_accepted() {
    let module = ne_input_design(Some("X19Y12_SLICE4"), Some("IOB_INPUT"), 0, None, None);
    assert_eq!(endpoints_of(&module, "consumer"), ["pad_iob"]);
}

/// From test_native_endpoint_legality.py::test_strict_validator_accepts_exact_pad_identity_shape
#[test]
fn exact_pad_identity_shape_is_accepted() {
    let result = validate(&ne_identity_design("X19Y13_IO22")).unwrap();
    assert_eq!(
        result["consumer"],
        ("IOB_INPUT".to_string(), vec!["pad_iob".to_string()])
    );
}

/// From test_native_endpoint_legality.py::test_strict_validator_rejects_forged_pad_identity_shape
/// (and the validator half of test_cpp_and_python_reject_same_serialized_identity_forgery)
#[test]
fn forged_pad_identity_shapes_are_refused() {
    let cases = [
        ("marker", "marker is not numeric 1"),
        ("init_missing", "exact INIT=0xAAAA"),
        ("init", "exact INIT=0xAAAA"),
        ("k", "exact K=4"),
        ("ff_missing", "explicit FF_USED=0"),
        ("ff", "explicit FF_USED=0"),
        ("i1", r"I\[1:3\] disconnected"),
        ("f", "one live F output"),
        ("q", "Q disconnected"),
        ("extra_port", "unexpected live port"),
        ("endpoint_count", "exactly one fixed GENERIC_IOB.O"),
        ("f_consumer", "ordinary fabric consumer"),
        ("mixed_f_consumer", "only ordinary fabric consumers"),
        ("pinpacked", "special attribute"),
        ("sync", "cannot claim a synchronizer root"),
        ("direct_d", "special attribute"),
        ("route_through", "special attribute"),
        ("carry", "dedicated carry ports"),
        ("cluster", "special attribute"),
        ("register_mode", "REGISTER_INPUT_MODE=NONE"),
    ];
    for (case, reason) in cases {
        let mut module = ne_identity_design("X19Y13_IO22");
        let net = |bit: i64| json!({"hide_name": 0, "bits": [bit], "attributes": {}});
        match case {
            "endpoint_count" => {
                let (name, cell) = Iob {
                    name: "second_pad",
                    bel: "X19Y13_IO23",
                    pad_bit: 11,
                    ..Iob::input()
                }
                .cell();
                module["cells"][name] = cell;
            }
            "f_consumer" => {
                module["cells"].as_object_mut().unwrap().remove("fabric");
            }
            "mixed_f_consumer" => {
                module["cells"]["hard_sink"] = json!({
                    "hide_name": 0, "type": "MCU_DOUT", "parameters": {}, "attributes": {},
                    "port_directions": {"DIN": "input"}, "connections": {"DIN": [3]},
                });
            }
            "q" => module["netnames"]["forged_q"] = net(7),
            "extra_port" => module["netnames"]["forged_clk"] = net(8),
            _ => {}
        }
        let identity = &mut module["cells"]["consumer"];
        match case {
            "marker" => identity["attributes"]["AGRV2K_PAD_INPUT_IDENTITY"] = json!(bin(2, 32)),
            "init_missing" => {
                identity["parameters"]
                    .as_object_mut()
                    .unwrap()
                    .remove("INIT");
            }
            "init" => identity["parameters"]["INIT"] = json!(bin(0x5555, 16)),
            "k" => identity["parameters"]["K"] = json!(bin(3, 32)),
            "ff_missing" => {
                identity["parameters"]
                    .as_object_mut()
                    .unwrap()
                    .remove("FF_USED");
            }
            "ff" => identity["parameters"]["FF_USED"] = json!(bin(1, 32)),
            "i1" => identity["connections"]["I"][1] = json!(3),
            "f" => identity["connections"]["F"] = json!([]),
            "q" => identity["connections"]["Q"] = json!([7]),
            "extra_port" => {
                identity["port_directions"]["CLK"] = json!("input");
                identity["connections"]["CLK"] = json!([8]);
            }
            "pinpacked" => identity["attributes"]["AGRV2K_IO_PINPACKED"] = json!(bin(1, 32)),
            "sync" => identity["attributes"]["agrv2k_pad_sync_stage"] = json!("stage1"),
            "direct_d" => identity["attributes"]["agrv2k_direct_d_feedback"] = json!(bin(1, 32)),
            "route_through" => identity["attributes"]["AGRV2K_ROUTE_THROUGH"] = json!(bin(1, 32)),
            "carry" => {
                identity["port_directions"]["CIN"] = json!("input");
                identity["connections"]["CIN"] = json!([]);
            }
            "cluster" => identity["attributes"]["NEXTPNR_CLUSTER"] = json!("forged_cluster"),
            "register_mode" => {
                identity["attributes"]["AGRV2K_REGISTER_INPUT_MODE"] = json!("DIRECT_D_I3")
            }
            _ => {}
        }
        let result = validate(&module);
        assert!(result.is_err(), "case {case} was accepted");
        assert_err(result, reason);
    }
}

/// From test_native_endpoint_legality.py::test_strict_validator_rejects_forged_native_input_shapes
#[test]
fn forged_native_input_shapes_are_refused() {
    type Case<'a> = (&'a str, Endpoint, i64, Option<&'a str>, &'a str);
    let cases: Vec<Case> = vec![
        (
            "zero",
            Some(None),
            0,
            None,
            "one or more genuine fixed GENERIC_IOB.O",
        ),
        ("registered", None, 1, None, "requires explicit FF_USED=0"),
        (
            "bad_bel",
            Some(Some(
                Iob {
                    bel: "X99Y99_IO999",
                    ..Iob::input()
                }
                .cell(),
            )),
            0,
            None,
            "malformed or unqualified fixed input NEXTPNR_BEL",
        ),
        (
            "wrong_port",
            Some(Some(
                Iob {
                    port: "I",
                    direction: "input",
                    ..Iob::input()
                }
                .cell(),
            )),
            0,
            None,
            "requires one or more genuine fixed GENERIC_IOB.O endpoints",
        ),
        (
            "wrong_direction",
            Some(Some(
                Iob {
                    direction: "input",
                    ..Iob::input()
                }
                .cell(),
            )),
            0,
            None,
            "port O is not declared output",
        ),
        (
            "wrong_type",
            Some(Some(
                Iob {
                    cell_type: "FORGED_IO",
                    ..Iob::input()
                }
                .cell(),
            )),
            0,
            None,
            "not GENERIC_IOB",
        ),
        (
            "identity",
            None,
            0,
            Some("AGRV2K_PAD_INPUT_IDENTITY"),
            "pad identity requires one live F output",
        ),
        (
            "synchronizer",
            None,
            0,
            Some("agrv2k_pad_sync_stage"),
            "cannot claim a synchronizer",
        ),
    ];
    for (name, endpoint, ff_used, special, reason) in cases {
        let module = ne_input_design(
            Some("X19Y12_SLICE4"),
            Some("IOB_INPUT"),
            ff_used,
            endpoint,
            special,
        );
        assert_err(validate(&module), reason);
        if name == "registered" {
            assert_err(
                core_prepare(&module, &CellMap::default(), &Options::new()),
                reason,
            );
        }
    }
}

/// From test_native_endpoint_legality.py::test_strict_native_input_rejects_mixed_fixed_output_endpoint
#[test]
fn native_input_cannot_also_claim_a_fixed_output() {
    let mut module = ne_input_design(Some("X19Y12_SLICE4"), Some("IOB_INPUT"), 0, None, None);
    module["cells"]["consumer"]["connections"]["F"] = json!([3]);
    let (name, cell) = Iob {
        name: "output_pad",
        bit: 3,
        ..Iob::output()
    }
    .cell();
    module["cells"][name] = cell;
    assert_err(validate(&module), "cannot also claim a GENERIC_IOB.I");
}

/// From test_native_endpoint_legality.py::test_strict_validator_rejects_forged_direct_emission_shapes
#[test]
fn forged_direct_emission_shapes_are_refused() {
    type Case<'a> = (&'a str, &'a str, Vec<(String, Value)>, &'a str, &'a str);
    let cases: Vec<Case> = vec![
        (
            "unknown",
            "FORGED",
            vec![Iob::output().cell()],
            "X19Y12_SLICE8",
            "unknown protocol token",
        ),
        (
            "malformed",
            "MALFORMED",
            vec![Iob::output().cell()],
            "X19Y12_SLICE8",
            "fail-closed",
        ),
        (
            "none_shape",
            "NONE",
            vec![Iob::output().cell()],
            "X19Y12_SLICE8",
            "inactive attribute",
        ),
        (
            "zero",
            "IOB_OUTPUT",
            vec![],
            "X19Y12_SLICE8",
            "one or more genuine",
        ),
        (
            "bad_slice_bel",
            "IOB_OUTPUT",
            vec![Iob::output().cell()],
            "FORGED",
            "placed slice NEXTPNR_BEL",
        ),
        (
            "bad_iob_bel",
            "IOB_OUTPUT",
            vec![
                Iob {
                    bel: "X99Y99_OPAD0",
                    ..Iob::output()
                }
                .cell(),
            ],
            "X19Y12_SLICE8",
            "malformed or unqualified fixed output NEXTPNR_BEL",
        ),
        (
            "wrong_port",
            "IOB_OUTPUT",
            vec![
                Iob {
                    port: "O",
                    direction: "output",
                    ..Iob::output()
                }
                .cell(),
            ],
            "X19Y12_SLICE8",
            "malformed mixed output endpoint claim",
        ),
        (
            "wrong_direction",
            "IOB_OUTPUT",
            vec![
                Iob {
                    direction: "output",
                    ..Iob::output()
                }
                .cell(),
            ],
            "X19Y12_SLICE8",
            "port I is not declared input",
        ),
        (
            "wrong_type",
            "IOB_OUTPUT",
            vec![
                Iob {
                    cell_type: "FORGED_IO",
                    ..Iob::output()
                }
                .cell(),
            ],
            "X19Y12_SLICE8",
            "not GENERIC_IOB",
        ),
    ];
    for (name, mode, endpoints, driver_bel, reason) in cases {
        let module = ne_design(Some(driver_bel), Some(mode), Some(endpoints));
        assert_err(validate(&module), reason);
        if name == "unknown" {
            assert_err(
                core_prepare(&module, &CellMap::default(), &Options::new()),
                reason,
            );
        }
    }
}

/// From test_native_endpoint_legality.py::test_legacy_attr_absent_routed_corpus_remains_accepted
/// (no retained routed corpus ships with the crate; a module without the attribute
/// yields no requirement and reads no table)
#[test]
fn attribute_absent_module_has_no_native_endpoint_requirement() {
    let mut module = ne_design(Some("X19Y12_SLICE8"), None, None);
    module["cells"]["driver"]["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("AGRV2K_NATIVE_ENDPOINT_MODE");
    let empty = Data::new("/nonexistent", Some("/nonexistent"));
    assert!(
        validate_module_native_endpoints(&module, &empty, None)
            .unwrap()
            .is_empty()
    );
}

// ---------------------------------------------------------------------------
// test_native_endpoint_legality.py: compiled runs through the Rust place-and-route
// on a strict device database emitted once per test binary. The Rust run has no
// `--no-route`, so the Python `--no-route` cases run the full flow and assert
// the same placement outcome.

use std::sync::OnceLock;
use weird_agrv2k::env::Env;
use weird_agrv2k::pnr::{PnrOptions, run_captured};

const STRICT_ENV: [&str; 6] = [
    "AGRV2K_CONDUCTION_GATE",
    "AGRV2K_HW_CARRY",
    "AGRV2K_LEDPADS",
    "AGRV2K_STRICT_GATE",
    "AGRV2K_XBAR_CONDUCT",
    "AGRV2K_CLEAN_SEL_GATE",
];

fn scratch_root() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity-logic-io-logic")
}

/// The `strict` profile of `devdb_fixtures.py`, emitted by the Rust emitter.
fn strict_devdb() -> &'static Path {
    static DEVDB: OnceLock<PathBuf> = OnceLock::new();
    DEVDB.get_or_init(|| {
        let out = scratch_root().join("strict");
        let _ = std::fs::remove_dir_all(&out);
        let chipdb = Path::new(DATA).join("chipdb");
        let mut opts = Options::new();
        for key in STRICT_ENV {
            opts.set(key, "1");
        }
        opts.set("AGRV2K_DATA", chipdb.to_string_lossy().into_owned());
        weird_agrv2k::emit::emit(opts, Path::new(DATA), &out).unwrap();
        for asset in weird_agrv2k::emit::meta::RUNTIME_ASSETS {
            let src = chipdb.join(asset);
            if src.exists() {
                std::fs::copy(&src, out.join(asset)).unwrap();
            }
        }
        out
    })
}

/// `dev_belpins.csv` as `(bel, pin) -> wire` and `dev_pips.csv` as `(src, dst)`.
struct Graph {
    belpins: BTreeMap<(String, String), String>,
    pips: Vec<(String, String)>,
}

impl Graph {
    fn load(dir: &Path) -> Graph {
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        let belpins = csv_records(&read("dev_belpins.csv"))
            .map(|r| ((r[0].clone(), r[1].clone()), r[2].clone()))
            .collect();
        let pips = csv_records(&read("dev_pips.csv"))
            .map(|r| (r[2].clone(), r[3].clone()))
            .collect();
        Graph { belpins, pips }
    }

    fn strict() -> &'static Graph {
        static GRAPH: OnceLock<Graph> = OnceLock::new();
        GRAPH.get_or_init(|| Graph::load(strict_devdb()))
    }

    fn wire(&self, bel: &str, pin: &str) -> &str {
        self.belpins
            .get(&(bel.to_string(), pin.to_string()))
            .unwrap_or_else(|| panic!("no belpin {bel}.{pin}"))
    }

    /// Wires reachable downhill from `source`.
    fn downhill(&self, source: &str) -> HashSet<String> {
        let mut next: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (src, dst) in &self.pips {
            next.entry(src).or_default().push(dst);
        }
        let mut seen = HashSet::from([source.to_string()]);
        let mut queue = std::collections::VecDeque::from([source.to_string()]);
        while let Some(wire) = queue.pop_front() {
            for &following in next.get(wire.as_str()).into_iter().flatten() {
                if seen.insert(following.to_string()) {
                    queue.push_back(following.to_string());
                }
            }
        }
        seen
    }

    /// `_output_reaches`: the slice's F reaches the endpoint's I.
    fn output_reaches(&self, bel: &str, endpoint: &str) -> bool {
        self.downhill(self.wire(bel, "F"))
            .contains(self.wire(endpoint, "I"))
    }

    /// `_input_reaches`: the endpoint pin reaches the slice pin.
    fn input_reaches(&self, bel: &str, endpoint: &str, pin: &str, endpoint_pin: &str) -> bool {
        self.downhill(self.wire(endpoint, endpoint_pin))
            .contains(self.wire(bel, pin))
    }

    /// `_input_reachable_bels`.
    fn input_reachable_bels(&self, endpoint: &str) -> BTreeSet<String> {
        let reachable = self.downhill(self.wire(endpoint, "O"));
        let slice = Regex::new(r"^X\d+Y\d+_SLICE\d+$").unwrap();
        self.belpins
            .iter()
            .filter(|((bel, pin), wire)| {
                pin == "I[0]" && slice.is_match(bel) && reachable.contains(*wire)
            })
            .map(|((bel, _), _)| bel.clone())
            .collect()
    }
}

fn csv_records(text: &str) -> impl Iterator<Item = Vec<String>> {
    weird_agrv2k::csv::parse_records(text)
        .into_iter()
        .skip(1)
        .filter(|r| !r.is_empty())
}

struct Run {
    returncode: i32,
    log: String,
    output: Option<Value>,
}

impl Run {
    fn cell(&self, name: &str) -> &Value {
        &self.output.as_ref().expect("no routed output")["modules"]["top"]["cells"][name]
    }

    fn identities(&self) -> Vec<&Value> {
        self.output.as_ref().expect("no routed output")["modules"]["top"]["cells"]
            .as_object()
            .unwrap()
            .values()
            .filter(|c| attrs_of(c).contains_key("AGRV2K_PAD_INPUT_IDENTITY"))
            .collect()
    }

    #[track_caller]
    fn ok(&self) -> &Self {
        assert_eq!(self.returncode, 0, "{}", self.log);
        self
    }

    #[track_caller]
    fn failed(&self) -> &Self {
        assert_ne!(self.returncode, 0, "{}", self.log);
        self
    }

    #[track_caller]
    fn has(&self, text: &str) -> &Self {
        assert!(self.log.contains(text), "log lacks {text:?}:\n{}", self.log);
        self
    }

    #[track_caller]
    fn lacks(&self, text: &str) -> &Self {
        assert!(!self.log.contains(text), "log has {text:?}:\n{}", self.log);
        self
    }
}

fn attrs_of(cell: &Value) -> &serde_json::Map<String, Value> {
    cell["attributes"].as_object().unwrap()
}

fn bel_of(cell: &Value) -> String {
    cell["attributes"]["NEXTPNR_BEL"]
        .as_str()
        .unwrap()
        .to_string()
}

#[derive(Clone)]
struct Flow<'a> {
    pack_only: bool,
    seed: Option<u64>,
    condplace: bool,
    pinpack: bool,
    env: &'a [(&'a str, &'a str)],
    devdb: Option<&'a Path>,
}

impl Default for Flow<'_> {
    fn default() -> Self {
        Flow {
            pack_only: false,
            seed: None,
            condplace: true,
            pinpack: true,
            env: &[],
            devdb: None,
        }
    }
}

/// `_run`: one place-and-route of `module` as the top of a design.
fn pnr(name: &str, module: &Value, flow: Flow) -> Run {
    let devdb = flow.devdb.unwrap_or_else(|| strict_devdb());
    let dir = scratch_root().join("runs");
    std::fs::create_dir_all(&dir).unwrap();
    let json = dir.join(format!("{name}.json"));
    let write = dir.join(format!("{name}_out.json"));
    let _ = std::fs::remove_file(&write);
    let design = json!({"creator": "parity", "modules": {"top": module}});
    std::fs::write(&json, serde_json::to_vec_pretty(&design).unwrap()).unwrap();
    let mut vars: Vec<(String, String)> = Vec::new();
    if flow.pinpack {
        vars.push(("AGRV2K_IO_PINPACK".into(), "1".into()));
    }
    if flow.condplace {
        vars.push(("AGRV2K_CONDPLACE".into(), "1".into()));
    }
    for (k, v) in flow.env {
        vars.push((k.to_string(), v.to_string()));
    }
    let opts = PnrOptions {
        uarch_args: vec![("chipdb".into(), devdb.to_string_lossy().into_owned())],
        json: json.clone(),
        write: Some(write.clone()),
        seed: flow.seed,
        placer: (!flow.pack_only).then(|| "heap".to_string()),
        router: (!flow.pack_only).then(|| "router2".to_string()),
        pack_only: flow.pack_only,
        ..PnrOptions::default()
    };
    let run = run_captured(&opts, Env::from_vars(vars.clone()));
    let mut output: Option<Value> = std::fs::read(&write)
        .ok()
        .map(|raw| serde_json::from_slice(&raw).unwrap());
    // nextpnr writes the packed netlist after `--pack-only`; the Rust driver
    // stops before writing, so take the packed design from a second run.
    if flow.pack_only && run.returncode == 0 {
        let (arch, _) = weird_agrv2k::pnr::run(&opts, Env::from_vars(vars)).unwrap();
        let text = weird_agrv2k::json::write_json(&arch.ctx, &Default::default());
        output = Some(serde_json::from_str(&text).unwrap());
    }
    let _ = std::fs::remove_file(&json);
    let _ = std::fs::remove_file(&write);
    Run {
        returncode: run.returncode,
        log: run.log,
        output,
    }
}

fn pack_only() -> Flow<'static> {
    Flow {
        pack_only: true,
        ..Flow::default()
    }
}

/// `_shared_input_design`.
fn shared_input_design(occupant_bels: &[String], congestion: bool) -> Value {
    let mut consumer = ne_slice(None, None, 6);
    consumer["parameters"]["INIT"] = json!(bin(0x6666, 16));
    consumer["connections"] = json!({"I": [2, 4, "x", "x"], "F": [], "Q": []});
    let mut cells = serde_json::Map::new();
    cells.insert("consumer".into(), consumer);
    cells.insert(
        "pad_a".into(),
        Iob {
            name: "pad_a",
            ..Iob::input()
        }
        .cell()
        .1,
    );
    cells.insert(
        "pad_b".into(),
        Iob {
            name: "pad_b",
            bel: "X19Y13_IO23",
            bit: 4,
            pad_bit: 11,
            ..Iob::input()
        }
        .cell()
        .1,
    );
    for (index, bel) in occupant_bels.iter().enumerate() {
        cells.insert(
            format!("occupied_{index}"),
            occupant(bel, 30 + index as i64),
        );
    }
    let net = |bit: i64| json!({"hide_name": 0, "bits": [bit], "attributes": {}});
    let mut netnames = json!({
        "pad_a": net(10), "pad_b": net(11),
        "pad_a_to_consumer": net(2), "pad_b_to_consumer": net(4),
    });
    if congestion {
        for index in 0..4 {
            let bit = 40 + index;
            let mut source = ne_slice(None, None, bit);
            source["parameters"]["INIT"] = json!(bin(0xFFFF, 16));
            source["connections"] = json!({"I": ["x", "x", "x", "x"], "F": [bit], "Q": []});
            let mut sink = ne_slice(None, None, 50 + index);
            sink["connections"] = json!({"I": [bit, "x", "x", "x"], "F": [], "Q": []});
            cells.insert(format!("traffic_source_{index}"), source);
            cells.insert(format!("traffic_sink_{index}"), sink);
            netnames[format!("traffic_{index}")] = net(bit);
        }
    }
    json!({
        "attributes": {"top": 1},
        "ports": {
            "pad_a_port": {"direction": "input", "bits": [10]},
            "pad_b_port": {"direction": "input", "bits": [11]},
        },
        "cells": cells,
        "netnames": netnames,
    })
}

/// The `occupied` slice of the Python designs.
fn occupant(bel: &str, output_bit: i64) -> Value {
    let mut occupied = ne_slice(Some(bel), None, output_bit);
    occupied["parameters"]["INIT"] = json!(bin(0, 16));
    occupied["connections"] = json!({"I": ["x", "x", "x", "x"], "F": [], "Q": []});
    occupied
}

fn with_occupant(mut module: Value, bel: &str) -> Value {
    module["cells"]["occupied"] = occupant(bel, 30);
    module
}

fn input_design(consumer_bel: Option<&str>, mode: Option<&str>) -> Value {
    ne_input_design(consumer_bel, mode, 0, None, None)
}

fn identity_design(
    identity_bel: Option<&str>,
    fabric_bel: Option<&str>,
    endpoint_bel: &str,
) -> Value {
    let mut module = ne_identity_design(endpoint_bel);
    let identity = module["cells"]["consumer"]["attributes"]
        .as_object_mut()
        .unwrap();
    match identity_bel {
        Some(bel) => {
            identity.insert("NEXTPNR_BEL".into(), json!(bel));
        }
        None => {
            identity.remove("NEXTPNR_BEL");
            identity.remove("BEL_STRENGTH");
        }
    }
    if let Some(bel) = fabric_bel {
        module["cells"]["fabric"]["attributes"]["NEXTPNR_BEL"] = json!(bel);
        module["cells"]["fabric"]["attributes"]["BEL_STRENGTH"] = json!(bin(5, 32));
    }
    module
}

fn slice_z(bel: &str) -> i64 {
    bel.rsplit_once("SLICE").unwrap().1.parse().unwrap()
}

/// From test_native_endpoint_legality.py::test_pack_only_leaves_ordinary_output_driver_unbound_and_typed
#[test]
fn pnr_pack_only_leaves_ordinary_output_driver_unbound_and_typed() {
    let run = pnr("pack_only", &ne_design(None, None, None), pack_only());
    run.ok()
        .has("for ordinary-placement legality")
        .has("CONDPLACE embedded 0 cells")
        .lacks("output-pin packed 'driver'");
    let attrs = attrs_of(run.cell("driver"));
    assert_eq!(attrs["AGRV2K_NATIVE_ENDPOINT_MODE"], "IOB_OUTPUT");
    assert!(!attrs.contains_key("NEXTPNR_BEL"));
    assert!(!attrs.contains_key("AGRV2K_IO_PINPACKED"));
}

/// From test_native_endpoint_legality.py::test_heap_owns_native_endpoint_and_occupancy_admits_an_alternate_legal_bel
#[test]
fn pnr_heap_places_native_output_and_occupancy_admits_another_bel() {
    let first = pnr("heap_first", &ne_design(None, None, None), Flow::default());
    first.ok();
    let first_bel = bel_of(first.cell("driver"));
    let second = pnr(
        "heap_occupied",
        &with_occupant(ne_design(None, None, None), &first_bel),
        Flow::default(),
    );
    second.ok();
    let second_bel = bel_of(second.cell("driver"));
    assert_ne!(first_bel, second_bel);
    let graph = Graph::strict();
    assert!(graph.output_reaches(&first_bel, "X19Y13_OPAD0"));
    assert!(graph.output_reaches(&second_bel, "X19Y13_OPAD0"));
    for run in [&first, &second] {
        run.has("CONDPLACE embedded 0 cells")
            .has("HeAP Placer Time:")
            .lacks("output-pin packed 'driver'")
            .lacks("DENSE-placed")
            .lacks("replay-bound");
    }
}

/// From test_native_endpoint_legality.py::test_normal_heap_and_router_path_reaches_mandatory_preroute_check
#[test]
fn pnr_native_output_passes_the_mandatory_preroute_check() {
    let run = pnr("heap_route", &ne_design(None, None, None), Flow::default());
    run.ok()
        .has("HeAP Placer Time:")
        .has("pre-route DRC verified 1 typed native endpoint(s)")
        .has("Running router2");
    assert_eq!(
        run.cell("driver")["attributes"]["AGRV2K_NATIVE_ENDPOINT_MODE"],
        "IOB_OUTPUT"
    );
}

/// From test_native_endpoint_legality.py::test_user_fixed_reachable_bel_is_typed_and_accepted
#[test]
fn pnr_user_fixed_reachable_output_bel_is_typed_and_accepted() {
    let run = pnr(
        "fixed_good",
        &ne_design(Some("X1Y1_SLICE0"), None, None),
        Flow::default(),
    );
    run.ok().has("for user-fixed legality");
    let driver = run.cell("driver");
    assert_eq!(bel_of(driver), "X1Y1_SLICE0");
    assert_eq!(
        driver["attributes"]["AGRV2K_NATIVE_ENDPOINT_MODE"],
        "IOB_OUTPUT"
    );
    assert!(Graph::strict().output_reaches("X1Y1_SLICE0", "X19Y13_OPAD0"));
}

/// A copy of the strict devdb without the pips leaving `bel`'s F wire
/// (`_disconnect_output_source`).
struct Disconnected(PathBuf);

impl Disconnected {
    fn new(bel: &str) -> Self {
        let source = strict_devdb();
        let dir = scratch_root().join(format!("disconnected-{bel}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wire = Graph::strict().wire(bel, "F").to_string();
        let pips = std::fs::read_to_string(source.join("dev_pips.csv")).unwrap();
        let mut lines = pips.lines();
        let mut kept = vec![lines.next().unwrap()];
        let mut removed = 0;
        for line in lines {
            if line.split(',').nth(2) == Some(wire.as_str()) {
                removed += 1;
            } else {
                kept.push(line);
            }
        }
        assert!(removed > 0);
        let n = kept.len() - 1;
        std::fs::write(dir.join("dev_pips.csv"), kept.join("\n") + "\n").unwrap();
        let n_pips = Regex::new(r"(?m)^n_pips,\d+$").unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap();
            if !path.is_file() || name == "dev_pips.csv" {
                continue;
            }
            if name == "dev_meta.csv" {
                let meta = std::fs::read_to_string(&path).unwrap();
                let meta = n_pips
                    .replace(&meta, format!("n_pips,{n}").as_str())
                    .into_owned();
                std::fs::write(dir.join(name), meta).unwrap();
            } else {
                std::fs::hard_link(&path, dir.join(name)).unwrap();
            }
        }
        assert!(!Graph::load(&dir).output_reaches(bel, "X19Y13_OPAD0"));
        Disconnected(dir)
    }
}

impl Drop for Disconnected {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// From test_native_endpoint_legality.py::test_user_fixed_unreachable_bel_is_rejected_by_placer_legality
#[test]
fn pnr_user_fixed_unreachable_output_bel_fails_placer_legality() {
    let devdb = Disconnected::new("X1Y1_SLICE8");
    let run = pnr(
        "fixed_bad",
        &ne_design(Some("X1Y1_SLICE8"), None, None),
        Flow {
            devdb: Some(&devdb.0),
            ..Flow::default()
        },
    );
    run.failed()
        .has("cannot conduct fixed output net 'driver_to_pad' to 'pad_iob'")
        .has("post-placement validity check failed");
}

/// From test_native_endpoint_legality.py::test_pack_only_leaves_direct_combinational_input_consumer_unbound_and_typed
#[test]
fn pnr_pack_only_defers_a_direct_input_consumer() {
    let run = pnr("input_pack_only", &input_design(None, None), pack_only());
    run.ok()
        .has("for ordinary-placement legality")
        .has("retained 0 exact consumer(s) and deferred 1 native consumer(s)")
        .lacks("input-pin packed pad 'pad_iob' consumer 'consumer'");
    let attrs = attrs_of(run.cell("consumer"));
    assert_eq!(attrs["AGRV2K_NATIVE_ENDPOINT_MODE"], "IOB_INPUT");
    assert!(!attrs.contains_key("NEXTPNR_BEL"));
    assert!(!attrs.contains_key("AGRV2K_IO_PINPACKED"));
}

fn binary_param(cell: &Value, name: &str) -> i64 {
    i64::from_str_radix(cell["parameters"][name].as_str().unwrap(), 2).unwrap()
}

/// From test_native_endpoint_legality.py::test_pack_only_defers_only_exact_generated_pad_identities
#[test]
fn pnr_pack_only_defers_exactly_the_generated_pad_identities() {
    let run = pnr(
        "identity_pack_only",
        &shared_input_design(&[], false),
        pack_only(),
    );
    run.ok()
        .has("isolated 2 physical-pad inputs from shared LUT 'consumer'")
        .has("retained 0 exact consumer(s) and deferred 2 native consumer(s)");
    assert_eq!(run.log.matches("pad-isolation consumer").count(), 2);
    let module = &run.output.as_ref().unwrap()["modules"]["top"];
    let live: HashSet<i64> = module["netnames"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|n| {
            n["bits"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_i64)
        })
        .collect();
    let identities = run.identities();
    assert_eq!(identities.len(), 2);
    for identity in identities {
        let attrs = attrs_of(identity);
        assert_eq!(attrs["AGRV2K_NATIVE_ENDPOINT_MODE"], "IOB_INPUT");
        assert!(!attrs.contains_key("NEXTPNR_BEL"));
        assert!(!attrs.contains_key("AGRV2K_IO_PINPACKED"));
        assert_eq!(binary_param(identity, "INIT"), 0xAAAA);
        assert_eq!(binary_param(identity, "FF_USED"), 0);
        assert_eq!(binary_param(identity, "K"), 4);
        let inputs = identity["connections"]["I"].as_array().unwrap();
        assert_eq!(inputs.len(), 4);
        assert!(inputs[0].is_i64());
        assert!(
            inputs[1..]
                .iter()
                .filter_map(Value::as_i64)
                .all(|b| !live.contains(&b))
        );
        assert_eq!(identity["connections"]["F"].as_array().unwrap().len(), 1);
        assert!(
            identity["connections"]
                .get("Q")
                .is_none_or(|q| q.as_array().unwrap().is_empty())
        );
    }
    let consumer = run.cell("consumer");
    assert_eq!(binary_param(consumer, "INIT"), 0x6666);
    assert!(!attrs_of(consumer).contains_key("AGRV2K_PAD_INPUT_IDENTITY"));
    assert!(!attrs_of(consumer).contains_key("AGRV2K_NATIVE_ENDPOINT_MODE"));
}

fn check_identity_bels(run: &Run) -> BTreeSet<String> {
    let identities = run.identities();
    assert_eq!(identities.len(), 2);
    let bels: BTreeSet<String> = identities.iter().map(|c| bel_of(c)).collect();
    assert_eq!(bels.len(), 2);
    for bel in &bels {
        let z = slice_z(bel);
        assert!(z != 0 && z % 2 == 0, "{bel}");
        assert_ne!(bel, "X1Y4_SLICE4");
    }
    bels
}

/// From test_native_endpoint_legality.py::test_heap_places_and_router2_routes_generated_pad_identities
#[test]
fn pnr_generated_pad_identities_place_and_route() {
    let run = pnr(
        "identity_heap_route",
        &shared_input_design(&[], false),
        Flow::default(),
    );
    run.ok()
        .has("HeAP Placer Time:")
        .has("pre-route DRC verified 2 typed native endpoint(s)")
        .has("Running router2");
    check_identity_bels(&run);
    let cells = run.output.as_ref().unwrap()["modules"]["top"]["cells"]
        .as_object()
        .unwrap();
    for identity in run.identities() {
        let input_bit = &identity["connections"]["I"][0];
        let endpoint = cells
            .values()
            .find(|c| c["type"] == "GENERIC_IOB" && c["connections"]["O"] == json!([input_bit]))
            .map(bel_of)
            .unwrap();
        assert!(Graph::strict().input_reaches(&bel_of(identity), &endpoint, "I[0]", "O"));
    }
}

/// From test_native_endpoint_legality.py::test_generated_identity_occupancy_uses_alternate_native_bels
#[test]
fn pnr_occupied_identity_bels_move_to_alternates() {
    let first = pnr(
        "identity_first",
        &shared_input_design(&[], false),
        Flow::default(),
    );
    first.ok();
    let first_bels: Vec<String> = check_identity_bels(&first).into_iter().collect();
    let second = pnr(
        "identity_occupied",
        &shared_input_design(&first_bels, false),
        Flow::default(),
    );
    second.ok();
    let second_bels = check_identity_bels(&second);
    assert!(first_bels.iter().all(|b| !second_bels.contains(b)));
}

/// From test_native_endpoint_legality.py::test_generated_identities_route_with_concurrent_ordinary_traffic
#[test]
fn pnr_generated_identities_route_beside_ordinary_traffic() {
    for seed in [1, 2, 3, 4, 7, 11, 19, 31] {
        let run = pnr(
            &format!("identity_congestion_seed_{seed}"),
            &shared_input_design(&[], true),
            Flow {
                seed: Some(seed),
                ..Flow::default()
            },
        );
        run.ok()
            .has("pre-route DRC verified 2 typed native endpoint(s)")
            .has("Running router2");
        check_identity_bels(&run);
    }
}

fn no_fit_identity_design() -> Value {
    let admissible: Vec<String> = Graph::strict()
        .input_reachable_bels("X19Y13_IO22")
        .into_iter()
        .filter(|bel| {
            let z = slice_z(bel);
            z != 0 && z % 2 == 0 && bel != "X1Y4_SLICE4"
        })
        .collect();
    assert!(!admissible.is_empty());
    let mut module = identity_design(None, None, "X19Y13_IO22");
    for (index, bel) in admissible.iter().enumerate() {
        module["cells"][format!("no_fit_{index}")] = occupant(bel, 1000 + index as i64);
    }
    module
}

fn no_fit_flow() -> Flow<'static> {
    Flow {
        condplace: false,
        pinpack: false,
        ..Flow::default()
    }
}

/// From test_native_endpoint_legality.py::test_typed_identity_fails_closed_when_every_admissible_bel_is_occupied
#[test]
fn pnr_identity_with_every_admissible_bel_occupied_fails_closed() {
    let run = pnr("identity_no_fit", &no_fit_identity_design(), no_fit_flow());
    run.failed()
        .has("Unable to find legal placement for cell 'consumer' of type 'GENERIC_SLICE' after 10001 attempts")
        .lacks("Running router2");
    assert!(run.output.is_none());
}

/// From test_native_endpoint_legality.py::test_generated_identity_preserves_forced_input_diagnostic_fallback
#[test]
fn pnr_forced_input_slice_keeps_the_legacy_pinpack_fallback() {
    let run = pnr(
        "identity_forced_slice",
        &shared_input_design(&[], false),
        Flow {
            env: &[("AGRV2K_INPUT_SLICE", "4")],
            ..pack_only()
        },
    );
    run.ok()
        .has("deferred 0 native consumer(s)")
        .lacks("pad-isolation consumer")
        .has("-> X19Y12_SLICE4");
    assert_eq!(run.log.matches("input-pin packed pad").count(), 1);
    let identities = run.identities();
    assert_eq!(identities.len(), 2);
    let mut retained = 0;
    for identity in identities {
        let attrs = attrs_of(identity);
        assert!(!attrs.contains_key("AGRV2K_NATIVE_ENDPOINT_MODE"));
        if let Some(packed) = attrs.get("AGRV2K_IO_PINPACKED") {
            retained += 1;
            assert_eq!(packed, &json!(bin(1, 32)));
        }
    }
    assert_eq!(retained, 1);
}

/// From test_native_endpoint_legality.py::test_heap_owns_native_input_and_occupancy_admits_alternate_reachable_bel
#[test]
fn pnr_heap_places_native_input_and_occupancy_admits_another_bel() {
    let first = pnr(
        "input_heap_first",
        &input_design(None, None),
        Flow::default(),
    );
    first.ok();
    let first_bel = bel_of(first.cell("consumer"));
    let second = pnr(
        "input_heap_occupied",
        &with_occupant(input_design(None, None), &first_bel),
        Flow::default(),
    );
    second.ok();
    let second_bel = bel_of(second.cell("consumer"));
    assert_ne!(first_bel, second_bel);
    let slice = Regex::new(r"^X\d+Y\d+_SLICE\d+$").unwrap();
    for (bel, run) in [(&first_bel, &first), (&second_bel, &second)] {
        assert!(Graph::strict().input_reaches(bel, "X19Y13_IO22", "I[0]", "O"));
        assert!(slice.is_match(bel));
        let xbar = &run.cell("consumer")["attributes"]["AGRV2K_SOURCE_TYPED_XBAR"];
        assert!(xbar == "1" || xbar == "1 ", "{xbar}");
        run.has("CONDPLACE embedded 0 cells")
            .has("HeAP Placer Time:")
            .lacks("input-pin packed pad 'pad_iob' consumer 'consumer'");
    }
}

/// From test_native_endpoint_legality.py::test_normal_heap_routes_native_input_through_mandatory_preroute_check
#[test]
fn pnr_native_input_passes_the_mandatory_preroute_check() {
    let run = pnr(
        "input_heap_route",
        &input_design(None, None),
        Flow::default(),
    );
    run.ok()
        .has("HeAP Placer Time:")
        .has("pre-route DRC verified 1 typed native endpoint(s)")
        .has("Running router2");
    assert_eq!(
        run.cell("consumer")["attributes"]["AGRV2K_NATIVE_ENDPOINT_MODE"],
        "IOB_INPUT"
    );
}

/// From test_native_endpoint_legality.py::test_mixed_input_output_slice_retains_exact_input_family
#[test]
fn pnr_mixed_input_output_slice_keeps_the_exact_input_family() {
    let mut module = input_design(None, None);
    module["cells"]["consumer"]["connections"]["F"] = json!([3]);
    let (name, mut output_iob) = Iob {
        name: "mixed_output_iob",
        bit: 3,
        ..Iob::output()
    }
    .cell();
    output_iob["connections"]["PAD"] = json!([11]);
    module["cells"][name] = output_iob;
    module["ports"]["output_pad"] = json!({"direction": "output", "bits": [11]});
    module["netnames"]["output_pad"] = json!({"hide_name": 0, "bits": [11], "attributes": {}});
    let run = pnr("input_output_mixed", &module, Flow::default());
    run.ok()
        .has("input-pin packed pad 'pad_iob' consumer 'consumer'")
        .has("deferred 0 native consumer(s)");
    let attrs = attrs_of(run.cell("consumer"));
    assert_eq!(attrs["AGRV2K_NATIVE_ENDPOINT_MODE"], "IOB_OUTPUT");
    assert_eq!(attrs["AGRV2K_IO_PINPACKED"], json!(bin(1, 32)));
    assert!(attrs.contains_key("NEXTPNR_BEL"));
}

/// From test_native_endpoint_legality.py::test_user_fixed_reachable_native_input_is_typed_and_accepted
#[test]
fn pnr_user_fixed_reachable_input_bel_is_typed_and_accepted() {
    let run = pnr(
        "input_fixed_good",
        &input_design(Some("X19Y12_SLICE4"), None),
        Flow::default(),
    );
    run.ok().has("for user-fixed legality");
    let consumer = run.cell("consumer");
    assert_eq!(bel_of(consumer), "X19Y12_SLICE4");
    assert_eq!(
        consumer["attributes"]["AGRV2K_NATIVE_ENDPOINT_MODE"],
        "IOB_INPUT"
    );
    assert!(Graph::strict().input_reaches("X19Y12_SLICE4", "X19Y13_IO22", "I[0]", "O"));
}

fn no_pinpack() -> Flow<'static> {
    Flow {
        pinpack: false,
        ..Flow::default()
    }
}

/// From test_native_endpoint_legality.py::test_user_fixed_exact_identity_is_accepted_on_reachable_nonzero_even_bel
#[test]
fn pnr_user_fixed_identity_on_a_reachable_nonzero_even_bel_is_accepted() {
    let run = pnr(
        "identity_fixed_good",
        &identity_design(Some("X19Y12_SLICE4"), None, "X19Y13_IO22"),
        no_pinpack(),
    );
    run.ok();
    let identity = run.cell("consumer");
    assert_eq!(bel_of(identity), "X19Y12_SLICE4");
    assert_eq!(
        identity["attributes"]["AGRV2K_NATIVE_ENDPOINT_MODE"],
        "IOB_INPUT"
    );
}

/// From test_native_endpoint_legality.py::test_user_fixed_identity_rejects_forbidden_or_unreachable_bels
#[test]
fn pnr_user_fixed_identity_on_a_forbidden_or_unreachable_bel_is_refused() {
    let cases = [
        (
            "X19Y12_SLICE0",
            "requires a nonzero even slice",
            "X19Y13_IO22",
        ),
        (
            "X19Y12_SLICE3",
            "requires a nonzero even slice",
            "X19Y13_IO22",
        ),
        ("X1Y4_SLICE4", "other than X1Y4_SLICE4", "X19Y13_IO23"),
        ("X1Y1_SLICE2", "fixed input net", "X19Y13_IO22"),
    ];
    for (bel, reason, endpoint) in cases {
        if bel == "X1Y4_SLICE4" {
            assert!(Graph::strict().input_reaches(bel, endpoint, "I[0]", "O"));
        }
        let run = pnr(
            &format!("identity_fixed_bad_{}", bel.to_lowercase()),
            &identity_design(Some(bel), None, endpoint),
            no_pinpack(),
        );
        run.failed()
            .has(reason)
            .has("post-placement validity check failed");
    }
}

/// From test_native_endpoint_legality.py::test_user_fixed_graph_reachable_odd_input_bel_retains_legacy_reject
#[test]
fn pnr_user_fixed_odd_input_bel_keeps_the_legacy_reject() {
    assert!(Graph::strict().input_reaches("X19Y12_SLICE3", "X19Y13_IO22", "I[0]", "O"));
    let run = pnr(
        "input_fixed_odd",
        &input_design(Some("X19Y12_SLICE3"), None),
        Flow {
            env: &[("AGRV2K_SOURCE_TYPED_XBAR", "0")],
            ..Flow::default()
        },
    );
    run.failed()
        .has("ordinary cell 'consumer' at X19Y12_SLICE3 uses an unqualified odd slice")
        .has("post-placement validity check failed");
}

/// From test_native_endpoint_legality.py::test_explicit_none_with_fixed_input_shape_fails_cpp_preplacement
/// and ::test_explicit_none_with_fixed_output_shape_fails_cpp_preplacement
#[test]
fn pnr_explicit_none_on_a_fixed_endpoint_shape_fails_before_placement() {
    for (name, module, cell) in [
        (
            "input_none_shape_cpp",
            input_design(None, Some("NONE")),
            "consumer",
        ),
        (
            "none_shape_cpp",
            ne_design(None, Some("NONE"), None),
            "driver",
        ),
    ] {
        let run = pnr(
            name,
            &module,
            Flow {
                condplace: false,
                pinpack: false,
                ..pack_only()
            },
        );
        run.failed()
            .has(&format!(
                "pre-placement native-endpoint DRC rejects '{cell}'"
            ))
            .has("NONE attribute disagrees with a fixed GENERIC_IOB endpoint shape")
            .lacks("Placing design");
    }
}

/// From test_native_endpoint_legality.py::test_cpp_and_python_reject_same_serialized_identity_forgery
#[test]
fn pnr_rejects_the_same_identity_forgery_as_the_validator() {
    for (case, reason) in [
        ("marker", "marker is not numeric 1"),
        ("init", "exact INIT=0xAAAA"),
    ] {
        let mut module = identity_design(Some("X19Y12_SLICE4"), None, "X19Y13_IO22");
        let identity = &mut module["cells"]["consumer"];
        if case == "marker" {
            identity["attributes"]["AGRV2K_PAD_INPUT_IDENTITY"] = json!(bin(2, 32));
        } else {
            identity["parameters"]["INIT"] = json!(bin(0x5555, 16));
        }
        assert_err(validate(&module), reason);
        let run = pnr(&format!("identity_forged_{case}"), &module, no_pinpack());
        run.failed()
            .has(reason)
            .has("post-placement validity check failed");
    }
}
