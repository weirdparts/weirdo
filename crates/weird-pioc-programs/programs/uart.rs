//! Another serial port: it sends on IO0 and receives on IO1 at the same time.
//! Bytes wait in a queue each way, so your sketch can do something else.
//!
//!     #include "uart.pioc.h"
//!     weird::Pioc pioc;
//!     pioc.begin();
//!     pioc.run(uart::code);
//!     pioc.push(uart::TX, 'A');
//!     uint8_t byte;
//!     if (pioc.pop(uart::RX, byte)) { /* ... */ }

/// Bits in a second, 8000 to 115200.
pub const BAUD: u32 = 115_200;

/// What to send.
pub static TX: Queue<8> = Queue::new();
/// What came in.
pub static RX: Queue<8> = Queue::new();
/// Bytes that had no room in `RX` or no stop bit.
pub static mut LOST: u8 = 0;

/// The timer runs out three times in each bit. It counts each clock, or
/// every eighth for a slow port.
const CLOCKS: u32 = CLOCK_HZ / (BAUD * 3);
const EIGHTH: bool = CLOCKS > 255;
const TICK: u8 = (CLOCKS >> (EIGHTH as u8 * 3)) as u8;
const TIMER: u8 = 1 << sfr::timer::TMR0_ENABLE | 7 - EIGHTH as u8 * 3;

timing! {
    // Everything has to be done before the timer runs out again.
    tick -> done: ..=125 clk;
}

fn main() {
    IO0.set_high();
    IO0.set_output();
    IO1.set_pull_up(true);
    // The pin needs a moment to go up.
    delay_us(50);
    sfr::write(sfr::TMR0_INIT, (256 - TICK as u16) as u8);
    sfr::write(sfr::TIMER_CTRL, TIMER);

    let mut level = true;
    let mut third: u8 = 0;
    // The bits that are left to send, and the ones to receive.
    let mut sends: u8 = 0;
    let mut out: u8 = 0;
    let mut takes: u8 = 0;
    let mut input: u8 = 0;
    // The ticks until the next bit to receive.
    let mut wait: u8 = 0;
    loop {
        let mut last: u8 = 0;
        loop {
            let now = sfr::read(sfr::TMR0_COUNT);
            if now < last {
                break;
            }
            last = now;
        }
        mark!(tick);
        IO0.set(level);

        if third == 0 {
            third = 3;
            if sends != 0 {
                // Ones follow the byte, for the stop bit.
                level = out & 1 != 0;
                out = out >> 1 | 0x80;
                sends -= 1;
            } else if let Some(byte) = TX.pop() {
                level = false;
                out = byte;
                sends = 9;
            }
        }
        third -= 1;

        if takes == 0 {
            if IO1.is_low() {
                // The middle of the first bit is one and a half bits away.
                takes = 9;
                wait = 4;
            }
        } else {
            wait -= 1;
            if wait == 0 {
                wait = 3;
                takes -= 1;
                if takes != 0 {
                    input >>= 1;
                    if IO1.is_high() {
                        input |= 0x80;
                    }
                } else if IO1.is_low() || !RX.push(input) {
                    LOST += 1;
                }
            }
        }
        mark!(done);
    }
}

// What the sketch does in the simulation:
// sim: IO0 uart 115200
// sim: push TX "Hello from the PIOC\r\n"
// sim: expect IO0 "Hello from the PIOC\r\n"
// sim: IO1 uart 115200 "Hi"
// sim: expect RX "Hi"
// sim: expect LOST 0
