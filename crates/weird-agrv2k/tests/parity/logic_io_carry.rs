//! Behaviour carried over from the reference engine's carry tests: `test_carry_local_inputs.py`,
//! `test_carry_routed_validation.py`, `test_carry_wide_corridor.py` and
//! `test_slice_input_mode.py`.
//!
//! The Rust validator returns only its verdict, so the Python assertions on the
//! reconstructed chains (profile names, roles, protected-edge counts) become
//! acceptance checks here.

use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use weird_agrv2k::canvas::Canvas;
use weird_agrv2k::cells::CellMap;
use weird_agrv2k::data::Data;
use weird_agrv2k::logic::carry::{self, CarryState, SliceConfig};
use weird_agrv2k::logic::carry_validate::validate_routed_carry;
use weird_agrv2k::logic::register_input::validate_module_register_inputs;
use weird_agrv2k::options::Options;
use weird_agrv2k::q32;

type Site = (i64, i64, i64);
/// Special-route lane: index, source BEL, source port, sink BEL, edges.
type Lane = (i64, String, String, String, Vec<(String, String)>);

const DEFAULT_HIGH: &str = "AGRV2K_CARRY_D_DEFAULT_HIGH";
const TOKEN: &str = "IMUX_UNSELECTED_HIGH_V1";
const A_FEEDBACK: &str = "AGRV2K_CARRY_A_Q_FEEDBACK";
const CORNER: [(i64, i64); 3] = [(20, 12), (20, 11), (20, 10)];

fn data_root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/data"))
}

fn data() -> Data {
    Data::new(data_root(), None)
}

fn tables() -> &'static (SliceConfig, CellMap) {
    static TABLES: OnceLock<(SliceConfig, CellMap)> = OnceLock::new();
    TABLES.get_or_init(|| {
        let data = data();
        (
            carry::load_slice_config(&data).unwrap(),
            CellMap::load(&data).unwrap(),
        )
    })
}

fn qualified_sites() -> HashSet<(i64, i64)> {
    carry::load_qualified_sites(&data()).unwrap()
}

/// `validate_routed_carry(module)` with its defaults: no witnessed sites, cap 9.
fn validate(module: &Value) -> anyhow::Result<()> {
    validate_routed_carry(module, &HashSet::new(), 9, &Options::new())
}

fn refusal(module: &Value) -> String {
    format!(
        "{:#}",
        validate(module).expect_err("carry validator accepted")
    )
}

#[track_caller]
fn assert_refuses(module: &Value, reason: &str) {
    let message = refusal(module);
    assert!(
        message.contains(reason),
        "expected {reason:?}, got {message:?}"
    );
}

#[track_caller]
fn assert_register_inputs_refuse(module: &Value, reason: &str) {
    let message = format!(
        "{:#}",
        validate_module_register_inputs(module).expect_err("register inputs accepted")
    );
    assert!(
        message.contains(reason),
        "expected {reason:?}, got {message:?}"
    );
}

fn binary(value: i64, width: usize) -> String {
    format!("{value:0width$b}")
}

fn bel(site: Site) -> String {
    format!("X{}Y{}_SLICE{}", site.0, site.1, site.2)
}

fn carry_route(before: Site, after: Site) -> String {
    let src = format!("X{}Y{}_CARRYOUT{:02}", before.0, before.1, before.2);
    let dst = format!("X{}Y{}_CARRYIN{:02}", after.0, after.1, after.2);
    format!("{dst};{src}.{dst};1;{src};;1")
}

fn qfb_route(site: Site) -> String {
    let (x, y, z) = site;
    let root = format!("X{x}Y{y}_OMUX{:02}", 3 * z + 2);
    let feedback = format!("X{x}Y{y}_OMUX{:02}", 3 * z + 1);
    let sink = format!("X{x}Y{y}_IMUX{:02}", 4 * z + 1);
    format!("{root};;1;{feedback};{root}.{feedback};1;{sink};{feedback}.{sink};1")
}

fn legacy_sites(count: usize, profile: u32) -> Vec<Site> {
    let result: Vec<Site> = if profile == 25 {
        (0..16)
            .map(|z| (20, 12, z))
            .chain((0..9).map(|z| (20, 11, z)))
            .collect()
    } else {
        (0..16)
            .map(|z| (20, 11, z))
            .chain((0..16).map(|z| (20, 12, z)))
            .chain([(20, 10, 0)])
            .collect()
    };
    result[..count].to_vec()
}

fn x20_downward() -> Vec<Site> {
    (0..16)
        .map(|z| (20, 12, z))
        .chain((0..16).map(|z| (20, 11, z)))
        .chain([(20, 10, 0)])
        .collect()
}

fn short(start_z: i64, members: i64, x: i64, y: i64) -> Vec<Site> {
    (start_z..start_z + members + 1)
        .map(|z| (x, y, z))
        .collect()
}

fn short_default() -> Vec<Site> {
    short(4, 3, 7, 8)
}

/// `_module`: packed chains whose cell names carry no meaning.
fn module_chains(chains: &[Vec<Site>], feedback: bool, registered: bool, prefix: &str) -> Value {
    let mut cells = Map::new();
    cells.insert(
        "unrelated_constant_driver".into(),
        json!({
            "type": "GENERIC_SLICE",
            "parameters": {"K": binary(4, 32), "FF_USED": binary(0, 32), "INIT": binary(0xFFFF, 16)},
            "attributes": {"NEXTPNR_BEL": "X1Y1_SLICE0"},
            "port_directions": {"F": "output", "I": "input"},
            "connections": {"F": [900], "I": ["0", "0", "0", "0"]},
        }),
    );
    let mut netnames = Map::new();
    netnames.insert("ordinary_d_source".into(), json!({"bits": [900]}));
    let mut next_bit: i64 = 1000;
    for (chain_index, sites) in chains.iter().enumerate() {
        let carry_bits: Vec<i64> = (next_bit..next_bit + sites.len() as i64).collect();
        next_bit += sites.len() as i64 + 100;
        cells.insert(
            format!("{prefix}_{chain_index}_alpha"),
            json!({
                "type": "GENERIC_SLICE",
                "parameters": {"K": binary(4, 32), "FF_USED": binary(0, 32), "INIT": binary(0, 16)},
                "attributes": {"NEXTPNR_BEL": bel(sites[0]), "AGRV2K_REGISTER_INPUT_MODE": "NONE"},
                "port_directions": {"COUT": "output", "Q": "output", "F": "output", "CLK": "input", "I": "input"},
                "connections": {"COUT": [carry_bits[0]], "Q": [], "F": [], "CLK": [], "I": ["0", "0", "0", "0"]},
            }),
        );
        for (index, &site) in sites.iter().enumerate().skip(1) {
            let (q_bit, f_bit, clk_bit) = (next_bit, next_bit + 1, next_bit + 2);
            next_bit += 3;
            let inputs = json!([
                next_bit,
                if feedback { q_bit } else { next_bit + 1 },
                "0",
                900
            ]);
            next_bit += 2;
            cells.insert(
                format!("{prefix}_{chain_index}_member_{index}"),
                json!({
                    "type": "GENERIC_SLICE",
                    "parameters": {
                        "K": binary(4, 32),
                        "FF_USED": binary(registered as i64, 32),
                        "INIT": binary(0x96E8, 16),
                    },
                    "attributes": {
                        "NEXTPNR_BEL": bel(site),
                        "AGRV2K_REGISTER_INPUT_MODE": if registered { "CARRY_SUM_TO_FF" } else { "NONE" },
                    },
                    "port_directions": {
                        "COUT": "output", "CIN": "input", "Q": "output",
                        "F": "output", "CLK": "input", "I": "input",
                    },
                    "connections": {
                        "COUT": [carry_bits[index]],
                        "CIN": [carry_bits[index - 1]],
                        "Q": if registered { json!([q_bit]) } else { json!([]) },
                        "F": if registered { json!([]) } else { json!([f_bit]) },
                        "CLK": if registered { json!([clk_bit]) } else { json!([]) },
                        "I": inputs,
                    },
                }),
            );
            if feedback {
                netnames.insert(
                    format!("feedback_{chain_index}_{index}"),
                    json!({"bits": [q_bit], "attributes": {"ROUTING": qfb_route(site)}}),
                );
            }
        }
        for (index, pair) in sites.windows(2).enumerate() {
            netnames.insert(
                format!("link_{chain_index}_{index}"),
                json!({"bits": [carry_bits[index]], "attributes": {"ROUTING": carry_route(pair[0], pair[1])}}),
            );
        }
        netnames.insert(
            format!("tail_{chain_index}"),
            json!({"bits": [carry_bits[carry_bits.len() - 1]]}),
        );
    }
    json!({"cells": cells, "netnames": netnames, "ports": {}})
}

