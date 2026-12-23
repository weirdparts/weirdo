//! USB-PD sink for the ch32-pico on Weird HAL's compact interrupt-driven sink,
//! reported over USB once a second.
//!
//! The sink requests the highest fixed source voltage that does not exceed
//! `board::USB_PD_MAX_MV`, at no more than `CURRENT_LIMIT_MA`. Header pin 40
//! is unswitched VBUS, so the board definition's limit is the voltage anything
//! attached there must tolerate; the catalog value is 5 V.
//!
//! Negotiation runs in the USBPD interrupt. `Sink::poll` runs its timeouts and
//! detach checks. A hard reset returns the source to 5 V, so the contract is
//! dropped before any further output. A two-second watchdog resets a stalled
//! application; the source then returns to 5 V when the sink stops answering.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    chip::adc::{self, Adc, SampleTime},
    embedded_io_async::Write,
    pd::{Pdo, Sink, event},
    time::{Duration, Ticker},
    watchdog,
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

/// Highest current to request; the ch32-pico has no qualified rating yet.
const CURRENT_LIMIT_MA: u32 = 1000;
const VREFINT_MV: u32 = 1200;
const VBUS_DIVIDER: u32 = 11;

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let Ok(mut dog) = watchdog::Instance::take().unwrap().start(2000) else {
        unreachable!("2 s is a valid IWDG timeout")
    };
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut sink = Sink::start(p.USBPD, p.PC14, p.PC15, board::USB_PD_MAX_MV);
    sink.request(board::USB_PD_MAX_MV, CURRENT_LIMIT_MA);
    let mut vbus = board::pin!(p, vbus_sense);
    let mut adc = Adc::new(
        p.ADC1,
        adc::Config {
            clkdiv: 7,
            ..Default::default()
        },
    );
    let mut ticker = Ticker::every(Duration::from_millis(10));
    let (mut ticks, mut events) = (0u32, 0u32);
    loop {
        ticker.next().await;
        sink.poll();
        events |= sink.take_events();
        ticks += 1;
        if ticks % 100 != 0 {
            continue;
        }
        dog.feed();
        let vref = u32::from(adc.convert(&mut adc::VrefInt, SampleTime::CYCLES11));
        let raw = u32::from(adc.convert(&mut vbus, SampleTime::CYCLES11));
        let vdd_mv = (VREFINT_MV * 4095).checked_div(vref).unwrap_or(0);
        let vbus_mv = raw * vdd_mv / 4095 * VBUS_DIVIDER;
        let status = sink.status();
        let mut line = Line::new();
        let (mv, ma) = status.contract.map_or((5000, 0), |c| (c.mv, c.ma));
        let _ = write!(
            line,
            "limit_mv={} state={} rev={} offered={} contract_mv={mv} contract_ma={ma} vbus_mv={vbus_mv} hard_resets={} events={events:#x}\r\n",
            board::USB_PD_MAX_MV,
            status.state as u8,
            status.revision + 1,
            status.source_pdos,
            status.hard_resets,
        );
        if !console.connected() {
            continue;
        }
        let _ = console.write_all(line.as_bytes()).await;
        if events & event::CAPABILITIES != 0 {
            for i in 0..usize::from(status.source_pdos) {
                let mut line = Line::new();
                if let Some((raw, pdo)) = sink.source_pdo(i) {
                    let _ = match pdo {
                        Pdo::Fixed { mv, ma } => write!(line, "pdo{} fixed {mv} mV {ma} mA", i + 1),
                        _ => write!(line, "pdo{} raw {raw:#010x}", i + 1),
                    };
                    let _ = line.write_str("\r\n");
                    let _ = console.write_all(line.as_bytes()).await;
                }
            }
        }
        events = 0;
    }
}
