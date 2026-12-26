//! The AG32 fabric toolchain (`ag32-fabric`: the place-and-route engine and
//! its device data, released together by date) and the AG32 OpenOCD
//! (`ag32-openocd`, built from `toolchains/ag32-openocd`), both pinned by the
//! project's toolchain release.
use super::{AG32_VERSION, Tools, archive, run};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// An installed or local `ag32-fabric`.
pub struct Fabric {
    pub exe: PathBuf,
    pub data: PathBuf,
    /// The `ag32-fabric` whose linked Yosys a source-built engine synthesizes with.
    pub yosys: Option<PathBuf>,
    /// Changes whenever the engine or its data does; part of the image cache key.
    pub identity: String,
}

/// Bind local engine overrides to file contents, even after a timestamp-preserving copy.
fn tree_stamp(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let meta = entry.metadata()?;
        if meta.is_dir() {
            tree_stamp(root, &entry.path(), out)?;
        } else {
            let path = entry.path();
            out.push(format!(
                "{:?} {}",
                path.strip_prefix(root)?,
                archive::digest(&path)?
            ));
        }
    }
    Ok(())
}

impl Tools {
    /// The release's `ag32-fabric`, or the one `WEIRDO_AG32_FABRIC` names: an
    /// unpacked release (`bin/ag32-fabric`, `data/`) or the engine's source
    /// directory, which is built with this release's Cargo.
    pub fn ag32_fabric(&self) -> Result<Fabric> {
        if let Some(path) = env::var_os("WEIRDO_AG32_FABRIC") {
            let path = PathBuf::from(path)
                .canonicalize()
                .context("resolving WEIRDO_AG32_FABRIC")?;
            let mut stamp = Vec::new();
            let mut yosys = None;
            let exe = if path.join("bin/ag32-fabric").is_file() {
                path.join("bin/ag32-fabric")
            } else if path.join("Cargo.toml").is_file() {
                // Built without Yosys (which takes long to build); synthesis
                // uses the one in this toolchain release's ag32-fabric.
                if let Some(release) = self.installed_ag32_fabric()? {
                    stamp.push(release.identity);
                    yosys = Some(release.exe);
                }
                self.build_ag32_fabric(&path)?
            } else {
                bail!(
                    "WEIRDO_AG32_FABRIC ({}) is neither an ag32-fabric release nor its source",
                    path.display()
                );
            };
            let data = path.join("data");
            ensure!(
                data.join("chipdb").is_dir(),
                "{} has no chipdb",
                data.display()
            );
            stamp.push(archive::digest(&exe)?);
            tree_stamp(&data, &data, &mut stamp)?;
            let identity = format!(
                "local-{}",
                archive::digest_bytes(stamp.join("\n").as_bytes())
            );
            return Ok(Fabric {
                exe,
                data,
                yosys,
                identity,
            });
        }
        self.installed_ag32_fabric()?.with_context(|| {
            format!(
                "toolchain release {} has no AG32 fabric toolchain; set [toolchain] version = \"{AG32_VERSION}\" in weird.toml",
                self.version
            )
        })
    }

    /// This toolchain release's `ag32-fabric`, installed, if it has one.
    fn installed_ag32_fabric(&self) -> Result<Option<Fabric>> {
        let Some(artifact) = self.packages.get("ag32-fabric") else {
            return Ok(None);
        };
        let (_store, _lock) = super::installation_lock(&self.home, &self.root)?;
        let root = self.root.join("ag32-fabric");
        artifact.install(self, &root)?;
        let mut identity = artifact.sha256.clone();
        if self.host == super::windows::HOST {
            let yosys = &self.packages["yosys"];
            yosys.install(self, &self.root.join("yosys"))?;
            identity.push_str(&yosys.sha256);
        }
        Ok(Some(Fabric {
            exe: root.join(format!("bin/ag32-fabric{}", env::consts::EXE_SUFFIX)),
            data: root.join("data"),
            yosys: None,
            identity,
        }))
    }

    fn build_ag32_fabric(&self, source: &Path) -> Result<PathBuf> {
        let output = self.root.join("ag32-fabric-local");
        fs::create_dir_all(&output)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(output.join(".build.lock"))?;
        lock.lock()?;
        eprintln!("Building ag32-fabric from {}", source.display());
        let mut command = self.cargo()?;
        command
            .args([
                "build",
                "--release",
                "--bin",
                "ag32-fabric",
                "--target",
                &self.host,
                "--manifest-path",
            ])
            .arg(source.join("Cargo.toml"))
            .env("CARGO_TARGET_DIR", &output)
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTFLAGS");
        if self.offline {
            command.arg("--offline");
        }
        run(&mut command)?;
        Ok(output.join(&self.host).join("release/ag32-fabric"))
    }

    /// The release's AG32 OpenOCD, or `WEIRDO_AG32_OPENOCD`.
    pub fn ag32_openocd(&self) -> Result<PathBuf> {
        if let Some(path) = env::var_os("WEIRDO_AG32_OPENOCD") {
            return Ok(path.into());
        }
        let artifact = self.packages.get("ag32-openocd").with_context(|| {
            format!(
                "toolchain release {} has no AG32 OpenOCD for {}; set WEIRDO_AG32_OPENOCD",
                self.version, self.host
            )
        })?;
        let (_store, _lock) = super::installation_lock(&self.home, &self.root)?;
        let root = self.root.join("ag32-openocd");
        artifact.install(self, &root)?;
        Ok(root.join("bin/openocd"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn concurrent_lazy_packages_publish_one_complete_release_view() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let cache = home.join("downloads");
        fs::create_dir_all(&cache).unwrap();
        let compressed = Vec::new();
        let gzip = flate2::write::GzEncoder::new(compressed, flate2::Compression::default());
        let mut tar = tar::Builder::new(gzip);
        for i in 0..16 {
            let bytes = vec![b'A' + i; 4096];
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(
                &mut header,
                format!("package/data/chipdb/part{i}"),
                bytes.as_slice(),
            )
            .unwrap();
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let digest = archive::digest_bytes(&bytes);
        fs::write(cache.join(&digest), bytes).unwrap();
        let artifact = archive::Artifact {
            url: "https://example.invalid/tool.tar.gz".into(),
            sha256: digest.clone(),
            flat: false,
        };
        let tools = Tools {
            root: home.join("toolchains/test/host"),
            host: "host".into(),
            offline: true,
            cargo_home: home.join("cargo-home"),
            home,
            cache,
            packages: std::collections::BTreeMap::from([
                ("ag32-fabric".into(), artifact.clone()),
                ("ag32-openocd".into(), artifact),
            ]),
            version: "test".into(),
            system: false,
        };
        fs::create_dir_all(&tools.root).unwrap();
        let barrier = Barrier::new(8);
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for i in 0..8 {
                let tools = &tools;
                let barrier = &barrier;
                jobs.push(scope.spawn(move || {
                    barrier.wait();
                    if i % 2 == 0 {
                        tools.installed_ag32_fabric().map(|_| ())
                    } else {
                        tools.ag32_openocd().map(|_| ())
                    }
                }));
            }
            for job in jobs {
                job.join().unwrap().unwrap();
            }
        });
        for package in ["ag32-fabric", "ag32-openocd"] {
            let root = tools.root.join(package);
            assert_eq!(
                fs::read_to_string(root.join(super::super::store::RECEIPT)).unwrap(),
                digest
            );
            for i in 0..16 {
                assert_eq!(
                    fs::read(root.join(format!("data/chipdb/part{i}"))).unwrap(),
                    vec![b'A' + i; 4096]
                );
            }
        }
    }
}
