//! Fabric AHB master request qualifiers and request payload: the vendor route
//! tables, the fail-closed packer guards and the ladder's no-retry rule.

use crate::agrv2k_a_support as support;

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use support::*;
use weird_agrv2k::agrv2k::{guard_fabric_ahb_dynamic_payload, guard_fabric_ahb_request_controls};
use weird_agrv2k::build::ladder::nonretryable_uarch_failure;
use weird_agrv2k::ctx::Ctx;
use weird_agrv2k::json::{ImportOptions, read_json};

type Row = HashMap<String, String>;

fn rows(name: &str) -> Vec<Row> {
    csv_rows(&chipdb().join(name))
}

fn signals(rows: &[Row]) -> BTreeSet<String> {
    rows.iter().map(|r| r["signal"].clone()).collect()
}

const CONTROL_SIGNALS: [&str; 11] = [
    "slave_ahb_hsel",
    "slave_ahb_hready",
    "slave_ahb_htrans[0]",
    "slave_ahb_htrans[1]",
    "slave_ahb_hsize[0]",
    "slave_ahb_hsize[1]",
    "slave_ahb_hsize[2]",
    "slave_ahb_hburst[0]",
    "slave_ahb_hburst[1]",
    "slave_ahb_hburst[2]",
    "slave_ahb_hwrite",
];

/// The eleven request controls in bit order, with their independent-FF BEL.
const CONTROLS: [(&str, &str); 11] = [
    ("HSEL", "X14Y7_SLICE14"),
    ("HREADY", "X14Y10_SLICE9"),
    ("HTRANS0", "X14Y7_SLICE11"),
    ("HTRANS1", "X16Y7_SLICE12"),
    ("HSIZE0", "X16Y10_SLICE14"),
    ("HSIZE1", "X17Y8_SLICE0"),
    ("HSIZE2", "X14Y10_SLICE10"),
    ("HBURST0", "X14Y7_SLICE12"),
    ("HBURST1", "X14Y10_SLICE14"),
    ("HBURST2", "X17Y8_SLICE2"),
    ("HWRITE", "X17Y8_SLICE12"),
];

const CONTROL_REFUSAL: &str = "agrv2k: fabric AHB master request controls match neither the exact shared safe-low oracle nor the exact eleven-source independent-FF oracle; dynamic request topology is unqualified and fails closed";

/// From test_mcu_slave_ahb_request_controls.py::test_all_request_qualifiers_have_exact_shared_routes_and_types
#[test]
fn request_qualifier_shared_routes_and_types() {
    let paths = rows("mcu_slave_ahb_request_control_paths.csv");
    let cfg = rows("mcu_slave_ahb_request_control_pip_cfg.csv");
    assert_eq!(paths.len(), 44);
    assert_eq!(cfg.len(), 13);
    assert_eq!(
        signals(&paths),
        CONTROL_SIGNALS.iter().map(|s| s.to_string()).collect()
    );
    let typed: BTreeMap<i64, &str> = weird_agrv2k::emit::mcu_ahb::TYPED_MCU
        .iter()
        .copied()
        .collect();
    let prims = std::fs::read_to_string(crate_dir().join("data/synth/prims.v")).unwrap();
    for (bit, (suffix, _)) in (165..).zip(CONTROLS) {
        let name = format!("MCU_SLAVE_AHB_{suffix}");
        assert_eq!(typed.get(&bit).copied(), Some(name.as_str()), "bit {bit}");
        assert!(prims.contains(&format!("module {name} ")), "{name}");
    }
}

