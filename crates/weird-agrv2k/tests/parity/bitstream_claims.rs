//! Behaviour carried over from the reference engine's claim-policy, D0 default-promotion and routing-selector admission
//! tests (`test_claim_policy.py`, `test_d0_default_promotion.py`,
//! `test_routing_selector_admission.py`).

use std::path::{Path, PathBuf};
use weird_agrv2k::data::Data;
use weird_agrv2k::options::Options;
use weird_agrv2k::routing::RoutingSelectorTables;
use weird_agrv2k::routing::selectors::{
    CleanEdges, nonportable_translation, relative_edges, rmux_identity_conflicts,
};
use weird_agrv2k::validate::claims::{Claim, PolicyDecision, evaluate_policy, permission_error};
use weird_agrv2k::validate::registry_tables::OPTIONS;

const ROUTING_OPTION: &str = "AGRV2K_ROUTING_SELECTOR_EXPERIMENT";
const APPROVAL: &str = "d0_default_promotion_approval.json";

fn data_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn chipdb() -> PathBuf {
    data_root().join("chipdb")
}

fn options(vars: &[(&str, &str)]) -> Options {
    Options::from_vars(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())))
}

fn evaluate(vars: &[(&str, &str)]) -> anyhow::Result<PolicyDecision> {
    evaluate_policy(&options(vars), &chipdb())
}

fn refusal(vars: &[(&str, &str)]) -> String {
    match evaluate(vars) {
        Ok(decision) => panic!("policy admitted {vars:?}: {:?}", decision.policy),
        Err(error) => format!("{error:#}"),
    }
}

fn assert_refused(vars: &[(&str, &str)], phrase: &str) {
    let message = refusal(vars);
    assert!(
        message.contains(phrase),
        "expected {phrase:?} in refusal of {vars:?}:\n{message}"
    );
}

fn selected<'a>(decision: &'a PolicyDecision, name: &str) -> Vec<&'a serde_json::Value> {
    decision
        .selected
        .iter()
        .filter(|row| row["name"] == name)
        .collect()
}

fn option_claim(name: &str) -> (&'static str, Claim) {
    let (_, _, _, maturity, claim) = OPTIONS
        .iter()
        .find(|(option, ..)| *option == name)
        .unwrap_or_else(|| panic!("{name} is not registered"));
    (
        maturity,
        claim.expect("registered option has claim metadata"),
    )
}

/// `test_claim_policy._claim`: an approved, reviewed claim at `tier`.
fn claim(tier: &'static str) -> Claim {
    Claim {
        evidence_tier: tier,
        conflict_count: 0,
        unknown_count: 0,
        negative_conflict: false,
        individual_only: false,
        statistical_trials: None,
        statistical_failures: None,
        statistical_images: None,
        statistical_contexts: None,
        statistical_sram_cycles: None,
        has_evidence_refs: true,
        emits: true,
        approval_state: "approved",
        approved: true,
        reviewed: true,
    }
}

fn statistical() -> Claim {
    Claim {
        statistical_trials: Some(300),
        statistical_failures: Some(0),
        statistical_images: Some(10),
        statistical_contexts: Some(3),
        statistical_sram_cycles: Some(3),
        ..claim("statistically_silicon_validated")
    }
}

