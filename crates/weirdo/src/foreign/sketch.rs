//! Link the Arduino sketch or frozen MicroPython VM with the target Rust runtime.
use super::*;
pub(super) struct Build<'a> {
    pub project: &'a Project,
    pub tools: &'a Tools,
    pub work: &'a Path,
    pub sdk: &'a Path,
    pub sdk_origin: &'a Path,
    pub tool_alias: &'a Path,
    pub staged: &'a Path,
    pub source: &'a Path,
    pub config: &'a Path,
}

pub(super) fn build(b: Build<'_>) -> Result<PathBuf> {
    let p = b.project;
    let target = p.resolved.board.target();
    let python = p.config.framework == Framework::Micropython;
    let ag32 = weird_board_config::ag32::is_chip(&p.resolved.board.chip);
    let arch = if ag32 { "ag32" } else { "ch32" };
    b.tools.ensure_target(target)?;
    let header = b.work.join("weird_board.h");
    fs::write(
        &header,
        if python {
            format!(
                "{}#define WEIRD_DIRETTA 1\n",
                board_header_source(&p.resolved)?
            )
        } else if ag32 {
            format!(
                "{}#define WEIRD_DIRETTA 1\n#define WEIRD_PIN_COUNT 32\n#define WEIRD_ADC_PIN(id) ((id) >= 7 && (id) <= 14)\n#define WEIRD_PIN_STATUS_LED 18\n#define WEIRD_PIN_STATUS_LED_ACTIVE_HIGH 1\n#define LED_BUILTIN WEIRD_PIN_STATUS_LED\n#define F_CPU {}UL\n",
                board_header_source(&p.resolved)?,
                weird_board_config::fabric::clock_hz(
                    p.resolved.fabric.as_ref().context("missing circuit")?
                )
            )
        } else {
            ch32::board_header(&p.resolved)?
        },
    )?;
    let sketch = b.work.join("sketch.a");
    let packed = b.work.join("circuit.pack");
    if python {
        let circuit = crate::backends::ag32::fabric(b.tools, &project::output(p), &p.resolved)?
            .context("missing circuit")?;
        let words: Vec<_> = circuit
            .bytes
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
            .collect();
        let mut data = Vec::new();
        weird_flash_protocol::fabric::pack(&words, |byte| data.push(byte));
        ensure!(
            weird_flash_protocol::fabric::unpack(&data).eq(words),
            "fabric compression failed verification"
        );
        eprintln!("Packed circuit into {} bytes", data.len());
        fs::write(&packed, data)?;
        micropython(
            b.tools,
            b.work,
            b.tool_alias,
            b.sdk,
            b.staged,
            &header,
            &sketch,
            None,
        )?;
    } else {
        arduino::build(arduino::Build {
            project: p,
            tools: b.tools,
            work: b.work,
            sdk: b.sdk,
            tool_alias: b.tool_alias,
            staged: b.staged,
            source: b.source,
            // The CH32 combine step emits the sketch archive itself; no runtime
            // archive or PSRAM linker script takes part.
            archive: &sketch,
            linker: &sketch,
            board_header: &header,
            elf: &sketch,
        })?;
    }
    // rustc applies the last matching remap; build-script output dirs only
    // need their crate-hash directory to identify a panic location.
    let mut flags = vec![
        format!("--remap-path-prefix={}=/weirdo-build", b.work.display()),
        format!(
            "--remap-path-prefix={}/=",
            b.work
                .join("rust")
                .join(target)
                .join("release/build")
                .display()
        ),
        format!("--remap-path-prefix={}/=", b.sdk_origin.display()),
    ];
    flags.extend(
        project::rust_flags(&[&p.root.canonicalize()?], b.tools)?
            .split('\x1f')
            .filter(|f| !f.is_empty())
            .map(str::to_owned),
    );
    flags.push("-Clink-arg=--whole-archive".to_owned());
    flags.push(format!("-Clink-arg={}", sketch.display()));
    flags.push("-Clink-arg=--no-whole-archive".to_owned());
    if python {
        for link in weird_board_config::ag32::python_links(&p.resolved)? {
            flags.push(format!("-Clink-arg=--defsym={link}"));
        }
    }
    if p.config.debug {
        for symbol in weird_board_config::ag32::DEBUG_SYMBOLS {
            flags.push(format!("-Clink-arg={symbol}"));
        }
    }
    let chip = p.resolved.board.chip.as_str();
    let llvm = b
        .tool_alias
        .join("rust/lib/rustlib")
        .join(&b.tools.host)
        .join("bin");
    let mut features = if ag32 {
        std::collections::BTreeSet::new()
    } else {
        let calls = ch32::sketch_calls(&llvm, &sketch, b.work)?;
        let mut features = ch32::features_for(chip, calls.iter().map(String::as_str));
        // The board's HID/MIDI functions enumerate whether or not the sketch calls them.
        features.extend(ch32::board_features(&p.resolved)?);
        features
    };
    if python {
        features.insert("micropython");
    }
    let built = b
        .work
        .join("rust")
        .join(target)
        .join(format!("release/weird-runtime-{arch}"));
    loop {
        let selected = std::iter::once(chip)
            .chain(features.iter().copied())
            .collect::<Vec<_>>()
            .join(",");
        run(b
            .tools
            .cargo()?
            .args([
                "build",
                "--locked",
                "--release",
                "--target",
                target,
                "--no-default-features",
                "--features",
                &selected,
                "--manifest-path",
            ])
            .arg(b.sdk_origin.join(format!("runtimes/{arch}/Cargo.toml")))
            .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
            .env("WEIRDO_CONFIG", b.config)
            .env("WEIRDO_PACKED_FABRIC", &packed)
            .env("CARGO_TARGET_DIR", b.work.join("rust")))?;
        if ag32 {
            break;
        }
        let missing = ch32::stubbed(&built, chip, &features)?;
        if missing.is_empty() {
            break;
        }
        // Reachable only from runtime-side roots such as an interrupt handler
        // the sketch defines; rebuild with the real implementation.
        features.extend(missing);
    }
    if !python {
        eprintln!(
            "Arduino C ABI groups: {}",
            if features.is_empty() {
                "core only".to_owned()
            } else {
                features.iter().copied().collect::<Vec<_>>().join(", ")
            }
        );
    }
    let image = project::prepare(p, &project::read_image(&built)?)?;
    let output = project::objects(p).join(target).join("release");
    fs::create_dir_all(&output)?;
    let name = if python { "micropython" } else { "arduino" };
    let elf = output.join(name);
    fs::copy(&built, &elf)?;
    let size = if python {
        let (app, vm) = crate::backends::ag32::packed_slots(&image)?;
        fs::write(output.join("micropython.bin"), app)?;
        fs::write(output.join("micropython-vm.bin"), vm)?;
        app.len() + vm.len()
    } else {
        fs::write(output.join("arduino.bin"), &image)?;
        image.len()
    };
    eprintln!(
        "Checked {} flash bytes for {} (experimental {name}): {}",
        size,
        p.resolved.board.id,
        elf.display()
    );
    if ag32 && !python {
        crate::backends::ag32::fabric(b.tools, &project::output(p), &p.resolved)?;
    }
    Ok(elf)
}
