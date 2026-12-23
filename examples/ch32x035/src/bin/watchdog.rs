//! Watchdog and reset-cause example, driven from a USB terminal.
//!
//! Prints the latched reset cause once a second. `w` starts a 1 s watchdog fed
//! every 250 ms, `s` stops feeding so it expires, and `r` requests a software
//! reset. The watchdog only runs after `w`, so normal boots never reset.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use embassy_futures::select::{Either, select};
use panic_halt as _;
use weird_hal::{
    chip::gpio::{Level, Output},
    embedded_io_async::{Read, Write},
    time::{Duration, Instant, Ticker},
    watchdog,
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
    let _motor1 = Output::new(board::pin!(p, motor1), Level::Low, Default::default());
    let _motor2 = Output::new(board::pin!(p, motor2), Level::Low, Default::default());
    let _motor3 = Output::new(board::pin!(p, motor3), Level::Low, Default::default());
    let _motor4 = Output::new(board::pin!(p, motor4), Level::Low, Default::default());
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let flags = watchdog::reset_flags();
    watchdog::clear_reset_flags();
    let mut instance = watchdog::Instance::take();
    let mut running: Option<watchdog::Watchdog> = None;
    let mut feeding = false;
    let mut ticker = Ticker::every(Duration::from_millis(250));
    let mut quarter = 0u32;
    let mut input = [0; 16];
    loop {
        let mut line = Line::new();
        match select(ticker.next(), console.read(&mut input)).await {
            Either::First(()) => {
                if feeding && let Some(dog) = running.as_mut() {
                    dog.feed();
                }
                quarter += 1;
                if !quarter.is_multiple_of(4) {
                    continue;
                }
                let _ = write!(
                    line,
                    "t_ms={} reset=0x{:08x} power_on={} software={} watchdog={} pin={} dog={}\r\n",
                    Instant::now().as_millis(),
                    flags.0,
                    flags.power_on(),
                    flags.software(),
                    flags.watchdog(),
                    flags.pin(),
                    match (running.is_some(), feeding) {
                        (false, _) => "off",
                        (true, true) => "fed",
                        (true, false) => "starving",
                    },
                );
            }
            Either::Second(Ok(n)) => {
                for &command in &input[..n] {
                    match command {
                        b'w' => {
                            if let Some(owner) = instance.take() {
                                match owner.start(1000) {
                                    Ok(dog) => running = Some(dog),
                                    Err((owner, _)) => instance = Some(owner),
                                }
                            }
                            feeding = running.is_some();
                            let _ = write!(line, "watchdog started={feeding}\r\n");
                        }
                        b's' => {
                            feeding = false;
                            let _ = write!(
                                line,
                                "stopped feeding at t_ms={}\r\n",
                                Instant::now().as_millis()
                            );
                        }
                        b'r' => watchdog::reset(),
                        _ => {}
                    }
                }
            }
            Either::Second(Err(_)) => continue,
        }
        if console.connected() {
            let _ = console.write_all(line.as_bytes()).await;
        }
    }
}
