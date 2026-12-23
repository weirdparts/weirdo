#![no_std]
#![no_main]

#[allow(dead_code)] // Applications choose which board resources to use.
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use hal::{embedded_hal::delay::DelayNs, embedded_io::Write};
use weird_hal as hal;

#[hal::entry]
fn main() -> ! {
    let mut p = board::init().unwrap();
    let mut uart = board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
        .unwrap()
        .unwrap();
    let mut delay = hal::chip::timer::Delay;
    loop {
        uart.write_all(b"weird-hal alive\r\n").unwrap();
        delay.delay_ms(1000);
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
