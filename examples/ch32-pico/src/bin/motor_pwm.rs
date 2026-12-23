//! Three-phase sine PWM for a gate driver, on TIM1 with complementary
//! outputs, dead time and a fault input.
//!
//! High-side gates are CH1–CH3 on PB9, PB10 and PB11, low-side gates CH1N–CH3N
//! on PB6, PB7 and PB8. PB5 is the break input: active low with the pad's
//! pull-up, for a driver's open-drain FAULT output. The bridge switches at
//! 20 kHz, centre-aligned, with 1 µs dead time; the phases follow a 1 Hz
//! electrical rotation at 40% modulation. A break stops all six outputs at
//! once (all low); send `r` to restart once the fault clears, `s` to stop.
//! Status is reported once a second over USB.
//!
//! Check the gate driver's input polarity and the dead time its MOSFETs need
//! before connecting a bridge.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    complementary_pwm::{Alignment, ComplementaryPwm, Config, Pins},
    embedded_io_async::Write,
    time::{Duration, Ticker},
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

/// sin(n * 90° / 16) scaled to 32767.
const QUARTER: [i32; 17] = [
    0, 3212, 6393, 9512, 12539, 15446, 18204, 20787, 23170, 25329, 27245, 28898, 30273, 31356,
    32137, 32609, 32767,
];
/// Sine of `step` 64ths of a turn.
fn sine(step: u32) -> i32 {
    let i = (step % 64) as usize;
    match i / 16 {
        0 => QUARTER[i],
        1 => QUARTER[32 - i],
        2 => -QUARTER[i - 32],
        _ => -QUARTER[64 - i],
    }
}
/// Normalized duty for a phase: 50% ± 40% of half scale.
fn duty(step: u32) -> u16 {
    (32768 + sine(step) * 2 / 5) as u16
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let pins = Pins {
        main: [
            Some(p.PB9.into()),
            Some(p.PB10.into()),
            Some(p.PB11.into()),
            None,
        ],
        complementary: [Some(p.PB6.into()), Some(p.PB7.into()), Some(p.PB8.into())],
        break_input: Some(p.PB5.into()),
    };
    let config = Config {
        frequency_hz: 20_000,
        alignment: Alignment::Center,
        dead_time_ns: 1000,
        ..Config::default()
    };
    let Ok(mut bridge) = ComplementaryPwm::new(p.TIM1, pins, &config) else {
        unreachable!("PB9-PB11, PB6-PB8 and PB5 are one TIM1 remap")
    };
    for phase in 0..3 {
        bridge.set_duty(phase, duty(0));
        bridge.enable(phase);
    }
    // 64 steps per turn at 1 Hz.
    let mut ticker = Ticker::every(Duration::from_micros(15_625));
    let (mut step, mut breaks) = (0u32, 0u32);
    let mut command = [0u8; 8];
    loop {
        ticker.next().await;
        step = step.wrapping_add(1);
        for phase in 0..3 {
            // Phases 120° apart: thirds of 64 steps, rounded.
            bridge.set_duty(phase, duty(step + [0, 43, 21][phase]));
        }
        if bridge.take_break() {
            breaks += 1;
        }
        if let Ok(n) = console.try_read(&mut command) {
            for &byte in &command[..n] {
                match byte {
                    b'r' => {
                        let _ = bridge.start();
                    }
                    b's' => bridge.stop(),
                    _ => {}
                }
            }
        }
        if step % 64 != 0 || !console.connected() {
            continue;
        }
        let mut line = Line::new();
        let _ = write!(
            line,
            "{} Hz, dead {} ns, {}, breaks {breaks}\r\n",
            bridge.frequency(),
            bridge.dead_time_ns(),
            if bridge.running() {
                "running"
            } else {
                "stopped"
            },
        );
        let _ = console.write_all(line.as_bytes()).await;
    }
}
