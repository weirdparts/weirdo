//! Reads a DHT22 (AM2302) temperature and humidity sensor on IO0. Its data pin
//! needs a resistor of 4.7k to 3.3 V. Most modules have one.
//!
//!     #include "dht22.pioc.h"
//!     weird::Pioc pioc;
//!     pioc.begin();
//!     pioc.run(dht22::code);
//!     if (pioc.call(dht22::measure())) {
//!         float percent = pioc.get(dht22::HUMIDITY) / 10.0;
//!         float celsius = pioc.get(dht22::TEMPERATURE) / 10.0;
//!     }
//!
//! Wait two seconds before you measure again. The sensor needs that long.

/// Relative humidity in tenths of a percent.
pub static mut HUMIDITY: u16 = 0;
/// In tenths of a degree Celsius. Below zero, the highest bit is set too.
pub static mut TEMPERATURE: u16 = 0;

static mut BYTES: [u8; 5] = [0; 5];

timing! {
    // The sensor wakes up when the line is low for a millisecond.
    IO0 low: 1..=2 ms;
}

/// Measure both. Returns false if no sensor answers, or not all of it.
#[command]
fn measure() -> bool {
    IO0.set_low();
    IO0.set_output();
    delay_ms(1);
    IO0.set_input();
    // It answers with 80 us low and 80 us high.
    if !wait_for(false) || !wait_for(true) || !wait_for(false) {
        return false;
    }
    let mut sum: u8 = 0;
    for i in 0..5 {
        let mut byte: u8 = 0;
        for _ in 0..8 {
            if !wait_for(true) {
                return false;
            }
            // A 0 is high for 26 us and a 1 for 70 us.
            delay_us(45);
            byte <<= 1;
            if IO0.is_high() {
                byte |= 1;
            }
            if !wait_for(false) {
                return false;
            }
        }
        BYTES[i] = byte;
        if i != 4 {
            sum += byte;
        }
    }
    if sum != BYTES[4] {
        return false;
    }
    HUMIDITY = (BYTES[0] as u16) << 8 | BYTES[1] as u16;
    TEMPERATURE = (BYTES[2] as u16) << 8 | BYTES[3] as u16;
    true
}

/// Wait for a level, but not much longer than the sensor ever takes.
fn wait_for(high: bool) -> bool {
    for _ in 0..200 {
        if IO0.is_high() == high {
            return true;
        }
        delay_ns(500);
    }
    false
}

fn main() {
    loop {
        host::serve();
    }
}

// What the sensor and the sketch do in the simulation:
// sim: IO0 dht22 21.5 40
// sim: call measure = true
// sim: expect HUMIDITY 400
// sim: expect TEMPERATURE 215