/// From test_mcu_slave_ahb_request_controls.py::test_request_qualifier_independent_ff_oracle_is_exact (tables)
#[test]
fn independent_ff_oracle_tables_are_exact() {
    let paths = rows("mcu_slave_ahb_request_control_independent_paths.csv");
    let cfg = rows("mcu_slave_ahb_request_control_independent_pip_cfg.csv");
    assert_eq!(paths.len(), 54);
    assert_eq!(cfg.len(), 39);
    assert_eq!(
        signals(&paths),
        CONTROL_SIGNALS.iter().map(|s| s.to_string()).collect()
    );
    let configurable: BTreeSet<(String, String)> = paths
        .iter()
        .filter(|r| !r["dst_wire"].contains("_SinkMUXPseudo") && !r["dst_wire"].contains("_OMUX"))
        .map(|r| (r["src_wire"].clone(), r["dst_wire"].clone()))
        .collect();
    let cfg_edges: BTreeSet<(String, String)> = cfg
        .iter()
        .map(|r| (r["src_wire"].clone(), r["dst_wire"].clone()))
        .collect();
    assert_eq!(configurable, cfg_edges);
    assert_eq!(
        paths
            .iter()
            .filter(|r| r["dst_wire"].contains("_OMUX"))
            .count(),
        4
    );
    let evidence: BTreeSet<&str> = paths
        .iter()
        .chain(&cfg)
        .map(|r| r["evidence"].as_str())
        .collect();
    assert_eq!(
        evidence,
        BTreeSet::from(["retained-independent-ff-request-controls"])
    );
}

/// From test_mcu_slave_ahb_request_controls.py::test_request_control_policy_refusal_is_not_retried_as_routing
#[test]
fn request_control_refusal_is_not_retried() {
    let refusal = format!("ERROR: {CONTROL_REFUSAL}\nERROR: Packing design failed.\n");
    assert!(nonretryable_uarch_failure(&refusal));
    assert!(!nonretryable_uarch_failure(
        "ERROR: Failed to route arc 1.0 of net 'ordinary_net'\n"
    ));
}

/// From test_mcu_slave_ahb_request_payload_evidence.py::test_request_payload_vendor_routes_are_complete_but_not_claimed_open (tables)
#[test]
fn request_payload_vendor_routes_are_complete() {
    let paths = rows("mcu_slave_ahb_request_payload_paths.csv");
    let cfg = rows("mcu_slave_ahb_request_payload_pip_cfg.csv");
    assert_eq!(paths.len(), 301);
    assert_eq!(cfg.len(), 85);
    let expected: BTreeSet<String> = (0..32)
        .map(|b| format!("slave_ahb_haddr[{b}]"))
        .chain((0..32).map(|b| format!("slave_ahb_hwdata[{b}]")))
        .collect();
    assert_eq!(signals(&paths), expected);
    let mut roots: BTreeMap<&str, usize> = BTreeMap::new();
    for r in paths.iter().filter(|r| r["step"] == "0") {
        *roots.entry(r["src_wire"].as_str()).or_default() += 1;
    }
    assert_eq!(
        roots,
        BTreeMap::from([("X14Y12_OMUX00", 15), ("X14Y12_OMUX02", 49)])
    );
}

fn clears(cfg: &[Row]) -> usize {
    cfg.iter()
        .map(|r| r["clear_selectors"].split(';').count())
        .sum()
}

/// From test_mcu_slave_ahb_request_payload_evidence.py::test_haddr2_dynamic_route_is_one_exact_registered_lane_and_fails_closed (tables)
#[test]
fn haddr2_dynamic_route_is_one_exact_registered_lane() {
    let paths = rows("mcu_slave_ahb_haddr2_dynamic_paths.csv");
    let cfg = rows("mcu_slave_ahb_haddr2_dynamic_pip_cfg.csv");
    assert_eq!(paths.len(), 5);
    assert_eq!(cfg.len(), 4);
    assert_eq!(
        signals(&paths),
        BTreeSet::from(["slave_ahb_haddr[2]".to_string()])
    );
    let steps: Vec<&str> = paths.iter().map(|r| r["step"].as_str()).collect();
    assert_eq!(steps, ["0", "1", "2", "3", "4"]);
    assert_eq!(paths[0]["src_wire"], "X18Y9_OMUX47");
    assert_eq!(paths[4]["dst_wire"], "X0Y5_SinkMUXPseudo47");
    let evidence: BTreeSet<&str> = paths
        .iter()
        .chain(&cfg)
        .map(|r| r["evidence"].as_str())
        .collect();
    assert_eq!(
        evidence,
        BTreeSet::from(["retained-independent-register-haddr2"])
    );
    assert_eq!(clears(&cfg), 40);
}

