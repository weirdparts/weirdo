//! Host locking adapter for upstream mip package.json, using source (.py) files.
use super::{
    foreign::{File, Graph, Package},
    store::{self, Store},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::Path};
use weird_board_config::Library;

const INDEX: &str = "https://micropython.org/pi/v2";
#[derive(Default, Deserialize)]
struct Metadata {
    version: Option<String>,
    #[serde(default)]
    hashes: Vec<(String, String)>,
    #[serde(default)]
    urls: Vec<(String, String)>,
    #[serde(default)]
    deps: Vec<(String, Option<String>)>,
}

fn source_path(path: &str) -> Result<()> {
    store::relative(path)?;
    ensure!(
        path.ends_with(".py") || path.ends_with(".mpy"),
        "MicroPython libraries require .py or .mpy modules: {path:?}"
    );
    Ok(())
}
fn registry_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            && name != "."
            && name != "..",
        "invalid mip package/version {name:?}; use url for remote sources"
    );
    Ok(())
}

fn remote(name: &str) -> bool {
    name.starts_with("https://")
        || ["github:", "gitlab:", "codeberg:"]
            .iter()
            .any(|p| name.starts_with(p))
}

// Pin shorthand references before resolving relative files. Plain HTTPS sources
// are pinned by full content hashes and fail if the server replaces the bytes.
pub(super) fn rewrite(location: &str, version: Option<&str>, cache: &Store) -> Result<String> {
    for host in ["github:", "gitlab:", "codeberg:"] {
        if let Some(tail) = location.strip_prefix(host) {
            let mut parts = tail.splitn(3, '/');
            let owner = parts.next().unwrap_or_default();
            let repo = parts.next().context("source needs owner/repository")?;
            registry_name(owner)?;
            registry_name(repo)?;
            let path = parts.next().unwrap_or("");
            if !path.is_empty() {
                store::relative(path.trim_end_matches('/'))?;
            }
            let revision = version.unwrap_or("HEAD");
            let commit = if revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit())
            {
                revision.to_owned()
            } else {
                let mut api = match host {
                    "github:" => store::url(&format!(
                        "https://api.github.com/repos/{owner}/{repo}/commits/"
                    ))?,
                    "gitlab:" => {
                        let mut u = store::url("https://gitlab.com/api/v4/projects/")?;
                        u.path_segments_mut()
                            .unwrap()
                            .pop_if_empty()
                            .push(&format!("{owner}/{repo}"))
                            .extend(["repository", "commits", ""]);
                        u
                    }
                    _ => store::url(&format!(
                        "https://codeberg.org/api/v1/repos/{owner}/{repo}/git/commits/"
                    ))?,
                };
                api.path_segments_mut()
                    .unwrap()
                    .pop_if_empty()
                    .push(revision);
                let data: serde_json::Value =
                    serde_json::from_slice(&cache.get(api.as_str(), None)?.1)?;
                let commit = data
                    .get("sha")
                    .or_else(|| data.get("id"))
                    .and_then(|s| s.as_str())
                    .context("Git provider did not return a commit")?;
                ensure!(
                    commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
                    "invalid Git commit"
                );
                commit.to_owned()
            };
            return Ok(match host {
                "github:" => {
                    format!("https://raw.githubusercontent.com/{owner}/{repo}/{commit}/{path}")
                }
                "gitlab:" => format!("https://gitlab.com/{owner}/{repo}/-/raw/{commit}/{path}"),
                _ => format!("https://codeberg.org/{owner}/{repo}/raw/commit/{commit}/{path}"),
            });
        }
    }
    store::url(location)?;
    Ok(location.into())
}

fn dependency(name: &str, version: Option<String>) -> Library {
    Library {
        path: None,
        url: remote(name).then(|| name.into()),
        version,
    }
}

