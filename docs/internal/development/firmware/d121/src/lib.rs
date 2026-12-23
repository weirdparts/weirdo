#![no_std]
/// Board configuration selected by Weirdo.
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
/// Halt after an unrecoverable failure.
pub fn halt() -> ! {
    loop {
        core::hint::spin_loop();
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    halt()
}

#[cfg(feature = "console-diagnostic")]
pub mod console;
