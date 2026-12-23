//! Authenticated reproduction of retained checkpoints (`retained_replay.py`,
//! `retained_routing.py`). Neither path ever admits a new design.

use super::pyjson::{py_str, sorted_sha256};
use super::special_routes::canonical_lf;
use crate::options::Options;
use anyhow::{Result, bail};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::Path;

const PROFILE: &str = "pre-owner-v1";
const QUALIFIED_PROFILES: [(&str, &str, &str); 2] = [
    (
        "mcu-ahb-bank16-read-word0",
        "1daa7de2d8a5297182b35c21d745900e93bb540bd4ca3320449108dccd3fbef2",
        "301edbab67a42edcfb958d4dda7f3ffba786d425123a7c27826fccfba6765160",
    ),
    (
        "mcu-ahb-bank16-public-scratch4",
        "97f164a72b22ea2f076f889ee771b577f482384469266dc489e0b2f243590610",
        "2aa4d1d65c57c1ae28612f5743b08a7683179786e2d467c20166add1fba60882",
    ),
];
const REGISTRY_SHA256: &str = "1115d38a900f328b8e1f1a89f767296b26db8f54f5aea5299148d974944c05b7";

fn qualified(name: &str) -> Option<(&'static str, &'static str)> {
    QUALIFIED_PROFILES
        .iter()
        .find(|(id, _, _)| *id == name)
        .map(|(_, routed, image)| (*routed, *image))
}

/// `_selected_profile`: the selected replay mode, if any.
pub fn selected_profile(options: &Options) -> Result<Option<String>> {
    let value = options
        .raw("AGRV2K_RETAINED_REPLAY")
        .filter(|v| !v.is_empty());
    let qualified_value = options
        .raw("AGRV2K_QUALIFIED_RETAINED_REPLAY")
        .filter(|v| !v.is_empty());
    if value.is_some() && qualified_value.is_some() {
        bail!("legacy and qualified retained replay modes are mutually exclusive");
    }
    if let Some(name) = qualified_value {
        if qualified(name).is_none() {
            bail!("unknown qualified retained replay profile: {name}");
        }
        return Ok(Some(name.to_string()));
    }
    match value {
        None => Ok(None),
        Some(PROFILE) => Ok(Some(PROFILE.to_string())),
        Some(other) => bail!("unknown retained replay version: {other}"),
    }
}

/// Whether either authenticated replay mode is selected.
pub fn enabled(options: &Options) -> Result<bool> {
    Ok(selected_profile(options)?.is_some())
}

/// The registry's checkpoints were recorded before the options took the
/// `AGRV2K_` prefix; its environments name them `AGAMEMNON_*`.
pub fn current_option_name(recorded: &str) -> String {
    match recorded.strip_prefix("AGAMEMNON_") {
        Some(rest) => format!("AGRV2K_{rest}"),
        None => recorded.to_string(),
    }
}

