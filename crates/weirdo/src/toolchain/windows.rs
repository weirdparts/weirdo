//! Windows builds use the GNU Rust host, even in an MSVC desktop application.
//! The official rust-mingw component includes the host linker and import libraries.
use super::*;
pub const HOST: &str = "x86_64-pc-windows-gnu";
const RUST: &str = include_str!("windows/rust-1.95.0.toml");

pub(super) fn add_host(release: &mut Release) -> Result<()> {
    ensure!(
        release.rust == "1.95.0",
        "Missing Windows Rust host for {}",
        release.rust
    );
    let mut tools: BTreeMap<String, Artifact> = toml::from_str(RUST)?;
    let mut native: BTreeMap<String, Artifact> =
        toml::from_str(include_str!("windows/build.toml"))?;
    match release.version.as_str() {
        AG32_VERSION => {}
        "2026.12.10-r2" => {
            native.extend(toml::from_str::<BTreeMap<_, _>>(include_str!(
                "windows/2026.12.10-r2.toml"
            ))?);
        }
        _ => {
            native.remove("yosys");
            native.remove("ag32-fabric");
        }
    }
    tools.extend(native);
    release.hosts.insert(HOST.into(), tools);
    Ok(())
}

// rustc uses dlltool for raw-dylib imports even in dependencies compiled
// for the host. GNU dlltool splits paths containing spaces and requires
// a separate assembler. The pinned llvm-ar also implements llvm-dlltool:
// expose it by its driver name on the private PATH used by Tools::apply.
#[cfg(windows)]
pub(super) fn install_dlltool(tools: &Tools) -> Result<()> {
    let bin = tools.root.join("bin");
    let dest = bin.join("dlltool.exe");
    if !dest.is_file() {
        fs::create_dir_all(&bin)?;
        let ar = tools.llvm("llvm-ar");
        if fs::hard_link(&ar, &dest).is_err() {
            let tmp = bin.join("dlltool.partial");
            store::copy_writable(&ar, &tmp)?;
            fs::rename(tmp, dest)?;
        }
    }
    Ok(())
}

// Official Rust archives contain the final directory tree, plus an installer
// manifest. Copy the component payload without requiring sh or symlink rights.
pub(super) fn component(root: &Path, package: &Path) -> Result<()> {
    let names = fs::read_to_string(root.join("components"))?;
    let name = names.trim();
    ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "Invalid Rust component name"
    );
    let dir = root.join(name);
    ensure!(
        dir.join("manifest.in").is_file(),
        "Missing Rust component manifest"
    );
    fs::rename(dir, package)?;
    fs::remove_file(package.join("manifest.in"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_pins_and_component_layout() -> Result<()> {
        for data in [LIBRARY_RELEASE, CH32_RELEASE, AG32_RELEASE] {
            let mut release: Release = toml::from_str(data)?;
            add_host(&mut release)?;
            let packages = &release.hosts[HOST];
            for name in ["zig", "arduino-cli", "ag32-fabric", "yosys"] {
                let diretta_only = matches!(name, "ag32-fabric" | "yosys");
                assert_eq!(
                    packages.contains_key(name),
                    !diretta_only || data == AG32_RELEASE
                );
                if let Some(artifact) = packages.get(name) {
                    assert!(artifact.url.starts_with("https://"));
                    assert_eq!(artifact.sha256.len(), 64);
                    assert!(artifact.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
                }
            }
            for name in [
                "rust-mingw",
                "rustc",
                "rust-std",
                "llvm-tools-preview",
                "cargo",
            ] {
                let a = &release.hosts[HOST][name];
                assert!(a.url.ends_with(&format!("-{}-{HOST}.tar.xz", release.rust)));
                assert_eq!(a.sha256.len(), 64);
            }
        }
        let tmp = tempfile::tempdir()?;
        let p = tmp.path().join("Rust tools 組件");
        fs::create_dir_all(p.join("rustc/bin"))?;
        fs::write(p.join("components"), "..\r\n")?;
        let dest = tmp.path().join("install");
        assert!(component(&p, &dest).is_err());
        fs::write(p.join("components"), "rustc\r\n")?;
        fs::write(p.join("rustc/manifest.in"), "file:bin/rustc.exe")?;
        fs::write(p.join("rustc/bin/rustc.exe"), "binary")?;
        component(&p, &dest)?;
        assert!(dest.join("bin/rustc.exe").is_file());
        assert!(!dest.join("manifest.in").exists());
        Ok(())
    }
}