fn explicit(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// A scratch chipdb root, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "parity-bitstream-claims-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    /// A chipdb holding an (unread) D0 amendment approval artifact.
    fn with_approval(name: &str) -> Scratch {
        let scratch = Scratch::new(name);
        std::fs::write(scratch.0.join(APPROVAL), "{}\n").unwrap();
        scratch
    }

    /// Link the real selector tables in so `RoutingSelectorTables::load` reaches admission.
    fn link_selector_tables(&self) {
        for name in ["sel_map.json", "sel_edge_pairs.agdb"] {
            std::os::unix::fs::symlink(chipdb().join(name), self.0.join(name)).unwrap();
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------------------------------------
// test_claim_policy.py
// ---------------------------------------------------------------------------------------------

/// From test_claim_policy.py::test_default_release_policy_admits_the_preexisting_v4_surface
#[test]
fn default_policy_is_release_strict_and_selects_only_release_items() {
    let decision = evaluate(&[]).unwrap();
    assert_eq!(decision.policy, "release-strict");
    assert!(!decision.selected.is_empty());
    for row in &decision.selected {
        assert_eq!(row["maturity"], "release", "{row}");
    }
}

/// From test_claim_policy.py::test_qualified_retained_replay_option_is_release_scoped
#[test]
fn qualified_retained_replay_profiles_are_release_options() {
    let name = "AGRV2K_QUALIFIED_RETAINED_REPLAY";
    assert_eq!(option_claim(name).1.evidence_tier, "individually_qualified");
    for profile in [
        "mcu-ahb-bank16-read-word0",
        "mcu-ahb-bank16-public-scratch4",
    ] {
        let decision = evaluate(&[(name, profile)]).unwrap();
        let rows = selected(&decision, name);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["maturity"], "release");
        assert_eq!(rows[0]["value"], profile);
    }
}

/// From test_claim_policy.py::test_qualified_retained_replay_unknown_profile_fails_before_emission
#[test]
fn unknown_qualified_retained_replay_profile_is_refused() {
    assert_refused(
        &[("AGRV2K_QUALIFIED_RETAINED_REPLAY", "arbitrary")],
        "option:AGRV2K_QUALIFIED_RETAINED_REPLAY: unknown qualified retained replay profile: arbitrary",
    );
}

/// From test_claim_policy.py::test_direct_d_site_list_is_a_qualified_narrowing_not_a_new_feature
#[test]
fn direct_d_site_list_is_a_release_narrowing() {
    let name = "AGRV2K_DIRECT_D_SITES";
    assert_eq!(option_claim(name).1.evidence_tier, "individually_qualified");
    let decision = evaluate(&[
        ("AGRV2K_DIRECT_D", "1"),
        (name, "X14Y11_SLICE4;X14Y11_SLICE7"),
    ])
    .unwrap();
    let rows = selected(&decision, name);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["value"], "X14Y11_SLICE4;X14Y11_SLICE7");
    assert_eq!(rows[0]["maturity"], "release");
}

/// From test_claim_policy.py::test_direct_d_site_list_cannot_broaden_the_release_pool
#[test]
fn direct_d_site_list_cannot_broaden_the_release_pool() {
    assert_refused(
        &[
            ("AGRV2K_DIRECT_D", "1"),
            ("AGRV2K_DIRECT_D_SITES", "X14Y11_SLICE4;X15Y8_SLICE12"),
        ],
        "option:AGRV2K_DIRECT_D_SITES: strict builds require an exact subset of X14Y11_SLICE4..7; outside \
         qualified pool: X15Y8_SLICE12",
    );
}

/// From test_claim_policy.py::test_direct_d_experiment_site_still_uses_its_own_evidence_gate
#[test]
fn direct_d_experiment_site_still_needs_differential_evidence() {
    let experiment = "AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT";
    assert_refused(
        &[
            ("AGRV2K_STRICT_POLICY", "experimental-strict"),
            ("AGRV2K_EXPERIMENTAL_FEATURES", experiment),
            ("AGRV2K_DIRECT_D", "1"),
            ("AGRV2K_DIRECT_D_SITES", "X15Y8_SLICE12"),
            (experiment, "1"),
        ],
        "differential or higher",
    );
}

/// From test_claim_policy.py::test_direct_d_site_list_requires_its_parent_presentation
#[test]
fn direct_d_site_list_requires_direct_d() {
    assert_refused(
        &[("AGRV2K_DIRECT_D_SITES", "X14Y11_SLICE4")],
        "option:AGRV2K_DIRECT_D_SITES: internal narrowing list requires AGRV2K_DIRECT_D=1",
    );
}

/// From test_claim_policy.py::test_research_unsafe_preserves_recovered_direct_d_sites
#[test]
fn research_unsafe_admits_recovered_direct_d_sites() {
    let decision = evaluate(&[
        ("AGRV2K_STRICT_POLICY", "research-unsafe"),
        ("AGRV2K_RESEARCH_UNSAFE", "1"),
        ("AGRV2K_DIRECT_D", "1"),
        ("AGRV2K_DIRECT_D_SITES", "X99Y99_SLICE99"),
    ])
    .unwrap();
    assert_eq!(decision.policy, "research-unsafe");
}

/// From test_claim_policy.py::test_pad_free_non_l48_devices_are_build_supported
#[test]
fn pad_free_builds_are_admitted_on_every_package() {
    for device in ["AGRV2KQ32", "AGRV2KL64", "AGRV2KL100"] {
        for policy in ["release-strict", "experimental-strict"] {
            let decision = evaluate(&[("AGRV2K_DEVICE", device), ("AGRV2K_STRICT_POLICY", policy)])
                .unwrap_or_else(|e| panic!("{device} {policy}: {e:#}"));
            assert_eq!(decision.policy, policy);
        }
    }
}

/// From test_claim_policy.py::test_electrical_surface_still_fails_closed_for_unqualified_packages
#[test]
fn electrical_surface_is_refused_on_unqualified_packages() {
    for device in ["AGRV2KL64", "AGRV2KL100"] {
        for policy in ["release-strict", "experimental-strict"] {
            for option in [
                "AGRV2K_PHYSICAL_IO",
                "AGRV2K_LEDPADS",
                "AGRV2K_PADFEED_TOP",
                "AGRV2K_HARDEN_PADFEED",
                "AGRV2K_LEFT_PAD_OUT",
            ] {
                let mut vars = vec![
                    ("AGRV2K_DEVICE", device),
                    ("AGRV2K_STRICT_POLICY", policy),
                    (option, "1"),
                ];
                if policy == "experimental-strict" {
                    vars.push(("AGRV2K_EXPERIMENTAL_FEATURES", option));
                }
                let message = refusal(&vars);
                assert!(
                    message.contains(&format!(
                        "option:AGRV2K_DEVICE={device}: strict emission of a physical/electrical surface ("
                    )) && message.contains("qualified only for AGRV2KL48"),
                    "{device} {policy} {option}:\n{message}"
                );
            }
        }
    }
}

/// From test_claim_policy.py::test_research_unsafe_still_admits_electrical_surface_on_unqualified_packages
#[test]
fn research_unsafe_admits_electrical_surface_on_unqualified_packages() {
    let decision = evaluate(&[
        ("AGRV2K_STRICT_POLICY", "research-unsafe"),
        ("AGRV2K_RESEARCH_UNSAFE", "1"),
        ("AGRV2K_DEVICE", "AGRV2KL100"),
        ("AGRV2K_PHYSICAL_IO", "1"),
    ])
    .unwrap();
    assert_eq!(decision.policy, "research-unsafe");
}

/// From test_claim_policy.py::test_part_must_name_a_known_family_part
#[test]
fn part_must_name_a_known_family_part() {
    assert_refused(
        &[("AGRV2K_PART", "BOGUS")],
        "option:AGRV2K_PART: unknown AG32 family part 'BOGUS'",
    );
}

/// From test_claim_policy.py::test_part_must_match_the_selected_device
#[test]
fn part_must_match_the_selected_device() {
    assert_refused(
        &[
            ("AGRV2K_DEVICE", "AGRV2KL100"),
            ("AGRV2K_PART", "AG32VF303CCT6"),
        ],
        "option:AGRV2K_PART=AG32VF303CCT6: package AGRV2KL48 does not match AGRV2K_DEVICE=AGRV2KL100",
    );
}

/// From test_claim_policy.py::test_part_consistent_with_device_is_admitted_on_a_pad_free_build
#[test]
fn part_matching_device_is_admitted_on_a_pad_free_build() {
    let decision = evaluate(&[
        ("AGRV2K_DEVICE", "AGRV2KL100"),
        ("AGRV2K_PART", "AG32VF407VGT6"),
    ])
    .unwrap();
    assert_eq!(decision.policy, "release-strict");
    let rows = selected(&decision, "AGRV2K_PART");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["value"], "AG32VF407VGT6");
    assert_eq!(
        option_claim("AGRV2K_PART").1.evidence_tier,
        "individually_qualified"
    );
}

