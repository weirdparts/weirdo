//! Router-chosen LUT input pins (`AGRV2K_LUT_PIN_SWAP`, on unless `0`).

use crate::agrv2k_a_support as support;

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use support::*;
use weird_agrv2k::agrv2k::{
    SLICE_LUT_TO_F_NS, SLICE_SETUP_NS, lut_pin_swap_enabled, lut_pin_swap_move_ns, permute_lut_init,
};
use weird_agrv2k::ctx::Ctx;

const FIXED_BEL: &str = "X16Y8_SLICE0";
const RING: [u64; 4] = [10, 11, 12, 13];
const NET_NAMES: [&str; 9] = [
    "r0", "r1", "r2", "r3", "mix", "pair", "loop", "dup", "fixed",
];

/// The Python reference `permute_init`.
fn permute_init(init: u64, perm: [usize; 4]) -> u64 {
    let mut out = 0;
    for physical_row in 0..16 {
        let logical_row: usize = (0..4)
            .filter(|&l| physical_row >> perm[l] & 1 == 1)
            .map(|l| 1 << l)
            .sum();
        if init >> logical_row & 1 == 1 {
            out |= 1 << physical_row;
        }
    }
    out
}

fn permutations() -> Vec<[usize; 4]> {
    let mut out = Vec::new();
    for a in 0..4 {
        for b in 0..4 {
            for c in 0..4 {
                for d in 0..4 {
                    let p = [a, b, c, d];
                    if (0..4).all(|i| p.contains(&i)) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

/// From test_lut_pin_swap.py::test_python_reference_permutation
#[test]
fn init_permutation_matches_the_reference_and_inverts() {
    let and_not = |a: u32, b: u32| -> u64 {
        (0..16u32)
            .filter(|r| r >> a & 1 == 1 && r >> b & 1 == 0)
            .map(|r| 1u64 << r)
            .sum()
    };
    // f = I0 & ~I1 with logical 0 on physical 1 becomes I1 & ~I0.
    assert_eq!(permute_init(and_not(0, 1), [1, 0, 2, 3]), and_not(1, 0));
    let perms = permutations();
    assert_eq!(perms.len(), 24);
    for perm in perms {
        let inverse: [usize; 4] =
            std::array::from_fn(|p| perm.iter().position(|&x| x == p).unwrap());
        assert_eq!(permute_init(permute_init(0xB4E1, perm), inverse), 0xB4E1);
        // The engine's permutation is the reference one.
        let engine = perm.map(|p| p as i32);
        for init in [0xB4E1u64, 0x0000, 0xFFFF, 0x8000, 0x6996, and_not(0, 1)] {
            assert_eq!(permute_lut_init(init, &engine), permute_init(init, perm));
        }
    }
    assert_eq!(permute_init(0xB4E1, [0, 1, 2, 3]), 0xB4E1);
    assert_eq!(permute_lut_init(0xB4E1, &[0, 1, 2, 3]), 0xB4E1);
}

/// From test_lut_pin_swap.py::test_option_is_on_unless_exactly_zero
#[test]
fn option_is_on_unless_exactly_zero() {
    let mut ctx = Ctx::default();
    assert!(lut_pin_swap_enabled(&ctx).unwrap());
    for (value, on) in [
        ("1", Some(true)),
        ("0", Some(false)),
        ("yes", None),
        ("", None),
        ("2", None),
    ] {
        ctx.env = vars(&[("AGRV2K_LUT_PIN_SWAP", value)]);
        match on {
            Some(on) => assert_eq!(lut_pin_swap_enabled(&ctx).unwrap(), on, "{value:?}"),
            None => assert_eq!(
                lut_pin_swap_enabled(&ctx).unwrap_err().to_string(),
                "agrv2k: AGRV2K_LUT_PIN_SWAP must be exactly 0 (off) or 1 (on, the default) when set",
                "{value:?}"
            ),
        }
    }
}

/// From test_lut_pin_swap.py::test_moves_are_charged_the_slower_physical_pin_delay
#[test]
fn moves_are_charged_the_slower_physical_pin_delay() {
    for bias in [0.0, 0.05, 0.3] {
        for physical in 0..4 {
            for logical in 0..4 {
                let expected = if physical == logical {
                    0.0
                } else {
                    let comb = SLICE_LUT_TO_F_NS[physical] - SLICE_LUT_TO_F_NS[logical];
                    let setup = SLICE_SETUP_NS[physical] - SLICE_SETUP_NS[logical];
                    bias + 0.0f64.max(comb.max(setup))
                };
                assert_eq!(lut_pin_swap_move_ns(physical, logical, bias), expected);
            }
        }
    }
    // Moving onto a faster pin costs only the bias.
    assert_eq!(lut_pin_swap_move_ns(3, 0, 0.05), 0.05);
    assert!(lut_pin_swap_move_ns(0, 3, 0.05) > 0.05);
}

fn slice(init: u64, inputs: [Value; 4], output: u64, extra: &[(&str, &str)]) -> Value {
    let mut attrs = json!({"AGRV2K_REGISTER_INPUT_MODE": "NONE"});
    for (k, v) in extra {
        attrs[*k] = json!(v);
    }
    json!({
        "hide_name": 0,
        "type": "GENERIC_SLICE",
        "parameters": {"FF_USED": bin(0, 32), "INIT": bin(init, 16), "K": bin(4, 32)},
        "attributes": attrs,
        "port_directions": {"Q": "output", "F": "output", "CLK": "input", "I": "input"},
        "connections": {"Q": [], "F": [output], "CLK": ["x"], "I": inputs},
    })
}

fn netlist() -> Value {
    let x = || json!("x");
    let r = |k: usize| json!(RING[k]);
    let mut cells = serde_json::Map::new();
    for (k, &bit) in RING.iter().enumerate() {
        cells.insert(
            format!("ring{k}"),
            slice(0x5555, [r((k + 3) % 4), x(), x(), x()], bit, &[]),
        );
    }
    cells.insert(
        "mix".into(),
        slice(0xB4E1, [r(0), r(1), r(2), r(3)], 20, &[]),
    );
    cells.insert(
        "pair".into(),
        slice(0x2222, [r(0), r(2), x(), x()], 21, &[]),
    );
    // Self-loop: frozen.
    cells.insert(
        "loop".into(),
        slice(0x8888, [json!(22), r(1), x(), x()], 22, &[]),
    );
    // I0/I1 share a net.
    cells.insert(
        "dup".into(),
        slice(0x7878, [r(1), r(1), r(2), x()], 23, &[]),
    );
    cells.insert(
        "fixed".into(),
        slice(0x4444, [r(3), r(0), x(), x()], 24, &[("BEL", FIXED_BEL)]),
    );
    let mut nets = serde_json::Map::new();
    for (k, bit) in RING.iter().enumerate() {
        nets.insert(
            format!("r{k}"),
            json!({"hide_name": 0, "bits": [bit], "attributes": {}}),
        );
    }
    for (name, bit) in [
        ("mix", 20),
        ("pair", 21),
        ("loop", 22),
        ("dup", 23),
        ("fixed", 24),
    ] {
        nets.insert(
            name.into(),
            json!({"hide_name": 0, "bits": [bit], "attributes": {}}),
        );
    }
    document(Value::Object(cells), Value::Object(nets))
}

fn route(env: &[(&str, &str)]) -> Outcome {
    run(
        &devdb("strict"),
        &netlist(),
        env,
        &Invocation::route().heap().seed(1).ignore_loops(),
    )
}

#[derive(Clone, Debug)]
struct Cell {
    init: u64,
    inputs: Vec<Option<String>>,
    bel: String,
    attrs: Value,
}

/// Cells with `I` translated to net names, and the wires of each named net.
fn cells_and_routes(out: &Outcome) -> (BTreeMap<String, Cell>, HashMap<String, BTreeSet<String>>) {
    let module = out.top();
    let mut name_of = HashMap::new();
    let mut routes = HashMap::new();
    for (name, net) in module["netnames"].as_object().unwrap() {
        let bits = net["bits"].as_array().unwrap();
        if NET_NAMES.contains(&name.as_str()) && bits.len() == 1 {
            name_of.insert(bits[0].to_string(), name.clone());
            let routing = net["attributes"]["ROUTING"].as_str().unwrap_or("");
            let wires = routing.split(';').step_by(3).map(str::to_string).collect();
            routes.insert(name.clone(), wires);
        }
    }
    let mut cells = BTreeMap::new();
    for (name, cell) in out.cells() {
        if cell["type"] != "GENERIC_SLICE" || name.starts_with('$') {
            continue;
        }
        cells.insert(
            name.clone(),
            Cell {
                init: param(cell, "INIT"),
                inputs: conn(cell, "I")
                    .iter()
                    .map(|b| name_of.get(&b.to_string()).cloned())
                    .collect(),
                bel: attr(cell, "NEXTPNR_BEL")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string(),
                attrs: cell["attributes"].clone(),
            },
        );
    }
    (cells, routes)
}

/// Truth table keyed by the named nets feeding the cell.
fn function(cell: &Cell) -> (Vec<String>, Vec<u64>) {
    let names: Vec<String> = cell
        .inputs
        .iter()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let table = (0..1u32 << names.len())
        .map(|values| {
            let value =
                |n: &String| u64::from(values >> names.iter().position(|m| m == n).unwrap() & 1);
            let row: u64 = cell
                .inputs
                .iter()
                .enumerate()
                .filter_map(|(k, n)| n.as_ref().map(|n| value(n) << k))
                .sum();
            cell.init >> row & 1
        })
        .collect();
    (names, table)
}

/// Every connected input's net reaches the slice's own IMUX for that pin.
fn check_pins(cells: &BTreeMap<String, Cell>, routes: &HashMap<String, BTreeSet<String>>) {
    let re = regex::Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap();
    for (name, cell) in cells {
        let c = re.captures(&cell.bel).unwrap();
        let (x, y, z): (u32, u32, u32) = (
            c[1].parse().unwrap(),
            c[2].parse().unwrap(),
            c[3].parse().unwrap(),
        );
        for (k, net) in cell.inputs.iter().enumerate() {
            if let Some(net) = net {
                let wire = format!("X{x}Y{y}_IMUX{:02}", 4 * z + k as u32);
                assert!(
                    routes[net].contains(&wire),
                    "{name} I[{k}]: {net} misses {wire}"
                );
            }
        }
    }
}

/// From test_lut_pin_swap.py::test_unknown_value_is_an_error
#[test]
fn unknown_value_is_an_error() {
    let out = route(&[("AGRV2K_LUT_PIN_SWAP", "yes")]);
    out.assert_failed_with("AGRV2K_LUT_PIN_SWAP must be exactly 0 (off) or 1 (on, the default)");
}

/// From test_lut_pin_swap.py::test_unset_means_on_and_is_byte_identical_to_one
#[test]
fn unset_means_on_and_is_identical_to_one() {
    let unset = route(&[]);
    let one = route(&[("AGRV2K_LUT_PIN_SWAP", "1")]);
    unset.assert_ok();
    one.assert_ok();
    assert_eq!(unset.json, one.json);
    assert!(unset.has("LUT pin swap ON:"), "{}", unset.tail());
    assert!(unset.has("LUT pin swap rewrote"), "{}", unset.tail());
    let text = unset.json.as_ref().unwrap().to_string();
    assert!(text.contains("AGRV2K_LUT_PIN_PERM"));
    assert!(!text.contains("LUTPERM"));
}

/// From test_lut_pin_swap.py::test_zero_adds_nothing_and_is_byte_identical_to_the_previous_default
/// (the pinned hash of the previous default's routed JSON is not portable).
#[test]
fn zero_adds_nothing() {
    let zero = route(&[("AGRV2K_LUT_PIN_SWAP", "0")]);
    zero.assert_ok();
    let text = zero.json.as_ref().unwrap().to_string();
    assert!(!text.contains("LUTPERM") && !text.contains("AGRV2K_LUT_PIN_PERM"));
    assert!(!zero.has("LUT pin swap"));
}

/// From test_lut_pin_swap.py::test_forced_swaps_permute_init_and_land_on_the_physical_input
/// (also the freeze rules of test_freeze_rules_cover_afexe_and_packer_owned_shapes
/// that this netlist exercises: self-loop, user-fixed BEL, repeated net).
#[test]
fn forced_swaps_permute_init_and_land_on_the_physical_input() {
    let off = route(&[("AGRV2K_LUT_PIN_SWAP", "0")]);
    let on = route(&[
        ("AGRV2K_LUT_PIN_SWAP", "1"),
        ("AGRV2K_LUT_PIN_SWAP_TEST_DERANGE", "*"),
    ]);
    off.assert_ok();
    on.assert_ok();
    assert!(!on.json.as_ref().unwrap().to_string().contains("LUTPERM"));
    let (off_cells, _) = cells_and_routes(&off);
    let (on_cells, on_routes) = cells_and_routes(&on);
    check_pins(&on_cells, &on_routes);
    for line in [
        "froze 1 slice(s): LUT self-loop",
        "froze 1 slice(s): user-fixed location",
        "froze 2 input pin(s): net repeats on another input of the same LUT",
    ] {
        assert!(on.has(line), "missing {line:?}:\n{}", on.tail());
    }
    let swapped: BTreeSet<&str> = on_cells
        .iter()
        .filter(|(_, c)| c.attrs.get("AGRV2K_LUT_PIN_PERM").is_some())
        .map(|(n, _)| n.as_str())
        .collect();
    for name in ["mix", "pair", "dup", "ring0", "ring1", "ring2", "ring3"] {
        assert!(swapped.contains(name), "{name} not swapped");
    }
    assert!(!swapped.contains("loop") && !swapped.contains("fixed"));
    for name in ["loop", "fixed"] {
        assert_eq!(on_cells[name].inputs, off_cells[name].inputs);
        assert_eq!(on_cells[name].init, off_cells[name].init);
    }
    for name in swapped {
        let cell = &on_cells[name];
        let perm_text = cell.attrs["AGRV2K_LUT_PIN_PERM"].as_str().unwrap();
        let perm: Vec<usize> = perm_text
            .chars()
            .map(|c| c.to_digit(10).unwrap() as usize)
            .collect();
        let pre = int2(&cell.attrs["AGRV2K_LUT_PRESWAP_INIT"]);
        let mut sorted = perm.clone();
        sorted.sort();
        assert_eq!(sorted, [0, 1, 2, 3]);
        let perm: [usize; 4] = perm.try_into().unwrap();
        assert_eq!(permute_init(pre, perm), cell.init, "{name}");
        assert_eq!(pre, off_cells[name].init, "{name}");
        // Every swappable connected input moved; dup keeps I0/I1.
        for (logical, net) in off_cells[name].inputs.iter().enumerate() {
            let Some(net) = net else { continue };
            let frozen = name == "dup" && logical < 2;
            assert_eq!(
                perm[logical] == logical,
                frozen,
                "{name} {logical} {perm:?}"
            );
            assert_eq!(cell.inputs[perm[logical]].as_ref(), Some(net));
        }
        assert_eq!(function(cell), function(&off_cells[name]), "{name}");
    }
}

/// From test_lut_pin_swap.py::test_unforced_swap_builds_and_preserves_every_function
#[test]
fn unforced_swap_builds_and_preserves_every_function() {
    let off = route(&[("AGRV2K_LUT_PIN_SWAP", "0")]);
    let on = route(&[]);
    off.assert_ok();
    on.assert_ok();
    assert!(on.has("LUT pin swap ON:") && on.has("LUT pin swap rewrote"));
    let (off_cells, _) = cells_and_routes(&off);
    let (on_cells, on_routes) = cells_and_routes(&on);
    check_pins(&on_cells, &on_routes);
    assert_eq!(off_cells.len(), on_cells.len());
    for (name, cell) in &off_cells {
        assert_eq!(function(&on_cells[name]), function(cell), "{name}");
    }
}
