//! Native DWARF decoding. Only explicitly labelled instruction addresses in
//! diagnostic lines are decoded; arbitrary serial data is never treated as PCs.
use addr2line::Loader;
use anyhow::{Context, Result, ensure};
use object::{Object, ObjectSection, SectionKind};
use std::{ops::Range, path::Path};

pub struct Symbols {
    loader: Loader,
    code: Vec<Range<u64>>,
    line: Vec<u8>,
    overflow: bool,
}
impl Symbols {
    pub fn open(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("reading symbols from {}", path.display()))?;
        let object = object::File::parse(&*bytes)?;
        ensure!(
            object.format() == object::BinaryFormat::Elf,
            "--elf requires the application ELF, not an upload image"
        );
        let code = object
            .sections()
            .filter(|s| s.kind() == SectionKind::Text)
            .filter_map(|s| {
                s.address()
                    .checked_add(s.size())
                    .map(|end| s.address()..end)
            })
            .collect();
        let loader = Loader::new(path).map_err(|e| anyhow::anyhow!("loading DWARF: {e}"))?;
        Ok(Self {
            loader,
            code,
            line: Vec::new(),
            overflow: false,
        })
    }
    pub fn describe(&self, address: u64) -> Result<Vec<String>> {
        if !self.code.iter().any(|range| range.contains(&address)) {
            return Ok(vec![format!(
                "0x{address:08x}: outside this ELF's executable sections"
            )]);
        }
        let mut frames = self
            .loader
            .find_frames(address)
            .map_err(|e| anyhow::anyhow!("reading DWARF: {e}"))?;
        // Line-table-only builds retain source locations but omit function
        // DIEs. Recover the name from ELF symbols in that case.
        let symbol = self
            .loader
            .find_symbol(address)
            .map(|name| addr2line::demangle_auto(name.into(), None).into_owned());
        let mut result = Vec::new();
        while let Some(frame) = frames.next()? {
            let name = frame
                .function
                .as_ref()
                .and_then(|f| f.demangle().ok())
                .map(|s| s.into_owned())
                .or_else(|| symbol.clone())
                .unwrap_or_else(|| "<unknown function>".into());
            let location = frame
                .location
                .map(|l| {
                    format!(
                        "{}:{}:{}",
                        l.file.unwrap_or("?"),
                        l.line.unwrap_or(0),
                        l.column.unwrap_or(0)
                    )
                })
                .unwrap_or_else(|| "no source location".into());
            result.push(format!("0x{address:08x}: {name} at {location}"));
        }
        if result.is_empty() {
            result.push(format!(
                "0x{address:08x}: {} (no DWARF source location)",
                symbol.as_deref().unwrap_or("<unknown>")
            ));
        }
        Ok(result)
    }
    pub fn receive(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut result = Vec::new();
        for &byte in bytes {
            if byte == b'\n' {
                if !self.overflow {
                    for pc in addresses(&String::from_utf8_lossy(&self.line)) {
                        match self.describe(pc) {
                            Ok(lines) => result.extend(lines),
                            Err(e) => result.push(format!("symbol lookup: {e}")),
                        }
                    }
                }
                self.line.clear();
                self.overflow = false;
            } else if self.line.len() < 4096 {
                self.line.push(byte);
            } else {
                self.overflow = true;
            }
        }
        result
    }
}
fn addresses(line: &str) -> Vec<u64> {
    if !line.contains("TRAP") && !line.contains("PANIC") && !line.contains("panic") {
        return Vec::new();
    }
    line.split_ascii_whitespace()
        .filter_map(|word| {
            let (_, raw) = ["pc=", "mepc=", "ra="]
                .iter()
                .find_map(|key| word.strip_prefix(key).map(|v| (*key, v)))?;
            let raw = raw
                .strip_prefix("0x")
                .unwrap_or(raw)
                .trim_end_matches([',', ';']);
            if raw.is_empty() || raw.len() > 16 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u64::from_str_radix(raw, 16).ok()
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires WEIRDO_TEST_ELF and WEIRDO_TEST_PC from the native debug fixture"]
    fn dwarf_source_and_chunked_monitor() -> Result<()> {
        let path = std::env::var("WEIRDO_TEST_ELF")?;
        let pc = u64::from_str_radix(&std::env::var("WEIRDO_TEST_PC")?, 16)?;
        let mut symbols = Symbols::open(Path::new(&path))?;
        let lines = symbols.describe(pc)?;
        let source =
            std::env::var("WEIRDO_TEST_SOURCE").unwrap_or_else(|_| "symbol-fixture.c".into());
        ensure!(
            lines
                .iter()
                .any(|l| l.contains("fault_site") && l.contains(&format!("{source}:"))),
            "{lines:?}"
        );
        assert!(symbols.receive(b"PSRAM TR").is_empty());
        assert!(
            symbols
                .receive(format!("AP pc={pc:08x}").as_bytes())
                .is_empty()
        );
        assert!(!symbols.receive(b"\r\n").is_empty());
        assert!(symbols.describe(0)?.iter().any(|l| l.contains("outside")));
        symbols.receive(&[b'X'; 4097]);
        assert!(
            symbols
                .receive(format!(" TRAP pc={pc:08x}\n").as_bytes())
                .is_empty()
        );
        Ok(())
    }
    #[test]
    fn diagnostic_addresses_only() {
        assert_eq!(
            addresses("PSRAM TRAP cause=00000002 pc=40001234 value=12345678"),
            [0x40001234]
        );
        assert_eq!(
            addresses("PANIC mepc=0x40001234 ra=40002345,"),
            [0x40001234, 0x40002345]
        );
        assert!(addresses("print('pc=40001234')").is_empty());
        assert!(addresses("TRAP pc=not-hex").is_empty());
    }
}