/// From test_claim_policy.py::test_missing_metadata_fails_closed
#[test]
fn missing_claim_metadata_fails_closed() {
    assert_eq!(
        permission_error("option:missing", "release", None, "release-strict", &[]).as_deref(),
        Some("option:missing: missing claim metadata (fail closed)")
    );
}

/// From test_claim_policy.py::test_differential_evidence_is_experimental_only
#[test]
fn differential_evidence_is_experimental_only() {
    let differential = claim("differentially_validated");
    let trial = explicit(&["trial"]);
    assert_eq!(
        permission_error(
            "option:trial",
            "release",
            Some(&differential),
            "release-strict",
            &trial
        )
        .as_deref(),
        Some(
            "option:trial: release-strict requires statistical or individual evidence after review"
        )
    );
    assert_eq!(
        permission_error(
            "option:trial",
            "experimental",
            Some(&differential),
            "experimental-strict",
            &trial
        ),
        None
    );
}

/// From test_claim_policy.py::test_statistical_release_floor_and_rule_of_three_are_enforced
#[test]
fn statistical_release_floor_is_enforced() {
    let valid = statistical();
    assert_eq!(
        permission_error(
            "feature:trial",
            "release",
            Some(&valid),
            "release-strict",
            &[]
        ),
        None
    );
    let short = Claim {
        statistical_trials: Some(299),
        ..valid
    };
    let error = permission_error(
        "feature:trial",
        "release",
        Some(&short),
        "release-strict",
        &[],
    )
    .unwrap();
    assert!(
        error.starts_with("feature:trial: statistical tier requires >=300 zero-failure trials"),
        "{error}"
    );
}

