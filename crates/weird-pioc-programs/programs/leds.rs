//! A light that runs along a strip of WS2812 LEDs on IO0. The PIOC makes the
//! colors itself, so your sketch only says what it should look like.
//!
//!     #include "leds.pioc.h"
//!     weird::Pioc pioc;
//!     pioc.begin();
//!     pioc.run(leds::code);
//!     pioc.call(leds::color(255, 80, 0));
//!     pioc.set(leds::STEP_MS, 30);

/// How many LEDs the strip has.
pub static COUNT: u8 = 8;
/// How long the light stays at each LED.
pub static STEP_MS: u8 = 50;

static mut RED: u8 = 0;
static mut GREEN: u8 = 40;
static mut BLUE: u8 = 255;

timing! {
    // A 0 and a 1. The pause between two bytes can be longer than between bits,
    // but after a long one the strip shows its colors.
    IO0 high: 250..=380 ns, 650..=950 ns;
    IO0 low: 300 ns..=5 us, 280 us..;
}

/// Shine in this color.
#[command]
fn color(red: u8, green: u8, blue: u8) {
    RED = red;
    GREEN = green;
    BLUE = blue;
}

fn send(byte: u8) {
    let mut rest = byte;
    for _ in 0..8 {
        IO0.set_high();
        delay_ns(270);
        IO0.set(rest & 0x80 != 0);
        delay_ns(400);
        IO0.set_low();
        rest <<= 1;
        delay_ns(200);
    }
}

fn main() {
    IO0.set_low();
    IO0.set_output();
    let mut head: u8 = 0;
    loop {
        for led in 0..COUNT {
            if led == head {
                send(GREEN);
                send(RED);
                send(BLUE);
            } else if led + 1 == head {
                send(GREEN >> 3);
                send(RED >> 3);
                send(BLUE >> 3);
            } else {
                for _ in 0..3 {
                    send(0);
                }
            }
        }
        head += 1;
        if head > COUNT {
            head = 0;
        }
        // The strip shows its new colors after a pause.
        delay_us(300);
        for _ in 0..STEP_MS {
            delay_ms(1);
            host::poll();
        }
    }
}

// What the sketch does in the simulation:
// sim: IO0 leds 8
// sim: set STEP_MS 1
// sim: expect IO0 #0028ff #000000
// sim: expect IO0 #00051f #0028ff #000000
// sim: call color(255, 80, 0)
// sim: wait 4ms
