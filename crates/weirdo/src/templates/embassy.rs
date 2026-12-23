#![no_std]
#![no_main]

#[allow(dead_code)] // Applications choose which board resources to use.
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use weird_hal as hal;

#[embassy_executor::main(entry = "hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut p = board::init().unwrap();
    let mut uart = board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
        .unwrap()
        .unwrap();
    loop {
        for &byte in b"weird-hal alive\r\n" {
            uart.write_byte(byte).await;
        }
        hal::time::Timer::after_secs(1).await;
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
