//! Early software BOOT-button handling, before a board assigns its UART pins.
use super::{gpio::Port, mmio, timer};

/// ROM build not supported by the known upgrade-entry tables.
#[derive(Debug)]
pub struct UnsupportedRom;

/// Read the vendor's ten-byte ROM build date without changing boot state.
pub fn build_date() -> [u8; 10] {
    let mut date = [0; 10];
    for (offset, byte) in date.iter_mut().enumerate() {
        // SAFETY: fixed, read-only build-date bytes in on-chip ROM.
        *byte = unsafe { core::ptr::read_volatile((0x3000_0060 + offset) as *const u8) };
    }
    date
}

/// Enter the immutable ROM UART loader without changing flash.
///
/// # Safety
/// Call only from early SRAM startup, with global interrupts disabled and all
/// peripheral interrupt sources inactive. A drained, blocking diagnostic UART
/// may remain configured. DMA must be stopped. Execution, stack and dirty cache lines
/// must not depend on external memory. This discards the application's stack.
pub unsafe fn enter_download() -> Result<core::convert::Infallible, UnsupportedRom> {
    let date = build_date();
    let (entry, stack) = crate::boot_config::recovery_entry(&date).ok_or(UnsupportedRom)?;
    // SAFETY: the caller has stopped application activity. Match Luban-Lite's
    // cache cleanup and ROM stack convention; branch directly without returning
    // through Rust after replacing SP. Opcode is vendor dcache.ciall/icache.iall.
    unsafe {
        core::arch::asm!(
            "csrci mstatus, 8",
            "fence iorw, iorw",
            ".word 0x0030000b",
            "fence iorw, iorw",
            "csrc 0x7c1, t0",
            ".word 0x0100000b",
            "fence.i",
            "mv sp, {stack}",
            "jr {entry}",
            entry = in(reg) entry,
            stack = in(reg) stack,
            in("t0") 3usize,
            options(noreturn)
        );
    }
}

/// Sample a board's BOOT input, restoring its inherited mux when not pressed.
/// A held button on an unknown ROM revision stops here rather than booting an
/// application and pretending that recovery succeeded.
///
/// # Safety
/// Same startup requirements as [`enter_download`]. The pin must be valid for
/// the package and wired as the declared button, with no active driver conflict.
pub unsafe fn check_button(port: Port, number: u8, active_high: bool) {
    mmio::enable_clock(0x83c, true);
    // Allow the UART upload's final ROM ACK to leave before borrowing its TX pad.
    timer::delay_us(1000);
    let bank = mmio::GPIO + port as usize * 0x100;
    let cfg = bank + 0x80 + usize::from(number) * 4;
    let previous = mmio::read(cfg);
    mmio::write(cfg, 0x10021 | if active_high { 0x200 } else { 0x300 });
    timer::delay_us(500);
    let pressed = (mmio::read(bank) & (1 << number) != 0) == active_high;
    mmio::write(cfg, previous);
    mmio::fence();
    if pressed {
        // SAFETY: inherited from this function's early-startup contract.
        let _ = unsafe { enter_download() };
        loop {
            core::hint::spin_loop();
        }
    }
}
