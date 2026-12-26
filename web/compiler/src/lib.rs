//! A fresh instance checks one linked image against the SDK's fixed profile.
#[path = "../../../crates/weirdo/src/backends/ag32/image.rs"]
mod ag32;
mod expand;
#[path = "../../../crates/weirdo/src/foreign/ch32/features.rs"]
mod features;
#[path = "../../../crates/weirdo/src/backends/ch32/image.rs"]
mod image;
use object::{Object, ObjectSymbol};

fn logica(input: &[u8], embassy: bool, pioc: bool) -> anyhow::Result<Vec<u8>> {
    let mut resolved: weird_board_config::Resolved =
        toml::from_str(include_str!("../logica.toml"))?;
    if embassy {
        resolved.runtime = "embassy".into();
    }
    if pioc {
        let board = [weird_board_config::LOGICA, weird_board_config::LOGICA_PIOC].concat();
        resolved.board.pioc = weird_board_config::Board::parse(&board)?.pioc;
    }
    let bytes = image::image(&resolved, input)?;
    // This SDK contains the core + IRQ profile. Never silently link a stub for
    // a driver the native CLI would enable by recompiling the Rust runtime.
    let file = object::File::parse(input)?;
    for symbol in file.symbols().filter(|s| s.is_definition()) {
        let Ok(name) = symbol.name() else { continue };
        for &(prefix, feature, _) in features::FFI_FEATURES {
            anyhow::ensure!(
                !name.starts_with(prefix) || feature == "irq" || (pioc && feature == "pioc"),
                "{name} requires {feature}, unavailable in the Logica browser SDK"
            );
        }
    }
    Ok(bytes)
}

#[unsafe(no_mangle)]
pub static mut ELF: [u8; 2097152] = [0; 2097152];
const PACKED_LEN: usize = (weird_board_config::ag32::USB_RECORD - weird_board_config::ag32::USB_APP
    + weird_board_config::fabric::IMAGE_BYTES) as usize;
#[unsafe(no_mangle)]
pub static mut OUTPUT: [u8; PACKED_LEN] = [0; PACKED_LEN];

/// Pack the circuit in `ELF` for MicroPython, which holds it in its program.
/// Returns the byte count in `OUTPUT`, or 0 when it does not fit.
#[unsafe(no_mangle)]
pub fn pack(len: usize) -> usize {
    let (input, out) = (&raw const ELF, &raw mut OUTPUT);
    // The module imports no functions. JS cannot access memory during this call.
    let (input, out) = unsafe { (&*input, &mut *out) };
    let words: Vec<u32> = input[..len]
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect();
    let mut packed = Vec::new();
    weird_flash_protocol::fabric::pack(&words, |byte| packed.push(byte));
    let same = weird_flash_protocol::fabric::unpack(&packed).eq(words);
    if !same || packed.len() > out.len() {
        return 0;
    }
    out[..packed.len()].copy_from_slice(&packed);
    packed.len()
}

/// Returns the byte count, or the negated length of a UTF-8 error message.
#[unsafe(no_mangle)]
pub fn check(len: usize, target: u32) -> i32 {
    // The module imports no functions. JS cannot access memory during this call.
    let raw = &raw const ELF;
    let input = unsafe { &*raw };
    let result = input
        .get(..len)
        .ok_or_else(|| anyhow::anyhow!("ELF too large"))
        .and_then(|elf| match target {
            0 | 4 | 8 => logica(elf, target == 4, target == 8),
            1..=3 | 5..=7 => {
                let mut profile: weird_board_config::Resolved =
                    toml::from_str(include_str!("../diretta.toml"))?;
                if target == 5 {
                    profile.runtime = "embassy".into();
                }
                if matches!(target, 6 | 7) {
                    profile.fabric.as_mut().unwrap().cores.remove("lights");
                }
                if target == 2 || target == 6 {
                    profile.boot = weird_board_config::ag32::BOOT_USB_SRAM.into();
                }
                // Packed Python builds and imports share the two-slot layout.
                // The loader owns the sector between the slots.
                if target == 3 {
                    profile.boot = weird_board_config::ag32::BOOT_USB_PACKED.into();
                    profile.memory.stack_size = 16384;
                    let bytes = ag32::image(&profile, elf)?;
                    let (app, vm) = ag32::packed_slots(&bytes)?;
                    return Ok([app, vm].concat());
                }
                let bytes = ag32::image(&profile, elf)?;
                if target == 2 || target == 6 {
                    anyhow::ensure!(
                        bytes.len() <= 8192 && bytes.len().is_multiple_of(4),
                        "ELF does not fit Diretta's USB RAM slot"
                    );
                }
                Ok(bytes)
            }
            _ => anyhow::bail!("Unknown browser target"),
        });
    let raw = &raw mut OUTPUT;
    let out = unsafe { &mut *raw };
    match result {
        Ok(bytes) if bytes.len() <= out.len() => {
            out[..bytes.len()].copy_from_slice(&bytes);
            bytes.len() as i32
        }
        Ok(_) => 0,
        Err(error) => {
            let message = error.to_string();
            let n = message.len().min(out.len());
            out[..n].copy_from_slice(&message.as_bytes()[..n]);
            -(n as i32)
        }
    }
}
