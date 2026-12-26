//! Experimental foreign projects. Cargo, Clang and upstream Make own compilation;
//! the CLI owns board resolution, image validation and the two-stage RAM upload.
use crate::{
    project::{self, Project},
    sdk,
    toolchain::Tools,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use weird_board_config::{Framework, Resolved};
use weirdo::psram::{pack, upload};
mod arduino;
mod ch32;
#[cfg(any(windows, test))]
mod frozen;
mod sketch;

pub fn validate(project: &Project) -> Result<()> {
    let c = &project.config;
    ensure!(
        c.experimental,
        "foreign runtimes require experimental = true"
    );
    let ag32 = weird_board_config::ag32::is_chip(&project.resolved.board.chip);
    #[cfg(windows)]
    ensure!(
        ag32 || weird_board_config::ch32::is_chip(&project.resolved.board.chip),
        "D121 Arduino and MicroPython builds require macOS or Linux"
    );
    ensure!(
        ag32 || project.resolved.boot == "d121-rom-sram" || project.resolved.flash.is_some(),
        "foreign persistent boot requires explicit flash application/filesystem partitions"
    );
    ensure!(
        c.manifest_path.is_none()
            && c.bin.is_none()
            && c.example.is_none()
            && c.linker_script.is_none(),
        "foreign projects use source_dir, not Rust manifest/bin/example or custom linker settings"
    );
    ensure!(
        c.features
            .iter()
            .all(|f| matches!(f.as_str(), "display" | "touch")),
        "foreign runtime supports only the display and touch features"
    );
    // Validate implemented capabilities, not the identity of one reference PCB.
    project.resolved.validate()?;
    if ag32 {
        ensure!(
            matches!(c.framework, Framework::Arduino | Framework::Micropython)
                && c.features.is_empty(),
            "Diretta supports Arduino and MicroPython without additional features"
        );
        weird_board_config::ag32::runtime_connections(&project.resolved)?;
        return Ok(());
    }
    let ch32 = weird_board_config::ch32::is_chip(&project.resolved.board.chip);
    ensure!(
        ch32 || matches!(project.resolved.board.chip.as_str(), "d121bav" | "d121bbv"),
        "foreign runtimes require an implemented D121 or CH32X035 chip backend"
    );
    if ch32 {
        return ch32::validate(project);
    }
    for capability in &c.features {
        match capability.as_str() {
            "display" => ensure!(
                project.resolved.board.display.is_some(),
                "display feature requires a board display definition"
            ),
            "touch" => ensure!(
                project.resolved.board.touch.is_some(),
                "touch feature requires a board touch definition"
            ),
            _ => unreachable!("features checked above"),
        }
    }
    pack::policy(&project.resolved.application())?;
    Ok(())
}

fn board_header_source(config: &Resolved) -> Result<String> {
    config.validate()?;
    // Validation restricts IDs to ASCII identifiers and chips to supported names.
    Ok(format!(
        "#pragma once\n#define MICROPY_HW_BOARD_NAME \"{}\"\n#define MICROPY_HW_MCU_NAME \"{}\"\n#define WEIRD_CONSOLE_BAUD {}\n",
        config.board.id,
        config.board.chip.to_ascii_uppercase(),
        config.board.console.baud
    ))
}

fn run(cmd: &mut Command) -> Result<()> {
    ensure!(
        cmd.status()
            .with_context(|| format!("starting {}", cmd.get_program().to_string_lossy()))?
            .success(),
        "{} failed",
        cmd.get_program().to_string_lossy()
    );
    Ok(())
}
fn output(cmd: &mut Command) -> Result<String> {
    let result = cmd
        .output()
        .with_context(|| format!("starting {}", cmd.get_program().to_string_lossy()))?;
    ensure!(
        result.status.success(),
        "{}: {}",
        cmd.get_program().to_string_lossy(),
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?)
}

/// Compile the PIOC programs that a sketch includes.
fn pioc_headers(staged: &Path, files: &[PathBuf]) -> Result<()> {
    let mut sources = std::collections::BTreeMap::new();
    for file in files {
        let path = file.strip_prefix(staged)?.to_string_lossy();
        let path = format!("src/{}", path.replace('\\', "/"));
        sources.insert(path, String::from_utf8_lossy(&fs::read(file)?).into_owned());
    }
    for (path, text) in weirdo_core::pioc::headers(&sources)? {
        fs::write(staged.join(path.trim_start_matches("src/")), text)?;
    }
    Ok(())
}

pub(crate) fn copy_sources(from: &Path, to: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    fs::create_dir_all(to)?;
    let mut entries = fs::read_dir(from)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        ensure!(
            !kind.is_symlink(),
            "source_dir must contain regular files/directories, not symlinks: {}",
            entry.path().display()
        );
        let destination = to.join(entry.file_name());
        if kind.is_dir() {
            copy_sources(&entry.path(), &destination, files)?;
        } else if kind.is_file() {
            // Shared tool sources are read-only; build copies must be editable.
            crate::toolchain::copy_writable(&entry.path(), &destination)?;
            files.push(destination);
        }
    }
    Ok(())
}

