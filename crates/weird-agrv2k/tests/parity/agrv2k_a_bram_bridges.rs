//! BRAM BEL resolution, output reach, graph-derived address bridges and
//! shared-tree negotiation (pack-only).

use crate::agrv2k_a_support as support;

use crate::agrv2k_a_bram as bram;

use bram::*;
use serde_json::Value;
use std::path::Path;
use support::*;

const PINPACK: (&str, &str) = ("AGRV2K_BRAM_PINPACK", "1");
const HARDCONST: (&str, &str) = ("AGRV2K_BRAM_HARDCONST", "1");
const SITE: (&str, &str) = ("AGRV2K_BRAM_SITE_READ_PATHS", "1");
const GENERIC_LOCK: (&str, &str) = ("AGRV2K_BRAM_GENERIC_LOCK", "1");
const TRACE: (&str, &str) = ("AGRV2K_TRACE_BRAM_CORRIDORS", "1");

#[test]
fn multisite_ram_ownership_precedes_ingress_packing() {
    let mut design = unassigned_design(None);
    let ram = design["modules"]["top"]["cells"]["ram"].clone();
    design["modules"]["top"]["cells"]["ram2"] = ram;
    // The second RAM has no readout here; this test exercises array/clock
    // ownership without conflating it with output-bridge allocation.
    design["modules"]["top"]["cells"]["ram2"]["connections"]["DataOutA[0]"] = serde_json::json!([]);
    let env = [PINPACK, SITE, ("AGRV2K_BRAM_MULTISITE", "1")];
    let out = run(
        &devdb("strict_pcf_bram_multi"),
        &design,
        &env,
        &Invocation::pack_only(),
    );
    out.assert_ok();
    assert_eq!(
        attr(out.cell("ram"), "BEL"),
        Some(&Value::from("X13Y4_BRAM"))
    );
    assert_eq!(
        attr(out.cell("ram2"), "BEL"),
        Some(&Value::from("X13Y3_BRAM"))
    );
    design["modules"]["top"]["cells"]["ram"]["attributes"]["BEL"] = Value::from("X13Y4_BRAM");
    design["modules"]["top"]["cells"]["ram2"]["attributes"]["BEL"] = Value::from("X13Y4_BRAM");
    let out = run(
        &devdb("strict_pcf_bram_multi"),
        &design,
        &env,
        &Invocation::pack_only(),
    );
    out.assert_failed_with("two RAMs request the same physical array");
}

/// `test_native_bram_unassigned_output._pack`.
fn pack_output(bel: Option<&str>, site_profile: bool, graph: &str) -> Outcome {
    let mut env = vec![PINPACK];
    if site_profile {
        env.push(SITE);
    }
    run(
        &devdb(graph),
        &unassigned_design(bel),
        &env,
        &Invocation::pack_only(),
    )
}

fn column(header: &str, name: &str) -> usize {
    split_csv(header).iter().position(|c| c == name).unwrap()
}

/// `test_native_bram_unassigned_output._has_output_egress`.
fn has_output_egress(devdb: &Path, bel: &str) -> bool {
    let belpins = std::fs::read_to_string(devdb.join("dev_belpins.csv")).unwrap();
    let mut lines = belpins.lines();
    let header = lines.next().unwrap();
    let (b, p, w) = (
        column(header, "bel"),
        column(header, "pin"),
        column(header, "wire"),
    );
    let wire = lines
        .map(split_csv)
        .find(|r| r[b] == bel && r[p] == "DataOutA[0]")
        .map(|r| r[w].clone())
        .unwrap();
    let pips = std::fs::read_to_string(devdb.join("dev_pips.csv")).unwrap();
    let mut lines = pips.lines();
    let src = column(lines.next().unwrap(), "src");
    lines.any(|l| split_csv(l)[src] == wire)
}

/// From test_native_bram_unassigned_output.py::test_unassigned_bram_output_packs_without_site_profile
#[test]
fn unassigned_bram_output_packs_without_site_profile() {
    pack_output(None, false, "strict_pcf").assert_ok();
}

