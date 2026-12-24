//! Uses a driver of each kind and prints what the hardware did. The browser
//! and the desktop CLI build it, and both programs print the same on a board.
#![no_std]
#![no_main]

use core::{
    fmt::Write,
    sync::atomic::{AtomicU32, Ordering},
};
use weird_hal::{
    self as hal,
    chip::{can::Frame, irq, system, timer::Timer0},
};

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

static TICKS: AtomicU32 = AtomicU32::new(0);

fn tick() {
    Timer0::take_update();
    TICKS.store(TICKS.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
}

/// Microseconds that `work` takes, by the processor's own timer.
fn time(work: impl FnOnce()) -> u64 {
    let ticks = || system::mtime() * (u64::from(system::mtime_prescaler()) + 1);
    let start = ticks();
    work();
    (ticks() - start) * 1_000_000 / u64::from(board::FABRIC_CLOCK_HZ)
}

#[hal::entry]
fn main() -> ! {
    let board = board::init();
    let mut fabric = board.fabric;
    let mut usb = fabric.usb;
    let mut crc = board.chip.crc;

    let uart = time(|| fabric.link.write(&[0x55; 100]));
    fabric.device.set_divider(64);
    let mut id = [0; 4];
    let mut transfer = Ok(());
    let spi = time(|| transfer = fabric.device.write_read(&[0x9f], &mut id));
    let i2c = fabric.bus.write(0x48, &[1]).is_err();
    let motor = fabric.motor.set_frequency(1000);
    fabric.motor.set_duty(0, 250);
    fabric.motor.listen(true);
    // SAFETY: the only handle for this source.
    let mut update = unsafe { irq::Interrupt::new(irq::GPTIMER0) };
    update.enable(tick);
    let wait = time(|| while TICKS.load(Ordering::Relaxed) < 50 {});
    update.disable();
    let rate = fabric.can.set_bitrate(500_000);
    let sent = fabric.can.transmit(&Frame::new(0x123, &[1, 2, 3]));
    fabric.pins.write(1, 1);
    let sum = crc.crc32(b"123456789");

    loop {
        while !usb.is_open() {}
        for _ in 0..2_000_000 {
            core::hint::spin_loop();
        }
        let _ = writeln!(
            usb,
            "clock {} uart {} spi {} {} i2c {} motor {} 50 ticks {} can {} {} crc {:08x} pins {}",
            board::FABRIC_CLOCK_HZ / 1_000_000,
            uart / 100,
            spi,
            transfer.is_ok(),
            i2c,
            motor,
            wait / 1000,
            rate,
            sent,
            sum,
            fabric.pins.read() & 1,
        );
        while usb.is_open() {}
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
