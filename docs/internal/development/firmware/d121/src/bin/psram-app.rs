#![no_std]
#![no_main]
//! Fixed-layout C program/stack probe, not an arbitrary image loader.
use core::{
    fmt::Write,
    sync::atomic::{AtomicU32, Ordering},
};
use weird_hal::{chip, embedded_io::Write as IoWrite};
use weird_hal_d121_diagnostics::{board, halt};

const IMAGE: &[u8] = include_bytes!(env!("WEIRD_PSRAM_PROBE"));
const ENTRY: u32 = 0x4001_0000;
const GLOBAL_POINTER: u32 = ENTRY + 0x800;
const STACK_LOW: u32 = 0x4002_0000;
const STACK_HIGH: u32 = STACK_LOW + 32 * 1024;
static CALLBACKS: AtomicU32 = AtomicU32::new(0);

// The foreign program has its own gp and stack. Switch gp back around callbacks
// so compiler/linker use of the SRAM Rust globals does not depend on relaxation.
core::arch::global_asm!(
    r#"
    .section .text.psram_bridge,"ax",@progbits
    .balign 4
    .global psram_call
psram_call:
    addi sp, sp, -16
    sw ra, 12(sp)
    sw s0, 8(sp)
    sw gp, 4(sp)
    mv s0, sp
    mv t0, a0
    mv sp, a1
    mv gp, a2
    mv a0, a3
    jalr ra, t0, 0
    mv sp, s0
    lw gp, 4(sp)
    lw s0, 8(sp)
    lw ra, 12(sp)
    addi sp, sp, 16
    ret
    .global psram_callback
psram_callback:
    addi sp, sp, -16
    sw ra, 12(sp)
    sw gp, 8(sp)
    .option push
    .option norelax
    la gp, __global_pointer$
    .option pop
    call rust_callback
    lw gp, 8(sp)
    lw ra, 12(sp)
    addi sp, sp, 16
    ret
"#
);
unsafe extern "C" {
    fn psram_call(entry: u32, stack: u32, gp: u32, services: *const Services) -> u32;
    fn psram_callback(value: u32) -> u32;
}

#[repr(C)]
struct Services {
    version: u32,
    callback: unsafe extern "C" fn(u32) -> u32,
    stack_low: u32,
    stack_high: u32,
}
const _: () = assert!(core::mem::size_of::<Services>() == 16);

#[unsafe(no_mangle)]
extern "C" fn rust_callback(value: u32) -> u32 {
    let local = core::hint::black_box([value; 32]);
    let address = core::hint::black_box(&local) as *const _ as u32;
    if address < STACK_LOW + 16 || address + 128 > STACK_HIGH - 16 {
        return 0;
    }
    CALLBACKS.fetch_add(1, Ordering::Relaxed);
    local[0] ^ 0xc001_cafe
}

struct Console(board::Console);
impl Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.0
            .write_all(text.as_bytes())
            .map_err(|_| core::fmt::Error)
    }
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
    // SAFETY: read-only machine-mode CSR diagnostic on E907.
    unsafe {
        core::arch::asm!("csrr {0}, 0x7c1", "csrr {1}, mstatus", out(reg) cache, out(reg) status, options(nostack));
    }
    writeln!(
        log,
        "\r\nPSRAM APP START mhcr={cache:08x} mstatus={status:08x}\r"
    )
    .unwrap();
    assert_eq!(cache, 0);
    assert_eq!(status & 8, 0);
    assert!(!IMAGE.is_empty() && IMAGE.len() <= 2048);
    let memory = board::psram(p.psram, |_| {}).unwrap().into_region();
    // Reserve the controller owner's full memory once. Neither callbacks nor
    // foreign code may retrain/reset XSPI or acquire these regions independently.
    let (_reserved, remaining) = memory.split_at_bytes(64 * 1024).ok().unwrap();
    let (mut app, remaining) = remaining.split_at_bytes(64 * 1024).ok().unwrap();
    let (mut stack, _remaining) = remaining.split_at_bytes(32 * 1024).ok().unwrap();
    assert_eq!(app.bytes_mut().as_ptr() as u32, ENTRY);
    assert_eq!(stack.bytes_mut().as_ptr() as u32, STACK_LOW);
    // Includes BSS; all mutable borrows end before foreign code starts.
    app.bytes_mut().fill(0);
    app.bytes_mut()[..IMAGE.len()].copy_from_slice(IMAGE);
    assert_eq!(&app.bytes_mut()[..IMAGE.len()], IMAGE);
    stack.bytes_mut().fill(0xa5);
    let services = Services {
        version: 1,
        callback: psram_callback,
        stack_low: STACK_LOW + 16,
        stack_high: STACK_HIGH - 16,
    };
    // SAFETY: synchronize this hart's stores and uncached instruction fetch.
    unsafe {
        core::arch::asm!("fence iorw, iorw", "fence.i", options(nostack));
    }
    writeln!(log, "PSRAM APP CALL image={} stack=32768\r", IMAGE.len()).unwrap();
    log.0.flush().unwrap();
    for run in 1..=32 {
        // SAFETY: the separately linked, reviewed C probe obeys RV32IMAC/ILP32,
        // returns normally and retains no pointers. Code/BSS and stack are
        // disjoint live owners. The bridge switches/restores gp/sp and preserves
        // callee-saved registers. Callback only uses its stack and SRAM counter.
        // No interrupt, DMA or Rust borrow accesses the foreign memory meanwhile.
        let result = unsafe { psram_call(ENTRY, STACK_HIGH - 16, GLOBAL_POINTER, &services) };
        if result != 0x600d_0000 | run {
            writeln!(log, "PSRAM APP FAIL run={run} result={result:08x}\r").unwrap();
            halt();
        }
    }
    let bytes = stack.bytes_mut();
    assert!(
        bytes[..16]
            .iter()
            .chain(&bytes[bytes.len() - 16..])
            .all(|&b| b == 0xa5)
    );
    assert_eq!(CALLBACKS.load(Ordering::Relaxed), 32);
    writeln!(
        log,
        "PSRAM APP PASS calls=32 callbacks=32 data/bss/rodata/stack/guards=ok\r"
    )
    .unwrap();
    loop {
        chip::timer::delay_us(1_000_000);
        writeln!(log, "PSRAM APP SRAM alive\r").unwrap();
    }
}