pub(super) fn resolve(
    root: &Path,
    cache: &Store,
    declarations: &BTreeMap<String, Library>,
    old: Option<&Graph>,
    upgrades: &[String],
    all: bool,
    graph: &mut Graph,
) -> Result<()> {
    struct Resolver<'a> {
        root: &'a Path,
        cache: &'a Store,
        old: Option<&'a Graph>,
        upgrades: &'a [String],
        all: bool,
        graph: &'a mut Graph,
        stack: Vec<String>,
    }
    impl Resolver<'_> {
        fn visit(&mut self, key: &str, request: &Library) -> Result<()> {
            ensure!(
                !self.stack.iter().any(|s| s == key),
                "mip dependency cycle: {:?} -> {key}",
                self.stack
            );
            if let Some(existing) = self.graph.packages.get(key) {
                ensure!(
                    &existing.source == request,
                    "conflicting mip requirements for {key}; use one exact version/source"
                );
                return Ok(());
            }
            ensure!(
                self.stack.len() < 64 && self.graph.packages.len() < 1024,
                "package graph exceeds depth/count limit"
            );
            self.stack.push(key.into());
            let reusable = self.old.and_then(|g| g.packages.get(key)).filter(|p| {
                p.source == *request
                    && !self.all
                    && !self.upgrades.iter().any(|s| s == key)
                    && request.path.is_none()
            });
            let package = if let Some(p) = reusable {
                p.clone()
            } else {
                self.fetch(key, request)?
            };
            for (name, request) in &package.dependencies {
                self.visit(name, request)?;
            }
            self.stack.pop();
            self.graph.packages.insert(key.into(), package);
            Ok(())
        }
        fn fetch(&self, key: &str, source: &Library) -> Result<Package> {
            let mut package = Package {
                source: source.clone(),
                version: source.version.clone(),
                metadata_sha256: None,
                archive: None,
                dependencies: BTreeMap::new(),
                files: BTreeMap::new(),
            };
            if let Some(path) = &source.path {
                let path = self.root.join(path);
                ensure!(
                    path.is_dir(),
                    "local library directory does not exist: {}",
                    path.display()
                );
                let metadata = path.join("package.json");
                if metadata.exists() {
                    let bytes = fs::read(metadata)?;
                    package.metadata_sha256 = Some(store::hash(&bytes));
                    let m: Metadata = serde_json::from_slice(&bytes)?;
                    package.version = m.version;
                    for (name, version) in m.deps {
                        ensure!(
                            !package.dependencies.contains_key(&name),
                            "duplicate dependency {name}"
                        );
                        package
                            .dependencies
                            .insert(name.clone(), dependency(&name, version));
                    }
                }
                local_files(&path)?;
                return Ok(package);
            }
            let (location, is_registry) = if let Some(url) = &source.url {
                let mut location = rewrite(url, source.version.as_deref(), self.cache)?;
                if !location.ends_with(".json")
                    && !location.ends_with(".py")
                    && !location.ends_with(".mpy")
                {
                    location = format!("{}/package.json", location.trim_end_matches('/'));
                }
                (location, false)
            } else {
                registry_name(key)?;
                let version = source.version.as_deref().unwrap_or("latest");
                registry_name(version)?;
                (format!("{INDEX}/package/py/{key}/{version}.json"), true)
            };
            if location.ends_with(".py") || location.ends_with(".mpy") {
                let name = store::url(&location)?
                    .path_segments()
                    .unwrap()
                    .next_back()
                    .unwrap()
                    .to_owned();
                self.file(&mut package, &name, &location, None)?;
                return Ok(package);
            }
            let (sha, bytes) = self.cache.get(&location, None)?;
            package.metadata_sha256 = Some(sha);
            let metadata: Metadata = serde_json::from_slice(&bytes)
                .with_context(|| format!("mip metadata {location}"))?;
            package.version = metadata.version.or_else(|| source.version.clone());
            let base = store::url(&location)?;
            for (target, short) in metadata.hashes {
                ensure!(
                    (8..=64).contains(&short.len()) && short.bytes().all(|b| b.is_ascii_hexdigit()),
                    "invalid mip file hash"
                );
                self.file(
                    &mut package,
                    &target,
                    &format!("{INDEX}/file/{}/{short}", &short[..2]),
                    Some(&short.to_lowercase()),
                )?;
            }
            for (target, url) in metadata.urls {
                let url = if remote(&url) {
                    rewrite(&url, source.version.as_deref(), self.cache)?
                } else {
                    base.join(&url)?.to_string()
                };
                self.file(&mut package, &target, &url, None)?;
            }
            for (name, version) in metadata.deps {
                ensure!(
                    !package.dependencies.contains_key(&name),
                    "duplicate dependency {name}"
                );
                package
                    .dependencies
                    .insert(name.clone(), dependency(&name, version));
            }
            ensure!(
                !is_registry || package.version.is_some(),
                "mip registry metadata lacks a version"
            );
            Ok(package)
        }
        fn file(
            &self,
            package: &mut Package,
            target: &str,
            url: &str,
            prefix: Option<&str>,
        ) -> Result<()> {
            source_path(target)?;
            ensure!(
                package.files.len() < 4096 && !package.files.contains_key(target),
                "too many files or duplicate target {target}"
            );
            let (sha, _) = self.cache.get(url, None)?;
            ensure!(
                prefix.is_none_or(|p| sha.starts_with(p)),
                "mip checksum mismatch for {target}"
            );
            package.files.insert(
                target.into(),
                File {
                    url: url.into(),
                    sha256: sha,
                },
            );
            Ok(())
        }
    }
    for key in upgrades {
        ensure!(
            old.is_some_and(|g| g.packages.contains_key(key)) || declarations.contains_key(key),
            "cannot upgrade unknown package {key}"
        );
    }
    let mut resolver = Resolver {
        root,
        cache,
        old,
        upgrades,
        all,
        graph,
        stack: vec![],
    };
    for (key, source) in declarations {
        resolver.visit(key, source)?;
    }
    // Detect collisions before publishing a successful lock.
    let mut owners = BTreeMap::new();
    for (name, p) in &resolver.graph.packages {
        let paths: Vec<_> = if let Some(path) = &p.source.path {
            local_files(&root.join(path))?.into_keys().collect()
        } else {
            p.files.keys().cloned().collect()
        };
        for path in paths {
            if let Some(other) = owners.insert(path.to_lowercase(), name) {
                anyhow::bail!("library file collision at {path}: {other} and {name}");
            }
        }
    }
    Ok(())
}