/// From test_mcu_slave_ahb_request_payload_evidence.py::test_haddr29_sram_base_route_shares_exact_hsel_source_and_fails_closed (tables)
#[test]
fn haddr29_sram_base_route_shares_the_hsel_first_hop() {
    let paths = rows("mcu_slave_ahb_haddr29_sram_base_paths.csv");
    let cfg = rows("mcu_slave_ahb_haddr29_sram_base_pip_cfg.csv");
    let controls = rows("mcu_slave_ahb_request_control_independent_paths.csv");
    assert_eq!(paths.len(), 4);
    assert_eq!(cfg.len(), 3);
    assert_eq!(
        signals(&paths),
        BTreeSet::from(["slave_ahb_haddr[29]".to_string()])
    );
    let steps: Vec<&str> = paths.iter().map(|r| r["step"].as_str()).collect();
    assert_eq!(steps, ["0", "1", "2", "3"]);
    assert_eq!(paths[0]["src_wire"], "X14Y7_OMUX44");
    assert_eq!(paths[3]["dst_wire"], "X0Y5_SinkMUXPseudo74");
    let evidence: BTreeSet<&str> = paths
        .iter()
        .chain(&cfg)
        .map(|r| r["evidence"].as_str())
        .collect();
    assert_eq!(
        evidence,
        BTreeSet::from(["retained-independent-register-haddr29"])
    );
    assert_eq!(clears(&cfg), 29);
    let mut hsel: Vec<&Row> = controls
        .iter()
        .filter(|r| r["signal"] == "slave_ahb_hsel")
        .collect();
    hsel.sort_by_key(|r| r["step"].parse::<i32>().unwrap());
    assert_eq!(paths[0]["src_wire"], hsel[0]["src_wire"]);
    assert_eq!(paths[0]["dst_wire"], hsel[0]["dst_wire"]);
    assert_ne!(paths[1]["dst_wire"], hsel[1]["dst_wire"]);
}

/// From test_mcu_slave_ahb_request_payload_evidence.py::test_haddr2_dynamic_policy_refusal_is_not_retried_as_routing
/// and ::test_haddr29_sram_base_policy_refusal_is_not_retried_as_routing
#[test]
fn payload_refusals_are_not_retried() {
    for refusal in [
        "ERROR: agrv2k: fabric AHB HADDR[2] matches neither the exact shared safe-low source nor the exact X18Y9_SLICE15 registered source; arbitrary dynamic payload topologies fail closed\nERROR: Packing design failed.\n",
        "ERROR: agrv2k: dynamic fabric AHB HADDR[29] is admitted only on the exact X14Y7_SLICE14 registered HSEL net; arbitrary SRAM-base payload topologies fail closed\nERROR: Packing design failed.\n",
        "ERROR: agrv2k: fabric AHB request payload matches neither the complete exact shared safe-low tree nor a qualified HADDR[2] dynamic profile; arbitrary dynamic payload topologies fail closed\n",
    ] {
        assert!(nonretryable_uarch_failure(refusal), "{refusal}");
    }
}

// ---- the packer guards, on netlists read into a bare context.

/// Netlist under construction: cells and nets by name.
#[derive(Default)]
struct Net {
    cells: Map<String, Value>,
    nets: Map<String, Value>,
    next: u64,
}

impl Net {
    fn bit(&mut self, name: &str) -> u64 {
        if let Some(n) = self.nets.get(name) {
            return n["bits"][0].as_u64().unwrap();
        }
        self.next += 1;
        let bit = 100 + self.next;
        self.nets
            .insert(name.into(), json!({"bits": [bit], "attributes": {}}));
        bit
    }

