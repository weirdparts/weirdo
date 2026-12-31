//! Shared managed tools. The release manifest pins every upstream download.
//! Installation does not use rustup, change shell profiles, or require a compiler.
pub mod ag32;
mod archive;
mod arduino;
mod desktop;
pub mod store;
mod wch;
mod windows;
use anyhow::{Context, Result, ensure};
use archive::Artifact;
pub(crate) use archive::digest_bytes;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
pub(crate) use store::replace;
pub use store::{copy_writable, prune};
use weird_board_config::{Framework, Toolchain};

const CH32_RELEASE: &str = include_str!("2026.11.02.toml");
const LIBRARY_RELEASE: &str = include_str!("2026.10.31.toml");
const AG32_R2_RELEASE: &str = include_str!("2026.12.10-r2.toml");
const AG32_RELEASE: &str = include_str!("2026.12.25.toml");
/// The release that new Diretta projects use.
pub const AG32_VERSION: &str = "2026.12.25";

fn release_manifest(version: &str) -> Result<&'static str> {
    match version {
        "2026.10.31" => Ok(LIBRARY_RELEASE),
        "2026.11.02" => Ok(CH32_RELEASE),
        "2026.12.10-r2" => Ok(AG32_R2_RELEASE),
        AG32_VERSION => Ok(AG32_RELEASE),
        _ => anyhow::bail!(
            "unsupported toolchain release {version}; supported: 2026.10.31, 2026.11.02, 2026.12.10-r2, {AG32_VERSION}"
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    version: String,
    rust: String,
    hosts: BTreeMap<String, BTreeMap<String, Artifact>>,
    sources: BTreeMap<String, Artifact>,
}

pub struct Tools {
    /// Release view: `$WEIRDO_HOME/toolchains/<release>/<host>`.
    pub root: PathBuf,
    pub host: String,
    pub offline: bool,
    home: PathBuf,
    cache: PathBuf,
    cargo_home: PathBuf,
    /// The release's packages for this host, installed on demand.
    packages: BTreeMap<String, Artifact>,
    version: String,
    #[cfg(test)]
    system: bool,
}

fn host() -> Result<&'static str> {
    match (env::consts::OS, env::consts::ARCH) {
        ("windows", "x86_64") => Ok(windows::HOST),
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        ("macos", "x86_64") => Ok("x86_64-apple-darwin"),
        ("linux", "aarch64") => Ok("aarch64-unknown-linux-gnu"),
        ("linux", "x86_64") => Ok("x86_64-unknown-linux-gnu"),
        _ => anyhow::bail!(
            "managed build tools currently support macOS and glibc Linux on ARM64/x86-64 and Windows x64 Rust builds; this host is unsupported"
        ),
    }
}
fn run(command: &mut Command) -> Result<()> {
    ensure!(
        command
            .status()
            .with_context(|| format!("starting {:?}", command.get_program()))?
            .success(),
        "tool setup failed: {:?}",
        command.get_program()
    );
    Ok(())
}

/// Serialize release-view publication, including lazy FPGA/debugger packages.
/// Pruning takes the store lock exclusively, so retain it until publication ends.
fn installation_lock(home: &Path, root: &Path) -> Result<(store::Lock, fs::File)> {
    let store = store::Lock::shared(home)?;
    fs::create_dir_all(root)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".install.lock"))?;
    file.lock().context("locking shared toolchain")?;
    Ok((store, file))
}