fn module(sites: &[Site]) -> Value {
    module_chains(&[sites.to_vec()], false, false, "carry")
}

fn module_with(sites: &[Site], feedback: bool, registered: bool) -> Value {
    module_chains(&[sites.to_vec()], feedback, registered, "carry")
}

fn cell_mut<'a>(module: &'a mut Value, name: &str) -> &'a mut Value {
    &mut module["cells"][name]
}

fn site_of(cell: &Value) -> Site {
    let bel = cell["attributes"]["NEXTPNR_BEL"].as_str().unwrap();
    let rest = bel.strip_prefix('X').unwrap();
    let (x, rest) = rest.split_once('Y').unwrap();
    let (y, z) = rest.split_once("_SLICE").unwrap();
    (x.parse().unwrap(), y.parse().unwrap(), z.parse().unwrap())
}

/// Keep the `ROUTING` triples whose wire passes `keep`.
fn filter_route(route: &str, keep: impl Fn(&str) -> bool) -> String {
    let fields: Vec<&str> = route.split(';').collect();
    fields
        .chunks(3)
        .filter(|triple| keep(triple[0]))
        .flatten()
        .copied()
        .collect::<Vec<_>>()
        .join(";")
}

/// `_local_module`: registered own-Q chain whose D inputs are typed default-high.
fn local_module(sites: &[Site]) -> (Value, Vec<String>, BTreeSet<String>) {
    let mut module = module_with(sites, true, true);
    let members: Vec<String> = module["cells"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, cell)| cell["connections"].get("CIN").is_some())
        .map(|(name, _)| name.clone())
        .collect();
    let clock = 987650000;
    let data: Vec<Value> = members
        .iter()
        .map(|name| module["cells"][name]["connections"]["I"][0].clone())
        .collect();
    module["ports"]["clock"] = json!({"direction": "input", "bits": [clock]});
    module["ports"]["data"] = json!({"direction": "input", "bits": data});
    for name in &members {
        module["cells"][name]["connections"]["CLK"] = json!([clock]);
    }
    let next_bit = 1 + module["cells"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|cell| cell["connections"].as_object().unwrap().values())
        .flat_map(|bits| bits.as_array().unwrap())
        .filter_map(Value::as_i64)
        .max()
        .unwrap();
    let mut terminals = BTreeSet::new();
    for (offset, name) in members.iter().enumerate() {
        let cell = cell_mut(&mut module, name);
        cell["attributes"][DEFAULT_HIGH] = json!(TOKEN);
        cell["connections"]["I"][3] = json!(next_bit + offset as i64);
        let (x, y, z) = site_of(cell);
        terminals.insert(format!("X{x}Y{y}_IMUX{:02}", 4 * z + 3));
    }
    for net in module["netnames"].as_object_mut().unwrap().values_mut() {
        let Some(route) = net
            .get("attributes")
            .and_then(|a| a.get("ROUTING"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let filtered = filter_route(route, |wire| !terminals.contains(wire));
        net["attributes"]["ROUTING"] = json!(filtered);
    }
    (module, members, terminals)
}

fn default_high() -> (Value, Vec<String>, BTreeSet<String>) {
    local_module(&x20_downward())
}

/// `_use_a_feedback`: swap the arithmetic operand onto I[0], fed by the local A path.
fn use_a_feedback(module: &mut Value, members: &[String]) {
    for name in members {
        let cell = cell_mut(module, name);
        let inputs = cell["connections"]["I"].as_array_mut().unwrap();
        inputs.swap(0, 1);
        cell["attributes"][A_FEEDBACK] = json!("LOCAL_PRESENTATION_V1");
        let init = i64::from_str_radix(cell["parameters"]["INIT"].as_str().unwrap(), 2).unwrap();
        let swapped: i64 = (0..16)
            .map(|row: i64| {
                ((init >> ((row & !3) | ((row & 1) << 1) | ((row & 2) >> 1))) & 1) << row
            })
            .sum();
        cell["parameters"]["INIT"] = json!(binary(swapped, 16));
        let (x, y, z) = site_of(cell);
        let q = cell["connections"]["Q"].clone();
        let old = format!("X{x}Y{y}_IMUX{:02}", 4 * z + 1);
        let new = format!("X{x}Y{y}_IMUX{:02}", 4 * z);
        for net in module["netnames"].as_object_mut().unwrap().values_mut() {
            if net["bits"] != q {
                continue;
            }
            let route = net["attributes"]["ROUTING"]
                .as_str()
                .unwrap()
                .replace(&old, &new);
            net["attributes"]["ROUTING"] = json!(route);
        }
    }
}

fn a_feedback() -> (Value, Vec<String>) {
    let (mut module, members, _) = default_high();
    use_a_feedback(&mut module, &members);
    (module, members)
}

fn net_name_for_bits(module: &Value, bits: &Value) -> String {
    module["netnames"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, net)| &net["bits"] == bits)
        .map(|(name, _)| name.clone())
        .unwrap()
}

fn prepare_with(
    module: &Value,
    cell_map: &CellMap,
    options: &Options,
) -> anyhow::Result<CarryState> {
    carry::prepare(module, &tables().0, cell_map, &data(), options)
}

fn corridor_off() -> Options {
    let mut options = Options::new();
    options.set("AGRV2K_CARRY_WIDE_CORRIDOR", "0");
    options
}

