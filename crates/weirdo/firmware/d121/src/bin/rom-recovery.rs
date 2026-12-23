#![no_std]
#![no_main]
//! Minimal SRAM recovery payload. No flash controller or flash writes.
use weird_hal::chip;
use weirdo_d121_payloads::board;

#[weird_hal::entry]
fn main() -> ! {
    let mut p = board::init().unwrap();
    let mut uart = board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
        .unwrap()
        .unwrap();
    uart.set_baud(board::CONSOLE_BAUD).unwrap();
    let revision = chip::boot::build_date()[6];
    uart.write_blocking(b"\r\nSD RECOVERY ROM=");
    uart.write_blocking(&[
        b"0123456789abcdef"[usize::from(revision >> 4)],
        b"0123456789abcdef"[usize::from(revision & 15)],
    ]);
    uart.write_blocking(b"; entering loader\r\n");
    uart.flush_blocking();
    drop(uart);
    // SAFETY: startup stopped inherited DMA; external memory is unused and
    // the only active peripheral is the drained, blocking diagnostic UART.
    // Its peripheral interrupt is disabled by Drop; global interrupts stay off.
    let _ = unsafe { chip::boot::enter_download() };
    loop {
        core::hint::spin_loop();
    }
}
