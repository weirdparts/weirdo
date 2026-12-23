//! Local Arduino package metadata used by both resolvers.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Deserialize, Serialize)]
pub struct Entry {
    pub name: String,
    pub version: String,
    pub url: String,
    pub checksum: String,
    #[serde(default)]
    pub dependencies: Vec<Requirement>,
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct Requirement {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}
pub fn local(text: &str) -> Result<Entry> {
    let fields: BTreeMap<_, _> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .filter_map(|s| s.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    let mut dependencies = vec![];
    if let Some(value) = fields.get("depends") {
        for value in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (name, version) = if let Some((name, version)) = value.split_once('(') {
                (
                    name.trim(),
                    Some(
                        version
                            .strip_suffix(')')
                            .context("invalid depends constraint")?
                            .trim()
                            .to_owned(),
                    ),
                )
            } else {
                (value, None)
            };
            dependencies.push(Requirement {
                name: name.into(),
                version,
            });
        }
    }
    Ok(Entry {
        name: fields
            .get("name")
            .context("library.properties needs name")?
            .to_string(),
        version: fields
            .get("version")
            .context("library.properties needs version")?
            .to_string(),
        dependencies,
        url: "https://example.invalid/editable-library.zip".into(),
        checksum: format!("SHA-256:{}", "0".repeat(64)),
        other: BTreeMap::from([
            ("architectures".into(), serde_json::json!(["*"])),
            ("archiveFileName".into(), "editable.zip".into()),
            ("size".into(), 0.into()),
        ]),
    })
}
