//! A rainbow on WS2812/NeoPixel LEDs driven by the PIOC on PC7 (header pin
//! 35 once SJ1 is bridged). Wire the strip's DIN to pin 35, GND to GND and
//! power it from 3.3 V or, through a level shifter, 5 V.
//!
//! The PIOC's bit codec times every bit, so USB interrupts cannot corrupt
//! the waveform, and the frame streams straight into the PIOC SRAM.
#![no_std]
#![no_main]
use weird_hal::{
    pioc::{
        Ws2812,
        smart_leds_trait::{RGB8, SmartLedsWriteAsync},
    },
    time::{Duration, Ticker},
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const LEDS: u8 = 16;

/// Hue 0..=255 to a dim RGB colour.
fn wheel(hue: u8) -> RGB8 {
    let (sector, offset) = (hue / 85, (hue % 85) * 3);
    let (rise, fall) = (offset / 8, (255 - offset) / 8);
    match sector {
        0 => RGB8::new(fall, rise, 0),
        1 => RGB8::new(0, fall, rise),
        _ => RGB8::new(rise, 0, fall),
    }
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let _console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let pioc = board::pioc!(p).ok().expect("PIOC unavailable");
    let mut strip = Ws2812::new(pioc).ok().expect("WS2812 program");
    let mut ticker = Ticker::every(Duration::from_millis(20));
    let mut hue = 0u8;
    loop {
        let frame = (0..LEDS).map(|i| wheel(hue.wrapping_add(i * (256 / LEDS as u16) as u8)));
        let _ = strip.write(frame).await;
        hue = hue.wrapping_add(1);
        ticker.next().await;
    }
}
