#![no_std]
#![no_main]
//! Bounded PSRAM instruction-fetch proof. Startup, stack, statics, logging and
//! control flow remain in SRAM. No flash writes or application handoff.
use core::fmt::Write;
use weird_hal::{chip, embedded_io::Write as IoWrite};
use weird_hal_d121_diagnostics::{board, halt};

// Relocation-free RV32 leaf functions. Only a0 changes; ra returns directly to
// the SRAM caller. No globals, stack accesses, loads, stores or indirect calls.
core::arch::global_asm!(
    r#"
    .section .rodata.psram_exec,"a",@progbits
    .balign 4
    .option push
    .option norvc
    .option norelax
    .global psram_leaf_a, psram_leaf_a_end, psram_leaf_b, psram_leaf_b_end
psram_leaf_a:
    addi a0, a0, 17
    xor a0, a0, a1
    ret
psram_leaf_a_end:
psram_leaf_b:
    addi a0, a0, 29
    xor a0, a0, a1
    ret
psram_leaf_b_end:
    .option pop
"#
);
unsafe extern "C" {
    static psram_leaf_a: u8;
    static psram_leaf_a_end: u8;
    static psram_leaf_b: u8;
    static psram_leaf_b_end: u8;
}
struct Console(board::Console);
impl Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.0
            .write_all(text.as_bytes())
            .map_err(|_| core::fmt::Error)
    }
}
fn payload(start: *const u8, end: *const u8) -> &'static [u8] {
    let length = (end as usize).checked_sub(start as usize).unwrap();
    assert_eq!(length, 12);
    // SAFETY: only the immutable assembler labels above are passed, with their
    // verified 12-byte extent. The loader places these bytes in SRAM rodata.
    unsafe { core::slice::from_raw_parts(start, length) }
}

#[weird_hal::entry]
fn main() -> ! {
    let mut p = board::init().unwrap();
    let mut log = Console(
        board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
            .unwrap()
            .unwrap(),
    );
    let (cache, status): (u32, u32);
    // SAFETY: read-only E907 machine-mode diagnostic CSR access.
    unsafe {
        core::arch::asm!("csrr {0}, 0x7c1", "csrr {1}, mstatus", out(reg) cache, out(reg) status, options(nostack));
    }
    writeln!(
        log,
        "\r\nPSRAM EXEC START mhcr={cache:08x} mstatus={status:08x}\r"
    )
    .unwrap();
    if status & 8 != 0 {
        writeln!(log, "PSRAM EXEC FAIL interrupts enabled\r").unwrap();
        halt();
    }
    let mut memory = match board::psram(p.psram, |event| {
        writeln!(log, "PSRAM {event:?}\r").unwrap();
    }) {
        Ok(memory) => memory,
        Err(error) => {
            writeln!(log, "PSRAM EXEC FAIL init={error:?}\r").unwrap();
            halt();
        }
    };
    let capacity = memory.capacity();
    let a = payload(&raw const psram_leaf_a, &raw const psram_leaf_a_end);
    let b = payload(&raw const psram_leaf_b, &raw const psram_leaf_b_end);
    for offset in [64, 4096 + 64, capacity - 128] {
        for (phase, source, add) in [(0, a, 17u32), (1, b, 29u32)] {
            let entry = {
                let memory = memory.bytes_mut();
                let region = &mut memory[offset - 16..offset + source.len() + 16];
                region.fill(0xa5);
                region[16..16 + source.len()].copy_from_slice(source);
                region.as_ptr().wrapping_add(16)
            };
            assert_eq!(entry as usize & 3, 0);
            // SAFETY: synchronize stores and instruction fetch on this single
            // hart. This does not change cache/memory-map policy.
            unsafe {
                core::arch::asm!("fence iorw, iorw", "fence.i", options(nostack));
            }
            for (i, expected) in source.iter().enumerate() {
                // SAFETY: the owned PSRAM allocation contains the full payload.
                assert_eq!(unsafe { entry.add(i).read_volatile() }, *expected);
            }
            writeln!(
                log,
                "PSRAM EXEC CALL phase={phase} address={:08x}\r",
                entry as usize
            )
            .unwrap();
            log.0.flush().unwrap();
            // SAFETY: explicit architecture probe. The copied C-ABI leaf was
            // assembled above, verified byte-for-byte and synchronized. The owner
            // stays live, no Rust references/DMA/interrupts access the range, and
            // the payload does not write memory or call outside itself. Fetch may
            // trap if the mapping is not executable; SRAM BOOT recovery remains
            // independent of this diagnostic.
            let function: unsafe extern "C" fn(u32, u32) -> u32 =
                unsafe { core::mem::transmute(entry) };
            for i in 0u32..64 {
                let x = i.wrapping_mul(0x1020_3041);
                let y = !i.rotate_left(7);
                let actual = unsafe { function(x, y) };
                let expected = x.wrapping_add(add) ^ y;
                if actual != expected {
                    writeln!(
                        log,
                        "PSRAM EXEC FAIL result={actual:08x} expected={expected:08x}\r"
                    )
                    .unwrap();
                    halt();
                }
            }
            let bytes = memory.bytes_mut();
            for index in offset - 16..offset + source.len() + 16 {
                let expected = if (offset..offset + source.len()).contains(&index) {
                    source[index - offset]
                } else {
                    0xa5
                };
                // SAFETY: bounded read from initialized, exclusively owned PSRAM.
                let actual = unsafe { bytes.as_ptr().add(index).read_volatile() };
                assert_eq!(actual, expected);
            }
            writeln!(log, "PSRAM EXEC RETURN phase={phase} calls=64 guards=ok\r").unwrap();
        }
    }
    writeln!(
        log,
        "PSRAM EXEC PASS calls=384 bytes={capacity}; code/stack owner remains SRAM\r"
    )
    .unwrap();
    loop {
        chip::timer::delay_us(1_000_000);
        writeln!(log, "PSRAM EXEC SRAM alive\r").unwrap();
    }
}
