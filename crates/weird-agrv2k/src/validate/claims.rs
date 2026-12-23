//! Fail-closed D0 maturity/evidence claim policy for emission (`claim_policy.py`).

use super::registry_tables::{
    CONSTANTS, ELECTRICAL_OPTIONS, FEATURE_OVERRIDES, FEATURES, OPTIONS, PART_NAMES, PARTS,
};
use crate::options::Options;
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

/// The `ClaimMetadata` fields `_permission_error` reads.
#[derive(Clone, Copy, Debug)]
pub struct Claim {
    pub evidence_tier: &'static str,
    pub conflict_count: i64,
    pub unknown_count: i64,
    pub negative_conflict: bool,
    pub individual_only: bool,
    pub statistical_trials: Option<i64>,
    pub statistical_failures: Option<i64>,
    pub statistical_images: Option<i64>,
    pub statistical_contexts: Option<i64>,
    pub statistical_sram_cycles: Option<i64>,
    pub has_evidence_refs: bool,
    pub emits: bool,
    pub approval_state: &'static str,
    pub approved: bool,
    pub reviewed: bool,
}

/// `PolicyDecision`. `selected` carries kind/name/maturity (and option values); the claim
/// metadata itself is only needed by the policy sidecar, which is not ported.
#[derive(Clone, Debug)]
pub struct PolicyDecision {
    pub policy: String,
    pub selected: Vec<Value>,
    pub explicit_experimental: Vec<String>,
}

impl PolicyDecision {
    /// The `routing_selector_manifest` binding, compared against the routing emitter's.
    pub fn routing_binding(&self) -> Option<&Value> {
        self.selected
            .iter()
            .find(|item| item["kind"] == "routing_selector_manifest")
    }
}

pub fn is_registered(name: &str) -> bool {
    OPTIONS.iter().any(|(option, ..)| *option == name)
}

const TIERS: [&str; 4] = [
    "decoded",
    "differentially_validated",
    "statistically_silicon_validated",
    "individually_qualified",
];

pub fn permission_error(
    name: &str,
    maturity: &str,
    claim: Option<&Claim>,
    policy: &str,
    explicit: &[String],
) -> Option<String> {
    let Some(claim) = claim else {
        return Some(format!("{name}: missing claim metadata (fail closed)"));
    };
    if !TIERS.contains(&claim.evidence_tier) {
        return Some(format!(
            "{name}: missing or invalid evidence tier (fail closed)"
        ));
    }
    if policy == "research-unsafe" {
        return None;
    }
    if claim.conflict_count != 0 || claim.unknown_count != 0 || claim.negative_conflict {
        return Some(format!(
            "{name}: claim metadata records conflicts, unknowns, or negative contradiction"
        ));
    }
    if claim.individual_only && claim.evidence_tier == "statistically_silicon_validated" {
        return Some(format!(
            "{name}: individual-only domain cannot be admitted by statistical evidence"
        ));
    }
    if claim.evidence_tier == "statistically_silicon_validated" {
        let below = |value: Option<i64>, min: i64| value.is_none_or(|v| v < min);
        if below(claim.statistical_trials, 300)
            || claim.statistical_failures != Some(0)
            || below(claim.statistical_images, 10)
            || below(claim.statistical_contexts, 3)
            || below(claim.statistical_sram_cycles, 3)
            || 3.0 / claim.statistical_trials.unwrap() as f64 > 0.01
        {
            return Some(format!(
                "{name}: statistical tier requires >=300 zero-failure trials, 10 images, 3 contexts, 3 SRAM cycles, \
                 and a <=1% rule-of-three bound"
            ));
        }
    }
    if claim.evidence_tier == "individually_qualified" && !claim.has_evidence_refs {
        return Some(format!(
            "{name}: individual qualification requires an oracle/evidence reference"
        ));
    }
    if !claim.emits && maturity == "diagnostic" {
        return None;
    }
    if maturity == "archival" {
        return Some(format!(
            "{name}: archival/unmapped emission is incompatible with strict policy"
        ));
    }
    if policy == "release-strict" {
        if maturity != "release" {
            return Some(format!("{name}: release-strict requires release maturity"));
        }
        if !["statistically_silicon_validated", "individually_qualified"]
            .contains(&claim.evidence_tier)
        {
            return Some(format!(
                "{name}: release-strict requires statistical or individual evidence after review"
            ));
        }
        if !["approved", "preexisting_v4"].contains(&claim.approval_state)
            || !claim.approved
            || !claim.reviewed
        {
            return Some(format!(
                "{name}: release-strict requires recorded approval and review"
            ));
        }
        return None;
    }
    if policy == "experimental-strict" {
        if maturity == "release" {
            return permission_error(name, maturity, Some(claim), "release-strict", explicit);
        }
        if maturity == "diagnostic" && !claim.emits {
            return None;
        }
        let bare = name.strip_prefix("option:").unwrap_or(name);
        if !explicit.iter().any(|e| e == name || e == bare) {
            return Some(format!(
                "{name}: experimental-strict requires an explicit feature ID"
            ));
        }
        if !TIERS[1..].contains(&claim.evidence_tier) {
            return Some(format!(
                "{name}: experimental-strict requires differential or higher evidence"
            ));
        }
        return None;
    }
    Some(format!("unsupported strict policy '{policy}'"))
}