/// From test_claim_policy.py::test_individual_only_domain_rejects_statistical_admission
#[test]
fn individual_only_domain_rejects_statistical_evidence() {
    let clock = Claim {
        individual_only: true,
        ..statistical()
    };
    assert_eq!(
        permission_error(
            "feature:clock",
            "release",
            Some(&clock),
            "release-strict",
            &[]
        )
        .as_deref(),
        Some("feature:clock: individual-only domain cannot be admitted by statistical evidence")
    );
}

/// From test_claim_policy.py::test_experimental_selection_must_be_explicit_and_at_least_differential
#[test]
fn experimental_selection_must_be_explicit_and_at_least_differential() {
    assert_eq!(
        permission_error(
            "option:trial",
            "experimental",
            Some(&claim("differentially_validated")),
            "experimental-strict",
            &[]
        )
        .as_deref(),
        Some("option:trial: experimental-strict requires an explicit feature ID")
    );
    assert_eq!(
        permission_error(
            "option:trial",
            "experimental",
            Some(&claim("decoded")),
            "experimental-strict",
            &explicit(&["trial"])
        )
        .as_deref(),
        Some("option:trial: experimental-strict requires differential or higher evidence")
    );
}

/// From test_claim_policy.py::test_archival_emission_is_never_strict_and_nonemitting_diagnostic_is_safe
#[test]
fn archival_emission_is_refused_and_non_emitting_diagnostic_is_admitted() {
    assert_eq!(
        permission_error(
            "option:old",
            "archival",
            Some(&claim("decoded")),
            "experimental-strict",
            &explicit(&["old"])
        )
        .as_deref(),
        Some("option:old: archival/unmapped emission is incompatible with strict policy")
    );
    let trace = Claim {
        emits: false,
        ..claim("decoded")
    };
    assert_eq!(
        permission_error(
            "option:trace",
            "diagnostic",
            Some(&trace),
            "release-strict",
            &[]
        ),
        None
    );
}

