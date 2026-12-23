//! WS2812/SK6812 ("NeoPixel") output on IO0 with the PIOC bit codec.
//!
//! The host stops the PIOC clock, copies the frame into the PIOC SRAM after
//! the program, restarts the clock and sends [`CMD_SEND`] with the
//! parameters below. See `asm/ws2812.asm`.
use weird_pioc::Program;

/// The assembled program.
pub const PROGRAM: Program<'static> = weird_pioc_macros::pioc!(file = "asm/ws2812.asm");

/// Mailbox command: send the frame described by the data registers.
pub const CMD_SEND: u8 = 1;
/// Reply: frame and latch time done.
pub const REPLY_DONE: u8 = 0;
/// Reply: zero byte count.
pub const REPLY_EMPTY: u8 = 2;
/// Data register: byte count low byte (high byte follows).
pub const REG_COUNT: usize = 0;
/// Data register: codec bit period in clocks.
pub const REG_PERIOD: usize = 2;
/// Data register: first data word address, high bits then low bits.
pub const REG_ADDRESS: usize = 3;
/// Data register: post-frame low time in 64 us units.
pub const REG_LATCH: usize = 5;

/// First SRAM word holding pixel data.
pub const DATA_WORD: u16 = PROGRAM.code.len() as u16;
/// Largest frame in bytes: the SRAM after the program.
pub const CAPACITY: usize = (weird_pioc::PROGRAM_WORDS - DATA_WORD as usize) * 2;

// Room for at least 1266 LEDs.
const _: () = assert!(CAPACITY >= 3800);

/// Codec period register value for a 1.167 us bit (WS2812's 1.25 us +-600 ns),
/// as in WCH's example: 56 clocks at 48 MHz. On hardware the period is the
/// register value in clocks. 0 is a quarter period high (292 ns at 48 MHz)
/// and 1 three quarters (875 ns).
pub const fn period_register(clock_hz: u32) -> u8 {
    let clocks = (clock_hz as u64 * 7 / 6_000_000) as u32;
    if clocks < 4 {
        4
    } else if clocks > 127 {
        127
    } else {
        clocks as u8
    }
}

/// Post-frame low time register value for at least `micros` (WS2812B needs 280 us).
pub const fn latch_register(micros: u32) -> u8 {
    let units = micros.div_ceil(64);
    if units > 255 { 255 } else { units as u8 }
}

/// The data-register block for a frame of `bytes` bytes.
pub const fn parameters(bytes: u16, clock_hz: u32, latch_us: u32) -> [u8; 6] {
    [
        bytes as u8,
        (bytes >> 8) as u8,
        period_register(clock_hz),
        (DATA_WORD >> 8) as u8,
        DATA_WORD as u8,
        latch_register(latch_us),
    ]
}

/// Wire order of one LED: green, red, blue.
pub const fn grb(red: u8, green: u8, blue: u8) -> [u8; 3] {
    [green, red, blue]
}

/// Pack bytes into PIOC SRAM words, low byte first, as the program reads them.
pub fn pack(bytes: &[u8], words: &mut [u16]) {
    for (word, pair) in words.iter_mut().zip(bytes.chunks(2)) {
        *word = u16::from(pair[0]) | u16::from(*pair.get(1).unwrap_or(&0)) << 8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timing_parameters() {
        assert_eq!(period_register(48_000_000), 56);
        assert_eq!(latch_register(300), 5);
        assert_eq!(parameters(300, 48_000_000, 300)[..3], [44, 1, 56]);
        let mut w = [0; 2];
        pack(&[1, 2, 3], &mut w);
        assert_eq!(w, [0x0201, 0x0003]);
    }
}
