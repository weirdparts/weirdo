//! Additional target and isolated upstream WCH helper, using managed compilers.
use super::*;
impl Tools {
    pub fn ensure_target(&self, target: &str) -> Result<()> {
        if target == weird_board_config::TARGET {
            return Ok(());
        }
        ensure!(
            target == weird_board_config::ch32::TARGET,
            "unsupported Rust target {target}"
        );
        ensure!(
            self.version.as_str() >= "2026.11.02",
            "CH32 requires toolchain version = '2026.11.02' or later"
        );
        // The release's Rust installation includes this target; see install_rust.
        ensure!(
            self.root.join("rust/lib/rustlib").join(target).is_dir(),
            "the {target} Rust target is not installed; run weirdo sync"
        );
        Ok(())
    }
    pub fn wch_helper(&self) -> Result<PathBuf> {
        let source = crate::sdk::root()?.join("crates/weirdo/helpers/wch");
        // One Cargo target directory per release serves every project. Each
        // build result is published by content so a later build for another
        // SDK version cannot replace a helper that is about to run.
        let output = self.root.join("wch-helper");
        fs::create_dir_all(&output)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(output.join(".build.lock"))?;
        lock.lock()?;
        // Cargo's fingerprint includes the pinned lockfile and source. Build into
        // the shared tools directory, never modify the shared SDK source cache.
        let mut command = self.cargo()?;
        command
            .args([
                "build",
                "--locked",
                "--release",
                "--target",
                &self.host,
                "--manifest-path",
            ])
            .arg(source.join("Cargo.toml"))
            .env("CARGO_TARGET_DIR", &output)
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTFLAGS")
            .env("MACOSX_DEPLOYMENT_TARGET", "13.0");
        if self.offline {
            command.arg("--offline");
        }
        run(&mut command)?;
        let name = format!("weirdo-wch{}", env::consts::EXE_SUFFIX);
        let built = output.join(&self.host).join("release").join(&name);
        let published = output.join("bin").join(archive::digest(&built)?);
        let helper = published.join(name);
        if !helper.is_file() {
            fs::create_dir_all(&published)?;
            let temp = published.join("weirdo-wch.partial");
            fs::copy(&built, &temp)?;
            fs::rename(temp, &helper)?;
        }
        Ok(helper)
    }
}
