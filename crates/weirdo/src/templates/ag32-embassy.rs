#![no_std]
#![no_main]

use weird_hal::{
    chip::fabric::Gpio,
    embedded_io_async::{Read, Write},
    time::Timer,
};

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[embassy_executor::task]
async fn blink(mut led: Gpio) {
    led.set_outputs(1);
    loop {
        led.write(1);
        Timer::after_millis(500).await;
        led.write(0);
        Timer::after_millis(500).await;
    }
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: embassy_executor::Spawner) -> ! {
    let fabric = board::init().fabric;
    spawner.spawn(blink(fabric.lights).unwrap());
    let mut usb = fabric.usb;
    let mut buf = [0; 64];
    loop {
        let n = Read::read(&mut usb, &mut buf).await.unwrap();
        Write::write_all(&mut usb, &buf[..n]).await.unwrap();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