pub(super) fn local_files(root: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let root = root.canonicalize().context("finding local library")?;
    let mut files = BTreeMap::new();
    let metadata = root.join("package.json");
    if metadata.exists() {
        let m: Metadata = serde_json::from_slice(&fs::read(&metadata)?)?;
        ensure!(
            m.hashes.is_empty(),
            "local package.json cannot use registry hashes; declare the registry package separately"
        );
        for (target, path) in m.urls {
            source_path(&target)?;
            let path = root.join(store::relative(&path)?).canonicalize()?;
            ensure!(
                path.starts_with(&root),
                "local package file escapes its directory"
            );
            ensure!(
                files.insert(target.clone(), fs::read(path)?).is_none(),
                "duplicate local target {target}"
            );
        }
        if !files.is_empty() {
            return Ok(files);
        }
    }
    fn scan(
        root: &Path,
        dir: &Path,
        depth: usize,
        files: &mut BTreeMap<String, Vec<u8>>,
    ) -> Result<()> {
        ensure!(
            depth < 32 && files.len() < 4096,
            "local library exceeds depth/file limit"
        );
        for e in fs::read_dir(dir)? {
            let e = e?;
            if e.file_name().to_string_lossy().starts_with('.') || e.file_name() == "__pycache__" {
                continue;
            }
            let kind = e.file_type()?;
            ensure!(
                !kind.is_symlink(),
                "local library contains a symlink: {}",
                e.path().display()
            );
            if kind.is_dir() {
                scan(root, &e.path(), depth + 1, files)?;
            } else if kind.is_file()
                && matches!(
                    e.path().extension().and_then(|x| x.to_str()),
                    Some("py" | "mpy")
                )
            {
                let path = e
                    .path()
                    .strip_prefix(root)?
                    .to_str()
                    .context("library filename must be UTF-8")?
                    .to_owned();
                source_path(&path)?;
                files.insert(path, fs::read(e.path())?);
            }
        }
        Ok(())
    }
    scan(&root, &root, 0, &mut files)?;
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use weird_board_config::Framework;
    fn setup() -> (tempfile::TempDir, Store, Graph) {
        let tmp = tempfile::tempdir().unwrap();
        let cache = Store {
            root: tmp.path().join("cache"),
            offline: true,
        };
        let graph = Graph {
            framework: Framework::Micropython,
            toolchain: "test".into(),
            declarations: "".into(),
            roots: vec![],
            packages: BTreeMap::new(),
        };
        (tmp, cache, graph)
    }
    fn cached(cache: &Store, url: &str, bytes: &[u8]) -> String {
        let sha = store::hash(bytes);
        store::write(&cache.root.join("files").join(&sha), bytes).unwrap();
        store::write(
            &cache
                .root
                .join("requests")
                .join(store::hash(url.as_bytes())),
            sha.as_bytes(),
        )
        .unwrap();
        sha
    }
    fn metadata(cache: &Store, name: &str, body: &str) {
        cached(
            cache,
            &format!("{INDEX}/package/py/{name}/latest.json"),
            body.as_bytes(),
        );
    }
    fn request() -> Library {
        Library {
            version: None,
            url: None,
            path: None,
        }
    }
    #[test]
    fn native_metadata_transitives_lock_preservation_and_explicit_upgrade() {
        let (tmp, cache, mut graph) = setup();
        let sha = cached(&cache, &format!("{INDEX}/file/00/00000000"), b"ignored");
        let payload = b"VALUE = 42\n";
        let digest = store::hash(payload);
        cached(
            &cache,
            &format!("{INDEX}/file/{}/{}", &digest[..2], &digest[..8]),
            payload,
        );
        metadata(&cache, "one", r#"{"version":"1.0","deps":[["two",null]]}"#);
        metadata(
            &cache,
            "two",
            &format!(
                r#"{{"version":"2.0","hashes":[["two.py","{}"]]}}"#,
                &digest[..8]
            ),
        );
        let requests = BTreeMap::from([("one".into(), request())]);
        resolve(tmp.path(), &cache, &requests, None, &[], false, &mut graph).unwrap();
        assert_eq!(graph.packages["two"].files["two.py"].sha256, digest);
        metadata(&cache, "two", r#"{"version":"3.0"}"#);
        let old = graph.clone();
        graph.packages.clear();
        resolve(
            tmp.path(),
            &cache,
            &requests,
            Some(&old),
            &[],
            false,
            &mut graph,
        )
        .unwrap();
        assert_eq!(graph.packages["two"].version.as_deref(), Some("2.0"));
        graph.packages.clear();
        resolve(
            tmp.path(),
            &cache,
            &requests,
            Some(&old),
            &["two".into()],
            false,
            &mut graph,
        )
        .unwrap();
        assert_eq!(graph.packages["two"].version.as_deref(), Some("3.0"));
        store::write(&cache.root.join("files").join(&sha), b"corrupt").unwrap();
        assert!(
            cache
                .get(&format!("{INDEX}/file/00/00000000"), Some(&sha))
                .unwrap_err()
                .to_string()
                .contains("checksum mismatch")
        );
        assert!(
            cache
                .get("https://example.invalid/missing", None)
                .unwrap_err()
                .to_string()
                .contains("offline")
        );
    }
    #[test]
    fn cycles_constraints_collisions_bytecode_and_traversal_fail() {
        let (tmp, cache, mut graph) = setup();
        metadata(&cache, "a", r#"{"version":"1","deps":[["b",null]]}"#);
        metadata(&cache, "b", r#"{"version":"1","deps":[["a",null]]}"#);
        let requests = BTreeMap::from([("a".into(), request())]);
        assert!(
            resolve(tmp.path(), &cache, &requests, None, &[], false, &mut graph)
                .unwrap_err()
                .to_string()
                .contains("cycle")
        );
        metadata(&cache, "b", r#"{"version":"1"}"#);
        let mut requests = requests;
        requests.insert(
            "b".into(),
            Library {
                version: Some("2".into()),
                ..request()
            },
        );
        graph.packages.clear();
        assert!(
            resolve(tmp.path(), &cache, &requests, None, &[], false, &mut graph)
                .unwrap_err()
                .to_string()
                .contains("conflicting")
        );
        for path in ["../x.py", "/x.py", "x/../x.py", "x\\x.py", "x.so"] {
            assert!(source_path(path).is_err(), "{path}");
        }
        cached(&cache, "https://example.invalid/same.py", b"pass\n");
        metadata(
            &cache,
            "a",
            r#"{"version":"1","urls":[["same.py","https://example.invalid/same.py"]]}"#,
        );
        metadata(
            &cache,
            "b",
            r#"{"version":"1","urls":[["SAME.py","https://example.invalid/same.py"]]}"#,
        );
        requests.insert("b".into(), request());
        graph.packages.clear();
        assert!(
            resolve(tmp.path(), &cache, &requests, None, &[], false, &mut graph)
                .unwrap_err()
                .to_string()
                .contains("collision")
        );
    }
    #[test]
    fn local_sources_are_live_and_metadata_maps_native_targets() {
        let (tmp, _, _) = setup();
        fs::write(tmp.path().join("sensor.py"), "VALUE=1").unwrap();
        assert_eq!(local_files(tmp.path()).unwrap()["sensor.py"], b"VALUE=1");
        fs::write(tmp.path().join("sensor.py"), "VALUE=2").unwrap();
        assert_eq!(local_files(tmp.path()).unwrap()["sensor.py"], b"VALUE=2");
        fs::write(
            tmp.path().join("package.json"),
            r#"{"urls":[["device/sensor.py","sensor.py"]]}"#,
        )
        .unwrap();
        let files = local_files(tmp.path()).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files["device/sensor.py"], b"VALUE=2");
    }
}
