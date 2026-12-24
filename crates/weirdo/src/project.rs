use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    path::{Path, PathBuf},
};
pub use weird_board_config::{Board, Environment, Resolved};

pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub config: Environment,
    pub resolved: Resolved,
}
impl Project {
    pub fn discover(environment: Option<&str>, board: Option<&str>) -> Result<Self> {
        let (root, file) = weird_board_config::discover(&env::current_dir()?)?;
        let (name, mut config) = file.select(environment)?;
        if let Some(board) = board {
            config.board = board.into();
        }
        let resolved = weird_board_config::resolve(&root, &config)?;
        Ok(Self {
            root,
            name,
            config,
            resolved,
        })
    }
}
pub struct Example {
    pub name: &'static str,
    pub binary: &'static str,
    pub feature: Option<&'static str>,
    pub image: &'static str,
    pub optimize: &'static str,
}
pub static EXAMPLES: &[Example] = &[
    Example {
        name: "console",
        binary: "d121bav-bringup",
        feature: Some("console-demo"),
        image: "weird-hal-d121bav",
        optimize: "s",
    },
    Example {
        name: "interactive",
        binary: "d121bav-interactive",
        feature: Some("interactive-demo"),
        image: "weird-hal-d121bav-interactive",
        optimize: "z",
    },
];
pub fn read_image(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        fs::metadata(path)?.len() <= 64 * 1024 * 1024,
        "image exceeds 64 MiB"
    );
    fs::read(path).with_context(|| format!("reading {}", path.display()))
}
pub fn prepare(project: &Project, input: &[u8]) -> Result<Vec<u8>> {
    if weird_board_config::ch32::is_chip(&project.resolved.board.chip) {
        return crate::backends::ch32::image(&project.resolved, input);
    }
    if weird_board_config::ag32::is_chip(&project.resolved.board.chip) {
        return crate::backends::ag32::image(&project.resolved, input);
    }
    let bytes =
        crate::backends::image::prepare_with_limit(input, project.resolved.memory.stack_bottom())?;
    // Search only actual loaded payload, not ELF debug strings or AIC checksum.
    let size = u32::from_le_bytes(bytes[20..24].try_into().unwrap()) as usize;
    project.resolved.verify_identity(&bytes[256..256 + size])?;
    Ok(bytes)
}
/// Panic locations can end up in flash (the CH32 crash handler keeps them).
/// Remove machine-local prefixes so images are independent of the checkout,
/// SDK and tool locations. rustc applies the last matching remap, so more
/// specific prefixes come last.
pub(crate) fn rust_flags(roots: &[&Path], tools: &crate::toolchain::Tools) -> Result<String> {
    let mut flags: Vec<String> = match std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        Ok(flags) => flags
            .split('\x1f')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        Err(_) => std::env::var("RUSTFLAGS")
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
    };
    // macOS may resolve a hard-linked rustc to an older managed release
    // without IMC. Use the sysroot whose target we checked for this build.
    if cfg!(target_os = "macos")
        && !tools.root.as_os_str().is_empty()
        && !flags
            .iter()
            .any(|s| s == "--sysroot" || s.starts_with("--sysroot="))
    {
        flags.push(format!("--sysroot={}", tools.root.join("rust").display()));
    }
    let home = tools.cargo_home();
    let mut prefixes: Vec<PathBuf> = roots.iter().map(|r| r.to_path_buf()).collect();
    prefixes.push(home.join("git/checkouts"));
    if let Ok(entries) = fs::read_dir(home.join("registry/src")) {
        let mut registries: Vec<PathBuf> =
            entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        registries.sort();
        prefixes.extend(registries);
    }
    for prefix in prefixes {
        // Cargo may report canonical paths, e.g. /private/tmp on macOS.
        let canonical = fs::canonicalize(&prefix).unwrap_or_else(|_| prefix.clone());
        for path in [prefix, canonical] {
            flags.push(format!("--remap-path-prefix={}/=", path.display()));
        }
    }
    Ok(flags.join("\x1f"))
}

/// Build directory of the selected environment.
pub fn output(project: &Project) -> PathBuf {
    project.root.join("target/weirdo").join(&project.name)
}

