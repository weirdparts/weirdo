//! Reads an HX711 load cell amplifier: its clock (SCK) on IO0, its data (DOUT)
//! on IO1. Each value waits in a queue until your sketch has time for it.
//!
//!     #include "hx711.pioc.h"
//!     weird::Pioc pioc;
//!     pioc.begin();
//!     pioc.run(hx711::code);
//!     uint8_t low, middle, high;
//!     if (pioc.pop(hx711::VALUES, low)) {
//!         pioc.pop(hx711::VALUES, middle);
//!         pioc.pop(hx711::VALUES, high);
//!         int32_t value = low | middle << 8 | int8_t(high) * 65536;
//!     }

/// Three bytes for each value, the lowest first.
pub static VALUES: Queue<16> = Queue::new();
/// Pulses after the value, which choose what to measure next: 1 for
/// channel A with a gain of 128, 2 for channel B, 3 for A with a gain of 64.
pub static GAIN: u8 = 1;

timing! {
    IO0 high: 200 ns..=50 us;
    IO0 low: 200 ns..;
}

#[inline]
fn pulse() {
    IO0.set_high();
    delay_ns(500);
    IO0.set_low();
}

fn read_byte() -> u8 {
    let mut byte: u8 = 0;
    for _ in 0..8 {
        pulse();
        byte <<= 1;
        // The bit stays until the next pulse.
        delay_ns(200);
        if IO1.is_high() {
            byte |= 1;
        }
    }
    byte
}

fn main() {
    IO0.set_low();
    IO0.set_output();
    IO1.set_pull_up(true);
    // The pin needs a moment to go up.
    delay_us(50);
    loop {
        // The data is low when there is a value.
        if IO1.is_low() {
            let high = read_byte();
            let middle = read_byte();
            let low = read_byte();
            for _ in 0..GAIN {
                pulse();
                delay_ns(500);
            }
            // Leave out the whole value if there is no room for it.
            if VALUES.len() <= 13 {
                VALUES.push(low);
                VALUES.push(middle);
                VALUES.push(high);
            }
            delay_us(70);
        }
    }
}

// What the scale and the sketch do in the simulation:
// sim: IO1 hx711 -1234
// sim: expect VALUES 0x2e 0xfb 0xff
// sim: expect VALUES 0x2e 0xfb 0xff