fn option_is_active(
    name: &str,
    default: Option<&str>,
    kind: &str,
    maturity: &str,
    options: &Options,
) -> bool {
    if maturity == "release" {
        return true;
    }
    if options.env(name).is_none() {
        return false;
    }
    let value = options.raw(name);
    if kind == "flag" {
        return value.is_some_and(|v| !v.is_empty());
    }
    value.is_some_and(|v| !v.is_empty()) && value != default
}

fn direct_d_sites_error(options: &Options, policy: &str) -> Option<String> {
    let raw = options.raw("AGRV2K_DIRECT_D_SITES").unwrap_or("");
    if raw.is_empty() || policy == "research-unsafe" {
        return None;
    }
    if !options.enabled("AGRV2K_DIRECT_D") {
        return Some(
            "option:AGRV2K_DIRECT_D_SITES: internal narrowing list requires AGRV2K_DIRECT_D=1"
                .into(),
        );
    }
    let mut allowed: BTreeSet<String> = [
        "X14Y11_SLICE4",
        "X14Y11_SLICE5",
        "X14Y11_SLICE6",
        "X14Y11_SLICE7",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if options.enabled("AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT") {
        allowed.insert("X15Y8_SLICE12".into());
    }
    allowed.extend(
        options
            .raw("AGRV2K_DIRECT_D_EXTRA_SITES")
            .unwrap_or("")
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    );
    let site = Regex::new(r"^X\d+Y\d+_SLICE\d+$").unwrap();
    let invalid: BTreeSet<&str> = raw
        .split(';')
        .map(str::trim)
        .filter(|t| !site.is_match(t) || !allowed.contains(*t))
        .collect();
    if invalid.is_empty() {
        return None;
    }
    Some(format!(
        "option:AGRV2K_DIRECT_D_SITES: strict builds require an exact subset of X14Y11_SLICE4..7; outside \
         qualified pool: {}",
        invalid.into_iter().collect::<Vec<_>>().join(",")
    ))
}

fn vendor_out_slice_error(options: &Options, policy: &str) -> Option<String> {
    let raw = options.raw("AGRV2K_VENDOR_OUT_SLICE").unwrap_or("");
    if raw.is_empty() || policy == "research-unsafe" {
        return None;
    }
    if ["14,9,4", "14,9,8", "14,9,10", "14,9,15"].contains(&raw) {
        return None;
    }
    Some(format!(
        "option:AGRV2K_VENDOR_OUT_SLICE: strict builds require an exact pad_output_qualified_L48.csv F/Q \
         presentation; outside qualified pool: {raw}"
    ))
}

fn part_device_error(options: &Options) -> Option<String> {
    let part_name = options.env("AGRV2K_PART")?;
    let Some((_, device_id)) = PARTS.iter().find(|(part, _)| *part == part_name) else {
        let _ = PART_NAMES;
        return Some(format!(
            "option:AGRV2K_PART: unknown AG32 family part '{part_name}'"
        ));
    };
    let device = options.raw("AGRV2K_DEVICE").unwrap_or("");
    if *device_id != device {
        return Some(format!(
            "option:AGRV2K_PART={part_name}: package {device_id} does not match AGRV2K_DEVICE={device}"
        ));
    }
    None
}

/// `routing_admission.selected_rows` for the row sets weirdo builds can reach: none. The
/// experimental (L48, experimental-strict) and amendment-promoted default paths are refused.
fn routing_selected_rows(options: &Options, chipdb_root: &Path) -> Result<()> {
    let policy = options.raw("AGRV2K_STRICT_POLICY").unwrap_or("");
    let device = options.raw("AGRV2K_DEVICE").unwrap_or("");
    if options.enabled("AGRV2K_ROUTING_SELECTOR_EXPERIMENT") {
        let explicit: BTreeSet<&str> = options
            .raw("AGRV2K_EXPERIMENTAL_FEATURES")
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if policy != "experimental-strict" {
            bail!("routing selectors require experimental-strict policy");
        }
        let option = "AGRV2K_ROUTING_SELECTOR_EXPERIMENT";
        if !explicit.contains(option) && !explicit.contains(format!("option:{option}").as_str()) {
            bail!("routing selector experiment requires its explicit feature ID");
        }
        if device != "AGRV2KL48" {
            bail!("routing selector admission is scoped to AGRV2KL48/L48");
        }
        bail!(
            "the experimental routing-selector admission (AGRV2K_ROUTING_SELECTOR_EXPERIMENT) is not ported"
        );
    }
    if policy == "release-strict"
        && device == "AGRV2KL48"
        && chipdb_root
            .join("d0_default_promotion_approval.json")
            .is_file()
    {
        bail!(
            "the D0 default-promotion routing admission (d0_default_promotion_approval.json) is not ported"
        );
    }
    Ok(())
}

/// `evaluate_policy(options)`; `chipdb_root` is `options.raw("AGRV2K_DATA", packaged chipdb)`.
pub fn evaluate_policy(options: &Options, chipdb_root: &Path) -> Result<PolicyDecision> {
    let policy = options
        .raw("AGRV2K_STRICT_POLICY")
        .unwrap_or("")
        .to_string();
    let explicit: Vec<String> = options
        .raw("AGRV2K_EXPERIMENTAL_FEATURES")
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut selected = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    if policy == "research-unsafe" && !options.enabled("AGRV2K_RESEARCH_UNSAFE") {
        errors.push(
            "research-unsafe requires AGRV2K_RESEARCH_UNSAFE=1; use the explicit CLI flag".into(),
        );
    }
    errors.extend(direct_d_sites_error(options, &policy));
    errors.extend(vendor_out_slice_error(options, &policy));
    errors.extend(part_device_error(options));
    if let Err(error) = super::retained::selected_profile(options) {
        errors.push(format!("option:AGRV2K_QUALIFIED_RETAINED_REPLAY: {error}"));
    }
    if let Err(error) = routing_selected_rows(options, chipdb_root) {
        errors.push(error.to_string());
    }
    let device = options.raw("AGRV2K_DEVICE").unwrap_or("");
    if !["AGRV2KL48", "AGRV2KQ32"].contains(&device) && policy != "research-unsafe" {
        let active: Vec<&str> = ELECTRICAL_OPTIONS
            .iter()
            .copied()
            .filter(|name| options.enabled(name))
            .collect();
        let package_outputs = policy == "release-strict"
            && crate::front::package_outputs::from_options(device, options)
                .is_ok_and(|pcf| !pcf.is_empty());
        if !active.is_empty()
            && !(package_outputs
                && active.iter().all(|opt| {
                    matches!(
                        *opt,
                        "AGRV2K_PHYSICAL_IO"
                            | "AGRV2K_LEDPADS"
                            | "AGRV2K_HARDEN_PADFEED"
                            | "AGRV2K_PADFEED_TOP"
                    )
                }))
        {
            errors.push(format!(
                "option:AGRV2K_DEVICE={device}: strict emission of a physical/electrical surface ({}) is \
                 qualified only for AGRV2KL48; Q32, L64, and L100 remain recovered, unqualified post-release \
                 package electrical data. A pad-free, fabric-logic-only build for this device is build-supported \
                 and does not hit this gate.",
                active.join(", ")
            ));
        }
    }
    for &(feature_id, maturity, evidence_tier, has_evidence) in FEATURES {
        let electrical = feature_id == "clocks" || feature_id == "physical_io";
        let mut claim = Claim {
            evidence_tier,
            conflict_count: 0,
            unknown_count: 0,
            negative_conflict: false,
            individual_only: electrical,
            statistical_trials: None,
            statistical_failures: None,
            statistical_images: None,
            statistical_contexts: None,
            statistical_sram_cycles: None,
            has_evidence_refs: has_evidence,
            emits: true,
            approval_state: "preexisting_v4",
            approved: true,
            reviewed: true,
        };
        if let Some((_, approval, review)) =
            FEATURE_OVERRIDES.iter().find(|(id, ..)| *id == feature_id)
        {
            if let Some(approval) = approval {
                claim.approval_state = approval;
            }
            if let Some(review) = review {
                claim.reviewed = !review.is_empty();
            }
        }
        let name = format!("feature:{feature_id}");
        errors.extend(permission_error(
            &name,
            maturity,
            Some(&claim),
            &policy,
            &explicit,
        ));
        selected.push(json!({"kind": "feature", "name": feature_id, "maturity": maturity}));
    }
    const EXEMPT: [&str; 8] = [
        "AGRV2K_DIRECT_D_EXTRA_SITES",
        "AGRV2K_NO_FFBRIDGE",
        "AGRV2K_NO_OMUX_PRESENT0",
        "AGRV2K_NO_BRAM_NARROW_WRITE",
        "AGRV2K_NO_BRAM_OUTREG_WRITETHRU",
        "AGRV2K_BRAM_NARROW_WRITE",
        "AGRV2K_NO_PLL_RATIO_MODEL",
        "AGRV2K_SHARED_CONTROL_ASYNC_CLEAR",
    ];
    for (name, default, kind, maturity, claim) in OPTIONS {
        if !option_is_active(name, *default, kind, maturity, options) {
            continue;
        }
        // The individually qualified two-array profile uses a constrained
        // subset of the read corpus. Its own claim and structural guards own
        // that composition; the unrestricted read option remains experimental.
        let bounded_read =
            *name == "AGRV2K_BRAM_SITE_READ_PATHS" && options.enabled("AGRV2K_BRAM_MULTISITE");
        let error = if (EXEMPT.contains(name) || bounded_read) && policy == "release-strict" {
            None
        } else {
            permission_error(
                &format!("option:{name}"),
                maturity,
                claim.as_ref(),
                &policy,
                &explicit,
            )
        };
        errors.extend(error);
        selected.push(json!({"kind": "option", "name": name, "value": options.raw(name), "maturity": maturity}));
    }
    for (name, maturity, claim) in CONSTANTS {
        errors.extend(permission_error(
            &format!("constant:{name}"),
            maturity,
            claim.as_ref(),
            &policy,
            &explicit,
        ));
        selected.push(json!({"kind": "constant", "name": name, "maturity": maturity}));
    }
    if !errors.is_empty() {
        bail!("claim policy rejected emission:\n- {}", errors.join("\n- "));
    }
    Ok(PolicyDecision {
        policy,
        selected,
        explicit_experimental: explicit,
    })
}