pub fn build(project: &Project, example: Option<&str>) -> Result<PathBuf> {
    if project.config.framework != weird_board_config::Framework::Rust {
        ensure!(example.is_none(), "--example is only for Rust presets");
        return crate::foreign::build(project);
    }
    let r = &project.resolved;
    let custom = project.config.manifest_path.is_some();
    ensure!(
        !(weird_board_config::ch32::is_chip(&r.board.chip)
            || weird_board_config::ag32::is_chip(&r.board.chip))
            || custom,
        "{} requires a custom Rust project manifest; D121 presets do not apply",
        if weird_board_config::ag32::is_chip(&r.board.chip) {
            "AG32"
        } else {
            "CH32"
        }
    );
    ensure!(
        !custom || example.is_none(),
        "--example cannot override an application's manifest_path"
    );
    let selected = example
        .or(project.config.example.as_deref())
        .unwrap_or("console");
    let preset = if custom {
        None
    } else {
        Some(
            EXAMPLES
                .iter()
                .find(|e| e.name == selected)
                .with_context(|| format!("unknown example {selected}; run weirdo build --list"))?,
        )
    };
    if let Some(p) = preset {
        validate_preset(r, p.name)?;
    }
    let manifest = match &project.config.manifest_path {
        Some(path) => project.root.join(path),
        None => crate::sdk::examples_manifest()?,
    }
    .canonicalize()
    .context("finding application Cargo.toml")?;
    let sdk = project
        .root
        .join("vendor/weird-hal/crates/weird-hal-agm/src");
    ensure!(
        r.fabric.as_ref().is_none_or(|f| f.capture.is_none())
            || !sdk.is_dir()
            || sdk.join("capture.rs").is_file(),
        "the SDK in vendor/weird-hal is too old for [fabric.capture]. Create a new project and copy its vendor/weird-hal over this one"
    );
    let binary = if let Some(p) = preset {
        p.binary
    } else {
        project
            .config
            .bin
            .as_deref()
            .context("application environment requires bin")?
    };
    ensure!(
        !binary.is_empty()
            && binary
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid binary name"
    );
    let output = output(project);
    fs::create_dir_all(&output)?;
    let fingerprint = r
        .fingerprint()?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let config_path = output.join(format!("resolved-{fingerprint}.toml"));
    let encoded = toml::to_string(r)?;
    if fs::read_to_string(&config_path).ok().as_deref() != Some(&encoded) {
        fs::write(&config_path, encoded)?;
    }
    let mut features = vec![r.board.chip.clone()];
    features.extend(project.config.features.clone());
    if let Some(feature) = preset.and_then(|p| p.feature) {
        features.push(feature.into());
    }
    let tools = crate::toolchain::Tools::ensure(
        &project.root,
        &project.config.toolchain,
        project.config.framework,
        false,
    )?;
    tools.ensure_target(r.target())?;
    let mut cmd = tools.cargo()?;
    cmd.current_dir(&project.root).arg("build");
    // Let Cargo identify the workspace. An arbitrary ancestor Cargo.lock may
    // belong to an unrelated project containing this application's directory.
    let location = tools
        .cargo()?
        .args([
            "locate-project",
            "--workspace",
            "--message-format",
            "plain",
            "--manifest-path",
        ])
        .arg(&manifest)
        .output()
        .context("locating Cargo workspace")?;
    ensure!(
        location.status.success(),
        "Cargo workspace lookup failed: {}",
        String::from_utf8_lossy(&location.stderr)
    );
    let workspace = PathBuf::from(String::from_utf8(location.stdout)?.trim_end());
    if workspace.with_file_name("Cargo.lock").is_file() {
        cmd.arg("--locked");
    }
    cmd.arg("--manifest-path").arg(&manifest).args([
        "--target",
        r.target(),
        "--release",
        "--no-default-features",
        "--features",
        &features.join(","),
        "--bin",
        binary,
    ]);
    cmd.env("WEIRDO_CONFIG", &config_path)
        .env("CARGO_TARGET_DIR", &output);
    let sdk = match preset {
        Some(_) => Some(crate::sdk::root()?),
        None => None,
    };
    let mut roots: Vec<&Path> = sdk.iter().map(PathBuf::as_path).collect();
    roots.push(&project.root);
    cmd.env("CARGO_ENCODED_RUSTFLAGS", rust_flags(&roots, &tools)?);
    if let Some(preset) = preset {
        cmd.env("CARGO_PROFILE_RELEASE_OPT_LEVEL", preset.optimize);
    }
    ensure!(
        cmd.status().context("starting cargo")?.success(),
        "firmware build failed"
    );
    let directory = output.join(r.target()).join("release");
    let image = prepare(project, &read_image(&directory.join(binary))?)?;
    if weird_board_config::ag32::is_chip(&r.board.chip) {
        let elf = directory.join(binary);
        fs::write(directory.join(format!("{binary}.bin")), &image)?;
        eprintln!(
            "Checked {} {} bytes for {}: {}",
            image.len(),
            if weird_board_config::ag32::in_flash(&r.boot) {
                "flash"
            } else {
                "SRAM"
            },
            r.board.id,
            elf.display()
        );
        if let Some(fabric) = crate::backends::ag32::fabric(&tools, &output, r)? {
            eprintln!("Fabric image: {}", fabric.path.display());
        }
        return Ok(elf);
    }
    if weird_board_config::ch32::is_chip(&r.board.chip) {
        let elf = directory.join(binary);
        fs::write(directory.join(format!("{binary}.bin")), &image)?;
        eprintln!(
            "Checked {} flash bytes for {}: {}",
            image.len(),
            r.board.id,
            elf.display()
        );
        return Ok(elf);
    }
    let path = directory.join(format!("{}.aic", preset.map_or(binary, |p| p.image)));
    fs::write(&path, &image)?;
    eprintln!(
        "Packed {} bytes for {} / {}: {}",
        image.len(),
        r.board.id,
        project.name,
        path.display()
    );
    Ok(path)
}
fn validate_preset(r: &Resolved, name: &str) -> Result<()> {
    if ["console", "interactive"].contains(&name) {
        ensure!(
            r.runtime == "embassy",
            "{name} requires executor = \"embassy\""
        );
    }
    if name == "interactive" {
        r.board
            .display
            .as_ref()
            .context("this example requires a display")?;
    }
    if name == "interactive" && !r.board.psram.regions.is_empty() {
        let d = r.board.display.as_ref().unwrap();
        let bytes = u32::from(d.stride_words) * u32::from(d.height) * 2;
        ensure!(
            ["frame_front", "frame_back"].iter().all(|name| r
                .board
                .psram
                .regions
                .get(*name)
                .is_some_and(|r| r.size >= bytes)),
            "display examples need frame_front and frame_back PSRAM regions sized for the configured stride and height"
        );
    }
    if name == "interactive" {
        ensure!(r.board.touch.is_some(), "this example requires GT911");
    }
    Ok(())
}