impl Tools {
    pub fn ensure(
        project: &Path,
        pin: &Toolchain,
        framework: Framework,
        offline: bool,
    ) -> Result<Self> {
        let release_text = release_manifest(&pin.version)?;
        let mut release: Release = toml::from_str(release_text)?;
        let host = host()?;
        if host == windows::HOST {
            ensure!(
                framework == Framework::Rust
                    || ["2026.12.10-r2", AG32_VERSION].contains(&pin.version.as_str())
                    || (pin.version == "2026.11.02" && framework == Framework::Arduino),
                "Windows supports Arduino on Logica or Diretta, and MicroPython on Diretta"
            );
            windows::add_host(&mut release)?;
        }
        let project = project.canonicalize()?;
        let home = store::home()?;
        let root = home.join("toolchains").join(&release.version).join(host);
        let (_store, _lock) = installation_lock(&home, &root)?;
        store::register(&home, &project, &release.version)?;
        let tools = Self {
            root,
            host: host.into(),
            offline,
            cache: store::downloads(&home),
            cargo_home: desktop::cargo_home(&home)?,
            home,
            packages: release.hosts[host].clone(),
            version: release.version.clone(),
            #[cfg(test)]
            system: false,
        };
        let packages = &release.hosts[host];
        if host != windows::HOST {
            packages["zig"].install(&tools, &tools.root.join("zig"))?;
            tools.wrappers()?;
        } else if framework != Framework::Rust {
            packages["zig"].install(&tools, &tools.root.join("zig"))?;
        }
        tools.certificates()?;
        tools.install_rust(&release, release_text)?;
        #[cfg(windows)]
        windows::install_dlltool(&tools)?;
        if framework != Framework::Rust
            && !(host == windows::HOST && framework == Framework::Micropython)
        {
            release.sources["newlib"].install(&tools, &tools.root.join("newlib"))?;
            let headers = tools.newlib();
            // Preserve upstream headers and notices; only the two configure outputs
            // are supplied by the SDK. RISC-V overlays mirror newlib installation.
            let configured = include_bytes!("../../../../runtimes/libc/newlib.h");
            let version = include_bytes!("../../../../runtimes/libc/_newlib_version.h");
            // Once configured, leave headers untouched: another build may be
            // reading them after releasing the installation lock.
            if fs::read(headers.join("newlib.h")).ok().as_deref() != Some(configured.as_slice())
                || fs::read(headers.join("_newlib_version.h")).ok().as_deref()
                    != Some(version.as_slice())
            {
                copy_tree(
                    &tools.root.join("newlib/newlib/libc/machine/riscv/machine"),
                    &headers.join("machine"),
                )?;
                copy_tree(
                    &tools.root.join("newlib/newlib/libc/machine/riscv/sys"),
                    &headers.join("sys"),
                )?;
                store::replace(&headers.join("newlib.h"), configured)?;
                store::replace(&headers.join("_newlib_version.h"), version)?;
            }
            release.sources["micropython"].install(&tools, &tools.root.join("micropython"))?;
        }
        if framework == Framework::Arduino {
            release.sources["arduino-api"].install(&tools, &tools.root.join("arduino-api"))?;
            if host != windows::HOST {
                release.sources["make"].install(&tools, &tools.root.join("make-source"))?;
                tools.install_make()?;
            }
            tools.install_arduino(&release)?;
        }
        if framework == Framework::Micropython && host == windows::HOST {
            packages["ag32-fabric"].install(&tools, &tools.root.join("ag32-fabric"))?;
        } else if framework == Framework::Micropython {
            packages["python"].install(&tools, &tools.root.join("python"))?;
            let lib = tools.root.join("micropython/lib/micropython-lib");
            // Upstream's source archive has an empty submodule directory.
            if lib.is_dir() && fs::read_dir(&lib)?.next().is_none() {
                fs::remove_dir(&lib)?;
            }
            release.sources["micropython-lib"].install(&tools, &lib)?;
            release.sources["make"].install(&tools, &tools.root.join("make-source"))?;
            tools.install_make()?;
        }
        if fs::read_to_string(tools.root.join("release.toml"))
            .ok()
            .as_deref()
            != Some(release_text)
        {
            store::replace(&tools.root.join("release.toml"), release_text.as_bytes())?;
        }
        Ok(tools)
    }

