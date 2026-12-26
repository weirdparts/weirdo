//! A square wave on both pins of the PIOC, the chip's second processor.
//! Select Simulate to watch it without a board.
//!
//! In your sketch, start it like this:
//!
//!     #include "wave.pioc.h"
//!     weird::Pioc pioc;
//!     pioc.begin();
//!     pioc.run(wave::code);
//!     pioc.set(wave::HALF_US, 100);

/// Half a period, in microseconds. The sketch can change it at any time.
pub static mut HALF_US: u16 = 500;
/// Finished periods.
pub static mut PERIODS: u16 = 0;

fn main() -> ! {
    IO0.set_output();
    IO1.set_output();
    IO1.set_high();
    loop {
        IO0.toggle();
        IO1.toggle();
        // Both ways take the same time, so both halves are equally long.
        #[equal_time]
        if IO0.is_low() {
            PERIODS += 1;
        }
        delay_us(HALF_US);
    }
}

// What the sketch does in the simulation:
// sim: set HALF_US 500
// sim: wait 2ms
// sim: set HALF_US 250
// sim: wait 1ms
// sim: set HALF_US 100
// sim: wait 1ms
