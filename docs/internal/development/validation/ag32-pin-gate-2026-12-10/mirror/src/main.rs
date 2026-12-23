#![no_std]
#![no_main]

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use weird_hal as hal;

#[hal::entry]
fn main() -> ! {
    let mut b = board::init(); b.fabric.console.write(b"gate enable probe up\r\n");
    loop {
        core::hint::spin_loop();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