// ---------------------------------------------------------------- local inputs

/// From test_carry_local_inputs.py::test_explicit_undriven_registered_carry_d_is_accepted
#[test]
fn explicit_undriven_registered_carry_d_is_accepted() {
    let (module, _, _) = default_high();
    validate(&module).unwrap();
    assert!(!validate_module_register_inputs(&module).unwrap().is_empty());
}

/// From test_carry_local_inputs.py::test_unknown_default_high_token_is_refused
#[test]
fn unknown_default_high_token_is_refused() {
    for value in ["1", "", "IMUX_UNSELECTED_HIGH_V2"] {
        let (mut module, members, _) = default_high();
        module["cells"][&members[0]]["attributes"][DEFAULT_HIGH] = json!(value);
        assert_refuses(&module, "malformed carry");
        assert_register_inputs_refuse(&module, "malformed carry");
    }
}

/// From test_carry_local_inputs.py::test_default_high_cannot_keep_a_live_input
#[test]
fn default_high_cannot_keep_a_live_input() {
    let (mut module, members, _) = default_high();
    let cell = cell_mut(&mut module, &members[0]);
    cell["connections"]["I"][3] = cell["connections"]["Q"][0].clone();
    assert_refuses(&module, "undriven registered");
    assert_register_inputs_refuse(&module, "malformed carry");
}

/// From test_carry_local_inputs.py::test_default_high_rejects_foreign_route_through_selector
#[test]
fn default_high_rejects_foreign_route_through_selector() {
    let (mut module, _, terminals) = default_high();
    let wire = terminals.first().unwrap();
    module["netnames"]["foreign-d-route"] = json!({
        "bits": [987654321],
        "attributes": {"ROUTING": format!("{wire};X20Y12_RMUX05.{wire};1")},
    });
    assert_refuses(&module, "route drives");
}

/// From test_carry_local_inputs.py::test_default_high_cannot_be_silently_untagged
#[test]
fn default_high_cannot_be_silently_untagged() {
    let (mut module, members, _) = default_high();
    module["cells"][&members[0]]["attributes"]
        .as_object_mut()
        .unwrap()
        .shift_remove(DEFAULT_HIGH);
    assert_refuses(&module, "mixed ordinary");
    assert_register_inputs_refuse(&module, "sum selector");
}

/// From test_carry_local_inputs.py::test_default_high_cannot_be_claimed_by_an_ordinary_slice
#[test]
fn default_high_cannot_be_claimed_by_an_ordinary_slice() {
    let (mut module, _, _) = default_high();
    let name = module["cells"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, c)| c["type"] == "GENERIC_SLICE" && c["connections"].get("COUT").is_none())
        .map(|(n, _)| n.clone())
        .unwrap();
    module["cells"][&name]["attributes"][DEFAULT_HIGH] = json!(TOKEN);
    assert_refuses(&module, "malformed carry");
    assert_register_inputs_refuse(&module, "malformed carry");
}

/// From test_carry_local_inputs.py::test_explicit_a_feedback_requires_its_local_presentation
#[test]
fn explicit_a_feedback_with_local_presentation_is_accepted() {
    let (module, _) = a_feedback();
    validate(&module).unwrap();
}

/// From test_carry_local_inputs.py::test_a_feedback_without_profile_stays_refused
#[test]
fn a_feedback_without_profile_stays_refused() {
    let (mut module, members) = a_feedback();
    module["cells"][&members[0]]["attributes"]
        .as_object_mut()
        .unwrap()
        .shift_remove(A_FEEDBACK);
    assert_refuses(&module, "outside the typed B");
}

/// From test_carry_local_inputs.py::test_a_feedback_missing_local_edge_is_refused
#[test]
fn a_feedback_missing_local_edge_is_refused() {
    let (mut module, members) = a_feedback();
    let q = module["cells"][&members[0]]["connections"]["Q"].clone();
    let net = net_name_for_bits(&module, &q);
    let route = module["netnames"][&net]["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .to_string();
    module["netnames"][&net]["attributes"]["ROUTING"] =
        json!(filter_route(&route, |wire| !wire.contains("IMUX")));
    assert_refuses(&module, "exact local presentation");
}

/// From test_carry_local_inputs.py::test_a_feedback_tag_does_not_authorize_b_or_unregistered_feedback
#[test]
fn a_feedback_tag_does_not_authorize_b_feedback() {
    let (mut module, members, _) = default_high();
    module["cells"][&members[0]]["attributes"][A_FEEDBACK] = json!("LOCAL_PRESENTATION_V1");
    assert_refuses(&module, "own Q on I");
}

/// From test_carry_local_inputs.py::test_local_inputs_reject_movable_short_chain
#[test]
fn local_inputs_reject_movable_short_chain() {
    let (module, _, _) = local_module(&(0..9).map(|z| (20, 12, z)).collect::<Vec<_>>());
    assert_refuses(&module, "X20 downward");
}

/// From test_carry_local_inputs.py::test_local_inputs_do_not_inherit_retained_x10_compatibility
#[test]
fn local_inputs_do_not_inherit_retained_x10_compatibility() {
    let sites: Vec<Site> = (0..16)
        .map(|z| (10, 4, z))
        .chain((0..9).map(|z| (10, 3, z)))
        .collect();
    let (module, _, _) = local_module(&sites);
    assert_refuses(&module, "X20 downward");
}

/// From test_carry_local_inputs.py::test_local_inputs_accept_each_fixed_corridor_prefix
#[test]
fn local_inputs_accept_each_fixed_corridor_prefix() {
    let sites = x20_downward();
    let cell_map = &tables().1;
    for width in 9..33 {
        for axis in ['A', 'B'] {
            let (mut module, members, _) = local_module(&sites[..width + 1]);
            if axis == 'A' {
                use_a_feedback(&mut module, &members);
            }
            validate(&module).unwrap_or_else(|e| panic!("width {width} axis {axis}: {e:#}"));
            for options in [corridor_off(), Options::new()] {
                let state = prepare_with(&module, cell_map, &options).unwrap();
                assert_eq!(state.default_high_fields.len(), 12 * width);
            }
        }
    }
}

/// From test_carry_local_inputs.py::test_local_inputs_reject_different_clocks
#[test]
fn local_inputs_reject_different_clocks() {
    let (mut module, members, _) = default_high();
    module["cells"][&members[0]]["connections"]["CLK"] = json!([987650100]);
    assert_refuses(&module, "one shared clock");
}

/// From test_carry_local_inputs.py::test_local_inputs_require_own_q_operand
#[test]
fn local_inputs_require_own_q_operand() {
    let (mut module, members, _) = default_high();
    let cell = cell_mut(&mut module, &members[0]);
    cell["connections"]["I"][1] = cell["connections"]["I"][0].clone();
    assert_refuses(&module, "one own-Q arithmetic operand");
}

/// From test_carry_local_inputs.py::test_a_feedback_rejects_a_foreign_routed_owner
#[test]
fn a_feedback_rejects_a_foreign_routed_owner() {
    let (mut module, members) = a_feedback();
    let q = module["cells"][&members[0]]["connections"]["Q"].clone();
    let mut foreign = module["netnames"][&net_name_for_bits(&module, &q)].clone();
    foreign["bits"] = json!([987654321]);
    module["netnames"]["foreign"] = foreign;
    assert_refuses(&module, "foreign use of CARRY_QFB_A");
}

/// From test_carry_local_inputs.py::test_a_feedback_is_protected_without_any_carry_owner
#[test]
fn a_feedback_is_protected_without_any_carry_owner() {
    let module = json!({"cells": {}, "ports": {}, "netnames": {"foreign": {
        "bits": [42],
        "attributes": {"ROUTING": "X20Y12_IMUX04;X20Y12_OMUX04.X20Y12_IMUX04;1;X20Y12_OMUX04;;1"},
    }}});
    assert_refuses(&module, "foreign use of CARRY_QFB_A");
}

/// From test_carry_local_inputs.py::test_a_feedback_cannot_hide_in_a_constant_or_multibit_alias
#[test]
fn a_feedback_cannot_hide_in_a_constant_or_multibit_alias() {
    for bits in [json!(["1"]), json!([42, 43])] {
        let (mut module, members) = a_feedback();
        let q = module["cells"][&members[0]]["connections"]["Q"].clone();
        let mut hidden = module["netnames"][&net_name_for_bits(&module, &q)].clone();
        hidden["bits"] = bits;
        module["netnames"]["hidden"] = hidden;
        assert!(validate(&module).is_err());
    }
}

/// From test_carry_local_inputs.py::test_a_feedback_cannot_have_a_second_q_driver
#[test]
fn a_feedback_cannot_have_a_second_q_driver() {
    let (mut module, members) = a_feedback();
    let q = module["cells"][&members[0]]["connections"]["Q"].clone();
    module["ports"]["foreign_q"] = json!({"direction": "input", "bits": q});
    assert_refuses(&module, "one exact Q driver");
}

/// From test_carry_local_inputs.py::test_default_fields_are_explicitly_cleared_and_finally_audited
#[test]
fn default_fields_are_explicitly_cleared_and_finally_audited() {
    let (module, _, _) = default_high();
    let state = prepare_with(&module, &tables().1, &corridor_off()).unwrap();
    let unique: HashSet<_> = state.default_high_fields.iter().collect();
    assert_eq!(state.default_high_fields.len(), 384);
    assert_eq!(unique.len(), 384);
    let mut canvas = Canvas::new(q32::header(), vec![255u8; 99936]);
    let writer = canvas
        .ownership
        .bind("carry", carry::writable_bits(&state), &[])
        .unwrap();
    carry::clear_bitstream(&mut canvas, &writer.clearing(), &state).unwrap();
    carry::emit_bitstream(&mut canvas, &writer, &state).unwrap();
    carry::audit_bitstream(&canvas.image, &state).unwrap();
    let (byte, mask) = state.default_high_fields[0];
    canvas.image[byte] |= mask;
    let message = carry::audit_bitstream(&canvas.image, &state)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("not unselected in the final image"),
        "{message}"
    );
}

