//! Arduino's CLI and built-in helpers, isolated from the user's Arduino setup.
use super::*;
const INDEX: &str = include_str!("arduino-index.json");

fn replace_bytes(input: &[u8], pattern: &[u8], replacement: &[u8]) -> Vec<u8> {
    let mut remaining = input;
    let mut output = Vec::new();
    while let Some(offset) = remaining.windows(pattern.len()).position(|w| w == pattern) {
        output.extend_from_slice(&remaining[..offset]);
        output.extend_from_slice(replacement);
        remaining = &remaining[offset + pattern.len()..];
    }
    output.extend_from_slice(remaining);
    output
}

impl Tools {
    pub(super) fn install_arduino(&self, release: &Release) -> Result<()> {
        release.hosts[&self.host]["arduino-cli"].install(self, &self.root.join("arduino-cli"))?;
        let data = self.root.join("arduino-data");
        fs::create_dir_all(&data)?;
        let index: serde_json::Value = serde_json::from_str(INDEX)?;
        for tool in index["packages"][0]["tools"]
            .as_array()
            .context("builtin tools")?
        {
            let name = tool["name"].as_str().context("tool name")?;
            let version = tool["version"].as_str().context("tool version")?;
            let destination = data.join("packages/builtin/tools").join(name).join(version);
            fs::create_dir_all(destination.parent().unwrap())?;
            if name == "ctags" && self.host != windows::HOST {
                release.sources["ctags"].install(self, &self.root.join("ctags-source"))?;
                self.install_ctags(&destination)?;
                continue;
            }
            let host = match self.host.as_str() {
                "aarch64-apple-darwin" => "arm64-apple-darwin",
                "x86_64-apple-darwin" => "x86_64-apple-darwin",
                "aarch64-unknown-linux-gnu" => "arm64-linux-gnueabihf",
                "x86_64-unknown-linux-gnu" => "x86_64-pc-linux-gnu",
                windows::HOST if name == "ctags" => "i686-mingw32",
                windows::HOST => "x86_64-mingw32",
                _ => anyhow::bail!("unsupported Arduino host"),
            };
            let system = tool["systems"]
                .as_array()
                .context("tool systems")?
                .iter()
                .find(|s| s["host"] == host)
                .context("missing pinned Arduino helper for host")?;
            Artifact {
                url: system["url"]
                    .as_str()
                    .context("tool URL")?
                    .replace("http://", "https://"),
                sha256: system["checksum"]
                    .as_str()
                    .and_then(|s| s.strip_prefix("SHA-256:"))
                    .context("tool checksum")?
                    .into(),
                flat: false,
            }
            .install(self, &destination)?;
        }
        Ok(())
    }

    fn install_ctags(&self, destination: &Path) -> Result<()> {
        if destination.join("ctags").is_file() {
            return Ok(());
        }
        eprintln!("Building Arduino ctags 5.8-arduino11 for {}", self.host);
        let work = tempfile::tempdir()?;
        copy_tree(&self.root.join("ctags-source"), work.path())?;
        // Upstream's reserved macro collides with current Darwin headers. Rename
        // that internal annotation in the build copy; source and notices stay intact.
        for entry in fs::read_dir(work.path())? {
            let path = entry?.path();
            if matches!(path.extension().and_then(|x| x.to_str()), Some("c" | "h")) {
                let mut bytes = fs::read(&path)?;
                for (pattern, replacement) in [
                    (b"__unused__".as_slice(), b"CTAGS_UNUSED".as_slice()),
                    (b"__DATE__", b"\"2017-03-31\""),
                    (b"__TIME__", b"\"10:40:09\""),
                ] {
                    bytes = replace_bytes(&bytes, pattern, replacement);
                }
                fs::write(path, bytes)?;
            }
        }
        let cc = work.path().join("weirdo-cc");
        fs::write(
            &cc,
            format!(
                "#!/bin/sh\nexec {} \"$@\"\n",
                quote(&self.root.join("bin/cc"))
            ),
        )?;
        executable(&cc)?;
        let mut configure = Command::new("/bin/sh");
        self.apply(&mut configure)?;
        run(configure
            .current_dir(work.path())
            .arg("configure")
            .env("CC", &cc)
            .env(
                "CFLAGS",
                "-O2 -Wno-error=implicit-int -Wno-error=implicit-function-declaration",
            ))?;
        let mut make = Command::new(self.root.join("bin/make"));
        self.apply(&mut make)?;
        run(make.current_dir(work.path()).arg("-j4"))?;
        fs::create_dir_all(destination)?;
        fs::copy(work.path().join("ctags"), destination.join("ctags.partial"))?;
        fs::rename(destination.join("ctags.partial"), destination.join("ctags"))?;
        Ok(())
    }

    pub fn arduino_data(&self, workspace: &Path) -> PathBuf {
        workspace.join("data")
    }

    pub fn arduino(&self, workspace: &Path) -> Result<Command> {
        let cli = self.root.join(format!(
            "arduino-cli/arduino-cli{}",
            env::consts::EXE_SUFFIX
        ));
        ensure!(
            cli.is_file(),
            "Arduino CLI is missing from the managed toolchain. Run weirdo sync."
        );
        fs::create_dir_all(workspace)?;
        // The release's helpers are shared; indexes belong to this invocation,
        // since library resolution writes a project-specific library index.
        // An explicit library index also prevents the CLI's first-run fallback
        // from downloading one during an offline build.
        let data = self.arduino_data(workspace);
        if !data.is_dir() {
            fs::create_dir_all(&data)?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(
                self.root.join("arduino-data/packages"),
                data.join("packages"),
            )?;
            #[cfg(windows)]
            copy_tree(
                &self.root.join("arduino-data/packages"),
                &data.join("packages"),
            )?;
            fs::write(data.join("package_index.json"), INDEX)?;
            fs::write(data.join("library_index.json"), "{\"libraries\":[]}")?;
        }
        let config = workspace.join("arduino-cli.yaml");
        fs::write(
            &config,
            format!(
                "directories:\n  data: {}\n  user: {}\n  downloads: {}\nbuild_cache:\n  path: {}\n  extra_paths: []\nlibrary:\n  enable_unsafe_install: true\n",
                serde_json::to_string(&data)?,
                serde_json::to_string(&workspace.join("user"))?,
                serde_json::to_string(&workspace.join("downloads"))?,
                serde_json::to_string(&workspace.join("cache"))?
            ),
        )?;
        let mut command = Command::new(cli);
        // Arduino's environment variables override its config file. Remove them
        // so global installs and extra package indexes cannot enter this build.
        for (key, _) in env::vars_os() {
            if key.to_string_lossy().starts_with("ARDUINO_") {
                command.env_remove(key);
            }
        }
        command
            .args(["--config-file"])
            .arg(config)
            .arg("--no-color");
        Ok(command)
    }
}
