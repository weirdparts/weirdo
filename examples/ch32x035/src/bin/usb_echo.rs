//! USB CDC echo with a heartbeat LED on the example board.
#![no_std]
#![no_main]
use panic_halt as _;
use weird_hal::{
    chip::gpio::{Level, Output},
    embedded_io_async::{Read, Write},
    time::Timer,
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    // The example board's stepper driver inputs stay off.
    let _motor1 = Output::new(board::pin!(p, motor1), Level::Low, Default::default());
    let _motor2 = Output::new(board::pin!(p, motor2), Level::Low, Default::default());
    let _motor3 = Output::new(board::pin!(p, motor3), Level::Low, Default::default());
    let _motor4 = Output::new(board::pin!(p, motor4), Level::Low, Default::default());
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut led = Output::new(board::pin!(p, status_led), Level::High, Default::default());
    let blink = async {
        loop {
            led.set_low();
            Timer::after_millis(100).await;
            led.set_high();
            Timer::after_millis(900).await;
        }
    };
    let echo = async {
        let mut bytes = [0; 64];
        loop {
            if let Ok(n) = console.read(&mut bytes).await {
                let _ = console.write_all(&bytes[..n]).await;
            }
        }
    };
    embassy_futures::join::join(blink, echo).await;
    unreachable!()
}