    /// A combinational or registered slice driving net `out` (from F or Q).
    fn slice(&mut self, name: &str, out: &str, init: u64, ff: bool, bel: Option<&str>) {
        let bit = self.bit(out);
        let mut attrs = Map::new();
        if let Some(bel) = bel {
            attrs.insert("BEL".into(), json!(bel));
        }
        self.cells.insert(
            name.into(),
            json!({
                "type": "GENERIC_SLICE",
                "parameters": {"K": "100", "INIT": bin(init, 16), "FF_USED": if ff { "1" } else { "0" }},
                "attributes": attrs,
                "port_directions": {"I": "input", "F": "output", "Q": "output"},
                "connections": {"I": ["x", "x", "x", "x"],
                                "F": if ff { json!([]) } else { json!([bit]) },
                                "Q": if ff { json!([bit]) } else { json!([]) }},
            }),
        );
    }

    /// The pinned zero dual-output constant of the payload tree.
    fn dual_const(&mut self, bel: &str) {
        let f0 = self.bit("low_omux0");
        let f2 = self.bit("low_omux2");
        self.cells.insert(
            "request_low".into(),
            json!({
                "type": "AGRV2K_DUAL_LUT_CONST",
                "parameters": {"VALUE": "0"},
                "attributes": {"BEL": bel},
                "port_directions": {"F0": "output", "F2": "output"},
                "connections": {"F0": [f0], "F2": [f2]},
            }),
        );
    }

    fn sink(&mut self, name: &str, ty: &str, net: &str) {
        let bit = self.bit(net);
        self.cells.insert(
            name.into(),
            json!({
                "type": ty, "parameters": {}, "attributes": {},
                "port_directions": {"DOUT": "input"},
                "connections": {"DOUT": [bit]},
            }),
        );
    }

    fn control(&mut self, suffix: &str, net: &str) {
        self.sink(
            &format!("control_{suffix}"),
            &format!("MCU_SLAVE_AHB_{suffix}"),
            net,
        );
    }

    fn ctx(self) -> Ctx {
        let mut ctx = Ctx::default();
        ctx.dev.lut_k = 4;
        let doc = document(Value::Object(self.cells), Value::Object(self.nets));
        read_json(&mut ctx, &doc.to_string(), &ImportOptions::default()).unwrap();
        ctx
    }
}

/// Eleven controls on one combinational source.
fn shared_controls(name: &str, init: u64, ff: bool, bel: &str) -> Net {
    let mut n = Net::default();
    n.slice(name, "request_low", init, ff, Some(bel));
    for (suffix, _) in CONTROLS {
        n.control(suffix, "request_low");
    }
    n
}

fn control_refusal(ctx: &Ctx) -> String {
    guard_fabric_ahb_request_controls(ctx)
        .expect_err("guard admitted")
        .to_string()
}

/// From test_mcu_slave_ahb_request_controls.py::test_request_qualifiers_fail_closed_outside_exact_shared_safe_low (admitted case)
#[test]
fn shared_safe_low_request_controls_are_admitted() {
    let ctx = shared_controls("safe_low", 0, false, "X14Y12_SLICE0").ctx();
    guard_fabric_ahb_request_controls(&ctx).unwrap();
    assert!(
        ctx.log.lines().iter().any(|l| l.contains(
            "admitted 11 fabric AHB request control(s) on the exact shared safe-low oracle"
        )),
        "{:?}",
        ctx.log.lines()
    );
}

/// From test_mcu_slave_ahb_request_controls.py::test_request_qualifiers_fail_closed_outside_exact_shared_safe_low
#[test]
fn request_controls_fail_closed_outside_the_shared_safe_low_oracle() {
    // Wrong BEL, non-zero INIT, registered source.
    for (init, ff, bel) in [
        (0, false, "X14Y12_SLICE1"),
        (0x0001, false, "X14Y12_SLICE0"),
        (0, true, "X14Y12_SLICE0"),
    ] {
        let ctx = shared_controls("safe_low", init, ff, bel).ctx();
        assert_eq!(control_refusal(&ctx), CONTROL_REFUSAL, "{init} {ff} {bel}");
    }
    // Two different safe-low nets.
    let mut n = Net::default();
    n.slice("low_a", "low_a", 0, false, Some("X14Y12_SLICE0"));
    n.slice("low_b", "low_b", 0, false, Some("X14Y12_SLICE0"));
    for (i, (suffix, _)) in CONTROLS.iter().enumerate() {
        n.control(suffix, if i == 5 { "low_b" } else { "low_a" });
    }
    assert_eq!(control_refusal(&n.ctx()), CONTROL_REFUSAL);
}

