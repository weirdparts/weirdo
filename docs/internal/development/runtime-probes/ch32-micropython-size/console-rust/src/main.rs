//! Size probe: board init and the usb-device CDC console (with 1200-baud ROM
//! entry) exported as `weird_console_read`/`weird_console_write`; no crash
//! records, panics halt. The linked C stub stands in for a VM's HAL calls.
#![no_std]
#![no_main]
use core::cell::RefCell;
use critical_section::Mutex;
use weird_hal::usb::Console;
mod board {
    #![allow(dead_code)]
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
static CONSOLE: Mutex<RefCell<Option<Console>>> = Mutex::new(RefCell::new(None));

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

unsafe extern "C" {
    fn weird_c_main() -> !;
}

#[unsafe(no_mangle)]
extern "C" fn weird_console_read(bytes: *mut u8, len: usize) -> isize {
    critical_section::with(|cs| {
        let mut c = CONSOLE.borrow(cs).borrow_mut();
        // SAFETY: the C caller passes a writable buffer of len bytes.
        let buf = unsafe { core::slice::from_raw_parts_mut(bytes, len) };
        c.as_mut().unwrap().try_read(buf).map_or(0, |n| n as isize)
    })
}

#[unsafe(no_mangle)]
extern "C" fn weird_console_write(bytes: *const u8, len: usize) -> isize {
    critical_section::with(|cs| {
        let mut c = CONSOLE.borrow(cs).borrow_mut();
        // SAFETY: the C caller passes a readable buffer of len bytes.
        let buf = unsafe { core::slice::from_raw_parts(bytes, len) };
        c.as_mut().unwrap().try_write(buf).map_or(0, |n| n as isize)
    })
}

#[weird_hal::entry]
fn main() -> ! {
    let p = board::init();
    let console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    critical_section::with(|cs| *CONSOLE.borrow(cs).borrow_mut() = Some(console));
    // SAFETY: the stub never returns.
    unsafe { weird_c_main() }
}