/// From test_native_bram_unassigned_output.py::test_site_profile_refuses_missing_or_non_bram_bel_by_name
#[test]
fn site_profile_refuses_missing_or_non_bram_bel_by_name() {
    for bel in [None, Some("X99Y99_BRAM"), Some("X14Y4_SLICE0")] {
        let out = pack_output(bel, true, "strict_pcf");
        let expected = if bel.is_none() {
            "site-read output requires an assigned or valid requested BRAM BEL"
        } else {
            "invalid requested BRAM BEL"
        };
        out.assert_failed_with(expected);
        assert!(!out.has("out_of_range"), "{bel:?}");
    }
}

/// From test_native_bram_unassigned_output.py::test_requested_bram_output_packs_at_every_site
#[test]
fn requested_bram_output_packs_at_every_site() {
    let db = devdb("strict_pcf_bram_site");
    for y in 1..=4 {
        let bel = format!("X13Y{y}_BRAM");
        assert!(has_output_egress(&db, &bel), "{bel}");
        for site_profile in [false, true] {
            let out = pack_output(Some(&bel), site_profile, "strict_pcf_bram_site");
            out.assert_ok();
            assert_eq!(
                attr(out.cell("ram"), "BEL"),
                Some(&Value::from(bel.clone()))
            );
        }
    }
}

/// From test_native_bram_unassigned_output.py::test_default_graph_packs_the_site_with_admitted_output
#[test]
fn default_graph_packs_the_site_with_admitted_output() {
    assert!(has_output_egress(&devdb("strict_pcf"), "X13Y4_BRAM"));
    for site_profile in [false, true] {
        pack_output(Some("X13Y4_BRAM"), site_profile, "strict_pcf").assert_ok();
    }
}

/// From test_native_bram_unassigned_output.py::test_packer_flag_cannot_supply_a_missing_graph_output
#[test]
fn packer_flag_cannot_supply_a_missing_graph_output() {
    let db = devdb("strict_pcf");
    for y in 1..=3 {
        let bel = format!("X13Y{y}_BRAM");
        assert!(!has_output_egress(&db, &bel), "{bel}");
        for site_profile in [false, true] {
            let out = pack_output(Some(&bel), site_profile, "strict_pcf");
            out.assert_failed_with(
                "BRAM output DataOutA[0] reaches slice input pins in only 0 tile(s)",
            );
            assert!(!out.has("out_of_range"));
        }
    }
}

/// `test_native_bram_bridges.run`.
fn pack_bridges(design: &Value, extra: &[(&str, &str)]) -> Outcome {
    let env = env_with(&[PINPACK, HARDCONST], extra);
    run(&devdb("strict"), design, &env, &Invocation::pack_only())
}

fn origin_of(out: &Outcome, memory: &str, bit: usize) -> (String, usize) {
    address_origin(out.cells(), &conn(out.cell(memory), "AddressA")[bit])
}

fn origin_of_consumer(out: &Outcome) -> (String, usize) {
    address_origin(out.cells(), &conn(out.cell("additional_consumer"), "I")[0])
}

/// From test_native_bram_bridges.py::test_default_bridges_disconnected_inputs_without_name_rules
#[test]
fn bridges_graph_disconnected_address_inputs_without_name_rules() {
    for memory in ["ram", "independent_memory_name"] {
        for addresses in [&[5][..], &[6], &[9], &[5, 6, 9]] {
            let out = pack_bridges(&bridge_design(addresses, false, None, memory), &[]);
            out.assert_ok();
            for &bit in addresses {
                assert_eq!(
                    origin_of(&out, memory, bit as usize),
                    (format!("mcu_haddr{}", bit + 2), 2),
                    "{memory} {addresses:?} bit {bit}"
                );
            }
        }
    }
}

/// From test_native_bram_bridges.py::test_reachable_input_stays_direct
#[test]
fn reachable_address_input_stays_direct() {
    let out = pack_bridges(&bridge_design(&[0], false, None, "ram"), &[]);
    out.assert_ok();
    assert_eq!(origin_of(&out, "ram", 0), ("mcu_haddr2".into(), 0));
    assert!(!out.has("inserted graph-disconnected"));
}

/// From test_native_bram_bridges.py::test_original_source_keeps_its_other_consumer
#[test]
fn bridged_source_keeps_its_other_consumer() {
    let out = pack_bridges(&bridge_design(&[5], false, Some(5), "ram"), &[]);
    out.assert_ok();
    assert_eq!(origin_of_consumer(&out), ("mcu_haddr7".into(), 0));
    assert_eq!(origin_of(&out, "ram", 5), ("mcu_haddr7".into(), 2));
}

