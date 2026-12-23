//! Firmware-assisted recovery check: the executor is starved by a busy loop
//! with interrupts enabled for STALL_SECONDS after USB starts. ROM entry must
//! still work in that window. Afterwards the probe echoes like `usb-echo`, so
//! a failed stalled entry falls back to the already qualified path.
#![no_std]
#![no_main]
use panic_halt as _;
use weird_hal::{
    chip::gpio::{Level, Output},
    embedded_io_async::{Read, Write},
    time::{Duration, Instant},
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const STALL_SECONDS: u64 = 120;

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let _motor1 = Output::new(board::pin!(p, motor1), Level::Low, Default::default());
    let _motor2 = Output::new(board::pin!(p, motor2), Level::Low, Default::default());
    let _motor3 = Output::new(board::pin!(p, motor3), Level::Low, Default::default());
    let _motor4 = Output::new(board::pin!(p, motor4), Level::Low, Default::default());
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    // LED on solid while stalled.
    let mut led = Output::new(board::pin!(p, status_led), Level::Low, Default::default());
    let end = Instant::now() + Duration::from_secs(STALL_SECONDS);
    while Instant::now() < end {
        core::hint::spin_loop();
    }
    led.set_high();
    let mut bytes = [0; 64];
    loop {
        if let Ok(n) = console.read(&mut bytes).await {
            let _ = console.write_all(&bytes[..n]).await;
        }
    }
}
