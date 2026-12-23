//! The option scopes and defaults of `registry.OPTIONS`, for the
//! `agrv2k_env` summary and `EngineOptions.digest` recorded in
//! `dev_meta.csv`.

use crate::options::Options;
use serde_json::{Map, Value};

/// `registry.OPTIONS` as `(name, default, scope)`, in registry order.
pub const OPTIONS: &[(&str, Option<&str>, &str)] = &[
    ("AGRV2K_STRICT_POLICY", Some("release-strict"), "bitgen"),
    ("AGRV2K_EXPERIMENTAL_FEATURES", Some(""), "bitgen"),
    ("AGRV2K_RETAINED_REPLAY", None, "bitgen"),
    ("AGRV2K_QUALIFIED_RETAINED_REPLAY", None, "bitgen"),
    ("AGRV2K_POLICY_SIDECAR", None, "bitgen"),
    ("AGRV2K_VALIDATED_ROUTED_SHA256", None, "bitgen"),
    ("AGRV2K_SPECIAL_ROUTE_DEVDB", None, "both"),
    ("AGRV2K_RESEARCH_UNSAFE", None, "both"),
    ("AGRV2K_DATA", None, "both"),
    ("AGRV2K_DEVICE", Some("AGRV2KL48"), "arch"),
    ("AGRV2K_PART", Some("AG32VF303CCT6"), "arch"),
    ("AGRV2K_PHYSICAL_IO", None, "both"),
    ("AGRV2K_HW_CARRY", None, "arch"),
    ("AGRV2K_CLEAN_SEL_GATE", None, "both"),
    ("AGRV2K_ROUTING_SELECTOR_EXPERIMENT", None, "both"),
    ("AGRV2K_STRICT_GATE", None, "arch"),
    ("AGRV2K_ROUTING_ADMISSION", Some("release-strict"), "both"),
    ("AGRV2K_CONDUCTION_GATE", None, "arch"),
    ("AGRV2K_XBAR_CONDUCT", None, "arch"),
    ("AGRV2K_LEDPADS", None, "arch"),
    ("AGRV2K_PADFEED_TOP", None, "arch"),
    ("AGRV2K_IO_PULLUP", Some(""), "bitgen"),
    ("AGRV2K_IO_OPEN_DRAIN", Some(""), "bitgen"),
    ("AGRV2K_HARDEN_PADFEED", None, "arch"),
    ("AGRV2K_LEFT_PAD_OUT", None, "both"),
    ("AGRV2K_DIRECT_D", None, "both"),
    ("AGRV2K_DIRECT_D_SITES", Some(""), "both"),
    ("AGRV2K_DIRECT_D_COMB_F2", None, "arch"),
    ("AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT", None, "both"),
    ("AGRV2K_DIRECT_D_EXTRA_SITES", Some(""), "both"),
    ("AGRV2K_BRAM_PORTB_EXIT", None, "both"),
    ("AGRV2K_BRAM_TMUX9_SOURCE_PROFILE", None, "both"),
    ("AGRV2K_BRAM_SITE_READ_PATHS", None, "both"),
    ("AGRV2K_BRAM_MULTISITE", None, "both"),
    (
        crate::validate::clock_resources::EXTERNAL_SITES,
        None,
        "both",
    ),
    ("AGRV2K_SHARED_CONTROL_ASYNC_CLEAR", None, "both"),
    ("AGRV2K_MCU_GPIO4_REQUEST_PATHS", None, "both"),
    ("AGRV2K_BRAM_PORTB_MCU_EXIT", None, "arch"),
    ("AGRV2K_NO_BRAM_WL", None, "arch"),
    ("AGRV2K_NO_BRAM_DATA_WL", None, "arch"),
    ("AGRV2K_BRAM_APPROACH", None, "arch"),
    ("AGRV2K_X9_FULL_ADDRESS", None, "arch"),
    ("AGRV2K_BRAM_HSE_INPUT", None, "bitgen"),
    ("AGRV2K_BRAM_EXPERIMENTAL_CONFIG", None, "bitgen"),
    ("AGRV2K_NO_BRAM_OUTREG_WRITETHRU", None, "both"),
    ("AGRV2K_BRAM_BYTEEN", None, "both"),
    ("AGRV2K_BRAM_NARROW_WRITE", None, "both"),
    ("AGRV2K_NO_BRAM_NARROW_WRITE", None, "both"),
    ("AGRV2K_X9_Q5_ALT_EXPERIMENT", None, "both"),
    ("AGRV2K_PIPELINED_APPLY_EXPERIMENT", None, "arch"),
    ("AGRV2K_SCRATCH3_EXPERIMENT", None, "arch"),
    ("AGRV2K_BRAM_ALL_EDGES", None, "arch"),
    ("AGRV2K_VENDOR_OUT_SLICE", None, "both"),
    ("AGRV2K_DUAL_LUT_CONST_BEL", None, "both"),
    ("AGRV2K_VENDOR_OUT_ALL", None, "both"),
    ("AGRV2K_NGCLK", Some("1"), "arch"),
    ("AGRV2K_CLK_SEAM", Some("5"), "bitgen"),
    ("AGRV2K_SYSCLK", Some("10"), "bitgen"),
    ("AGRV2K_HSE", Some("8"), "bitgen"),
    ("AGRV2K_NO_PLL_RATIO_MODEL", None, "bitgen"),
    ("AGRV2K_BASELINE", None, "bitgen"),
    ("AGRV2K_FROM_SCRATCH_BASE", None, "bitgen"),
    ("AGRV2K_NOSPINE", None, "bitgen"),
    ("AGRV2K_NO_SEAM", None, "bitgen"),
    ("AGRV2K_NO_CLKGEN", None, "bitgen"),
    ("AGRV2K_MCU_XY", Some("10,5"), "arch"),
    ("AGRV2K_MCU_ENTRY", None, "arch"),
    ("AGRV2K_MESH_TEMPLATE", None, "bitgen"),
    ("AGRV2K_ALLOW_UNMAPPED", None, "bitgen"),
    ("AGRV2K_TRUE_TOPO", None, "arch"),
    ("AGRV2K_OBSERVED_ONLY", None, "arch"),
    ("AGRV2K_TRUSTED", None, "arch"),
    ("AGRV2K_EDGE_BLACKLIST", Some(""), "arch"),
    ("AGRV2K_EDGE_BLACKLIST_FILE", None, "arch"),
    ("AGRV2K_AFEXE_ABSENT", None, "arch"),
    ("AGRV2K_COLUMN_DEAD", None, "arch"),
    ("AGRV2K_NO_EXIT_WL", None, "arch"),
    ("AGRV2K_SOFT_PREFER", None, "arch"),
    ("AGRV2K_SOFT_PENALTY", Some("30"), "arch"),
    ("AGRV2K_SPAN_DELAY", None, "arch"),
    ("AGRV2K_SPAN_STEP", Some("0.1"), "arch"),
    ("AGRV2K_WIRE_TIMING_MARGIN", Some("1.0"), "arch"),
    ("AGRV2K_CLEAN_SEL_PREFER", None, "arch"),
    ("AGRV2K_CLEAN_SEL_PENALTY", Some("30"), "arch"),
    ("AGRV2K_XBAR_FULL", None, "arch"),
    ("AGRV2K_FBRESTRICT", None, "arch"),
    ("AGRV2K_FB_OFFSET3", None, "arch"),
    ("AGRV2K_NO_INTRA_RMUX", None, "arch"),
    ("AGRV2K_OBS_IMUX", None, "arch"),
    ("AGRV2K_NO_OMUX_PRESENT0", None, "arch"),
    ("AGRV2K_NO_FFBRIDGE", None, "arch"),
    ("AGRV2K_PADFEED_ONLY", None, "arch"),
    ("AGRV2K_PROBE", None, "arch"),
    ("AGRV2K_DEBUG", None, "bitgen"),
    ("AGRV2K_OWNERSHIP_TRACE", None, "bitgen"),
];

