//! Native Arduino sketch processing and library discovery over the Rust-backed core.
use super::*;

pub(super) struct Build<'a> {
    pub project: &'a Project,
    pub tools: &'a Tools,
    pub work: &'a Path,
    pub sdk: &'a Path,
    pub tool_alias: &'a Path,
    pub staged: &'a Path,
    pub source: &'a Path,
    pub archive: &'a Path,
    pub linker: &'a Path,
    pub board_header: &'a Path,
    pub elf: &'a Path,
}

pub(super) fn build(b: Build<'_>) -> Result<()> {
    let workspace = b.work.join("arduino");
    let mut command = b.tools.arduino(&workspace)?;
    // CH32 combines into an archive that the Rust runtime links whole.
    let ch32 = weird_board_config::ch32::is_chip(&b.project.resolved.board.chip);
    let ag32 = weird_board_config::ag32::is_chip(&b.project.resolved.board.chip);
    let arch = if ag32 {
        "ag32"
    } else if ch32 {
        "ch32"
    } else {
        "d121"
    };
    let hardware = workspace.join("user/hardware/weird").join(arch);
    let core = hardware.join("cores/weird");
    copy_sources(&b.sdk.join("runtimes/arduino/core"), &core, &mut Vec::new())?;
    fs::copy(
        b.sdk.join("runtimes/arduino/main.cpp"),
        core.join("main.cpp"),
    )?;
    let mut api = vec![];
    copy_sources(
        &b.tool_alias.join("arduino-api/api"),
        &core.join("api"),
        &mut api,
    )?;
    for file in api {
        if file.extension().and_then(|s| s.to_str()) == Some("cpp")
            && !matches!(
                file.file_name().and_then(|s| s.to_str()),
                Some("Print.cpp" | "Stream.cpp" | "String.cpp" | "Common.cpp")
            )
        {
            fs::remove_file(file)?;
        }
    }
    fs::copy(
        b.tool_alias.join("micropython/shared/libc/string0.c"),
        core.join("string0.c"),
    )?;
    // Both runtimes use the same pinned LittleFS2 source and on-disk format.
    // No MicroPython VM is linked into Arduino.
    for name in ["lfs2.c", "lfs2.h", "lfs2_util.c", "lfs2_util.h"] {
        fs::copy(
            b.tool_alias.join("micropython/lib/littlefs").join(name),
            core.join(name),
        )?;
    }
    // Compile only required routines from the already pinned newlib sources.
    // Include wrappers preserve upstream relative headers and copyright notices.
    for (n, source) in LIBC_SOURCES.iter().enumerate() {
        let path = b.tool_alias.join("newlib/newlib/libc").join(source);
        fs::write(
            core.join(format!("newlib_{n}.c")),
            format!("#include {}\n", serde_json::to_string(&recipe_path(&path))?),
        )?;
    }
    fs::copy(
        b.sdk.join("crates/weird-hal-ffi/include/weird_hal.h"),
        core.join("weird_hal.h"),
    )?;
    fs::copy(b.board_header, core.join("weird_board.h"))?;
    copy_sources(
        &b.sdk.join("runtimes/arduino/libraries/Weird"),
        &hardware.join("libraries/Weird"),
        &mut vec![],
    )?;
    let libs = workspace.join("user/libraries");
    crate::libraries::foreign::stage(&b.project.root, &b.project.name, &b.project.config, &libs)?;
    let llvm = b
        .tool_alias
        .join("rust/lib/rustlib")
        .join(&b.tools.host)
        .join("bin");
    let base_flags = "-mabi=ilp32 -mcmodel=medany -Os -g1 -ffreestanding -fno-builtin -fno-stack-protector -ffunction-sections -fdata-sections -fno-unwind-tables -fno-asynchronous-unwind-tables -DLFS2_NO_DEBUG -DLFS2_NO_WARN -DLFS2_NO_ERROR -DLFS2_NO_MALLOC";
    // target-cc selects rv32imac; a later -march wins for the CH32's RV32IMC.
    // CH32 flash is small: build for minimum size, and let a failed LittleFS
    // assertion trap at its own site, as newlib's __assert_func would, without
    // its file and expression strings.
    let flags = if ch32 {
        let debug = if b.project.config.debug {
            " -g -fstandalone-debug"
        } else {
            ""
        };
        format!(
            "{base_flags} -march=rv32imc -Oz{debug} \"-DLFS2_ASSERT(test)=((test)?(void)0:__builtin_trap())\""
        )
    } else if b.project.config.debug {
        format!("{base_flags} -Og -g -fstandalone-debug")
    } else {
        base_flags.to_owned()
    };
    let (name, arch_define) = if ag32 {
        ("Diretta", "-DARDUINO_ARCH_AG32")
    } else if ch32 {
        ("Weird CH32X035", "-DARDUINO_ARCH_CH32")
    } else {
        ("Weird D121", "-DARDUINO_ARCH_D121")
    };
    // Arduino canonicalizes inputs on macOS (/var becomes /private/var).
    // Map debug locations only: project paths must not enter __FILE__ strings
    // or change deployable bytes. Both direct and copied sketch paths occur in
    // Arduino's preprocessed output. More specific mappings come last.
    let debug_paths = debug_path_flags(b.work, b.source)?;
    let clock_flags = b
        .project
        .resolved
        .board
        .clocks
        .cpu_hz
        .map(|hz| format!("-DF_CPU={hz}UL"))
        .unwrap_or_default();
    let tools = recipe_path(b.tool_alias);
    let llvm = recipe_path(&llvm);
    let suffix = std::env::consts::EXE_SUFFIX;
    // There is no shell wrapper on Windows. Supply the same Clang defaults
    // before recipe-specific options such as the Logica -march override.
    let (bin, driver, driver_flags) = if cfg!(windows) {
        (
            "zig",
            "zig.exe",
            format!(
                r#" clang --target=riscv32-unknown-none-elf -march=rv32imac -resource-dir "{tools}/zig/lib""#
            ),
        )
    } else {
        ("bin", "target-cc", String::new())
    };
    let platform = format!(
        r#"name={name}
version=0.1.0
compiler.path={tools}/{bin}/
compiler.c.cmd={driver}
compiler.flags={flags} {clock_flags} "-ffile-prefix-map={work}=/weirdo-build" {debug_paths} -DARDUINO=10819 {arch_define} -I "{{runtime.platform.path}}/libraries/Weird/src" -isystem "{tools}/newlib/newlib/libc/include" -include "{{build.core.path}}/weird_board.h"
compiler.c.flags={{compiler.flags}} -std=c11 -D_GNU_SOURCE=1
compiler.cpp.flags={{compiler.flags}} -std=c++17 -nostdinc++ -fno-exceptions -fno-rtti -fno-threadsafe-statics -fno-c++-static-destructors -include "{{build.core.path}}/Arduino.h"
compiler.warning_flags=-Wall
compiler.warning_flags.none=-w
compiler.warning_flags.default=-Wall
compiler.warning_flags.more=-Wall -Wextra
compiler.warning_flags.all=-Wall -Wextra
recipe.c.o.pattern="{{compiler.path}}{{compiler.c.cmd}}"{driver_flags} {{compiler.c.flags}} {{compiler.warning_flags}} {{includes}} -MMD -c "{{source_file}}" -o "{{object_file}}"
recipe.cpp.o.pattern="{{compiler.path}}{{compiler.c.cmd}}"{driver_flags} -x c++ {{compiler.cpp.flags}} {{compiler.warning_flags}} {{includes}} -MMD -c "{{source_file}}" -o "{{object_file}}"
recipe.S.o.pattern="{{compiler.path}}{{compiler.c.cmd}}"{driver_flags} {{compiler.flags}} {{includes}} -MMD -c "{{source_file}}" -o "{{object_file}}"
recipe.ar.pattern="{llvm}/llvm-ar{suffix}" rcs "{{archive_file_path}}" "{{object_file}}"
recipe.c.combine.pattern={combine}
recipe.preproc.macros.pattern="{{compiler.path}}{{compiler.c.cmd}}"{driver_flags} -x c++ {{compiler.cpp.flags}} {{includes}} -E -CC "{{source_file}}" -o "{{preprocessed_file_path}}"
recipe.size.pattern="{llvm}/llvm-size{suffix}" -A "{{build.path}}/{{build.project_name}}.elf"
recipe.size.regex=^(?:\.text|\.rodata|\.data)\s+(\d+).*
recipe.size.regex.data=^(?:\.data|\.bss)\s+(\d+).*
"#,
        work = recipe_path(b.work),
        // CH32 collects every object into one archive that the runtime links
        // whole. A relocatable `ld -r` merge would join same-named sections
        // from different files (such as -Oz's OUTLINED_FUNCTION_n), so the
        // final --gc-sections could no longer drop them separately.
        combine = if ch32 || ag32 {
            format!(
                r#""{llvm}/llvm-ar{suffix}" qcsL "{{build.path}}/{{build.project_name}}.elf" {{object_files}} "{{archive_file_path}}""#,
            )
        } else {
            format!(
                r#""{llvm}/rust-lld" -flavor gnu --gc-sections --wrap=d121_trap -T "{linker}" {{object_files}} --whole-archive "{{archive_file_path}}" --no-whole-archive "{archive}" -o "{{build.path}}/{{build.project_name}}.elf""#,
                linker = b.linker.display(),
                archive = b.archive.display()
            )
        },
    );
    fs::write(hardware.join("platform.txt"), platform)?;
    fs::write(
        hardware.join("boards.txt"),
        "application.name=Configured Weird board\napplication.build.core=weird\napplication.build.board=WEIRD_APPLICATION\n",
    )?;
    let sketch = b.work.join("sketch");
    let mut files = vec![];
    copy_sources(b.staged, &sketch, &mut files)?;
    if b.project.config.debug {
        // Every variable stays in memory and every line runs in order. The
        // core and libraries stay small.
        for file in &files {
            if matches!(
                file.extension().and_then(|s| s.to_str()),
                Some("c" | "cc" | "cpp" | "cxx" | "ino")
            ) {
                let source = fs::read(file)?;
                let start = b"#pragma clang optimize off\n#line 1\n";
                fs::write(file, [start, source.as_slice()].concat())?;
            }
        }
    }
    if !sketch.join("sketch.ino").exists() {
        if sketch.join("main.ino").exists() {
            fs::rename(sketch.join("main.ino"), sketch.join("sketch.ino"))?;
        } else {
            fs::write(
                sketch.join("sketch.ino"),
                "// C++ project entry points are in main.cpp.\n",
            )?;
        }
    }
    b.tools.apply(&mut command)?;
    run(command
        .args([
            "compile",
            "--fqbn",
            &format!("weird:{arch}:application"),
            "--warnings",
            "all",
            "--jobs",
            "4",
            "--build-path",
        ])
        .arg(b.work.join("arduino-build"))
        .arg(&sketch))?;
    fs::copy(b.work.join("arduino-build/sketch.ino.elf"), b.elf)?;
    Ok(())
}

