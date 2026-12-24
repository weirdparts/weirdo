//! Diretta starts the USB recovery handler before constructors or sketch code.
#![no_std]
#![no_main]

// Shared with the D121 runtime: a fixed BSS arena for the C allocator.
#[path = "../../d121/src/arduino_heap.rs"]
mod arduino_heap;
const ARDUINO_HEAP_SIZE: usize = 4 * 1024;

use riscv as _;
#[cfg(not(browser_board))]
use weird_hal_ffi::Platform;
use weird_hal_ffi::install;
#[cfg(browser_board)]
mod browser;
#[cfg(feature = "micropython")]
mod registers;
#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

unsafe extern "C" {
    fn weird_foreign_main() -> !;
    static __preinit_array_start: u32;
    static __preinit_array_end: u32;
    static __init_array_start: u32;
    static __init_array_end: u32;
}

// The linker-collected arrays hold compiler-emitted constructors; AG32
// startup has already initialized .data and .bss.
unsafe fn constructors(mut at: *const u32, end: *const u32) {
    while at < end {
        // SAFETY: the caller supplies the linker's aligned array of valid
        // extern-C no-argument functions, called exactly once.
        unsafe {
            let function: unsafe extern "C" fn() = core::mem::transmute(at.read());
            function();
            at = at.add(1);
        }
    }
}

#[weird_hal::entry]
fn main() -> ! {
    #[cfg(browser_board)]
    let platform = browser::platform();
    #[cfg(not(browser_board))]
    let platform = {
        let usb = board::runtime_usb(board::init().fabric);
        // SAFETY: `init` loaded the circuit that `board.rs` describes and
        // started its peripherals. Their other handles are gone.
        unsafe {
            Platform::new(
                usb,
                board::CONNECTIONS,
                board::FABRIC_CLOCK_HZ,
                board::CORE_CLOCK_HZ,
            )
        }
    };
    if install(platform).is_err() {
        panic!("FFI already installed");
    }
    // SAFETY: linker-provided constructor arrays, run once before the sketch.
    unsafe {
        constructors(
            &raw const __preinit_array_start,
            &raw const __preinit_array_end,
        );
        constructors(&raw const __init_array_start, &raw const __init_array_end);
        weird_foreign_main()
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