/// `options_from(env).digest(scope)`.
pub fn digest(opts: &Options, scope: &str) -> String {
    let mut selected = Map::new();
    for &(name, default, option_scope) in OPTIONS {
        // Preserve existing profile digests when this opt-in extension is
        // absent, while binding its value into every enabled build.
        if matches!(
            name,
            "AGRV2K_BRAM_MULTISITE" | crate::validate::clock_resources::EXTERNAL_SITES
        ) && opts.env(name).is_none()
        {
            continue;
        }
        if scope == "both" || option_scope == scope || option_scope == "both" {
            let value = opts.env(name).or(default);
            selected.insert(
                name.to_string(),
                value.map_or(Value::Null, |v| Value::String(v.to_string())),
            );
        }
    }
    crate::validate::pyjson::sorted_sha256(&Value::Object(selected))
}

/// `emit_uarch_db`'s `agrv2k_env`: every arch/both-scope option present in
/// the environment, sorted, `name=value` joined by `;` with `\` and `;`
/// escaped in values.
pub fn env_summary(opts: &Options) -> String {
    let mut names: Vec<&str> = OPTIONS
        .iter()
        .filter(|(name, _, scope)| {
            (*scope == "arch" || *scope == "both") && opts.env(name).is_some()
        })
        .map(|(name, _, _)| *name)
        .collect();
    names.sort();
    names
        .iter()
        .map(|name| {
            let value = opts
                .env(name)
                .unwrap_or("")
                .replace('\\', r"\\")
                .replace(';', r"\;");
            format!("{name}={value}")
        })
        .collect::<Vec<_>>()
        .join(";")
}
