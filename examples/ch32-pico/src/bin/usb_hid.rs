//! Composite USB on the ch32-pico: the CDC console (with 1200-baud ROM entry)
//! plus a HID gamepad. The `usb-hid` environment adds `hid = ["gamepad"]` to
//! the board's `[usb]` table.
//!
//! Every 500 ms the gamepad report toggles button 1 and steps the hat switch
//! and X axis, so a host-side HID reader sees changing input without the
//! device typing or moving a pointer. The console echoes input and reports
//! the number of reports sent.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    embedded_io_async::{Read, Write},
    time::{Duration, Ticker, with_timeout},
    usb::{Hid, hid::GamepadReport},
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
    let mut hid = Hid::take().expect("board [usb] hid configured");
    let mut ticker = Ticker::every(Duration::from_millis(500));
    let (mut step, mut sent) = (0u8, 0u32);
    let mut buffer = [0; 64];
    loop {
        ticker.next().await;
        let report = GamepadReport {
            buttons: u16::from(step & 1),
            axes: [(step as i8).wrapping_mul(16), 0, 0, 0],
            hat: step % 9,
        };
        if hid.try_gamepad(&report).is_ok() {
            sent += 1;
        }
        step = step.wrapping_add(1);
        if !console.connected() {
            continue;
        }
        let mut line = Line::new();
        let _ = write!(
            line,
            "gamepad reports={sent} ready={} step={step}\r\n",
            hid.ready()
        );
        let _ = console.write_all(line.as_bytes()).await;
        if let Ok(Ok(n)) = with_timeout(Duration::from_millis(1), console.read(&mut buffer)).await {
            let _ = console.write_all(&buffer[..n]).await;
        }
    }
}