/// From test_claim_policy.py::test_current_decoded_experiment_is_rejected_without_promotion
#[test]
fn decoded_experiment_is_refused_even_when_explicit() {
    let name = "AGRV2K_X9_Q5_ALT_EXPERIMENT";
    assert_eq!(option_claim(name).1.evidence_tier, "decoded");
    assert_refused(
        &[
            ("AGRV2K_STRICT_POLICY", "experimental-strict"),
            ("AGRV2K_EXPERIMENTAL_FEATURES", name),
            (name, "1"),
        ],
        &format!("option:{name}: experimental-strict requires differential or higher evidence"),
    );
}

/// From test_claim_policy.py::test_research_unsafe_requires_explicit_gate_and_preserves_unqualified_data
/// and test_d0_default_promotion.py::test_research_unsafe_stays_the_only_flag_gated_predicted_surface
#[test]
fn research_unsafe_requires_its_gate_and_then_admits_unqualified_data() {
    assert_refused(
        &[("AGRV2K_STRICT_POLICY", "research-unsafe")],
        "research-unsafe requires AGRV2K_RESEARCH_UNSAFE=1; use the explicit CLI flag",
    );
    let decision = evaluate(&[
        ("AGRV2K_STRICT_POLICY", "research-unsafe"),
        ("AGRV2K_RESEARCH_UNSAFE", "1"),
        ("AGRV2K_DEVICE", "AGRV2KL100"),
        ("AGRV2K_XBAR_FULL", "1"),
        ("AGRV2K_MESH_TEMPLATE", "1"),
    ])
    .unwrap();
    assert_eq!(decision.policy, "research-unsafe");
    for name in [
        "AGRV2K_RESEARCH_UNSAFE",
        "AGRV2K_XBAR_FULL",
        "AGRV2K_MESH_TEMPLATE",
    ] {
        assert_eq!(selected(&decision, name).len(), 1, "{name} not selected");
    }
}

/// From test_claim_policy.py::test_bram_b4_config_is_differential_experimental_only
#[test]
fn bram_b4_config_is_differential_and_experimental_only() {
    let name = "AGRV2K_BRAM_EXPERIMENTAL_CONFIG";
    let (maturity, metadata) = option_claim(name);
    assert_eq!(maturity, "experimental");
    assert_eq!(metadata.evidence_tier, "differentially_validated");
    assert_eq!(metadata.approval_state, "approved");
    assert!(metadata.approved && metadata.reviewed);
    assert_refused(
        &[(name, "1")],
        &format!("option:{name}: release-strict requires release maturity"),
    );
    assert_refused(
        &[("AGRV2K_STRICT_POLICY", "experimental-strict"), (name, "1")],
        &format!("option:{name}: experimental-strict requires an explicit feature ID"),
    );
    let decision = evaluate(&[
        ("AGRV2K_STRICT_POLICY", "experimental-strict"),
        ("AGRV2K_EXPERIMENTAL_FEATURES", name),
        (name, "1"),
    ])
    .unwrap();
    let rows = selected(&decision, name);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["maturity"], "experimental");
}

/// From test_claim_policy.py::test_no_ffbridge_registered_experimental_so_exemption_is_load_bearing
/// and test_no_ffbridge_is_exempt_under_release_strict
#[test]
fn no_ffbridge_is_an_experimental_option_exempt_under_release_strict() {
    let name = "AGRV2K_NO_FFBRIDGE";
    assert_eq!(option_claim(name).0, "experimental");
    let decision = evaluate(&[(name, "1")]).unwrap();
    assert_eq!(decision.policy, "release-strict");
    let rows = selected(&decision, name);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["maturity"], "experimental");
}

/// From test_claim_policy.py::test_a_non_exempted_experimental_flag_still_fails_release_strict
#[test]
fn non_exempt_experimental_flag_is_refused_under_release_strict() {
    assert_refused(
        &[("AGRV2K_NO_INTRA_RMUX", "1")],
        "option:AGRV2K_NO_INTRA_RMUX: release-strict requires release maturity",
    );
}

