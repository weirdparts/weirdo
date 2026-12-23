//! BRAM packing rules: a constant-high write enable is refused or admitted
//! only on the board-proven shape, and a narrow-egress output lane is
//! re-driven through a bound identity bridge.

use crate::agrv2k_a_support as support;

use serde_json::{Value, json};
use support::*;

const ENV: [(&str, &str); 2] = [("AGRV2K_BRAM_PINPACK", "1"), ("AGRV2K_BRAM_HARDCONST", "1")];

const REFUSAL: &str = "The generic control-blob path has no silicon-qualified";
const ADMITTED: &str = "admitted because this x18 BRAM's own read side is real";

/// One BRAM at X13Y4 with port-A width code `width`, `WeA` tied to `we`
/// (`None`: unconnected) and DataOutA[`lane`] read by a slice when `read`.
fn bram(width: u64, we: Option<&str>, read: bool, lane: usize) -> Value {
    let out = format!("DataOutA[{lane}]");
    let mut ram = json!({
        "type": "ALTA_BRAM9K",
        "parameters": {"PORTA_WIDTH": bin(width, 5), "PORTB_WIDTH": bin(width, 5)},
        "attributes": {"BEL": "X13Y4_BRAM"},
        "port_directions": {out.clone(): "output", "Clk0": "input"},
        "connections": {out: [2], "Clk0": [3]},
    });
    if let Some(we) = we {
        ram["port_directions"]["WeA"] = json!("input");
        ram["connections"]["WeA"] = json!([we]);
    }
    let mut cells = json!({
        "ram": ram,
        "clock": {"type": "MCU_BUS_CLOCK", "attributes": {}, "parameters": {},
                  "port_directions": {"CLK": "output"}, "connections": {"CLK": [3]}},
    });
    if read {
        cells["sink"] = json!({
            "type": "GENERIC_SLICE", "attributes": {},
            "parameters": {"K": "100", "INIT": bin(0xAAAA, 16), "FF_USED": "0"},
            "port_directions": {"I": "input", "F": "output", "Q": "output"},
            "connections": {"I": [2, "x", "x", "x"], "F": [], "Q": []},
        });
    }
    document(
        cells,
        json!({"read": {"bits": [2], "attributes": {}}, "clock": {"bits": [3], "attributes": {}}}),
    )
}

fn pack(design: &Value, extra: &[(&str, &str)]) -> Outcome {
    let env: Vec<(&str, &str)> = ENV.iter().chain(extra).copied().collect();
    run(&devdb("strict"), design, &env, &Invocation::pack_only())
}

/// From test_bram_constant_write_enable.py::test_pack_bram_localize_const_admits_a_proven_x18_unconditional_write_with_real_read
/// and ::test_inferred_write_bram_with_constant_high_we_is_now_admitted_with_a_warning
#[test]
fn x18_unconditional_write_with_real_read_is_admitted_with_a_warning() {
    let out = pack(&bram(0, Some("1"), true, 0), &[]);
    out.assert_ok();
    assert!(!out.has(REFUSAL));
    assert!(
        out.log
            .lines()
            .any(|l| l.starts_with("Warning:") && l.contains(ADMITTED)),
        "{}",
        out.tail()
    );
    // WeA stays a real driven net, not dropped.
    let wea = conn(out.cell("ram"), "WeA");
    assert!(
        !wea.is_empty() && wea.iter().all(Value::is_u64),
        "WeA {wea:?}"
    );
}

/// From test_bram_constant_write_enable.py (module doc: every other width, an x18 write
/// without a real read, and AGRV2K_NO_BRAM_OUTREG_WRITETHRU keep the refusal)
#[test]
fn other_unconditional_writes_are_refused() {
    let message = "agrv2k: BRAM pin 'WeA' is tied to a constant 1 (an unconditional write-enable). The generic control-blob path has no silicon-qualified write-enabled default for this shape, so silently dropping it would fold the image to the read-only ROM control blob. Route a dynamic write-enable signal, pair the write with a live Port-B read, add a real read on this port at x18, or use --qualified-bram-write.";
    for (design, extra) in [
        (bram(0, Some("1"), false, 0), &[][..]),
        (bram(8, Some("1"), true, 0), &[][..]),
        (
            bram(0, Some("1"), true, 0),
            &[("AGRV2K_NO_BRAM_OUTREG_WRITETHRU", "1")][..],
        ),
    ] {
        let out = pack(&design, extra);
        out.assert_failed_with(message);
        assert!(!out.has(ADMITTED));
    }
}

/// From test_bram_constant_write_enable.py::test_genuine_readonly_bram_does_not_trip_the_write_enable_guard
#[test]
fn read_only_bram_does_not_trip_the_write_enable_guard() {
    for we in [None, Some("0")] {
        let out = pack(&bram(0, we, true, 0), &[]);
        out.assert_ok();
        assert!(!out.has("unconditional write-enable"), "{}", out.tail());
    }
}

/// From test_bram_output_reach_bridge.py::test_bram_output_reach_bridge_pass_is_present_and_ordered
/// and ::test_bram_output_reach_bridge_names_are_json_safe
#[test]
fn narrow_egress_output_lane_gets_a_bound_identity_bridge() {
    let out = pack(&bram(0, None, true, 12), &[]);
    out.assert_ok();
    let name = "ram_DataOutA_12_OUTBRIDGE";
    let bridge = out.cell(name);
    assert_eq!(
        attr(bridge, "AGRV2K_BRAM_OUTPUT_BRIDGE"),
        Some(&json!("DataOutA[12]"))
    );
    assert_eq!(param(bridge, "FF_USED"), 0);
    // The consumer now reads the bridge; the bridge reads the lane on the
    // one input its identity truth table passes through.
    let f = &conn(bridge, "F")[0];
    assert_eq!(&conn(out.cell("sink"), "I")[0], f);
    let lane = &conn(out.cell("ram"), "DataOutA")[0];
    let inputs = conn(bridge, "I");
    let pin = inputs.iter().position(|b| b == lane).expect("bridge input");
    let truth = param(bridge, "INIT");
    assert!((0..16).all(|a| (truth >> a) & 1 == (a >> pin) & 1));
    let line = out
        .log
        .lines()
        .find(|l| l.contains("BRAM output DataOutA[12] egress reaches few slice pins"))
        .unwrap_or_else(|| panic!("no bridge line:\n{}", out.tail()));
    assert!(
        line.contains(&format!("through identity LUT '{name}' at X14Y4_SLICE")),
        "{line}"
    );

    // The kill switch leaves the lane unbridged.
    let off = pack(
        &bram(0, None, true, 12),
        &[("AGRV2K_NO_BRAM_OUTPUT_REACH_BRIDGE", "1")],
    );
    off.assert_ok();
    assert!(!off.cells().contains_key(name));
    assert!(!off.has("egress reaches few slice pins"));
}

/// From test_bram_output_reach_bridge.py (a lane with broad egress is left alone)
#[test]
fn broad_egress_output_lane_is_not_reach_bridged() {
    let out = pack(&bram(0, None, true, 0), &[]);
    out.assert_ok();
    assert!(!out.cells().keys().any(|n| n.ends_with("OUTBRIDGE")));
    assert!(!out.has("egress reaches few slice pins"));
}