fn independent_controls(moved: Option<usize>, count: usize) -> Net {
    let mut n = Net::default();
    for (i, (suffix, bel)) in CONTROLS.iter().enumerate().take(count) {
        let bel = if moved == Some(i) {
            "X20Y12_SLICE0"
        } else {
            bel
        };
        let net = format!("control_q{i}");
        n.slice(&format!("control_ff{i}"), &net, 0xAAAA, true, Some(bel));
        n.control(suffix, &net);
    }
    n
}

/// From test_mcu_slave_ahb_request_controls.py::test_request_qualifier_independent_ff_oracle_is_exact
#[test]
fn independent_ff_oracle_admits_only_the_exact_eleven_sources() {
    let ctx = independent_controls(None, 11).ctx();
    guard_fabric_ahb_request_controls(&ctx).unwrap();
    assert!(ctx.log.lines().iter().any(|l| l.contains(
        "admitted all 11 fabric AHB request controls on the exact independent-FF oracle"
    )));
    for moved in [0, 4, 10] {
        let ctx = independent_controls(Some(moved), 11).ctx();
        assert_eq!(control_refusal(&ctx), CONTROL_REFUSAL, "moved {moved}");
    }
    // A partial independent composition is not admitted either.
    assert_eq!(
        control_refusal(&independent_controls(None, 10).ctx()),
        CONTROL_REFUSAL
    );
}

/// From test_mcu_slave_ahb_request_controls.py::test_request_qualifiers_fail_closed_outside_exact_shared_safe_low (through pack)
#[test]
fn request_control_refusal_stops_packing() {
    let mut n = shared_controls("safe_low", 0x0001, false, "X14Y12_SLICE0");
    n.cells.insert(
        "clock".into(),
        json!({"type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
               "port_directions": {"CLK": "output"}, "connections": {"CLK": [3]}}),
    );
    let doc = document(Value::Object(n.cells), Value::Object(n.nets));
    let out = run(&devdb("strict"), &doc, &[], &Invocation::pack_only());
    out.assert_failed_with(CONTROL_REFUSAL);
    assert!(nonretryable_uarch_failure(&out.log));
}

/// The 64 payload endpoints: HADDR[b] and HWDATA[b] on the dual safe-low
/// constant, with `haddr2`/`haddr29` replaced as given.
fn payload(haddr2: Option<&str>, haddr29: Option<&str>) -> Net {
    let mut n = Net::default();
    n.dual_const("X14Y12_DUAL_SLICE0");
    for b in 0..32 {
        let low = if b % 2 == 0 { "low_omux0" } else { "low_omux2" };
        let net = match b {
            2 => haddr2.unwrap_or(low),
            29 => haddr29.unwrap_or(low),
            _ => low,
        };
        n.sink(&format!("haddr{b}"), "MCU_DOUT", net);
        n.sink(&format!("hwdata{b}"), "MCU_DOUT", low);
    }
    n
}

const HADDR2_REFUSAL: &str = "agrv2k: fabric AHB request payload matches neither the complete exact shared safe-low tree nor a qualified HADDR[2] dynamic profile; arbitrary dynamic payload topologies fail closed";
const HADDR29_REFUSAL: &str = "agrv2k: dynamic fabric AHB HADDR[29] is admitted only on the exact X14Y7_SLICE14 registered HSEL net; arbitrary SRAM-base payload topologies fail closed";