/// From test_claim_policy.py::test_q32_electrical_surface_is_admitted_under_strict_policy
#[test]
fn q32_electrical_surface_is_admitted_under_release_strict() {
    let decision = evaluate(&[
        ("AGRV2K_DEVICE", "AGRV2KQ32"),
        ("AGRV2K_STRICT_POLICY", "release-strict"),
        ("AGRV2K_PHYSICAL_IO", "1"),
    ])
    .unwrap();
    assert_eq!(decision.policy, "release-strict");
}

// ---------------------------------------------------------------------------------------------
// test_d0_default_promotion.py
// ---------------------------------------------------------------------------------------------

/// From test_d0_default_promotion.py::test_live_shipped_gate_is_unapproved_and_default_denies_routing_rows
#[test]
fn shipped_chipdb_has_no_d0_approval_and_selects_no_routing_rows() {
    assert!(!chipdb().join(APPROVAL).exists());
    let decision = evaluate(&[]).unwrap();
    assert_eq!(decision.policy, "release-strict");
    assert!(
        decision
            .selected
            .iter()
            .all(|row| row["kind"] != "routing_selector")
    );
    assert!(decision.routing_binding().is_none());
}

/// From test_d0_default_promotion.py::test_gate_approved_promotes_witnessed_rows_to_default
/// (Rust: the amendment path is not ported, so an approval artifact is refused, never applied)
#[test]
fn d0_approval_artifact_is_refused_by_the_claim_policy() {
    let root = Scratch::with_approval("policy");
    let error = evaluate_policy(&options(&[]), &root.0).unwrap_err();
    assert!(
        format!("{error:#}").contains(
            "the D0 default-promotion routing admission (d0_default_promotion_approval.json) is not ported"
        ),
        "{error:#}"
    );
}

/// From test_d0_default_promotion.py::test_gate_approved_promotes_witnessed_rows_to_default
/// (Rust: the routing selector tables refuse the unported amendment path)
#[test]
fn d0_approval_artifact_is_refused_by_the_routing_tables() {
    let root = Scratch::with_approval("tables");
    root.link_selector_tables();
    let data = Data::new(data_root(), root.0.to_str());
    let error = RoutingSelectorTables::load(&data, &options(&[]))
        .err()
        .expect("approval artifact must be refused");
    assert_eq!(
        format!("{error:#}"),
        "D0 default-promotion approval artifacts are not supported by this generator"
    );
}

/// From test_d0_default_promotion.py::test_differentially_validated_is_default_denied_without_amendment
#[test]
fn differential_routing_claim_is_default_denied_under_release_strict() {
    let (maturity, routing) = option_claim(ROUTING_OPTION);
    assert_eq!(maturity, "experimental");
    let differential = Claim {
        approval_state: "approved",
        ..claim("differentially_validated")
    };
    assert_eq!(
        permission_error(
            &format!("option:{ROUTING_OPTION}"),
            "experimental",
            Some(&differential),
            "release-strict",
            &[]
        )
        .as_deref(),
        Some("option:AGRV2K_ROUTING_SELECTOR_EXPERIMENT: release-strict requires release maturity")
    );
    assert!(
        permission_error(
            &format!("option:{ROUTING_OPTION}"),
            maturity,
            Some(&routing),
            "release-strict",
            &[]
        )
        .is_some()
    );
}

/// From test_d0_default_promotion.py::test_default_promotion_is_inactive_outside_release_strict
/// and test_default_promotion_does_not_activate_off_l48
#[test]
fn d0_approval_is_ignored_outside_release_strict_l48() {
    let root = Scratch::with_approval("scope");
    let decision = evaluate_policy(
        &options(&[("AGRV2K_STRICT_POLICY", "experimental-strict")]),
        &root.0,
    )
    .unwrap();
    assert_eq!(decision.policy, "experimental-strict");
    let decision = evaluate_policy(
        &options(&[
            ("AGRV2K_DEVICE", "AGRV2KQ32"),
            ("AGRV2K_STRICT_POLICY", "research-unsafe"),
            ("AGRV2K_RESEARCH_UNSAFE", "1"),
        ]),
        &root.0,
    )
    .unwrap();
    assert_eq!(decision.policy, "research-unsafe");
    let decision = evaluate_policy(&options(&[("AGRV2K_DEVICE", "AGRV2KQ32")]), &root.0).unwrap();
    assert_eq!(decision.policy, "release-strict");
}

