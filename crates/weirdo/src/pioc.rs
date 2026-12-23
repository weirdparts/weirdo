//! Native file adapter for the shared PIOC compiler.
use anyhow::{Context, Result};
use std::{fs, path::Path};
use weirdo_core::pioc::{self, Format};

pub fn assemble(source: &Path, format: Format, name: Option<&str>) -> Result<Vec<u8>> {
    pioc::assemble(source, format, name, |file| {
        let bytes = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        if file.extension().is_some_and(|s| s == "rs") {
            Ok(String::from_utf8(bytes)?)
        } else {
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
    })
}
pub fn disassemble(input: &Path) -> Result<String> {
    pioc::disassemble(&fs::read(input).with_context(|| format!("reading {}", input.display()))?)
}

#[cfg(test)]
mod tests {
    use super::*;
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