    fn install_rust(&self, release: &Release, release_text: &str) -> Result<()> {
        let receipt = self.root.join("rust/.weirdo-release");
        let mut components = vec![
            &release.hosts[&self.host]["rustc"],
            &release.hosts[&self.host]["cargo"],
            &release.hosts[&self.host]["rust-std"],
            &release.hosts[&self.host]["llvm-tools-preview"],
            &release.sources["target"],
        ];
        // Shared views are never modified in place, so additional targets are
        // part of the release's Rust installation.
        components.extend(release.sources.get("ch32-target"));
        components.extend(self.packages.get("rust-mingw"));
        let keys: Vec<String> = components
            .iter()
            .map(|a| format!("installed-{}", a.sha256))
            .collect();
        let receipt_data = if self.host == windows::HOST {
            format!("{release_text}\n{}", keys.join("\n"))
        } else if cfg!(target_os = "macos") {
            // Replaces installations that hard-linked rustc into the store.
            format!("{release_text}\ncopied\n")
        } else {
            release_text.to_owned()
        };
        if fs::read_to_string(&receipt).ok().as_deref() == Some(receipt_data.as_str())
            && self.rust_bin("cargo").is_file()
            && self.rust_bin("rustc").is_file()
            && self.llvm("llvm-objdump").is_file()
        {
            return keys.iter().try_for_each(|key| self.uses(key));
        }
        eprintln!("Installing Rust {} for {}", release.rust, self.host);
        let staging = tempfile::tempdir_in(&self.root)?;
        let prefix = staging.path().join("rust");
        for (artifact, key) in components.into_iter().zip(&keys) {
            // Each component is installed once into its own store entry, then
            // hard-linked into this release's prefix.
            let entry = store::entry(&self.home, key, |package| {
                let path = artifact.download(&self.cache, self.offline)?;
                let work = tempfile::tempdir_in(package.parent().context("package parent")?)?;
                if self.host == windows::HOST {
                    artifact.unpack(&path, work.path())?;
                    let entries =
                        fs::read_dir(work.path())?.collect::<std::io::Result<Vec<_>>>()?;
                    ensure!(entries.len() == 1, "Invalid Windows Rust component");
                    return windows::component(&entries[0].path(), package);
                }
                // rust-installer's argument parser splits whitespace. An alias keeps
                // installation on the store's filesystem without exposing that path.
                let alias = tempfile::tempdir()?;
                let staged = alias.path().join("install");
                #[cfg(unix)]
                std::os::unix::fs::symlink(work.path(), &staged)?;
                let unpacked = tempfile::tempdir_in(&staged)?;
                artifact.unpack(&path, unpacked.path())?;
                let entries =
                    fs::read_dir(unpacked.path())?.collect::<std::io::Result<Vec<_>>>()?;
                ensure!(entries.len() == 1, "invalid Rust component archive");
                run(Command::new("/bin/sh")
                    .arg(entries[0].path().join("install.sh"))
                    .arg(format!("--prefix={}", staged.join("rust").display()))
                    .arg("--disable-ldconfig"))?;
                fs::rename(work.path().join("rust"), package)?;
                Ok(())
            })?;
            store::merge(&entry, &prefix, true)?;
            self.uses(key)?;
        }
        fs::write(prefix.join(".weirdo-release"), receipt_data)?;
        let destination = self.root.join("rust");
        // Only generated, incomplete installations are replaced; never user Rust.
        if destination.exists() {
            fs::remove_dir_all(&destination)?;
        }
        fs::rename(prefix, destination)?;
        Ok(())
    }

    fn uses(&self, key: &str) -> Result<()> {
        store::uses(&self.root, key)
    }