/// `test_native_bram_bridges.assert_negotiated_address_paths`.
fn assert_negotiated_address_paths(out: &Outcome) {
    assert!(
        out.has("evicted generic BRAM")
            || out
                .log
                .lines()
                .any(|l| l.contains("jointly pre-routed AddressA[9]")
                    && l.contains("(expanded search)")),
        "{}",
        out.tail()
    );
    for bit in [5, 9, 11] {
        assert!(
            out.has(&format!("BRAM trace verified AddressA[{bit}] ")),
            "AddressA[{bit}]:\n{}",
            out.tail()
        );
    }
}

/// `test_native_bram_bridges.assert_shared_address_consumers_preserved`.
fn assert_shared_address_consumers_preserved(out: &Outcome, memory: &str) {
    let address = conn(out.cell(memory), "AddressA");
    let other = &conn(out.cell("additional_consumer"), "I")[0];
    assert_eq!(&address[5], other);
    assert_eq!(origin_of_consumer(out), ("mcu_haddr7".into(), 1));
    assert_eq!(origin_of(out, memory, 9), ("mcu_haddr11".into(), 1));
    assert_eq!(origin_of(out, memory, 11), ("mcu_haddr13".into(), 0));
}

/// From test_native_bram_bridges.py::test_opt_in_joint_allocator_negotiates_independent_generic_branches
#[test]
fn joint_allocator_negotiates_independent_generic_branches() {
    let out = pack_bridges(
        &bridge_design(&[5, 9, 11], true, None, "ram"),
        &[GENERIC_LOCK, TRACE],
    );
    out.assert_ok();
    assert_negotiated_address_paths(&out);
}

/// From test_native_bram_bridges.py::test_joint_allocator_preserves_consumers_when_rerouting_shared_branch
/// and test_native_bram_shared_requests.py::test_existing_shared_tree_keeps_consumers_after_rerouting
#[test]
fn joint_allocator_preserves_consumers_when_rerouting_shared_branch() {
    for memory in ["ram", "independent_shared_memory"] {
        let out = pack_bridges(
            &bridge_design(&[5, 9, 11], true, Some(5), memory),
            &[GENERIC_LOCK, TRACE],
        );
        out.assert_ok();
        assert_negotiated_address_paths(&out);
        assert_shared_address_consumers_preserved(&out, memory);
    }
}

/// From test_native_bram_shared_requests.py::test_shared_request_preserves_both_consumers_and_displaced_source
#[test]
fn shared_request_preserves_both_consumers_and_displaced_source() {
    for memory in ["ram", "independent_shared_memory"] {
        let out = pack_bridges(
            &bridge_design(&[5, 9, 11], true, Some(9), memory),
            &[GENERIC_LOCK, TRACE],
        );
        out.assert_ok();
        assert_negotiated_address_paths(&out);
        let address = conn(out.cell(memory), "AddressA");
        let other = &conn(out.cell("additional_consumer"), "I")[0];
        assert_eq!(&address[9], other);
        assert_eq!(origin_of_consumer(&out), ("mcu_haddr11".into(), 1));
        assert_eq!(origin_of(&out, memory, 5), ("mcu_haddr7".into(), 1));
        assert_eq!(origin_of(&out, memory, 11), ("mcu_haddr13".into(), 0));
    }
}

/// From test_native_bram_bridges.py::test_shared_branch_contention_still_refuses_without_joint_negotiation
#[test]
fn shared_branch_contention_refuses_without_joint_negotiation() {
    let out = pack_bridges(
        &bridge_design(&[5, 9, 11], true, Some(5), "ram"),
        &[GENERIC_LOCK, ("AGRV2K_NO_BRAM_JOINT", "1")],
    );
    out.assert_failed_with("no simultaneous strict-graph");
}

/// From test_native_bram_bridges.py::test_bridge_bisection_switch_preserves_old_refusal
#[test]
fn bridge_bisection_switch_preserves_old_refusal() {
    let out = pack_bridges(
        &bridge_design(&[5], false, None, "ram"),
        &[("AGRV2K_NO_BRAM_AUTOBRIDGE", "1"), GENERIC_LOCK],
    );
    out.assert_failed_with("no simultaneous strict-graph");
}