// ---------------------------------------------------------------------------------------------
// test_routing_selector_admission.py
// ---------------------------------------------------------------------------------------------

/// From test_routing_selector_admission.py::test_activation_fails_closed_outside_exact_experimental_contract
#[test]
fn routing_selector_experiment_fails_closed_outside_its_contract() {
    let base = [
        ("AGRV2K_DEVICE", "AGRV2KL48"),
        ("AGRV2K_EXPERIMENTAL_FEATURES", ROUTING_OPTION),
        (ROUTING_OPTION, "1"),
    ];
    let with = |extra: &[(&'static str, &'static str)]| {
        let mut vars: Vec<(&str, &str)> = base.to_vec();
        for &(key, value) in extra {
            vars.retain(|(k, _)| *k != key);
            vars.push((key, value));
        }
        vars
    };
    let strict = ("AGRV2K_STRICT_POLICY", "experimental-strict");
    let cases: [(Vec<(&str, &str)>, &str); 4] = [
        (
            with(&[]),
            "routing selectors require experimental-strict policy",
        ),
        (
            with(&[strict, ("AGRV2K_EXPERIMENTAL_FEATURES", "")]),
            "routing selector experiment requires its explicit feature ID",
        ),
        (
            with(&[strict, ("AGRV2K_DEVICE", "AGRV2KL100")]),
            "routing selector admission is scoped to AGRV2KL48/L48",
        ),
        (
            with(&[strict]),
            "the experimental routing-selector admission (AGRV2K_ROUTING_SELECTOR_EXPERIMENT) is not ported",
        ),
    ];
    for (vars, phrase) in &cases {
        assert_refused(vars, phrase);
    }
    let data = Data::new(data_root(), None);
    let tables_error = |vars: &[(&str, &str)]| {
        RoutingSelectorTables::load(&data, &options(vars))
            .err()
            .map(|e| format!("{e:#}"))
            .expect("routing tables must refuse the experiment")
    };
    for (vars, phrase) in &cases[..3] {
        assert_eq!(tables_error(vars), *phrase);
    }
    assert_eq!(
        tables_error(&cases[3].0),
        "routing selector admission rows (L48 experimental-strict) are not supported by this generator"
    );
}

/// From test_routing_selector_admission.py::test_an_admitted_row_cannot_override_exact_rmux_source_identity
/// (Rust has no admitted rows; the refusal itself lives in `nonportable_translation`)
#[test]
fn rmux_translation_naming_another_exact_source_is_withdrawn() {
    let mut clean = CleanEdges::default();
    let rmux = u64::from(clean.families.intern(b"RMUX").unwrap());
    let key = |dx: u64, dy: u64, di: u64, sx: u64, sy: u64, si: u64| {
        dx << 56 | dy << 48 | rmux << 40 | di << 32 | rmux << 24 | sx << 16 | sy << 8 | si
    };
    clean.map.insert(key(2, 5, 31, 6, 5, 21), (5, 6));
    clean.map.insert(key(1, 4, 31, 1, 8, 67), (5, 6));
    let relative = relative_edges(&clean, false);
    let conflicts = rmux_identity_conflicts(&clean, &relative);
    assert!(nonportable_translation(
        &clean,
        &conflicts,
        "X5Y4_RMUX21",
        "X1Y4_RMUX31"
    ));
    // The exact edges themselves stay portable.
    assert!(!nonportable_translation(
        &clean,
        &conflicts,
        "X6Y5_RMUX21",
        "X2Y5_RMUX31"
    ));
    assert!(!nonportable_translation(
        &clean,
        &conflicts,
        "X1Y8_RMUX67",
        "X1Y4_RMUX31"
    ));
}