/// From test_mcu_slave_ahb_request_payload_evidence.py::test_haddr2_dynamic_route_is_one_exact_registered_lane_and_fails_closed (guard)
#[test]
fn haddr2_dynamic_payload_admits_only_the_exact_register() {
    // The complete shared safe-low tree passes silently.
    let ctx = payload(None, None).ctx();
    guard_fabric_ahb_dynamic_payload(&ctx).unwrap();

    let mut n = payload(Some("haddr2_dynamic"), None);
    n.slice(
        "haddr2_reg",
        "haddr2_dynamic",
        0xAAAA,
        true,
        Some("X18Y9_SLICE15"),
    );
    let ctx = n.ctx();
    guard_fabric_ahb_dynamic_payload(&ctx).unwrap();
    assert!(ctx.log.lines().iter().any(|l| l.contains(
        "admitted one exact registered HADDR[2] source with 63 safe-low fabric AHB payload lanes"
    )));

    for (ff, bel) in [(true, "X18Y9_SLICE14"), (false, "X18Y9_SLICE15")] {
        let mut n = payload(Some("haddr2_dynamic"), None);
        n.slice("haddr2_reg", "haddr2_dynamic", 0xAAAA, ff, Some(bel));
        let err = guard_fabric_ahb_dynamic_payload(&n.ctx()).unwrap_err();
        assert_eq!(err.to_string(), HADDR2_REFUSAL, "{ff} {bel}");
    }
}

/// From test_mcu_slave_ahb_request_payload_evidence.py::test_haddr29_sram_base_route_shares_exact_hsel_source_and_fails_closed (guard)
#[test]
fn haddr29_sram_base_payload_must_share_the_exact_hsel_register() {
    // HADDR[29] on a register other than the HSEL one fails closed.
    let mut n = payload(Some("haddr2_dynamic"), Some("sram_base"));
    n.slice(
        "haddr2_reg",
        "haddr2_dynamic",
        0xAAAA,
        true,
        Some("X18Y9_SLICE15"),
    );
    n.slice(
        "sram_base_reg",
        "sram_base",
        0xAAAA,
        true,
        Some("X14Y7_SLICE14"),
    );
    let err = guard_fabric_ahb_dynamic_payload(&n.ctx()).unwrap_err();
    assert_eq!(err.to_string(), HADDR29_REFUSAL);

    // Shared with the exact HSEL net, with HADDR[0:1] on the HSIZE[0]/[2]
    // registers: the SRAM-base profile.
    let mut n = payload(Some("haddr2_dynamic"), Some("control_q0"));
    n.slice(
        "haddr2_reg",
        "haddr2_dynamic",
        0xAAAA,
        true,
        Some("X18Y9_SLICE15"),
    );
    for (i, (suffix, bel)) in CONTROLS.iter().enumerate() {
        let net = format!("control_q{i}");
        n.slice(&format!("control_ff{i}"), &net, 0xAAAA, true, Some(bel));
        n.control(suffix, &net);
    }
    // haddr0 <- HSIZE0 (control_q4), haddr1 <- HSIZE2 (control_q6).
    n.sink("haddr0", "MCU_DOUT", "control_q4");
    n.sink("haddr1", "MCU_DOUT", "control_q6");
    let ctx = n.ctx();
    guard_fabric_ahb_dynamic_payload(&ctx).unwrap();
    assert!(ctx.log.lines().iter().any(|l| l.contains(
        "admitted exact HADDR[2], HADDR[29]/HSEL, and HADDR[0:1]/HSIZE shared-source fabric AHB payload profile with 60 safe-low lanes"
    )));

    // The same HSEL net but the register away from X14Y7_SLICE14.
    let mut n = payload(Some("haddr2_dynamic"), Some("hsel_q"));
    n.slice(
        "haddr2_reg",
        "haddr2_dynamic",
        0xAAAA,
        true,
        Some("X18Y9_SLICE15"),
    );
    n.slice("hsel_reg", "hsel_q", 0xAAAA, true, Some("X14Y7_SLICE13"));
    n.control("HSEL", "hsel_q");
    let err = guard_fabric_ahb_dynamic_payload(&n.ctx()).unwrap_err();
    assert_eq!(err.to_string(), HADDR29_REFUSAL);
}
