//! Portable foreign library lock format and graph checks.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use weird_board_config::{Environment, Framework, Library};

pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LockFile {
    pub schema: u32,
    #[serde(default)]
    pub env: BTreeMap<String, Graph>,
}
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    pub framework: Framework,
    pub toolchain: String,
    pub declarations: String,
    pub roots: Vec<String>,
    pub packages: BTreeMap<String, Package>,
}
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub source: Library,
    pub version: Option<String>,
    pub metadata_sha256: Option<String>,
    pub archive: Option<File>,
    pub dependencies: BTreeMap<String, Library>,
    pub files: BTreeMap<String, File>,
}
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub url: String,
    pub sha256: String,
}

pub fn validate_graph(graph: &Graph, config: &Environment) -> Result<()> {
    ensure!(
        graph.roots == config.libraries.keys().cloned().collect::<Vec<_>>(),
        "weird.lock root declarations disagree"
    );
    fn visit<'a>(
        name: &'a str,
        graph: &'a Graph,
        active: &mut BTreeSet<&'a str>,
        visited: &mut BTreeSet<&'a str>,
    ) -> Result<()> {
        ensure!(
            !active.contains(name) && active.len() < 64,
            "cycle or depth limit in weird.lock at {name}"
        );
        if visited.contains(name) {
            return Ok(());
        }
        active.insert(name);
        let package = graph
            .packages
            .get(name)
            .with_context(|| format!("weird.lock is missing {name}"))?;
        for (name, request) in &package.dependencies {
            ensure!(
                graph
                    .packages
                    .get(name)
                    .is_some_and(|p| &p.source == request),
                "weird.lock dependency source mismatch for {name}"
            );
            visit(name, graph, active, visited)?;
        }
        active.remove(name);
        visited.insert(name);
        Ok(())
    }
    let mut visited = BTreeSet::new();
    for (name, request) in &config.libraries {
        ensure!(
            graph
                .packages
                .get(name)
                .is_some_and(|p| &p.source == request),
            "weird.lock source mismatch for {name}"
        );
        visit(name, graph, &mut BTreeSet::new(), &mut visited)?;
    }
    ensure!(
        visited.len() == graph.packages.len(),
        "weird.lock contains unreachable libraries; run weirdo lock --upgrade"
    );
    Ok(())
}

pub fn declarations(
    config: &Environment,
    mut read: impl FnMut(&Path) -> Result<Vec<u8>>,
) -> Result<String> {
    let mut text = toml::to_string(&config.libraries)?;
    for source in config.libraries.values() {
        if let Some(path) = &source.path {
            let file = path.join(if config.framework == Framework::Arduino {
                "library.properties"
            } else {
                "package.json"
            });
            text.push_str(&hash(&read(&file)?));
        }
    }
    Ok(hash(text.as_bytes()))
}
pub fn tree(graph: &Graph, o: &crate::libraries::Tree) -> Result<String> {
    use std::fmt::Write;
    let mut out = String::new();
    if let Some(target) = &o.invert {
        ensure!(
            graph.packages.contains_key(target),
            "unknown locked library {target}"
        );
        for (name, pkg) in &graph.packages {
            if pkg.dependencies.contains_key(target) {
                writeln!(out, "{name} -> {target}")?;
            }
        }
    } else {
        fn visit(
            out: &mut String,
            g: &Graph,
            key: &str,
            depth: usize,
            max: Option<usize>,
        ) -> Result<()> {
            if max.is_some_and(|m| depth > m) {
                return Ok(());
            }
            #[cfg(target_arch = "wasm32")]
            ensure!(
                out.len() < 1024 * 1024,
                "Dependency tree too large. Use --depth."
            );
            ensure!(depth < 64, "cycle in weird.lock");
            let p = g.packages.get(key).context("incomplete dependency graph")?;
            writeln!(
                out,
                "{}{key} {}{}",
                "  ".repeat(depth),
                p.version.as_deref().unwrap_or(""),
                if p.source.path.is_some() {
                    " (editable path)"
                } else {
                    ""
                }
            )?;
            for child in p.dependencies.keys() {
                visit(out, g, child, depth + 1, max)?;
            }
            Ok(())
        }
        for key in &graph.roots {
            visit(&mut out, graph, key, 0, o.depth)?;
        }
    }
    Ok(out)
}