pub fn build(project: &Project) -> Result<PathBuf> {
    validate(project)?;
    let source = project
        .root
        .join(
            project
                .config
                .source_dir
                .as_deref()
                .unwrap_or(Path::new("src")),
        )
        .canonicalize()
        .context("finding source_dir")?;
    ensure!(source.is_dir(), "source_dir must be a directory");
    let project_root = project.root.canonicalize()?;
    ensure!(
        source.starts_with(&project_root) && source != project_root,
        "source_dir must be a subdirectory of the project, separate from generated target files"
    );
    let tools = Tools::ensure(
        &project.root,
        &project.config.toolchain,
        project.config.framework,
        false,
    )?;
    let sdk = sdk::root()?;
    let sdk_origin = sdk.canonicalize()?;
    let work = tempfile::Builder::new()
        .prefix("weirdo-runtime-")
        .tempdir()?;
    let work = work.path();
    // Preserve explicitly supplied Rust flags, then remove machine-local paths
    // from panic locations/debug information in every runtime dependency.
    let mut rust_flags: Vec<String> = match std::env::var("CARGO_ENCODED_RUSTFLAGS") {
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
    // Panic locations in registry crates get a host-independent name.
    let cargo_home = tools.cargo_home();
    for (path, stable) in [
        (work, "/weirdo-build"),
        (sdk_origin.as_path(), "/weird-sdk"),
        (tools.root.as_path(), "/weird-toolchain"),
        (cargo_home.as_path(), "/weird-toolchain/cargo-home"),
        (project_root.as_path(), "/weird-project"),
    ] {
        rust_flags.push(format!("--remap-path-prefix={}={stable}", path.display()));
    }
    // Make interprets spaces in dependency names. Symlinks under a temporary
    // directory keep shared tools usable even in paths containing spaces.
    #[cfg(windows)]
    let (tool_alias, sdk_alias) = (tools.root.clone(), dunce::canonicalize(&sdk)?);
    #[cfg(unix)]
    let (tool_alias, sdk_alias) = {
        let tool_alias = work.join("tools");
        let sdk_alias = work.join("sdk");
        std::os::unix::fs::symlink(&tools.root, &tool_alias)?;
        std::os::unix::fs::symlink(&sdk, &sdk_alias)?;
        (tool_alias, sdk_alias)
    };
    let sdk = sdk_alias;
    let llvm = tool_alias
        .join("rust/lib/rustlib")
        .join(&tools.host)
        .join("bin");

    let staged = work.join("src");
    let mut files = Vec::new();
    copy_sources(&source, &staged, &mut files)?;
    if project.config.framework == Framework::Micropython {
        crate::libraries::foreign::stage(&project.root, &project.name, &project.config, &staged)?;
    } else {
        pioc_headers(&staged, &files)?;
    }
    let config = work.join("resolved.toml");
    fs::write(&config, toml::to_string(&project.resolved.application())?)?;
    if weird_board_config::ch32::is_chip(&project.resolved.board.chip)
        || weird_board_config::ag32::is_chip(&project.resolved.board.chip)
    {
        return sketch::build(sketch::Build {
            project,
            tools: &tools,
            work,
            sdk: &sdk,
            sdk_origin: &sdk_origin,
            tool_alias: &tool_alias,
            staged: &staged,
            source: &source,
            config: &config,
        });
    }
    let mut features = vec![
        project.resolved.board.chip.clone(),
        "psram-runtime".to_owned(),
    ];
    features.extend(project.config.features.clone());
    if project.config.framework == Framework::Arduino {
        features.push("arduino-heap".into());
    }
    run(tools
        .cargo()?
        .args([
            "build",
            "--locked",
            "--release",
            "--target",
            weird_board_config::TARGET,
            "--no-default-features",
            "--features",
            &features.join(","),
            "--manifest-path",
        ])
        // Cargo's path-package identity must not contain our random Make
        // symlink. Source remapping alone cannot stabilize crate identities.
        // Cargo handles spaces; only the native Make build needs that alias.
        .arg(sdk_origin.join("runtimes/d121/Cargo.toml"))
        .env("CARGO_ENCODED_RUSTFLAGS", rust_flags.join("\x1f"))
        .env("WEIRDO_CONFIG", &config)
        .env("CARGO_TARGET_DIR", work.join("rust")))?;
    let archive = work
        .join("rust")
        .join(weird_board_config::TARGET)
        .join("release/libweird_runtime_d121.a");
    let linker = work.join("application.x");
    let template = fs::read_to_string(sdk.join("runtimes/d121/application.x"))?;
    ensure!(
        template.matches("LENGTH = 4M - 64K").count() == 1,
        "PSRAM linker template changed"
    );
    fs::write(
        &linker,
        template.replace(
            "LENGTH = 4M - 64K",
            &format!("LENGTH = {} - 64K", project.resolved.board.psram_bytes()),
        ),
    )?;
    let board_header = work.join("weird_board.h");
    fs::write(&board_header, board_header_source(&project.resolved)?)?;
    let elf = work.join("application.elf");
    if project.config.framework == Framework::Arduino {
        arduino::build(arduino::Build {
            project,
            tools: &tools,
            work,
            sdk: &sdk,
            tool_alias: &tool_alias,
            staged: &staged,
            source: &source,
            archive: &archive,
            linker: &linker,
            board_header: &board_header,
            elf: &elf,
        })?;
    } else {
        micropython(
            &tools,
            work,
            &tool_alias,
            &sdk,
            &staged,
            &board_header,
            &elf,
            Some((&archive, &linker)),
        )?;
    }
    let disassembly = output(Command::new(llvm.join("llvm-objdump")).arg("-d").arg(&elf))?;
    ensure!(
        !disassembly
            .split_whitespace()
            .any(|word| word.starts_with("amo") && word.contains('.')
                || word.starts_with("lr.")
                || word.starts_with("sc.")),
        "application contains memory atomics unsupported by uncached PSRAM"
    );
    let undefined = output(
        Command::new(llvm.join("llvm-nm"))
            .arg("--undefined-only")
            .arg(&elf),
    )?;
    // Weak references stay undefined and link as 0; the code tests them.
    let strong: Vec<&str> = undefined
        .lines()
        .filter(|line| line.split_whitespace().next() == Some("U"))
        .collect();
    ensure!(
        strong.is_empty(),
        "application has undefined symbols:\n{}",
        strong.join("\n")
    );
    let image = pack::pack(&project::read_image(&elf)?, &project.resolved.application())?;
    prepare(project, &image)?;
    let out = project.root.join("target/weirdo").join(&project.name);
    fs::create_dir_all(&out)?;
    fs::copy(&elf, out.join("application.elf"))?;
    fs::copy(&board_header, out.join("weird_board.h"))?;
    fs::copy(&linker, out.join("application.x"))?;
    fs::write(
        out.join("resolved.toml"),
        toml::to_string_pretty(&project.resolved)?,
    )?;
    let path = out.join("application.wapp");
    fs::write(&path, &image)?;
    if project.resolved.boot == "d121-spi-nor" {
        persistent_loader(project)?;
    }
    eprintln!(
        "Built experimental PSRAM application: {} ({} bytes)",
        path.display(),
        image.len()
    );
    Ok(path)
}

#[allow(clippy::too_many_arguments)]
fn micropython(
    tools: &Tools,
    work: &Path,
    tool_alias: &Path,
    sdk: &Path,
    staged: &Path,
    board_header: &Path,
    elf: &Path,
    psram: Option<(&Path, &Path)>,
) -> Result<()> {
    #[cfg(windows)]
    if psram.is_none() {
        return frozen::build(tools, work, staged, elf);
    }
    let mp = tool_alias.join("micropython");
    let llvm = tool_alias
        .join("rust/lib/rustlib")
        .join(&tools.host)
        .join("bin");
    let newlib = tool_alias.join("newlib/newlib/libc/include");
    let include = sdk.join("crates/weird-hal-ffi/include");
    let lld = llvm.join("rust-lld");
    let staged = staged.to_owned();
    ensure!(
        staged.join("main.py").is_file(),
        "MicroPython source_dir needs main.py"
    );
    // Zig's multi-input -E fallback omits its implicit target include paths.
    // Keep upstream's parallel workers, but preprocess one file per command.
    // Patch a build-local copy; the verified project source stays unchanged.
    let local_mp = work.join("micropython-source");
    copy_sources(&mp, &local_mp, &mut Vec::new())?;
    let generator = local_mp.join("py/makeqstrdefs.py");
    let original = fs::read_to_string(&generator)?;
    let batch = "batch_size = (len(sources) + cpus - 1) // cpus";
    ensure!(
        original.matches(batch).count() == 1,
        "pinned MicroPython preprocessor changed"
    );
    fs::write(generator, original.replace(batch, "batch_size = 1"))?;
    // Zig needs an explicit input language to set up headers for stdin.
    // Separate recipe steps also keep a failed preprocessor from being
    // hidden by the final sed in upstream's shell pipeline.
    let py_make = local_mp.join("py/py.mk");
    fs::write(&py_make, qstr_recipe(&fs::read_to_string(&py_make)?)?)?;
    let mp = local_mp;
    let cross = work.join("mpy-cross");
    let mut cross_make = Command::new(tool_alias.join("bin/make"));
    tools.apply(&mut cross_make)?;
    // Zig's host Clang can reserve rbp. Use MicroPython's portable register
    // capture for the x86_64 host tool only, leaving target firmware untouched.
    // Upstream already selects it on Intel Macs.
    #[cfg(all(target_arch = "x86_64", not(target_os = "macos")))]
    cross_make.arg("CFLAGS_EXTRA=-DMICROPY_GCREGS_SETJMP=1");
    // A build directory inside a checkout must not give the frozen VM
    // the enclosing project's Git version. Let upstream read mpconfig.h.
    let ceiling = work.canonicalize()?;
    run(cross_make
        .env("GIT_CEILING_DIRECTORIES", &ceiling)
        .arg("-C")
        .arg(mp.join("mpy-cross"))
        .arg("-j4")
        // Host compiler output needs neither a map nor a debug stripper.
        // Zig's Mach-O linker does not implement Apple's -map flag.
        .args(["LDFLAGS_ARCH=", "STRIP="])
        .arg(format!("SIZE={}", llvm.join("llvm-size").display()))
        .arg(format!("CC={}", tool_alias.join("bin/cc").display()))
        .arg(format!(
            "PYTHON={}",
            tool_alias.join("python/bin/python3").display()
        ))
        .arg(format!("BUILD={}", cross.display())))?;
    let manifest = work.join("manifest.py");
    fs::write(&manifest, "freeze(\"$(PROJECT_DIR)\")\n")?;
    let stamp = work.join("toolchain.txt");
    fs::write(
        &stamp,
        output(Command::new(tool_alias.join("zig/zig")).arg("version"))?,
    )?;
    let mut make = Command::new(tool_alias.join("bin/make"));
    tools.apply(&mut make)?;
    // Timestamp of the pinned MicroPython source revision, not today's
    // date. Users can supply SOURCE_DATE_EPOCH for their own release.
    make.env(
        "SOURCE_DATE_EPOCH",
        std::env::var("SOURCE_DATE_EPOCH").unwrap_or_else(|_| "1787579045".into()),
    );
    make.env("GIT_CEILING_DIRECTORIES", ceiling)
        .arg("-C")
        .arg(sdk.join("runtimes/micropython/port"))
        .args(["-j4", "TARGET_FLAGS="]);
    if let Some((archive, linker)) = psram {
        make.arg("psram")
            .arg(format!("FFI_PSRAM_ARCHIVE={}", archive.display()))
            .arg(format!("PSRAM_LINKER={}", linker.display()));
    } else {
        make.args(["archive", "DIRETTA=1", "CSUPEROPT=-Oz"])
            .arg(format!("AR={}", llvm.join("llvm-ar").display()));
    }
    make.arg(format!(
        "CFLAGS_EXTRA=-ffile-prefix-map={}=/weirdo-build",
        work.display()
    ));
    for (name, path) in [
        ("MICROPY_DIR", mp),
        ("BUILD", work.join("micropython")),
        ("MICROPY_MPYCROSS", cross.join("mpy-cross")),
        ("CC", tool_alias.join("bin/target-cc")),
        ("AS", tool_alias.join("bin/target-cc")),
        ("PYTHON", tool_alias.join("python/bin/python3")),
        ("SIZE", llvm.join("llvm-size")),
        ("NEWLIB_INCLUDE", newlib),
        ("FFI_INCLUDE", include),
        ("RUST_LLD", lld),
        ("TOOLCHAIN_STAMP", stamp),
        ("BOARD_HEADER", board_header.to_owned()),
        ("USER_C_MODULES", sdk.join("runtimes/micropython")),
        ("FROZEN_MANIFEST", manifest),
        ("MICROPY_MANIFEST_PROJECT_DIR", staged),
    ] {
        make.arg(format!("{name}={}", path.display()));
    }
    run(&mut make)?;
    fs::copy(
        work.join(if psram.is_some() {
            "micropython/psram.elf"
        } else {
            "micropython/vm.a"
        }),
        elf,
    )?;
    Ok(())
}
fn qstr_recipe(original: &str) -> Result<String> {
    let pipeline = "\t$(Q)$(CAT) $(PY_QSTR_DEFS) $(QSTR_DEFS) $(QSTR_DEFS_COLLECTED) | $(SED) 's/^Q(.*)/\"&\"/' | $(CPP) $(CFLAGS) - | $(SED) 's/^\\\"\\(Q(.*)\\)\\\"/\\1/' > $(HEADER_BUILD)/qstrdefs.preprocessed.h";
    ensure!(
        original.matches(pipeline).count() == 1,
        "pinned MicroPython QSTR recipe changed"
    );
    Ok(original.replace(pipeline, concat!(
        "\t$(Q)$(CAT) $(PY_QSTR_DEFS) $(QSTR_DEFS) $(QSTR_DEFS_COLLECTED) > $(HEADER_BUILD)/qstrdefs.input.h\n",
        "\t$(Q)$(SED) 's/^Q(.*)/\"&\"/' $(HEADER_BUILD)/qstrdefs.input.h > $(HEADER_BUILD)/qstrdefs.quoted.h\n",
        "\t$(Q)$(CPP) $(CFLAGS) -x c $(HEADER_BUILD)/qstrdefs.quoted.h > $(HEADER_BUILD)/qstrdefs.output.h\n",
        "\t$(Q)$(SED) 's/^\\\"\\(Q(.*)\\)\\\"/\\1/' $(HEADER_BUILD)/qstrdefs.output.h > $(HEADER_BUILD)/qstrdefs.preprocessed.h",
    )))
}

pub fn prepare(project: &Project, bytes: &[u8]) -> Result<Vec<u8>> {
    validate(project)?;
    let policy = pack::policy(&project.resolved.application())?;
    let raw = bytes
        .get(..weird_app_image::HEADER_LEN)
        .context("truncated application header")?;
    let layout = weird_app_image::Header::decode(raw.try_into()?, policy)
        .map_err(|e| anyhow::anyhow!("application header: {e:?}"))?;
    if let Some(flash) = &project.resolved.flash {
        layout
            .check_storage(flash.application.size)
            .context("application exceeds its flash partition")?;
    }
    if project.config.features.iter().any(|f| f == "display") {
        let display = project
            .resolved
            .board
            .display
            .as_ref()
            .expect("validated display");
        let required = u64::from(display.stride_words) * u64::from(display.height) * 4;
        let end =
            u64::from(weird_app_image::BASE) + u64::from(project.resolved.board.psram_bytes());
        ensure!(
            u64::from(layout.free_start()) + required <= end,
            "display framebuffers do not fit after application code, heap and stack"
        );
    }
    layout
        .verify(&bytes[weird_app_image::HEADER_LEN..])
        .map_err(|e| anyhow::anyhow!("application payload: {e:?}"))?;
    Ok(bytes.to_vec())
}

pub fn loader(project: &Project) -> Result<Vec<u8>> {
    first_stage(project, false)
}

pub fn persistent_loader(project: &Project) -> Result<Vec<u8>> {
    ensure!(
        project.resolved.boot == "d121-spi-nor" && project.resolved.flash.is_some(),
        "persistent PSRAM boot requires d121-spi-nor and explicit flash partitions"
    );
    first_stage(project, true)
}

fn first_stage(project: &Project, persistent: bool) -> Result<Vec<u8>> {
    validate(project)?;
    let mut config = project.config.clone();
    config.framework = Framework::Rust;
    config.manifest_path = Some(sdk::payloads_manifest()?);
    let kind = if persistent {
        "nor-loader"
    } else {
        "ram-loader"
    };
    config.bin = Some(format!("d121bav-{kind}"));
    config.features = vec![kind.into()];
    let stage = Project {
        root: project.root.clone(),
        name: project.name.clone(),
        config,
        resolved: if persistent {
            project.resolved.clone()
        } else {
            project.resolved.application()
        },
    };
    let path = project::build(&stage, None)?;
    project::prepare(&stage, &project::read_image(&path)?)
}

pub fn upload(port: &mut dyn serialport::SerialPort, bytes: &[u8]) -> Result<()> {
    port.set_timeout(Duration::from_millis(100))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut line = Vec::new();
    loop {
        ensure!(
            Instant::now() < deadline,
            "no PSRAM loader banner; reset the board before retrying"
        );
        let mut byte = [0];
        match port.read(&mut byte) {
            Ok(0) => anyhow::bail!("loader disconnected"),
            Ok(_) => {
                line.push(byte[0]);
                if byte[0] == b'\n' {
                    if line == b"RAM READY WAPP1\r\n" {
                        break;
                    }
                    ensure!(
                        !line.starts_with(b"RAM FAIL"),
                        "loader: {}",
                        String::from_utf8_lossy(&line)
                    );
                    line.clear();
                }
                ensure!(line.len() <= 256, "unexpected loader banner");
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => (),
            Err(e) => return Err(e.into()),
        }
    }
    port.set_timeout(Duration::from_secs(10))?;
    upload::send(port, bytes)?;
    port.set_timeout(Duration::from_millis(100))?;
    eprintln!(
        "Verified and handed off {} PSRAM application bytes",
        bytes.len() - weird_app_image::HEADER_LEN
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn project(text: &str) -> Project {
        let root = std::env::current_dir().unwrap();
        let file = weird_board_config::ProjectFile::parse(text).unwrap();
        let (name, config) = file.select(None).unwrap();
        let resolved = weird_board_config::resolve(&root, &config).unwrap();
        Project {
            root,
            name,
            config,
            resolved,
        }
    }
    #[test]
    fn custom_board_capabilities_identity_and_memory_are_checked() {
        let text = include_str!("../../../examples/arduino/multitouch/weird.toml");
        let mut p = project(text);
        p.resolved.board = weird_board_config::Board::parse(include_str!(
            "../../../docs/internal/development/runtime-probes/boards/d121bbv-uart2.toml"
        ))
        .unwrap();
        p.config.features.clear();
        validate(&p).unwrap();
        let header = board_header_source(&p.resolved).unwrap();
        assert!(header.contains("\"development-d121bbv-uart2\""));
        assert!(header.contains("\"D121BBV\""));
        p.config.features = vec!["display".into()];
        assert!(
            validate(&p)
                .unwrap_err()
                .to_string()
                .contains("display definition")
        );
        p.config.features = vec!["touch".into()];
        assert!(
            validate(&p)
                .unwrap_err()
                .to_string()
                .contains("touch definition")
        );
        p.config.features.clear();
        p.resolved.board.psram.regions.insert(
            "reserved".into(),
            weird_board_config::MemoryRegion {
                offset: 0,
                size: 64,
            },
        );
        assert!(
            validate(&p)
                .unwrap_err()
                .to_string()
                .contains("named PSRAM")
        );
    }

    #[test]
    fn framebuffers_must_fit_after_the_validated_application() {
        use weird_app_image::{APP_MIN, BASE, CRC, Header};
        let p = project(include_str!(
            "../../../examples/arduino/multitouch/weird.toml"
        ));
        let policy = pack::policy(&p.resolved.application()).unwrap();
        let payload = [0u8; 4];
        let mut header = Header {
            part: policy.part,
            board: policy.board,
            load: APP_MIN,
            file_size: 4,
            memory_size: 4,
            entry: APP_MIN,
            stack_bottom: APP_MIN + 64,
            stack_top: APP_MIN + 64 + 16384,
            global_pointer: APP_MIN,
            payload_crc: CRC.checksum(&payload),
        };
        let image = |h: Header| {
            let mut bytes = h.encode().to_vec();
            bytes.extend_from_slice(&payload);
            bytes
        };
        prepare(&p, &image(header)).unwrap();
        header.stack_top = BASE + p.resolved.board.psram_bytes();
        header.stack_bottom = header.stack_top - 16384;
        assert!(
            prepare(&p, &image(header))
                .unwrap_err()
                .to_string()
                .contains("framebuffers do not fit")
        );
    }
    #[test]
    fn complete_examples_select_foreign_frameworks_and_refuse_unsafe_options() {
        let text = include_str!("../../../examples/arduino/multitouch/weird.toml");
        let arduino = project(text);
        assert_eq!(arduino.config.framework, Framework::Arduino);
        validate(&arduino).unwrap();
        for features in ["[]", "[\"display\"]", "[\"touch\"]"] {
            validate(&project(
                &text.replace("[\"display\", \"touch\"]", features),
            ))
            .unwrap();
        }
        let mp = project(include_str!(
            "../../../examples/micropython/multitouch/weird.toml"
        ));
        assert_eq!(mp.config.framework, Framework::Micropython);
        validate(&mp).unwrap();
        let fast = project(&format!(
            "{text}\n[env.q343.board_overrides.clocks]\ncpu_hz=396000000\n"
        ));
        validate(&fast).unwrap();
        assert_eq!(
            fast.resolved.application().board.clocks.cpu_hz,
            Some(396_000_000)
        );
        for changed in [
            text.replace("experimental = true", "experimental = false"),
            text.replace("d121-rom-sram", "d121-spi-nor"),
            text.replace("executor = \"none\"", "executor = \"embassy\""),
            text.replace("\"display\"", "\"unimplemented\""),
            text.replace("[env.q343]", "[env.q343]\nmanifest_path = \"Cargo.toml\""),
        ] {
            assert!(validate(&project(&changed)).is_err(), "accepted {changed}");
        }
        assert!(prepare(&arduino, &[]).is_err());
        assert!(prepare(&arduino, &[0; 128]).is_err());
    }
    #[test]
    fn persistent_examples_require_partitions_and_keep_ram_application_identity() {
        for text in [
            include_str!("../../../examples/arduino/multitouch/weird.toml"),
            include_str!("../../../examples/micropython/multitouch/weird.toml"),
        ] {
            let mut p =
                project(&text.replace("default_env = \"q343\"", "default_env = \"q343-flash\""));
            validate(&p).unwrap();
            assert_ne!(
                p.resolved.fingerprint().unwrap(),
                p.resolved.application().fingerprint().unwrap()
            );
            let identity = p.resolved.application().fingerprint().unwrap();
            p.resolved.flash.as_mut().unwrap().application.size -= 4096;
            assert_ne!(identity, p.resolved.application().fingerprint().unwrap());
            p.resolved.flash = None;
            assert!(validate(&p).is_err());
        }
    }
}
