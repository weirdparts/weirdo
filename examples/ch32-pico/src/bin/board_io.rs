//! Status LED, VDD and VBUS for the ch32-pico. The LED flashes three times at
//! boot, then blinks at 1 Hz;
//! readings are reported once a second while a terminal is connected.
//!
//! VBUS is header pin 40, measured through the board's 100k/10k divider on PB0
//! (ADC channel 8); VDD comes from the internal 1.2 V reference.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    chip::{
        adc::{self, Adc, SampleTime},
        gpio::{Level, Output},
    },
    crash,
    embedded_io_async::Write,
    time::{Duration, Ticker, Timer},
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const VREFINT_MV: u32 = 1200;
/// R1/R2 on the ch32-pico: VBUS / 11.
const VBUS_DIVIDER: u32 = 11;

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut led = Output::new(
        board::pin!(p, status_led),
        Level::from(!board::STATUS_LED_ACTIVE_HIGH),
        Default::default(),
    );
    let mut vbus = board::pin!(p, vbus_sense);
    let mut adc = Adc::new(
        p.ADC1,
        adc::Config {
            clkdiv: 7,
            ..Default::default()
        },
    );
    // Three quick flashes mark every boot, so a RESET press is visible.
    for _ in 0..6 {
        led.toggle();
        Timer::after_millis(80).await;
    }
    // Blink from boot; report a previous crash once a terminal has settled.
    let mut ticker = Ticker::every(Duration::from_millis(500));
    let mut seconds = 0u32;
    let mut connected_for = 0u32;
    loop {
        ticker.next().await;
        led.toggle();
        if !console.connected() {
            connected_for = 0;
            continue;
        }
        connected_for += 1;
        if connected_for == 1 {
            continue;
        }
        if connected_for == 2
            && let Some(report) = crash::take_report()
        {
            let _ = console.write_all(report.as_bytes()).await;
        }
        if connected_for % 2 != 0 {
            continue;
        }
        seconds += 1;
        let vref = u32::from(adc.convert(&mut adc::VrefInt, SampleTime::CYCLES11));
        let raw = u32::from(adc.convert(&mut vbus, SampleTime::CYCLES11));
        let vdd_mv = (VREFINT_MV * 4095).checked_div(vref).unwrap_or(0);
        let vbus_mv = raw * vdd_mv / 4095 * VBUS_DIVIDER;
        let mut line = Line::new();
        let _ = write!(
            line,
            "t={seconds} vdd_mv={vdd_mv} vbus_raw={raw} vbus_mv={vbus_mv}\r\n"
        );
        if console.connected() {
            let _ = console.write_all(line.as_bytes()).await;
        }
    }
}
