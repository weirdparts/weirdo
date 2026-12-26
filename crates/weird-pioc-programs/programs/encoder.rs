//! Follows a rotary encoder with its A on IO0 and B on IO1. It doesn't miss a
//! step while your sketch is busy.
//!
//!     #include "encoder.pioc.h"
//!     weird::Pioc pioc;
//!     pioc.begin();
//!     pioc.run(encoder::code);
//!     int16_t steps = pioc.call(encoder::position());

static mut POSITION: u16 = 0;
/// Times that both pins changed at once, which is too fast to follow.
pub static mut MISSED: u8 = 0;

timing! {
    // The encoder has to stay at each step for at least this long.
    look -> look: ..=1500 ns;
}

/// The steps so far. Most encoders have four of them for each click.
#[command]
fn position() -> u16 {
    POSITION
}

/// Count on from here.
#[command]
fn set_position(to: u16) {
    POSITION = to;
}

/// Which of the four places of a cycle the encoder is at.
#[inline]
fn place() -> u8 {
    // Read both pins at once.
    let pins = sfr::read(sfr::PORT_IO);
    let mut place = 0;
    if pins & 1 << sfr::io::IN1 != 0 {
        place = 3;
    }
    if pins & 1 << sfr::io::IN0 != 0 {
        place ^= 1;
    }
    place
}

fn main() {
    IO0.set_pull_up(true);
    IO1.set_pull_up(true);
    // The pins need a moment to go up.
    delay_us(50);
    let mut before = place();
    loop {
        mark!(look);
        let now = place();
        let moved = now - before & 3;
        before = now;
        if moved == 1 {
            POSITION += 1;
        } else if moved == 3 {
            POSITION -= 1;
        } else if moved == 2 {
            MISSED += 1;
        }
        host::poll();
    }
}

// What the encoder and the sketch do in the simulation:
// sim: IO0 low
// sim: IO1 low
// sim: wait 100us
// sim: turn 12 20us
// sim: call position = 12
// sim: turn -20 5us
// sim: call position = 65528
// sim: call set_position(100)
// sim: turn 4 2us
// sim: call position = 104
// sim: expect MISSED 0
