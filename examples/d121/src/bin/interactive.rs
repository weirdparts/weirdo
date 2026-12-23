#![no_std]
#![no_main]
//! Five-contact touch display with an independent status task.

use embassy_executor::Spawner;
use weird_hal::{embedded_hal::digital::OutputPin, framebuffer::Rgb565Layout, time::Timer};
use weird_hal_d121_examples::{interactive, multitouch};

use interactive::{Devices, Error, HEIGHT, STATUS, STRIDE, WIDTH};
use multitouch::Scene;

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: Spawner) {
    let (mut devices, uart) = interactive::setup();
    spawner.spawn(interactive::report(uart).unwrap());

    if let Err(error) = run(&mut devices).await {
        STATUS.failed(error as u32);
        devices.backlight.set_low().unwrap();
    }
    // Keep the devices and framebuffers owned while telemetry reports the fault.
    core::future::pending::<()>().await;
}

async fn run(devices: &mut Devices) -> Result<(), Error> {
    Timer::after_millis(60).await;
    devices.backlight.set_high().unwrap();
    devices.initialize_touch()?;

    let layout =
        Rgb565Layout::new(WIDTH.into(), HEIGHT.into(), STRIDE.into()).map_err(|_| Error::Layout)?;
    let mut scene = Scene::new();
    loop {
        if let Some(contacts) = devices.read_touch()? {
            STATUS.contacts(scene.contacts(), &contacts);
            scene.update(contacts);
        }
        scene.draw(&mut devices.frame(layout)?).unwrap();
        devices.present().await?;
        scene.presented();
        STATUS.presented();
        Timer::after_millis(10).await;
    }
}