    fn wrappers(&self) -> Result<()> {
        fs::create_dir_all(self.root.join("bin"))?;
        let zig = quote(&self.root.join("zig/zig"));
        let host_libraries = if self.host.ends_with("apple-darwin") {
            let stubs = self.root.join("macos");
            fs::create_dir_all(&stubs)?;
            for (name, contents) in [
                ("libiconv.tbd", include_str!("macos/libiconv.tbd")),
                ("libcharset.1.tbd", include_str!("macos/libcharset.1.tbd")),
                ("LICENSE", include_str!("macos/LICENSE")),
                ("README.md", include_str!("macos/README.md")),
                (
                    "IOKit.framework/IOKit.tbd",
                    include_str!("macos/IOKit.framework/IOKit.tbd"),
                ),
                (
                    "CoreFoundation.framework/CoreFoundation.tbd",
                    include_str!("macos/CoreFoundation.framework/CoreFoundation.tbd"),
                ),
            ] {
                fs::create_dir_all(stubs.join(name).parent().unwrap())?;
                if fs::read_to_string(stubs.join(name)).ok().as_deref() != Some(contents) {
                    fs::write(stubs.join(name), contents)?;
                }
            }
            format!(
                " -L{} -F{} -Wno-unused-command-line-argument",
                quote(&stubs),
                quote(&stubs)
            )
        } else {
            String::new()
        };
        let host_target = if self.host.ends_with("apple-darwin") {
            format!("{}-macos.13.0", env::consts::ARCH)
        } else {
            format!("{}-linux-gnu", env::consts::ARCH)
        };
        for (name, command) in [
            (
                "cc",
                format!("{zig} cc -target {host_target}{host_libraries}"),
            ),
            (
                "c++",
                format!("{zig} c++ -target {host_target}{host_libraries}"),
            ),
            ("ar", format!("{zig} ar")),
            ("ranlib", format!("{zig} ranlib")),
            (
                "ld",
                format!(
                    "{} -flavor {}",
                    quote(&self.llvm("rust-lld")),
                    if self.host.ends_with("apple-darwin") {
                        "darwin"
                    } else {
                        "gnu"
                    }
                ),
            ),
            ("nm", quote(&self.llvm("llvm-nm"))),
            ("objdump", quote(&self.llvm("llvm-objdump"))),
            ("strip", quote(&self.llvm("llvm-strip"))),
            ("size", quote(&self.llvm("llvm-size"))),
            (
                "target-cc",
                format!(
                    "{zig} clang --target=riscv32-unknown-none-elf -march=rv32imac -mabi=ilp32 -mcmodel=medany -resource-dir {}",
                    quote(&self.root.join("zig/lib"))
                ),
            ),
        ] {
            let path = self.root.join("bin").join(name);
            // Relative cache configuration is passed by apply(), not the user's
            // Zig settings. Quoting supports project paths containing spaces.
            let contents = format!("#!/bin/sh\nexec {command} \"$@\"\n");
            if fs::read_to_string(&path).ok().as_deref() != Some(&contents) {
                let mut temp = tempfile::NamedTempFile::new_in(self.root.join("bin"))?;
                use std::io::Write;
                temp.write_all(contents.as_bytes())?;
                executable(temp.path())?;
                temp.persist(&path).map_err(|e| e.error)?;
            }
        }
        Ok(())
    }

