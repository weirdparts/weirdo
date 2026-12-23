//! SPI1 loopback on the header: jumper pin 25 (PA7, MOSI) to pin 21 (PA6,
//! MISO). Each second a counting pattern is exchanged at 1, 6 and 12 MHz by
//! DMA, awaited through `embedded-hal-async`, and the result is reported over
//! USB. Pin 24 (PA5) carries SCK.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    embedded_hal_async::spi::SpiBus,
    embedded_io_async::Write,
    spi::Spi,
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
    let Ok(spi) = Spi::new(p.SPI1, p.PA5.into(), p.PA7.into(), p.PA6.into()) else {
        unreachable!("PA5/PA7/PA6 is the SPI1 route")
    };
    let mut spi = spi.with_dma(p.DMA1_CH2, p.DMA1_CH3);
    let mut ticker = Ticker::every(Duration::from_secs(1));
    let mut round = 0u8;
    loop {
        ticker.next().await;
        round = round.wrapping_add(1);
        let mut line = Line::new();
        for hz in [1_000_000, 6_000_000, 12_000_000] {
            let achieved = spi.configure(hz, 0, false).unwrap_or(0);
            let mut bytes = [0u8; 32];
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = round.wrapping_add(i as u8);
            }
            let ok = SpiBus::transfer_in_place(&mut spi, &mut bytes)
                .await
                .is_ok()
                && bytes
                    .iter()
                    .enumerate()
                    .all(|(i, &b)| b == round.wrapping_add(i as u8));
            let _ = write!(line, "{achieved} Hz {} ", if ok { "ok" } else { "FAIL" });
        }
        let _ = line.write_str("\r\n");
        if console.connected() {
            let _ = console.write_all(line.as_bytes()).await;
        }
    }
}
