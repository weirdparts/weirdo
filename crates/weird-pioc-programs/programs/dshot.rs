//! Drives a brushless motor controller with DShot600 on IO0. Take the
//! propeller off while you try it.
//!
//!     #include "dshot.pioc.h"
//!     weird::Pioc pioc;
//!     pioc.begin();
//!     pioc.run(dshot::code);
//!     delay(2000);                        // the controller starts
//!     pioc.call(dshot::throttle(100));    // 48 to 2047, or 0 to stop
//!
//! Call it again at least every quarter of a second. Otherwise the motor
//! stops, so it doesn't keep running when your sketch hangs.

/// The throttle, a bit that asks for telemetry, and the checksum.
static mut FRAME: u16 = 0;
/// Frames until the motor stops.
static mut LEFT: u16 = 0;

/// A bit takes 1.67 us. A 0 is high for three eighths of it, a 1 for six.
const BIT: u32 = CLOCK_HZ / 600_000;

timing! {
    IO0 high: 625 +- 50 ns, 1250 +- 50 ns;
    IO0 period: 1667 +- 30 ns, 20 us..;
}

/// Turn this fast, 48 to 2047. 0 stops the motor.
#[command]
fn throttle(value: u16) {
    let bits = value << 1;
    let sum = bits ^ bits >> 4 ^ bits >> 8;
    FRAME = bits << 4 | sum & 15;
    LEFT = 2000;
}

fn send(frame: u16) {
    let mut rest = frame;
    for _ in 0..16 {
        IO0.set_high();
        delay_cycles(BIT * 3 / 8 - 3);
        IO0.set(rest & 0x8000 != 0);
        delay_cycles(BIT * 3 / 8 - 1);
        IO0.set_low();
        rest <<= 1;
        delay_cycles(BIT / 4 - 7);
    }
}

fn main() {
    IO0.set_low();
    IO0.set_output();
    loop {
        send(FRAME);
        if LEFT == 0 {
            FRAME = 0;
        } else {
            LEFT -= 1;
        }
        delay_us(98);
        host::poll();
    }
}

// What the sketch does in the simulation:
// sim: IO0 dshot600
// sim: expect IO0 0
// sim: call throttle(1046)
// sim: expect IO0 1046
// sim: wait 1ms