    fn certificates(&self) -> Result<()> {
        use base64::Engine;
        let mut pem = String::new();
        for certificate in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
            pem.push_str("-----BEGIN CERTIFICATE-----\n");
            let encoded = base64::engine::general_purpose::STANDARD.encode(certificate.as_ref());
            for chunk in encoded.as_bytes().chunks(64) {
                pem.push_str(std::str::from_utf8(chunk)?);
                pem.push('\n');
            }
            pem.push_str("-----END CERTIFICATE-----\n");
        }
        fs::write(
            self.root.join("ca-certificates-LICENSE"),
            include_str!("certificates/LICENSE"),
        )?;
        let destination = self.root.join("ca-certificates.pem");
        if fs::read_to_string(&destination).ok().as_deref() != Some(&pem) {
            let mut temp = tempfile::NamedTempFile::new_in(&self.root)?;
            use std::io::Write;
            temp.write_all(pem.as_bytes())?;
            temp.persist(destination).map_err(|e| e.error)?;
        }
        Ok(())
    }

    fn install_make(&self) -> Result<()> {
        let destination = self.root.join("bin/make");
        if destination.is_file() {
            return Ok(());
        }
        eprintln!("Building GNU Make 4.4.1 with the managed compiler");
        // Build outside the source installation. Relative wrappers avoid configure
        // and Make's whitespace-sensitive command variables.
        let work = tempfile::tempdir()?;
        copy_tree(&self.root.join("make-source"), work.path())?;
        for name in ["cc", "ar", "ranlib"] {
            let wrapper = work.path().join(name);
            fs::write(
                &wrapper,
                format!(
                    "#!/bin/sh\nexec {} \"$@\"\n",
                    quote(&self.root.join("bin").join(name))
                ),
            )?;
            executable(&wrapper)?;
        }
        let mut configure = Command::new("/bin/sh");
        self.apply(&mut configure)?;
        run(configure
            .current_dir(work.path())
            .arg("configure")
            .args([
                "--disable-dependency-tracking",
                "--without-guile",
                "--disable-nls",
            ])
            .env("CC", work.path().join("cc"))
            .env("AR", work.path().join("ar"))
            .env("RANLIB", work.path().join("ranlib")))?;
        let mut build = Command::new("/bin/sh");
        self.apply(&mut build)?;
        run(build.current_dir(work.path()).arg("build.sh"))?;
        let temp = self.root.join("bin/make.partial");
        fs::copy(work.path().join("make"), &temp)?;
        fs::rename(temp, destination)?;
        Ok(())
    }

    pub fn rust_bin(&self, name: &str) -> PathBuf {
        self.root
            .join("rust/bin")
            .join(format!("{name}{}", env::consts::EXE_SUFFIX))
    }
    pub fn llvm(&self, name: &str) -> PathBuf {
        self.root
            .join("rust/lib/rustlib")
            .join(&self.host)
            .join("bin")
            .join(format!("{name}{}", env::consts::EXE_SUFFIX))
    }
    pub fn newlib(&self) -> PathBuf {
        self.root.join("newlib/newlib/libc/include")
    }
    /// Shared Cargo registry/git cache; Cargo serializes its own access.
    pub fn cargo_home(&self) -> PathBuf {
        self.cargo_home.clone()
    }
    #[cfg(test)]
    pub fn for_test() -> Self {
        Self {
            root: PathBuf::new(),
            host: String::new(),
            offline: false,
            home: PathBuf::new(),
            cache: PathBuf::new(),
            cargo_home: PathBuf::new(),
            packages: BTreeMap::new(),
            version: String::new(),
            system: true,
        }
    }
    pub fn cargo(&self) -> Result<Command> {
        #[cfg(test)]
        if self.system {
            return Ok(Command::new("cargo"));
        }

        let mut command = Command::new(self.rust_bin("cargo"));
        self.apply(&mut command)?;
        Ok(command)
    }
    pub fn apply(&self, command: &mut Command) -> Result<()> {
        let mut paths = vec![
            self.root.join("bin"),
            self.root.join("rust/bin"),
            self.root.join("python/bin"),
        ];
        if let Some(path) = env::var_os("PATH") {
            paths.extend(env::split_paths(&path));
        }
        command
            .env("PATH", env::join_paths(paths)?)
            .env("CARGO_HOME", self.cargo_home())
            .env("RUSTC", self.rust_bin("rustc"))
            .env("RUSTDOC", self.rust_bin("rustdoc"))
            .env(
                "CARGO_TARGET_RISCV32IMAC_UNKNOWN_NONE_ELF_LINKER",
                self.llvm("rust-lld"),
            )
            .env(
                "CARGO_TARGET_RISCV32IMC_UNKNOWN_NONE_ELF_LINKER",
                self.llvm("rust-lld"),
            )
            .env(
                format!(
                    "CARGO_TARGET_{}_LINKER",
                    self.host.replace('-', "_").to_uppercase()
                ),
                self.root.join("bin/cc"),
            )
            .env("CC", self.root.join("bin/cc"))
            .env("CXX", self.root.join("bin/c++"))
            .env("AR", self.root.join("bin/ar"))
            .env("ZIG_GLOBAL_CACHE_DIR", self.home.join("zig-cache"))
            .env_remove("SDKROOT")
            .env_remove("DEVELOPER_DIR")
            .env_remove("RUSTUP_TOOLCHAIN")
            .env_remove("RUSTC_WRAPPER")
            .env_remove("RUSTC_WORKSPACE_WRAPPER");
        if self.host == windows::HOST {
            let bin = self
                .root
                .join("rust/lib/rustlib")
                .join(&self.host)
                .join("bin/self-contained");
            command
                .env(
                    "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER",
                    bin.join("x86_64-w64-mingw32-gcc.exe"),
                )
                .env_remove("CC")
                .env_remove("CXX")
                .env_remove("AR");
        }
        // Cargo's libcurl needs full certificates, unlike the downloader's
        // rustls trust anchors. Minimal Linux installs may have no CA package.
        if env::var_os("CARGO_HTTP_CAINFO").is_none() {
            command.env("CARGO_HTTP_CAINFO", self.root.join("ca-certificates.pem"));
        }
        if env::var_os("SSL_CERT_FILE").is_none() {
            command.env("SSL_CERT_FILE", self.root.join("ca-certificates.pem"));
        }
        command.env("CARGO_NET_GIT_FETCH_WITH_CLI", "false");
        if self.offline {
            command.env("CARGO_NET_OFFLINE", "true");
        }
        Ok(())
    }
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}
#[cfg(unix)]
fn executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}
#[cfg(not(unix))]
fn executable(_: &Path) -> Result<()> {
    anyhow::bail!("unsupported tool host")
}
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        } else if entry.file_type()?.is_file() {
            // Never write through a store link; build copies stay editable.
            store::copy_writable(&entry.path(), &to.join(entry.file_name()))?;
        } else {
            anyhow::bail!("unexpected source symlink: {}", entry.path().display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toolchain_pins_are_exact() {
        for pin in ["2026.10.31", "2026.11.02", "2026.12.10-r2", AG32_VERSION] {
            let release: Release = toml::from_str(release_manifest(pin).unwrap()).unwrap();
            assert_eq!(release.version, pin);
        }
        assert!(release_manifest("unknown").is_err());
    }

    #[test]
    fn ag32_release_adds_only_the_ag32_packages() {
        let ag32: Release = toml::from_str(AG32_RELEASE).unwrap();
        let base: Release = toml::from_str(CH32_RELEASE).unwrap();
        assert_eq!(ag32.version, AG32_VERSION);
        assert_eq!(ag32.rust, base.rust);
        assert_eq!(
            ag32.sources.keys().collect::<Vec<_>>(),
            base.sources.keys().collect::<Vec<_>>()
        );
        for (host, packages) in &ag32.hosts {
            assert!(packages.contains_key("ag32-fabric"), "{host}");
            for (name, a) in packages {
                assert!(
                    a.url.starts_with("https://") && a.sha256.len() == 64,
                    "{host} {name}"
                );
                if !name.starts_with("ag32-") {
                    assert_eq!(a.sha256, base.hosts[host][name].sha256, "{host} {name}");
                }
            }
        }
    }
    #[test]
    fn release_is_complete_and_pinned() {
        let release: Release = toml::from_str(LIBRARY_RELEASE).unwrap();
        assert_eq!(release.version, "2026.10.31");
        assert_eq!(release.version, Toolchain::default().version);
        for packages in release.hosts.values() {
            for name in [
                "rustc",
                "cargo",
                "rust-std",
                "llvm-tools-preview",
                "zig",
                "python",
            ] {
                let a = &packages[name];
                assert!(a.url.starts_with("https://"));
                assert_eq!(a.sha256.len(), 64);
            }
        }
        let root = tempfile::tempdir().unwrap();
        assert!(
            Tools::ensure(
                root.path(),
                &Toolchain {
                    version: "../invalid".into()
                },
                Framework::Rust,
                true
            )
            .is_err()
        );
        assert!(!root.path().join(".weirdo").exists());
    }
}
