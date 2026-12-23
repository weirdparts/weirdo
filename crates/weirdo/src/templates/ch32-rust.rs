#![no_std]
#![no_main]
use weird_hal::{chip::delay::Delay, crash};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[weird_hal::entry]
fn main() -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    // Report a previous panic or trap once a terminal has finished opening.
    while !console.connected() {}
    Delay.delay_ms(200);
    let mut buffer = [0; 128];
    let (mut sent, mut count) = (0, 0);
    if let Some(report) = crash::take_report() {
        count = report.as_bytes().len();
        buffer[..count].copy_from_slice(report.as_bytes());
    }
    loop {
        if sent == count {
            if let Ok(n) = console.try_read(&mut buffer) {
                sent = 0;
                count = n;
            }
        }
        if sent < count {
            if let Ok(n) = console.try_write(&buffer[sent..count]) {
                sent += n;
            }
        }
    }
}