/// From test_carry_local_inputs.py::test_missing_default_selector_bit_refuses_before_emission
#[test]
fn missing_default_selector_bit_refuses_before_emission() {
    let (module, _, _) = default_high();
    let mut broken = tables().1.clone();
    assert!(
        broken
            .cells
            .shift_remove(&(20, 12, "CFG_IMUX1".to_string(), 36))
            .is_some()
    );
    let message = prepare_with(&module, &broken, &corridor_off())
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("twelve distinct D-selector bits"),
        "{message}"
    );
}

// ------------------------------------------------------------ routed validation

/// From test_carry_routed_validation.py::test_accepts_renamed_translated_short_chain_and_reports_roles
#[test]
fn accepts_renamed_translated_short_chain() {
    let module = module_chains(&[short_default()], false, false, "names_have_no_authority");
    validate(&module).unwrap();
}

/// From test_carry_routed_validation.py::test_accepts_independent_disjoint_short_chains_with_one_shared_d_source
#[test]
fn accepts_independent_disjoint_short_chains_with_one_shared_d_source() {
    let module = module_chains(
        &[short(0, 2, 2, 3), short(8, 2, 9, 10)],
        false,
        false,
        "carry",
    );
    validate(&module).unwrap();
}

/// From test_carry_routed_validation.py::test_accepts_exact_retained_legacy_profile_prefix
#[test]
fn accepts_exact_retained_legacy_25_profile() {
    validate(&module(&legacy_sites(25, 25))).unwrap();
}

/// From test_carry_routed_validation.py::test_long_carry_requires_exact_downward_x20_prefix
#[test]
fn long_carry_requires_exact_downward_x20_prefix() {
    for count in [26, 32, 33] {
        let sites = x20_downward()[..count].to_vec();
        validate(&module_with(&sites, true, true)).unwrap();
        let bad = [
            legacy_sites(count, 33),
            sites.iter().map(|&(_, y, z)| (19, y, z)).collect(),
            sites.iter().map(|&(x, y, z)| (x, y - 1, z)).collect(),
        ];
        for bad in bad {
            assert_refuses(&module(&bad), "X20Y12 downward footprint");
        }
    }
}

/// From test_carry_routed_validation.py::test_long_carry_rejects_a_skipped_tile_even_with_correct_root
#[test]
fn long_carry_rejects_a_skipped_tile_even_with_correct_root() {
    let sites: Vec<Site> = (0..16)
        .map(|z| (20, 12, z))
        .chain((0..16).map(|z| (20, 10, z)))
        .collect();
    assert_refuses(&module(&sites), "exact retained x20-downward-33");
}

/// From test_carry_routed_validation.py::test_legacy25_cannot_translate_to_the_new_downward_seam
#[test]
fn legacy25_cannot_translate_to_the_new_downward_seam() {
    for count in [10, 17, 25] {
        let sites: Vec<Site> = legacy_sites(count, 25)
            .into_iter()
            .map(|(x, y, z)| (x, y - 1, z))
            .collect();
        assert_refuses(&module(&sites), "X20Y12 downward footprint");
    }
}

/// From test_carry_routed_validation.py::test_exact_retained_counter24_footprint_remains_readable
#[test]
fn exact_retained_counter24_footprint_remains_readable() {
    let sites: Vec<Site> = legacy_sites(25, 25)
        .into_iter()
        .map(|(_, y, z)| (10, y - 8, z))
        .collect();
    validate(&module(&sites)).unwrap();
    let shifted: Vec<Site> = sites.iter().map(|&(x, y, z)| (x, y - 1, z)).collect();
    for bad in [&sites[..sites.len() - 1], &shifted[..]] {
        assert_refuses(&module(bad), "X20Y12 downward footprint");
    }
}

