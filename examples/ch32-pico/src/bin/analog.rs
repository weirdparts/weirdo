//! Op-amp gain and a touch key on the ch32-pico, with no wiring.
//!
//! OPA1 amplifies the board's VBUS / 11 divider on PB0 by 4 (internal PGA)
//! onto PA3, a back pad with ADC channel 3. Header pin 31 (PA0) is a touch
//! key: the status LED lights while it is touched. Readings are reported
//! every 100 ms while a terminal is connected. Keep pin 31 untouched at
//! start-up: the charge time is calibrated then, and the first touch sample
//! seeds the baseline.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    adc::Adc,
    chip::gpio::{Level, Output},
    embedded_io_async::Write,
    opa::{Feedback, Gain, Opa, OpampConfig},
    time::{Duration, Ticker},
    touchkey::{CHARGE, DISCHARGE, Filter},
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const PB0: u8 = 32;
const PA3: u8 = 3;
const PA0: u8 = 0;

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut led = Output::new(
        board::pin!(p, status_led),
        Level::from(!board::STATUS_LED_ACTIVE_HIGH),
        Default::default(),
    );
    // The run-time drivers take pad numbers; holding the tokens keeps the
    // pads out of other code.
    let (_vbus, _out, _touch) = (board::pin!(p, vbus_sense), p.PA3, p.PA0);
    let mut adc = Adc::new(p.ADC1);
    let vbus_channel = adc.configure_pad(PB0).unwrap();
    let touch_channel = adc.configure_pad(PA0).unwrap();
    let mut opa = Opa::new(p.OPA);
    let amp = opa
        .open_opamp(
            1,
            OpampConfig {
                positive: PB0,
                feedback: Feedback::Pga(Gain::X4),
                output: PA3,
            },
        )
        .unwrap();
    let amp_channel = amp.adc_channel().unwrap();
    let (charge, _) = adc
        .calibrate_touch(touch_channel, DISCHARGE)
        .unwrap_or((CHARGE, 0));
    let mut key = Filter::default();
    let mut ticker = Ticker::every(Duration::from_millis(100));
    loop {
        ticker.next().await;
        let raw = adc.touch(touch_channel, charge, DISCHARGE).unwrap_or(0);
        let touched = key.update(raw);
        led.set_level(Level::from(touched == board::STATUS_LED_ACTIVE_HIGH));
        if !console.connected() {
            continue;
        }
        let vbus = adc.read(vbus_channel).unwrap_or(0);
        let amplified = adc.read(amp_channel).unwrap_or(0);
        let mut line = Line::new();
        let _ = write!(
            line,
            "vbus_raw={vbus} x4_raw={amplified} charge={charge} touch_raw={raw} baseline={} touched={}\r\n",
            key.baseline(),
            u8::from(touched)
        );
        let _ = console.write_all(line.as_bytes()).await;
    }
}