fn recipe_path(path: &Path) -> String {
    if cfg!(windows) {
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/")
    } else {
        path.display().to_string()
    }
}

fn debug_path_flags(work: &Path, source: &Path) -> Result<String> {
    ensure!(
        !source.to_string_lossy().contains(['\r', '\n']),
        "Arduino source paths cannot contain newlines"
    );
    let mapping = |from: &Path, to: &Path| {
        let argument = format!(
            "-fdebug-prefix-map={}={}",
            recipe_path(from),
            recipe_path(to)
        );
        format!(
            "\"{}\"",
            argument.replace('\\', "\\\\").replace('"', "\\\"")
        )
    };
    let canonical = work.canonicalize()?;
    let mut flags = Vec::new();
    for root in [work, canonical.as_path()] {
        for directory in ["sketch", "arduino-build/sketch"] {
            let staged = root.join(directory);
            flags.push(mapping(&staged, source));
            if source.join("main.ino").is_file() && !source.join("sketch.ino").exists() {
                for name in ["sketch.ino", "sketch.ino.cpp"] {
                    flags.push(mapping(&staged.join(name), &source.join("main.ino")));
                }
            }
        }
    }
    Ok(flags.join(" "))
}

pub(super) const LIBC_SOURCES: &[&str] = &[
    "stdlib/abs.c",
    "string/strrchr.c",
    "ctype/ctype_.c",
    "ctype/tolower.c",
    "ctype/toupper.c",
    "ctype/isspace.c",
    "stdlib/atol.c",
    "stdlib/strtol.c",
    "stdlib/atof.c",
    "stdlib/strtod.c",
    "stdlib/mprec.c",
    "stdlib/gdtoa-gethex.c",
    "stdlib/gdtoa-hexnan.c",
    "reent/impure.c",
    "locale/locale.c",
    "stdlib/wctomb_r.c",
    "stdlib/mbtowc_r.c",
    "errno/errno.c",
    "stdio/findfp.c",
];