/// From test_carry_routed_validation.py::test_accepts_only_exact_release_strict_legacy_seam_footprints
#[test]
fn accepts_only_exact_release_strict_legacy_seam_footprints() {
    for sites in [
        vec![(10, 4, 14), (10, 4, 15), (10, 3, 0)],
        vec![(15, 2, 14), (15, 2, 15), (15, 1, 0)],
    ] {
        validate(&module(&sites)).unwrap();
        let neighboring: Vec<Site> = sites.iter().map(|&(x, y, z)| (x + 1, y, z)).collect();
        assert_refuses(&module(&neighboring), "crosses a tile");
    }
}

/// From test_carry_routed_validation.py::test_rejects_short_tile_gap_and_duplicate_placement
#[test]
fn rejects_short_tile_gap_and_duplicate_placement() {
    for (site, reason) in [
        ((7, 9, 6), "crosses a tile"),
        ((7, 8, 8), "not consecutive"),
        ((7, 8, 4), "duplicate site"),
    ] {
        let mut sites = short_default();
        sites[2] = site;
        assert_refuses(&module(&sites), reason);
    }
}

/// From test_carry_routed_validation.py::test_rejects_mutated_retained_profile_and_multiple_legacy_chains
#[test]
fn rejects_mutated_retained_profile_and_multiple_legacy_chains() {
    let mut sites = legacy_sites(25, 25);
    sites[16] = (20, 13, 0);
    assert_refuses(&module(&sites), "exact retained legacy-25");
    let two = module_chains(
        &[short(0, 5, 2, 3), short(0, 5, 9, 10)],
        false,
        false,
        "carry",
    );
    assert_refuses(&two, "requires one retained legacy");
}

/// From test_carry_routed_validation.py::test_rejects_missing_seed_inserted_logic_branch_and_interior_fanout
#[test]
fn rejects_missing_seed_inserted_logic_branch_and_interior_fanout() {
    let base = module(&short(0, 3, 7, 8));
    let mut missing = base.clone();
    missing["cells"]
        .as_object_mut()
        .unwrap()
        .shift_remove("carry_0_alpha");
    assert_refuses(&missing, "lacks one direct carry COUT driver");

    let mut inserted = base.clone();
    inserted["cells"]["carry_0_member_1"]["connections"]["CIN"] = json!([900]);
    assert_refuses(&inserted, "lacks one direct carry COUT driver");

    let mut branched = base.clone();
    let mut clone = base["cells"]["carry_0_member_3"].clone();
    clone["attributes"]["NEXTPNR_BEL"] = json!("X7Y8_SLICE10");
    clone["connections"]["CIN"] = base["cells"]["carry_0_member_1"]["connections"]["CIN"].clone();
    clone["connections"]["COUT"] = json!([9999]);
    branched["cells"]["unrelated_clone"] = clone;
    assert_refuses(&branched, "branches to multiple CIN");

    let mut fanout = base.clone();
    let first_cout = base["cells"]["carry_0_member_1"]["connections"]["COUT"][0].clone();
    fanout["cells"]["ordinary_observer"] = json!({
        "type": "GENERIC_SLICE", "attributes": {},
        "port_directions": {"I": "input"},
        "connections": {"I": [first_cout, "0", "0", "0"]},
    });
    assert_refuses(&fanout, "ordinary fanout");
}

