//! Native file adapter for the shared PIOC compiler.
use anyhow::{Context, Result, bail};
use std::{fs, path::Path};
use weirdo_core::pioc::{self, Format, Pick};

pub fn assemble(source: &Path, format: Format, name: Option<&str>) -> Result<Vec<u8>> {
    pioc::assemble(source, format, name, read)
}
fn read(file: &Path) -> Result<String> {
    let bytes = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    if file.extension().is_some_and(|s| s == "rs") {
        Ok(String::from_utf8(bytes)?)
    } else {
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}
/// Run a program, and tell what it did.
pub fn simulate(source: &Path, program: Option<&str>, waves: bool) -> Result<()> {
    let pick = program.map_or(Pick::Only, Pick::Name);
    let done = pioc::simulate(source, pick, &mut read)?;
    println!("{}", done.report.join("\n"));
    if waves {
        let source = std::path::absolute(source)?;
        let folder = source.parent().unwrap_or(&source);
        let root = folder
            .ancestors()
            .find(|dir| dir.join("weird.toml").exists())
            .unwrap_or(folder);
        let path = root.join("target/weirdo/sim").join(done.program + ".vcd");
        fs::create_dir_all(path.parent().unwrap_or(root))?;
        fs::write(&path, done.waves)?;
        println!("Wrote {}", path.display());
    }
    if !done.errors.is_empty() {
        bail!("{}", done.errors.join("\n"));
    }
    Ok(())
}
pub fn disassemble(input: &Path) -> Result<String> {
    pioc::disassemble(&fs::read(input).with_context(|| format!("reading {}", input.display()))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_simulation_writes_its_waves_to_the_project() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("weird.toml"), "").unwrap();
        let source = dir.path().join("src/echo.asm");
        let program = "; sim: send 1\n; sim: expect 1\nL: WAITB WB_DATA_MW_SR_1\n MOV SFR_CTRL_WR, A\n MOVA SFR_CTRL_RD\n BS SFR_SYS_CFG, SB_INT_REQ\n JMP L\n";
        fs::write(&source, program).unwrap();
        simulate(&source, None, true).unwrap();
        let waves = dir.path().join("target/weirdo/sim/echo.vcd");
        assert!(fs::read_to_string(waves).unwrap().contains("echo $end"));
        fs::write(&source, program.replace("expect 1", "expect 2")).unwrap();
        let e = simulate(&source, None, false).unwrap_err().to_string();
        assert!(
            e.ends_with("echo.asm:2: error: the reply is 1, expected 2"),
            "{e}"
        );
        assert!(simulate(&source, Some("other"), false).is_err());
    }
    #[test]
    fn headers_and_listings() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("blink-2.asm");
        fs::write(&source, "loop: BS SFR_PORT_IO, 0\n JMP loop\n").unwrap();
        let c = String::from_utf8(assemble(&source, Format::C, None).unwrap()).unwrap();
        assert!(
            c.contains("static const uint16_t BLINK_2[3] = {\n    0x0000, 0x480b, 0x6001, // 000"),
            "{c}"
        );
        assert!(c.contains("#define BLINK_2_LOOP 0x1"));
        let r = String::from_utf8(assemble(&source, Format::Rust, Some("x")).unwrap()).unwrap();
        assert!(r.contains("pub const X: [u16; 3]") && r.contains("pub const X_LOOP: u16 = 0x1;"));
        let bin = dir.path().join("p.bin");
        fs::write(&bin, assemble(&source, Format::Bin, None).unwrap()).unwrap();
        assert!(disassemble(&bin).unwrap().contains("002  6001  JMP 0x001"));
        let rs = dir.path().join("echo.rs");
        fs::write(
            &rs,
            "#[pioc::program]\nmod echo {\n  pub static mut N: u8 = 0;\n  fn main() -> ! { loop { N += 1; host::reply(host::recv() + N); } }\n}\n",
        )
        .unwrap();
        let c = String::from_utf8(assemble(&rs, Format::C, None).unwrap()).unwrap();
        assert!(
            c.contains("#define ECHO_N_REG 0") && !c.contains("MAIN_"),
            "{c}"
        );
        fs::write(&rs, "fn main() { let x: u8 = 300; }\n").unwrap();
        let e = assemble(&rs, Format::C, None).unwrap_err().to_string();
        assert!(e.contains("echo.rs:1:25: 300 does not fit in u8"), "{e}");
        fs::write(&source, " MOVLW 1\n").unwrap();
        let e = assemble(&source, Format::C, None).unwrap_err().to_string();
        assert!(e.contains("did you mean `MOVL`"), "{e}");
    }
}