fn load_registry(chipdb_root: &Path) -> Result<Vec<Value>> {
    let raw = canonical_lf(&std::fs::read(
        chipdb_root.join("retained_pre_owner_v1.json"),
    )?);
    if crate::py::sha256_hex(&raw) != REGISTRY_SHA256 {
        bail!("retained replay registry digest mismatch");
    }
    let registry: Value = serde_json::from_slice(&raw)?;
    let Some(rows) = registry.get("artifacts").and_then(Value::as_array) else {
        bail!("retained replay registry has no artifacts");
    };
    if rows.len() != 58 {
        bail!("retained replay registry count mismatch");
    }
    Ok(rows.clone())
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

/// `qualified_clock_identity`: the exact legacy clock identity for the closed qualified mode.
pub fn qualified_clock_identity(
    options: &Options,
    routed_sha256: &str,
    module: &Map<String, Value>,
    chipdb_root: &Path,
) -> Result<Option<String>> {
    let Some(selected) = selected_profile(options)? else {
        return Ok(None);
    };
    let Some((routed, image)) = qualified(&selected) else {
        return Ok(None);
    };
    let module_hash = sorted_sha256(&Value::Object(module.clone()));
    let rows = load_registry(chipdb_root)?;
    let matches: Vec<&Value> = rows
        .iter()
        .filter(|row| {
            text(row, "routed_sha256") == Some(routed_sha256)
                && text(row, "canonical_module_sha256") == Some(module_hash.as_str())
        })
        .collect();
    if matches.len() != 1 {
        bail!("qualified retained replay requires its exact authenticated checkpoint");
    }
    let row = matches[0];
    if text(row, "routed_sha256") != Some(routed) || text(row, "bitstream_sha256") != Some(image) {
        bail!("qualified retained replay profile does not bind this checkpoint/image pair");
    }
    Ok(Some(image.to_string()))
}

/// `retained_replay.authenticate`: the final-image identity a selected replay must reproduce.
pub fn authenticate_replay(
    options: &Options,
    routed_path: &Path,
    module: &Map<String, Value>,
    chipdb_root: &Path,
) -> Result<Option<String>> {
    let Some(selected) = selected_profile(options)? else {
        return Ok(None);
    };
    let rows = load_registry(chipdb_root)?;
    let source_hash = crate::py::sha256_hex(&canonical_lf(&std::fs::read(routed_path)?));
    let module_hash = sorted_sha256(&Value::Object(module.clone()));
    let matches: Vec<&Value> = rows
        .iter()
        .filter(|row| {
            text(row, "routed_sha256") == Some(source_hash.as_str())
                && text(row, "canonical_module_sha256") == Some(module_hash.as_str())
        })
        .collect();
    if matches.len() != 1 {
        bail!("retained replay requires an exact authenticated original checkpoint");
    }
    let row = matches[0];
    if let Some((routed, image)) = qualified(&selected)
        && (text(row, "routed_sha256") != Some(routed)
            || text(row, "bitstream_sha256") != Some(image))
    {
        bail!("qualified retained replay profile does not bind this checkpoint/image pair");
    }
    if let Some(environment) = row.get("environment").and_then(Value::as_object) {
        for (recorded, value) in environment {
            let key = &current_option_name(recorded);
            // Registered options read their default; others read the plain environment.
            let actual = if super::claims::is_registered(key) {
                options.raw(key)
            } else {
                options.env(key)
            };
            let actual = actual.map(str::to_string).unwrap_or_else(|| "None".into());
            if actual != py_str(Some(value)) {
                bail!("retained replay environment mismatch at {recorded}");
            }
        }
    }
    Ok(text(row, "bitstream_sha256").map(str::to_string))
}

const SERV_ROUTED_SHA256: &str = "4ffe1076ce65a9a2e0bbbdcbeb67900c6c6249367b3c4f7da41210fdec4563d2";
const SERV_MODULE_SHA256: &str = "d77104e0c8a8e6a996ed62b24abbba182094944a67e97deb3805523ac6a2b7e4";
const SERV_IMAGE_SHA256: &str = "abe1c97a44fb235c56d377f3060a74d2a22f99db76cabcdccd1749ffdb4ae5a0";
const SERV_PRE_OWNER_SHA256: &str =
    "8f9c76bedcd7e9c684726bd9f1ac3889a435e62f399498aed4a9c68ba620dd7f";
const SERV_PIP: &str = "X18Y3_RMUX27.X18Y6_RMUX20";
const SERV_ENVIRONMENT: [(&str, &str); 4] = [
    ("AGRV2K_DIRECT_D", "1"),
    ("AGRV2K_HSE", "8"),
    ("AGRV2K_LEFT_PAD_OUT", "1"),
    ("AGRV2K_SYSCLK", "25"),
];

/// `retained_routing.authenticate`. `withdrawn` is `retained_routing.withdrawn_pips(pips,
/// clean_edges)`, computed by the routing area from its selector tables. Returns the allowed
/// historical pips and the mandatory final-image identity.
pub fn authenticate_routing(
    withdrawn: BTreeSet<String>,
    routed_path: &Path,
    module: &Map<String, Value>,
    options: &Options,
) -> Result<(BTreeSet<String>, Option<String>)> {
    if withdrawn.is_empty() {
        return Ok((withdrawn, None));
    }
    let reason = "withdrawn selector translation requires an exact retained checkpoint";
    if withdrawn.len() != 1 || !withdrawn.contains(SERV_PIP) {
        bail!(
            "{reason}: {}",
            withdrawn.iter().cloned().collect::<Vec<_>>().join(", ")
        );
    }
    let source = canonical_lf(&std::fs::read(routed_path)?);
    if crate::py::sha256_hex(&source) != SERV_ROUTED_SHA256
        || sorted_sha256(&Value::Object(module.clone())) != SERV_MODULE_SHA256
    {
        bail!("{reason}");
    }
    for (key, expected) in SERV_ENVIRONMENT {
        if options.raw(key).unwrap_or("None") != expected {
            bail!("retained routing environment mismatch at {key}");
        }
    }
    let image = if enabled(options)? {
        SERV_PRE_OWNER_SHA256
    } else {
        SERV_IMAGE_SHA256
    };
    Ok((withdrawn, Some(image.to_string())))
}
