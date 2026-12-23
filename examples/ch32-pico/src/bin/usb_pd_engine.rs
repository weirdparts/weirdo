//! USB-PD sink for the ch32-pico, reported over USB once a second.
//!
//! The device policy requests the highest fixed source voltage that does not
//! exceed `board::USB_PD_MAX_MV`, at no more than `CURRENT_LIMIT_MA`. Header pin
//! 40 is unswitched VBUS, so the board definition's limit is the voltage
//! anything attached there must tolerate; the catalog value is 5 V.
//!
//! A hard reset returns the source to 5 V, so the recorded contract is dropped
//! before any further output. A two-second watchdog resets a stalled
//! application; the source then returns to 5 V when the sink stops answering.
#![no_std]
#![no_main]
use core::{cell::Cell, fmt::Write as _};
use critical_section::Mutex;
use usbpd::{
    _50milliamperes_mod::_50milliamperes,
    protocol_layer::message::data::{
        request::{CurrentRequest, PowerSource, VoltageRequest},
        source_capabilities::{PowerDataObject, SourceCapabilities},
    },
    sink::{
        device_policy_manager::{
            DevicePolicyManager, DrpDevicePolicyManager, EprDevicePolicyManager, SinkDpm,
        },
        policy_engine::Sink,
    },
    units::ElectricCurrent,
};
use weird_hal::{
    chip::{
        adc::{self, Adc, SampleTime},
        bind_interrupts, peripherals,
    },
    embedded_io_async::Write,
    time::{Duration, Ticker, Timer},
    usbpd::{Driver, InterruptHandler},
    watchdog,
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

bind_interrupts!(struct Irqs {
    USBPD => InterruptHandler<peripherals::USBPD>;
});

/// Highest current to request; the ch32-pico has no qualified rating yet.
const CURRENT_LIMIT_MA: u32 = 1000;
const VREFINT_MV: u32 = 1200;
const VBUS_DIVIDER: u32 = 11;

#[derive(Clone, Copy, Default)]
struct Status {
    /// Fixed PDOs the source offered.
    offered: u8,
    /// Requested but not yet ready: (mV, mA).
    pending: Option<(u32, u32)>,
    /// Ready contract: (mV, mA). `None` means the 5 V default.
    contract: Option<(u32, u32)>,
    hard_resets: u32,
    exits: u32,
}
static STATUS: Mutex<Cell<Status>> = Mutex::new(Cell::new(Status {
    offered: 0,
    pending: None,
    contract: None,
    hard_resets: 0,
    exits: 0,
}));
fn update(f: impl FnOnce(&mut Status)) {
    critical_section::with(|cs| {
        let cell = STATUS.borrow(cs);
        let mut status = cell.get();
        f(&mut status);
        cell.set(status);
    });
}

struct Policy;
impl DevicePolicyManager for Policy {
    async fn request(&mut self, caps: &SourceCapabilities) -> PowerSource {
        let limit_mv = board::USB_PD_MAX_MV;
        let mut offered = 0;
        let mut best = None;
        for pdo in caps.pdos() {
            if let PowerDataObject::FixedSupply(fixed) = pdo {
                offered += 1;
                let mv = u32::from(fixed.raw_voltage()) * 50;
                if mv <= limit_mv && best.is_none_or(|(_, b)| mv > b) {
                    best = Some((fixed, mv));
                }
            }
        }
        let request = best.and_then(|(fixed, mv)| {
            let ma = (u32::from(fixed.raw_max_current()) * 10).min(CURRENT_LIMIT_MA);
            let supply = PowerSource::find_specific_fixed_voltage(caps, fixed.voltage())?;
            let current = ElectricCurrent::new::<_50milliamperes>(ma / 50);
            let source = PowerSource::new_fixed_specific(supply, CurrentRequest::Specific(current));
            source.ok().map(|s| (s, mv, ma))
        });
        update(|s| {
            s.offered = offered;
            s.pending = request.as_ref().map(|r| (r.1, r.2));
        });
        match request {
            Some((source, _, _)) => source,
            // vSafe5V is always the first PDO.
            None => PowerSource::new_fixed(CurrentRequest::Highest, VoltageRequest::Safe5V, caps)
                .unwrap(),
        }
    }
    async fn transition_power(&mut self, _accepted: &PowerSource) {
        update(|s| s.contract = s.pending.take());
    }
    async fn hard_reset(&mut self) {
        update(|s| {
            s.contract = None;
            s.pending = None;
            s.hard_resets += 1;
        });
    }
}
impl EprDevicePolicyManager for Policy {}
impl DrpDevicePolicyManager for Policy {}
impl SinkDpm for Policy {}

struct EmbassyTimer;
impl usbpd::timers::Timer for EmbassyTimer {
    async fn after_millis(milliseconds: u64) {
        Timer::after_millis(milliseconds).await
    }
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let Ok(mut dog) = watchdog::Instance::take().unwrap().start(2000) else {
        unreachable!("2 s is a valid IWDG timeout")
    };
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut driver = Driver::new(p.USBPD, p.PC14, p.PC15, Irqs);
    let mut vbus = board::pin!(p, vbus_sense);
    let mut adc = Adc::new(
        p.ADC1,
        adc::Config {
            clkdiv: 7,
            ..Default::default()
        },
    );
    let sink = async {
        loop {
            let mut sink: Sink<_, EmbassyTimer, _> = Sink::new(&mut driver, Policy);
            // The engine exits when the partner stops responding; start over
            // from the 5 V default.
            let _ = sink.run().await;
            update(|s| {
                s.contract = None;
                s.pending = None;
                s.exits += 1;
            });
            Timer::after_millis(500).await;
        }
    };
    let report = async {
        let mut ticker = Ticker::every(Duration::from_millis(1000));
        loop {
            ticker.next().await;
            dog.feed();
            let vref = u32::from(adc.convert(&mut adc::VrefInt, SampleTime::CYCLES11));
            let raw = u32::from(adc.convert(&mut vbus, SampleTime::CYCLES11));
            let vdd_mv = (VREFINT_MV * 4095).checked_div(vref).unwrap_or(0);
            let vbus_mv = raw * vdd_mv / 4095 * VBUS_DIVIDER;
            let status = critical_section::with(|cs| STATUS.borrow(cs).get());
            let mut line = Line::new();
            let (mv, ma) = status.contract.unwrap_or((5000, 0));
            let _ = write!(
                line,
                "limit_mv={} offered={} contract_mv={mv} contract_ma={ma} vbus_mv={vbus_mv} hard_resets={} exits={}\r\n",
                board::USB_PD_MAX_MV,
                status.offered,
                status.hard_resets,
                status.exits,
            );
            if console.connected() {
                let _ = console.write_all(line.as_bytes()).await;
            }
        }
    };
    embassy_futures::join::join(sink, report).await;
    unreachable!()
}