/// From test_carry_routed_validation.py::test_rejects_missing_extra_and_wrong_internal_routes
#[test]
fn rejects_missing_extra_and_wrong_internal_routes() {
    let mut missing = module(&short_default());
    missing["netnames"]["link_0_0"]["attributes"]
        .as_object_mut()
        .unwrap()
        .shift_remove("ROUTING");
    assert_refuses(&missing, "has no ROUTING");

    let mut extra = module(&short_default());
    let route = extra["netnames"]["link_0_0"]["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .to_string();
    extra["netnames"]["link_0_0"]["attributes"]["ROUTING"] =
        json!(format!("{route};X7Y8_RMUX01;X7Y8_RMUX00.X7Y8_RMUX01;1"));
    assert_refuses(&extra, "exact one-edge route");

    let mut wrong = module(&short_default());
    wrong["netnames"]["link_0_0"]["attributes"]["ROUTING"] =
        json!(route.replace("CARRYIN05", "CARRYIN15"));
    assert_refuses(&wrong, "exact one-edge route");
}

/// From test_carry_routed_validation.py::test_registered_own_q_requires_exact_bridge_and_typed_slice_qfb
#[test]
fn registered_own_q_requires_exact_bridge_and_typed_slice_qfb() {
    let module = module_with(&short(4, 2, 7, 8), true, true);
    validate(&module).unwrap();
    let mut missing = module.clone();
    let route = missing["netnames"]["feedback_0_1"]["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .to_string();
    let cut = route.rsplitn(4, ';').last().unwrap().to_string();
    missing["netnames"]["feedback_0_1"]["attributes"]["ROUTING"] = json!(cut);
    assert_refuses(&missing, "root/bridge/SLICE_QFB");
}

/// From test_carry_routed_validation.py::test_registered_without_own_q_does_not_claim_qfb
#[test]
fn registered_without_own_q_is_accepted() {
    validate(&module_with(&short(4, 2, 7, 8), false, true)).unwrap();
}

/// From test_carry_routed_validation.py::test_terminal_cout_requires_fabric_export
#[test]
fn terminal_cout_requires_fabric_export() {
    let mut module = module(&(0..5).map(|z| (15, 1, z)).collect::<Vec<_>>());
    let terminal = module["cells"]["carry_0_member_4"]["connections"].clone();
    module["cells"]["ordinary_observer"] = json!({
        "type": "LUT", "port_directions": {"I": "input"},
        "connections": {"I": terminal["COUT"]},
    });
    assert_refuses(&module, "CIN-to-F export slice is required");
    module["cells"]["ordinary_observer"]["connections"]["I"] = terminal["F"].clone();
    validate(&module).unwrap();
}

/// From test_carry_routed_validation.py::test_ordinary_slice_may_own_its_exact_local_qfb_resource
#[test]
fn ordinary_slice_may_own_its_exact_local_qfb_resource() {
    let module = json!({
        "cells": {"ordinary_registered_feedback": {
            "type": "GENERIC_SLICE",
            "parameters": {"FF_USED": binary(1, 32)},
            "attributes": {"NEXTPNR_BEL": "X2Y2_SLICE3"},
            "port_directions": {"Q": "output", "I": "input"},
            "connections": {"Q": [42], "I": [50, 42, 51, 52]},
        }},
        "netnames": {"ordinary_feedback": {"bits": [42], "attributes": {"ROUTING": qfb_route((2, 2, 3))}}},
        "ports": {},
    });
    validate(&module).unwrap();
    let mut multiple = module.clone();
    multiple["cells"]["foreign_q_driver"] = json!({
        "type": "GENERIC_SLICE", "port_directions": {"Q": "output"}, "connections": {"Q": [42]},
    });
    assert_refuses(&multiple, "one exact Q driver");
}

/// From test_carry_routed_validation.py::test_legacy_carry_profile_may_retain_an_ordinary_q_feedback_detour
#[test]
fn legacy_carry_profile_may_retain_an_ordinary_q_feedback_detour() {
    let mut module = module_with(&legacy_sites(25, 25), true, true);
    module["netnames"]["feedback_0_1"]["attributes"]["ROUTING"] =
        json!("X20Y12_RMUX01;X20Y12_OMUX05.X20Y12_RMUX01;1;X20Y12_OMUX05;;1");
    validate(&module).unwrap();
}

/// From test_carry_routed_validation.py::test_dynamic_seed_requires_exact_live_i0_and_external_driver
#[test]
fn dynamic_seed_requires_exact_live_i0_and_external_driver() {
    let mut module = module(&short(4, 2, 7, 8));
    let seed = cell_mut(&mut module, "carry_0_alpha");
    seed["parameters"]["INIT"] = json!(binary(0x00AA, 16));
    seed["connections"]["I"][0] = json!(777);
    module["ports"]["carry_in"] = json!({"direction": "input", "bits": [777]});
    validate(&module).unwrap();
    let mut malformed = module.clone();
    malformed["cells"]["carry_0_alpha"]["connections"]["I"][1] = json!(778);
    malformed["ports"]["wrong_extra"] = json!({"direction": "input", "bits": [778]});
    assert_refuses(&malformed, "folded/dynamic I[0] role");
}

/// From test_carry_routed_validation.py::test_rejects_foreign_carry_and_slice_qfb_resource_use
#[test]
fn rejects_foreign_carry_and_slice_qfb_resource_use() {
    let mut module_a = module(&short_default());
    module_a["netnames"]["foreign_carry"] = json!({"bits": [900], "attributes": {
        "ROUTING": "X2Y2_CARRYIN01;X2Y2_CARRYOUT00.X2Y2_CARRYIN01;1;X2Y2_CARRYOUT00;;1"}});
    assert_refuses(&module_a, "foreign use of carry PIP");
    let mut module_b = module(&short_default());
    module_b["netnames"]["foreign_qfb"] =
        json!({"bits": [900], "attributes": {"ROUTING": qfb_route((2, 2, 3))}});
    assert_refuses(&module_b, "foreign use of SLICE_QFB");
}

/// From test_carry_routed_validation.py::test_rejects_foreign_bel_occupancy_and_bad_d_source
#[test]
fn rejects_foreign_bel_occupancy_and_bad_d_source() {
    let mut occupied = module(&short_default());
    occupied["cells"]["foreign_occupant"] = json!({
        "type": "GENERIC_SLICE", "attributes": {"BEL": "X7Y8_SLICE5"},
        "connections": {}, "port_directions": {},
    });
    let message = refusal(&occupied);
    assert!(
        regex::Regex::new("foreign cell.*occupies")
            .unwrap()
            .is_match(&message),
        "{message}"
    );
    let mut bad_d = module(&short_default());
    bad_d["cells"]["unrelated_constant_driver"]["type"] = json!("FAKE_CONST");
    assert_refuses(&bad_d, "ordinary GENERIC_SLICE.F");
}

/// From test_carry_routed_validation.py::test_noncarry_module_is_a_dependency_free_noop
#[test]
fn noncarry_module_is_a_dependency_free_noop() {
    validate(&json!({
        "cells": {"ordinary": {"type": "GENERIC_SLICE", "connections": {}}},
        "netnames": {}, "ports": {},
    }))
    .unwrap();
}

/// From test_carry_routed_validation.py::test_exact_legacy_partial_tff_reaches_only_the_existing_emission_refusal
#[test]
fn exact_legacy_partial_tff_is_accepted_only_byte_exact() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/parity/logic_io/carry/tff_routed.json");
    let document: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let module = &document["modules"]["top"];
    validate(module).unwrap();
    let mut changed = module.clone();
    let first = changed["cells"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    first["attributes"]["forged"] = json!("1");
    assert_refuses(&changed, "foreign use of SLICE_QFB");
}

/// From test_carry_routed_validation.py::test_noncarry_module_cannot_bypass_protected_resource_scan
#[test]
fn noncarry_module_cannot_bypass_protected_resource_scan() {
    for (route, reason) in [
        (
            "X2Y2_CARRYIN01;X2Y2_CARRYOUT00.X2Y2_CARRYIN01;1;X2Y2_CARRYOUT00;;1".to_string(),
            "foreign use of carry PIP",
        ),
        (qfb_route((2, 2, 3)), "foreign use of SLICE_QFB"),
    ] {
        let module = json!({
            "cells": {"ordinary": {"type": "GENERIC_SLICE", "connections": {}}},
            "netnames": {"ordinary": {"bits": [42], "attributes": {"ROUTING": route}}},
            "ports": {},
        });
        assert_refuses(&module, reason);
    }
}

fn malformed_protected_alias_module(bits: Value) -> Value {
    json!({"cells": {}, "ports": {}, "netnames": {"forged_protected_alias": {
        "bits": bits,
        "attributes": {"ROUTING": "X1Y1_OMUX01;;5;X1Y1_IMUX01;X1Y1_OMUX01.X1Y1_IMUX01;5"},
    }}})
}

/// From test_carry_routed_validation.py::test_protected_routes_reject_non_scalar_integer_aliases_at_every_boundary
#[test]
fn protected_routes_reject_non_scalar_integer_aliases_at_every_boundary() {
    let expected = "ROUTING alias must contain exactly one integer signal bit";
    for bits in [
        json!(["0"]),
        json!(["1"]),
        json!(["x"]),
        json!([]),
        json!([42, "0"]),
        json!([42, 43]),
        json!("42"),
        json!([true]),
    ] {
        let module = malformed_protected_alias_module(bits.clone());
        assert_refuses(&module, expected);
        // The carry feature is the first emission planner and refuses with the same reason.
        let message = format!(
            "{:#}",
            carry::prepare(
                &module,
                &SliceConfig::new(),
                &CellMap::default(),
                &data(),
                &Options::new()
            )
            .unwrap_err()
        );
        assert!(message.contains(expected), "{bits}: {message}");
    }
}

/// From test_carry_routed_validation.py::test_literal_alias_cannot_claim_protected_carry_roots_or_edges
#[test]
fn literal_alias_cannot_claim_protected_carry_roots_or_edges() {
    for route in [
        "X1Y1_CARRYOUT00;;5",
        "X1Y1_CARRYIN01;X1Y1_CARRYOUT00.X1Y1_CARRYIN01;5;X1Y1_CARRYOUT00;;5",
    ] {
        let mut module = malformed_protected_alias_module(json!(["0"]));
        module["netnames"]["forged_protected_alias"]["attributes"]["ROUTING"] = json!(route);
        assert_refuses(&module, "exactly one integer signal bit");
    }
}

/// From test_carry_routed_validation.py::test_literal_alias_with_ordinary_route_remains_outside_carry_ownership
#[test]
fn literal_alias_with_ordinary_route_remains_outside_carry_ownership() {
    let mut module = malformed_protected_alias_module(json!(["0"]));
    module["netnames"]["forged_protected_alias"]["attributes"]["ROUTING"] =
        json!("X1Y1_OMUX00;;5;X1Y1_IMUX00;X1Y1_OMUX00.X1Y1_IMUX00;5");
    validate(&module).unwrap();
}

/// `_mixed_n55_n56_document`'s top module: the four typed L48 left-output lanes from
/// the shipped catalog plus a short carry chain at X1Y1 with roots before PIPs.
fn mixed_n55_n56_module() -> Value {
    let text =
        std::fs::read_to_string(data_root().join("chipdb/special_routes_l48_left_output.csv"))
            .unwrap();
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |name: &str| header.iter().position(|h| *h == name).unwrap();
    let mut lanes: Vec<Lane> = Vec::new();
    for line in lines.filter(|l| !l.is_empty()) {
        let row: Vec<&str> = line.split(',').collect();
        let lane: i64 = row[col("lane")].parse().unwrap();
        if lanes.last().map(|l| l.0) != Some(lane) {
            lanes.push((
                lane,
                row[col("source_bel")].into(),
                row[col("source_port")].into(),
                row[col("sink_bel")].into(),
                Vec::new(),
            ));
        }
        lanes
            .last_mut()
            .unwrap()
            .4
            .push((row[col("src_wire")].into(), row[col("dst_wire")].into()));
    }
    assert_eq!(lanes.len(), 4);
    let mut cells = Map::new();
    let mut netnames = Map::new();
    for (index, source_bel, source_port, sink_bel, edges) in &lanes {
        let bit = 100 + index;
        cells.insert(
            format!("n55_driver_{index}"),
            json!({
                "type": "GENERIC_SLICE",
                "attributes": {
                    "NEXTPNR_BEL": source_bel,
                    "AGRV2K_SPECIAL_ROUTE_CLASS": "L48_LEFT_OUTPUT",
                    "AGRV2K_SPECIAL_ROUTE_VERSION": "v1",
                    "AGRV2K_SPECIAL_ROUTE_LANE": index.to_string(),
                },
                "port_directions": {"Q": "output", "F": "output", "I": "input"},
                "connections": {(source_port.clone()): [bit]},
            }),
        );
        cells.insert(
            format!("n55_sink_{index}"),
            json!({
                "type": "GENERIC_IOB",
                "attributes": {"NEXTPNR_BEL": sink_bel},
                "port_directions": {"I": "input", "PAD": "inout"},
                "connections": {"I": [bit], "PAD": []},
            }),
        );
        let mut triples = vec![edges[0].0.clone(), String::new(), "1".into()];
        for (src, dst) in edges {
            triples.extend([dst.clone(), format!("{src}.{dst}"), "5".into()]);
        }
        netnames.insert(
            format!("n55_lane_{index}"),
            json!({"bits": [bit], "attributes": {"ROUTING": triples.join(";")}}),
        );
    }
    let carry = module_chains(&[short(4, 3, 1, 1)], false, false, "mixed_carry");
    for (name, cell) in carry["cells"].as_object().unwrap() {
        cells.insert(format!("n56_{name}"), cell.clone());
    }
    for (name, net) in carry["netnames"].as_object().unwrap() {
        let mut net = net.clone();
        if name.starts_with("link_") {
            let route = net["attributes"]["ROUTING"].as_str().unwrap().to_string();
            let parts: Vec<&str> = route.split(';').collect();
            assert_eq!(parts.len(), 6);
            let reordered = parts[3..6]
                .iter()
                .chain(&parts[0..3])
                .copied()
                .collect::<Vec<_>>()
                .join(";");
            net["attributes"]["ROUTING"] = json!(reordered);
        }
        netnames.insert(format!("n56_{name}"), net);
    }
    json!({"attributes": {"top": 1}, "cells": cells, "netnames": netnames, "ports": {}})
}

/// From test_carry_routed_validation.py::test_mixed_n55_n56_checkpoint_closes_both_independent_validators
/// (carry half; the special-route half needs the strict_pcf devdb graph).
#[test]
fn mixed_n55_n56_checkpoint_closes_the_carry_validator() {
    validate(&mixed_n55_n56_module()).unwrap();
}

/// From test_carry_routed_validation.py::test_mixed_n55_n56_attacks_fail_on_their_own_owner
/// (carry half).
#[test]
fn mixed_n55_n56_attacks_fail_on_their_own_owner() {
    let control = mixed_n55_n56_module();

    let mut partial_carry = control.clone();
    let route = partial_carry["netnames"]["n56_link_0_0"]["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .to_string();
    let root = route.split(';').next().unwrap();
    partial_carry["netnames"]["n56_link_0_0"]["attributes"]["ROUTING"] =
        json!(format!("{root};;1"));
    assert_refuses(&partial_carry, "does not contain its exact one-edge route");

    let mut partial_lane = control.clone();
    let lane = partial_lane["netnames"]["n55_lane_0"]["attributes"]["ROUTING"]
        .as_str()
        .unwrap()
        .to_string();
    let parts: Vec<&str> = lane.split(';').collect();
    partial_lane["netnames"]["n55_lane_0"]["attributes"]["ROUTING"] =
        json!(parts[..parts.len() - 3].join(";"));
    validate(&partial_lane).unwrap();

    let mut alias = control.clone();
    alias["netnames"]["n56_literal_alias_attack"] =
        json!({"bits": ["0"], "attributes": {"ROUTING": route}});
    assert_refuses(&alias, "exactly one integer signal bit");
}

// ---------------------------------------------------------------- wide corridor

/// From test_carry_wide_corridor.py::test_qualified_sites_table_pins_the_witness_export
#[test]
fn qualified_sites_table_pins_the_witness_export() {
    let sites = qualified_sites();
    assert_eq!(sites.len(), 117);
    assert!(sites.contains(&(20, 12)));
}

/// From test_carry_wide_corridor.py::test_corner_tile_is_not_the_only_qualified_site
#[test]
fn corner_tile_is_not_the_only_qualified_site() {
    let non_corner: Vec<_> = qualified_sites()
        .into_iter()
        .filter(|s| !CORNER.contains(s))
        .collect();
    assert!(non_corner.len() >= 100);
    assert!(non_corner.iter().any(|&(x, _)| x <= 5));
    assert!(non_corner.iter().any(|&(x, _)| x >= 15));
}

/// Witnessed tiles away from the X20 corridor; X1Y1 is left out because the fixture's
/// `unrelated_constant_driver` sits at X1Y1_SLICE0 (the Python helper has the same clash).
fn non_corner_sites() -> Vec<(i64, i64)> {
    let mut sites: Vec<_> = qualified_sites()
        .into_iter()
        .filter(|s| !CORNER.contains(s) && *s != (1, 1))
        .collect();
    sites.sort();
    sites
}

/// From test_carry_wide_corridor.py::test_wide_chain_validates_at_a_witnessed_non_corner_tile
/// (every witnessed non-corner tile, not one arbitrary set member).
#[test]
fn wide_chain_validates_at_every_witnessed_non_corner_tile() {
    let sites = qualified_sites();
    for (x, y) in non_corner_sites() {
        let module = module(&short(0, 12, x, y));
        validate_routed_carry(&module, &sites, 16, &Options::new())
            .unwrap_or_else(|e| panic!("X{x}Y{y}: {e:#}"));
    }
}

/// From test_carry_wide_corridor.py::test_wide_chain_at_an_unwitnessed_tile_is_refused
#[test]
fn wide_chain_at_an_unwitnessed_tile_is_refused() {
    let sites = qualified_sites();
    assert!(!sites.contains(&(14, 8)));
    let module = module(&short(0, 12, 14, 8));
    let message = format!(
        "{:#}",
        validate_routed_carry(&module, &sites, 16, &Options::new()).unwrap_err()
    );
    assert!(
        message.contains("not a silicon-witnessed site"),
        "{message}"
    );
}

/// From test_carry_wide_corridor.py::test_short_chain_at_or_below_nine_sites_is_unrestricted_by_the_table
#[test]
fn short_chain_at_or_below_nine_sites_is_unrestricted_by_the_table() {
    let module = module(&short(0, 8, 14, 8));
    validate_routed_carry(&module, &HashSet::new(), 16, &Options::new()).unwrap();
}

/// From test_carry_wide_corridor.py::test_kill_switch_reproduces_the_exact_previous_nine_site_cap
#[test]
fn nine_site_cap_refuses_a_wide_chain_even_at_a_witnessed_tile() {
    let (x, y) = non_corner_sites()[0];
    let module = module(&short(0, 12, x, y));
    assert!(validate_routed_carry(&module, &qualified_sites(), 9, &Options::new()).is_err());
    assert!(validate(&module).is_err());
}

/// From test_carry_wide_corridor.py::test_carry_feature_prepare_defaults_to_wide_corridor_on
/// and ::test_carry_feature_loads_the_same_table_carry_validate_uses
#[test]
fn prepare_defaults_to_wide_corridor_on_and_honours_the_kill_switch() {
    let (x, y) = non_corner_sites()[0];
    let module = module(&short(0, 12, x, y));
    prepare_with(&module, &tables().1, &Options::new()).unwrap();
    let mut on = Options::new();
    on.set("AGRV2K_CARRY_WIDE_CORRIDOR", "1");
    prepare_with(&module, &tables().1, &on).unwrap();
    assert!(prepare_with(&module, &tables().1, &corridor_off()).is_err());
}

// ------------------------------------------------------------ slice input mode

fn ordinary_module(site: Site, registered: bool) -> Value {
    let output = if registered { "Q" } else { "F" };
    json!({"ports": {}, "netnames": {}, "cells": {"ordinary": {
        "type": "GENERIC_SLICE",
        "attributes": {"NEXTPNR_BEL": bel(site)},
        "parameters": {"K": "100", "INIT": "1111000011110000", "FF_USED": (registered as i64).to_string()},
        "connections": {"I": ["0", "0", 10, "0"], (output): [11]},
    }}})
}

fn default_frame() -> Vec<u8> {
    static FRAME: OnceLock<Vec<u8>> = OnceLock::new();
    FRAME
        .get_or_init(|| {
            let data = data();
            let options = Options::new();
            let feature_map = q32::load_feature_map(&data).unwrap();
            q32::build_frame(&data, &options, &feature_map).unwrap()
        })
        .clone()
}

fn field(x: i64, y: i64, feature: &str) -> (usize, u8) {
    tables().0[&(x, y, feature.to_string())]
}

/// Prepare with the slice table only, then run clear and emit over `image`.
fn clear_and_emit(module: &Value, image: Vec<u8>) -> (Canvas, CarryState) {
    let state = prepare_with(module, &CellMap::default(), &corridor_off()).unwrap();
    let mut canvas = Canvas::new(q32::header(), image);
    let writer = canvas
        .ownership
        .bind("carry", carry::writable_bits(&state), &[])
        .unwrap();
    carry::clear_bitstream(&mut canvas, &writer.clearing(), &state).unwrap();
    carry::emit_bitstream(&mut canvas, &writer, &state).unwrap();
    (canvas, state)
}

/// From test_slice_input_mode.py::test_ordinary_input_c_overrides_base_carry_mode
#[test]
fn ordinary_input_c_overrides_base_carry_mode() {
    for site @ (x, y, z) in [(20, 12, 6), (20, 11, 6), (19, 12, 6)] {
        for registered in [false, true] {
            let module = ordinary_module(site, registered);
            let mut image = default_frame();
            let (qbyte, qmask) = field(x, y, &format!("CFG_LUTCMUX[{}]", 2 * z));
            image[qbyte] |= qmask;
            let before = image.clone();
            let (canvas, _) = clear_and_emit(&module, image);
            let (byte, mask) = field(x, y, &format!("CFG_LUTCMUX[{}]", 2 * z + 1));
            assert_eq!(
                canvas.image[byte] & mask,
                0,
                "ordinary C still selects dedicated carry input"
            );
            let mut expected = before;
            expected[byte] &= !mask;
            assert!(
                canvas.image == expected,
                "changed unrelated slice configuration or an unused slice"
            );
        }
    }
}

/// From test_slice_input_mode.py::test_ordinary_slice_missing_carry_mode_field_refuses
#[test]
fn ordinary_slice_missing_carry_mode_field_refuses() {
    let mut broken = tables().0.clone();
    broken.remove(&(20, 12, "CFG_LUTCMUX[13]".to_string()));
    let message = carry::prepare(
        &ordinary_module((20, 12, 6), true),
        &broken,
        &CellMap::default(),
        &data(),
        &Options::new(),
    )
    .unwrap_err()
    .to_string();
    assert!(message.contains("CFG_LUTCMUX[13]"), "{message}");
}

/// From test_slice_input_mode.py::test_final_audit_rejects_reintroduced_carry_mode
#[test]
fn final_audit_rejects_reintroduced_carry_mode() {
    let module = ordinary_module((20, 12, 6), true);
    let (mut canvas, state) = clear_and_emit(&module, default_frame());
    carry::audit_bitstream(&canvas.image, &state).unwrap();
    let (byte, mask) = field(20, 12, "CFG_LUTCMUX[13]");
    canvas.image[byte] |= mask;
    let message = carry::audit_bitstream(&canvas.image, &state)
        .unwrap_err()
        .to_string();
    assert!(
        regex::Regex::new("ordinary slice.*carry input")
            .unwrap()
            .is_match(&message),
        "{message}"
    );
}

/// From test_slice_input_mode.py::test_lut_independent_of_c_preserves_all_configuration
#[test]
fn lut_independent_of_c_preserves_all_configuration() {
    for init in [0, 0xffff, 0xaaaa, 0xcccc, 0xff00, 0x6666] {
        let mut module = ordinary_module((20, 12, 6), false);
        module["cells"]["ordinary"]["parameters"]["INIT"] = json!(binary(init, 16));
        let before = default_frame();
        let (canvas, state) = clear_and_emit(&module, before.clone());
        carry::audit_bitstream(&canvas.image, &state).unwrap();
        assert!(canvas.image == before, "INIT {init:#06x} changed the image");
    }
}
