#![no_std]
#![no_main]

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use weird_hal as hal;

#[hal::entry]
fn main() -> ! {
    let _board = board::init();
    unsafe { core::ptr::write_volatile(0x20001020 as *mut u32, 0x50494e43); }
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
