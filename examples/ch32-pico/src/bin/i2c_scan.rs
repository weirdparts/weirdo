//! Scan the header I2C bus (pins 6/7, PA11 SDA / PA10 SCL) every two seconds
//! and list responding seven-bit addresses over USB. Fit external pull-ups.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    embedded_io_async::Write,
    time::{Duration, Ticker},
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut bus = board::i2c1(p.I2C1, p.PA10, p.PA11);
    let mut ticker = Ticker::every(Duration::from_secs(2));
    loop {
        ticker.next().await;
        if !console.connected() {
            continue;
        }
        let mut line = Line::new();
        let _ = write!(line, "i2c1 {} Hz:", board::I2C1_HZ);
        let mut found = 0;
        for address in 0x08..=0x77 {
            match bus.probe(address) {
                Ok(()) => {
                    found += 1;
                    let _ = write!(line, " {address:#04x}");
                }
                Err(weird_hal::i2c::Error::AddressNack) => {}
                Err(weird_hal::i2c::Error::Bus) => {
                    let _ = write!(line, " bus held low: fit pull-ups on SDA/SCL");
                    break;
                }
                Err(error) => {
                    let _ = write!(line, " error {error:?} at {address:#04x}");
                    break;
                }
            }
        }
        let _ = write!(line, " ({found} found)\r\n");
        let _ = console.write_all(line.as_bytes()).await;
    }
}
