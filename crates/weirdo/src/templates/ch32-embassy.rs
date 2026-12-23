#![no_std]
#![no_main]
use weird_hal::{
    crash,
    embedded_io_async::{Read, Write},
    time::Timer,
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    // Report a previous panic or trap once a terminal has finished opening.
    while !console.connected() {
        Timer::after_millis(10).await;
    }
    Timer::after_millis(200).await;
    if let Some(report) = crash::take_report() {
        let _ = console.write_all(report.as_bytes()).await;
    }
    let mut buffer = [0; 64];
    loop {
        if let Ok(n) = console.read(&mut buffer).await {
            let _ = console.write_all(&buffer[..n]).await;
        }
    }
}
