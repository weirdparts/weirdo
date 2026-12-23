//! NEC infrared transmit and receive programs and frame logic.
//!
//! Frames are four bytes, sent LSB first: address, inverted address (or
//! the high byte of an extended 16-bit address), command, inverted command.
//!
//! [`TX_PROGRAM`] and [`RX_PROGRAM`] are assembly; [`tx`] is the same
//! transmitter written in Rust with `#[program]`.
use weird_pioc::Program;

/// Transmitter on IO0 (38 kHz carrier during marks).
pub const TX_PROGRAM: Program<'static> = weird_pioc_macros::pioc!(file = "asm/nec_tx.asm");
/// Receiver on IO0 for an active-low demodulating module.
pub const RX_PROGRAM: Program<'static> = weird_pioc_macros::pioc!(file = "asm/nec_rx.asm");

/// The transmitter of [`TX_PROGRAM`] written in Rust with `#[program]`: the
/// same protocol, registers and timing, so either can be loaded.
#[weird_pioc_macros::program]
pub mod tx {
    /// The four frame bytes in send order (`SFR_DATA_REG0..3`), written by
    /// the host before [`CMD_FRAME`].
    #[reg(0)]
    pub static FRAME: [u8; 4] = [0; 4];

    /// Transmit the frame in [`FRAME`].
    pub const CMD_FRAME: u8 = 1;
    /// Transmit a repeat code.
    pub const CMD_REPEAT: u8 = 2;

    /// Timer 0 reload: clock / 8, toggling every 79 counts, 37.97 kHz at 48 MHz.
    const CARRIER_INIT: u8 = (256 - 79) as u8;
    /// Timer mode, clock / 8, output to IO0.
    const CARRIER_ON: u8 = 1 << sfr::timer::TMR0_ENABLE | 1 << sfr::timer::TMR0_OUT_EN | 0b100;
    /// One NEC unit, 562.5 us, in clocks.
    const UNIT: u32 = CLOCK_HZ / 16_000 * 9;

    fn main() -> ! {
        IO0.set_low();
        IO0.set_output();
        sfr::write(sfr::TMR0_INIT, CARRIER_INIT);
        loop {
            let answer = match host::recv() {
                CMD_FRAME => {
                    mark(16); // 9 ms leader
                    space(8); // 4.5 ms
                    for i in 0..4 {
                        let mut byte = FRAME[i];
                        for _ in 0..8 {
                            // LSB first: a 1 is a long space.
                            mark(1);
                            space(if byte & 1 != 0 { 3 } else { 1 });
                            byte >>= 1;
                        }
                    }
                    mark(1);
                    0
                }
                CMD_REPEAT => {
                    mark(16);
                    space(4); // 2.25 ms
                    mark(1);
                    0
                }
                _ => 1,
            };
            host::reply(answer);
        }
    }

    /// Carrier for `units` of 562.5 us.
    fn mark(units: u8) {
        sfr::write(sfr::TMR0_COUNT, CARRIER_INIT);
        sfr::write(sfr::TIMER_CTRL, CARRIER_ON);
        space(units);
        sfr::write(sfr::TIMER_CTRL, 0);
    }

    /// Silence (or the running carrier) for `units` of 562.5 us.
    fn space(units: u8) {
        for _ in 0..units {
            // Each pass of the loop adds 3 clocks.
            delay_cycles(UNIT - 3);
        }
    }
}

/// Transmit the frame in `REG0..3`.
pub const CMD_FRAME: u8 = 1;
/// Transmit a repeat code.
pub const CMD_REPEAT: u8 = 2;
/// Receiver reply: a frame is in `REG0..3`.
pub const REPLY_FRAME: u8 = 0;
/// Receiver reply: a repeat code.
pub const REPLY_REPEAT: u8 = 1;
/// Receiver data register counting unread answers that were overwritten.
pub const REG_OVERRUNS: usize = 4;

/// A decoded NEC message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    /// 8-bit address, or a 16-bit extended address.
    pub address: u16,
    /// Command byte.
    pub command: u8,
}

/// Frame bytes in send order. Addresses above 255 use extended NEC.
pub const fn encode(address: u16, command: u8) -> [u8; 4] {
    let (low, high) = if address > 0xff {
        (address as u8, (address >> 8) as u8)
    } else {
        (address as u8, !(address as u8))
    };
    [low, high, command, !command]
}

/// Decode frame bytes; `None` if the command check byte is wrong.
pub const fn decode(bytes: [u8; 4]) -> Option<Command> {
    if bytes[2] != !bytes[3] {
        return None;
    }
    let address = if bytes[1] == !bytes[0] {
        bytes[0] as u16
    } else {
        bytes[0] as u16 | (bytes[1] as u16) << 8
    };
    Some(Command {
        address,
        command: bytes[2],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_and_extended_frames_round_trip() {
        assert_eq!(encode(0x04, 0x08), [0x04, 0xfb, 0x08, 0xf7]);
        assert_eq!(
            decode(encode(0x04, 0x08)),
            Some(Command {
                address: 4,
                command: 8
            })
        );
        assert_eq!(
            decode(encode(0x1234, 0x55)),
            Some(Command {
                address: 0x1234,
                command: 0x55
            })
        );
        assert_eq!(decode([1, 0xfe, 2, 2]), None);
    }
}
