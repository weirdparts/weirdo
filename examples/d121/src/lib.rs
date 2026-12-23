#![no_std]
//! Shared support for the D121 examples.

/// Board setup and tasks for the interactive application.
#[cfg(feature = "interactive-demo")]
pub mod interactive;

/// Portable marker rendering and telemetry, also used by desktop tests.
#[cfg(feature = "multitouch")]
pub mod multitouch;

/// Board wiring generated from the selected weirdo environment.
#[cfg(target_os = "none")]
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

/// Halt the example after an unrecoverable failure.
#[cfg(target_os = "none")]
pub fn halt() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    halt()
}
