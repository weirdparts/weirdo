//! Optional golden test against WCH's PIOC example listings.
//!
//! WCH's examples carry no license, so their sources and outputs are not in
//! this repository. To run this check, clone https://github.com/openwch/ch32x035
//! and point `WEIRD_PIOC_WCH_EVT` at its `EVT/EXAM/PIOC` directory:
//!
//! ```sh
//! WEIRD_PIOC_WCH_EVT=/path/to/ch32x035/EVT/EXAM/PIOC cargo test -p weird-pioc --features std --test wch_listings
//! ```
//!
//! Each `.ASM` with a WASM53B `.BIN` beside it must assemble to identical words.
#![cfg(feature = "std")]
use std::{fs, path::Path};
use weird_pioc::{asm, isa::Instruction};

fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("asm"))
            && !path
                .file_name()
                .unwrap()
                .eq_ignore_ascii_case("PIOC_INC.ASM")
        {
            out.push(path);
        }
    }
}

#[test]
fn wch_examples_assemble_to_their_listed_words() {
    let Some(root) = std::env::var_os("WEIRD_PIOC_WCH_EVT") else {
        eprintln!("WEIRD_PIOC_WCH_EVT not set; skipping the WCH listing comparison");
        return;
    };
    let mut files = Vec::new();
    sources(Path::new(&root), &mut files);
    files.sort();
    let mut compared = 0;
    for path in files {
        let bin = path.with_extension("BIN");
        let Ok(expected) = fs::read(&bin) else {
            continue;
        };
        let assembly =
            asm::assemble_file(&path).unwrap_or_else(|e| panic!("{}:\n{e}", path.display()));
        let ours = assembly.bytes();
        let n = expected.len().max(ours.len());
        for i in (0..n).step_by(2) {
            let want = expected
                .get(i..i + 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]));
            let got = ours.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
            if want != got {
                let at = i / 2;
                let line = assembly.locations.get(at).copied().flatten();
                panic!(
                    "{}: word 0x{at:03X} differs: WASM53B {want:04X?}, ours {got:04X?} ({}) from {line:?}",
                    path.display(),
                    got.map(|w| Instruction::decode(w).display(Some(at as u16)).to_string())
                        .unwrap_or_default(),
                );
            }
        }
        compared += 1;
        eprintln!("{}: {} words match", path.display(), ours.len() / 2);
    }
    assert!(
        compared > 0,
        "no .ASM/.BIN pairs found under {}",
        Path::new(&root).display()
    );
}
