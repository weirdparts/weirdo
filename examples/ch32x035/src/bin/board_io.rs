//! GPIO, edge interrupt and ADC check for the example board, reported over USB.
//!
//! Once a second: hall level and edge count (EXTI on PA1), VDD from the internal
//! 1.2 V reference and VBUS through the board's 100k/10k divider.
#![no_std]
#![no_main]
use core::{cell::Cell, fmt::Write as _};
use panic_halt as _;
use weird_hal::{
    chip::{
        adc::{self, Adc, SampleTime},
        exti::ExtiInput,
        gpio::{Level, Output, Pull},
    },
    embedded_io_async::Write,
    time::{Duration, Ticker},
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const VREFINT_MV: u32 = 1200;

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let _motor1 = Output::new(board::pin!(p, motor1), Level::Low, Default::default());
    let _motor2 = Output::new(board::pin!(p, motor2), Level::Low, Default::default());
    let _motor3 = Output::new(board::pin!(p, motor3), Level::Low, Default::default());
    let _motor4 = Output::new(board::pin!(p, motor4), Level::Low, Default::default());
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut led = Output::new(board::pin!(p, status_led), Level::High, Default::default());
    // The PCB also pulls the open-drain hall switch up.
    let mut hall = ExtiInput::new(board::pin!(p, hall), p.EXTI1, Pull::Up);
    let mut vbus = board::pin!(p, vbus_sense);
    let mut adc = Adc::new(
        p.ADC1,
        adc::Config {
            clkdiv: 7,
            ..Default::default()
        },
    );

    let hall_edges = Cell::new(0u32);
    let hall_active = Cell::new(hall.is_low());
    let edges = async {
        loop {
            hall.wait_for_any_edge().await;
            hall_edges.set(hall_edges.get() + 1);
            hall_active.set(hall.is_low());
        }
    };
    let report = async {
        let mut ticker = Ticker::every(Duration::from_secs(1));
        let mut seconds = 0u32;
        loop {
            ticker.next().await;
            seconds += 1;
            led.toggle();
            let vref = u32::from(adc.convert(&mut adc::VrefInt, SampleTime::CYCLES11));
            let raw = u32::from(adc.convert(&mut vbus, SampleTime::CYCLES11));
            let vdd_mv = (VREFINT_MV * 4095).checked_div(vref).unwrap_or(0);
            let vbus_mv = raw * vdd_mv / 4095 * 11;
            let mut line = Line::new();
            let _ = write!(
                line,
                "t={seconds} hall={} edges={} vref_raw={vref} vdd_mv={vdd_mv} vbus_raw={raw} vbus_mv={vbus_mv}\r\n",
                if hall_active.get() { "active" } else { "idle" },
                hall_edges.get(),
            );
            if console.connected() {
                let _ = console.write_all(line.as_bytes()).await;
            }
        }
    };
    embassy_futures::join::join(edges, report).await;
    unreachable!()
}
