//! Freeze source into the same target VM archive used by the browser.
//! Its interned-string pool stays intact. The four source tables are
//! supplied by the project and linked with the normal Rust startup.
use super::*;

fn modules(root: &Path, dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        ensure!(!kind.is_symlink(), "Unexpected link in staged sources");
        let path = entry.path();
        if kind.is_dir() {
            modules(root, &path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "py") {
            files.push(path.strip_prefix(root)?.to_owned());
        }
    }
    Ok(())
}

fn assembly(root: &Path) -> Result<String> {
    use std::fmt::Write;
    ensure!(
        root.join("main.py").is_file(),
        "MicroPython source_dir needs main.py"
    );
    let mut files = Vec::new();
    modules(root, root, &mut files)?;
    files.sort();
    let mut names = Vec::new();
    let mut sizes = Vec::new();
    let mut content = Vec::new();
    for path in files {
        let name = path
            .to_str()
            .context("Python module name is not UTF-8")?
            .replace('\\', "/");
        let source = fs::read_to_string(root.join(path))?;
        ensure!(!source.contains('\0'), "NUL in Python module {name}");
        let bytes = if source.is_empty() {
            b"\n".as_slice()
        } else {
            source.as_bytes()
        };
        ensure!(
            content.len() + bytes.len() <= 36864,
            "Frozen sources exceed Diretta storage"
        );
        names.extend_from_slice(name.as_bytes());
        names.push(0);
        sizes.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        content.extend_from_slice(bytes);
        content.push(0);
    }
    names.push(0);
    sizes.extend_from_slice(&[0; 4]);
    content.push(0);
    let mut output = String::from(".section .rodata.frozen,\"a\"\n");
    for (label, data) in [
        ("names", names),
        ("str_sizes", sizes),
        ("str_content", content),
        ("mpy_content", vec![0; 4]),
    ] {
        writeln!(
            output,
            ".balign 4\n.globl mp_frozen_{label}\nmp_frozen_{label}:"
        )?;
        for chunk in data.chunks(64) {
            writeln!(
                output,
                ".byte {}",
                chunk
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )?;
        }
    }
    Ok(output)
}

#[cfg(windows)]
pub(super) fn build(tools: &Tools, work: &Path, staged: &Path, archive: &Path) -> Result<()> {
    fs::write(work.join("frozen.s"), assembly(staged)?)?;
    let mut compiler = Command::new(tools.root.join("zig/zig.exe"));
    tools.apply(&mut compiler)?;
    run(compiler.current_dir(work).args([
        "clang",
        "--target=riscv32-unknown-none-elf",
        "-march=rv32imac",
        "-mabi=ilp32",
        "-c",
        "frozen.s",
        "-o",
        "frozen.o",
    ]))?;
    crate::toolchain::copy_writable(&tools.root.join("ag32-fabric/vm.a"), archive)?;
    run(Command::new(tools.llvm("llvm-ar"))
        .arg("rcs")
        .arg(archive)
        .arg(work.join("frozen.o")))
}

#[test]
fn source_tables_preserve_unicode_and_empty_modules() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    assert!(assembly(dir).is_err());
    fs::write(dir.join("main.py"), "π")?;
    fs::create_dir(dir.join("helpers"))?;
    fs::write(dir.join("helpers/__init__.py"), "")?;
    let source = assembly(dir)?;
    assert!(source.contains("mp_frozen_str_sizes:\n.byte 1,0,0,0,2,0,0,0,0,0,0,0"));
    assert!(source.contains("mp_frozen_str_content:\n.byte 10,0,207,128,0,0"));
    fs::write(dir.join("main.py"), "\0")?;
    assert!(assembly(dir).is_err());
    Ok(())
}
