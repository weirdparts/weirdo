//! Changes the PIOC's program while the main program runs, for Weirdo IDE. It
//! can also watch and set the shared registers, and use the mailbox.
//!
//! The IDE asks over the USB console, whose driver answers here before the
//! program sees the request. Only programs built with `live = true` in
//! `weird.toml` contain this, see `weird_board_config::ch32::tool_symbols`.

use super::sfr;
use weird_link::{Reader, Writer};

const VERSION: u8 = b'1';
/// Words of the program in one request.
const MOST: usize = 12;

/// The PIOC, as the host sees it.
trait Machine {
    /// Whether the main program owns it.
    fn taken(&self) -> bool;
    fn config(&self) -> u8;
    fn set_config(&mut self, value: u8);
    /// `SFR_PORT_IO`.
    fn port(&self) -> u8;
    fn register(&self, index: usize) -> u8;
    fn set_register(&mut self, index: usize, value: u8);
    /// Words of the program memory, while the clock is off.
    fn word(&self, at: usize) -> u16;
    fn set_word(&mut self, at: usize, value: u16);
    fn send(&mut self, byte: u8);
    /// Reading the reply lets the program go on.
    fn receive(&mut self) -> u8;
    /// The program is in reset, or it started: set up the pull-ups.
    fn pull_ups(&mut self, started: bool);
}

const CLOCK: u8 = 1 << sfr::sys::MST_CLK_GATE;
const RESET: u8 = 1 << sfr::sys::MST_RESET;
/// What the host may write, except for the clock and reset.
const KEEP: u8 = 1 << sfr::sys::MST_IO_EN0 | 1 << sfr::sys::MST_IO_EN1 | 1 << sfr::sys::MST_CFG_B4;

/// Whether to start the program after a change. It ran before.
struct Live {
    resume: bool,
}

impl Live {
    /// Answer `body` in `out`, with `n` if the main program does not use the PIOC.
    ///
    /// - `q`: the version, `SFR_SYS_CFG` and `SFR_PORT_IO`.
    /// - `h` and a count of words: a hash of the program's first words. Pauses
    ///   the program for less than a millisecond.
    /// - `l`: stop and reset, to load another program.
    /// - `w`, a place and up to 12 words: write them. Only after `l`.
    /// - `g`: start the program, if it ran before `l`.
    /// - `d` and 0 or 1: half of the shared registers.
    /// - `e`, a register's number and bytes: set them.
    /// - `c` and a byte: send it. Answers `b` if the last one is still there.
    /// - `r`: take the reply. Answers `x` if there is none.
    fn answer(&mut self, pioc: &mut impl Machine, body: &[u8], out: &mut Writer) -> Option<()> {
        let (kind, digits) = body.split_first()?;
        let mut rest = Reader(digits);
        if !pioc.taken() {
            out.bytes(b"n");
            return Some(());
        }
        out.bytes(&[*kind]);
        let config = pioc.config();
        match kind {
            b'q' => {
                out.bytes(&[VERSION]);
                out.digits(config.into(), 2);
                out.digits(pioc.port().into(), 2);
            }
            b'h' => {
                let count = rest.number(3)? as usize;
                if count > super::PROGRAM_WORDS {
                    return None;
                }
                if config & CLOCK != 0 {
                    pioc.set_config(config & KEEP);
                }
                // FNV-1a over the words.
                let hash = (0..count).fold(0x811c_9dc5_u32, |hash, at| {
                    (hash ^ u32::from(pioc.word(at))).wrapping_mul(0x0100_0193)
                });
                if config & CLOCK != 0 {
                    pioc.set_config(config & KEEP | CLOCK);
                }
                out.number(hash);
            }
            b'l' => {
                // The IDE asks again if an answer gets lost.
                self.resume |= config & CLOCK != 0;
                pioc.set_config(config & KEEP | RESET);
                pioc.pull_ups(false);
            }
            b'w' => {
                out.bytes(digits.get(..3)?);
                let from = rest.number(3)? as usize;
                let count = rest.0.len() / 4;
                if config & (CLOCK | RESET) != RESET
                    || !(1..=MOST).contains(&count)
                    || from + count > super::PROGRAM_WORDS
                {
                    return None;
                }
                for at in from..from + count {
                    let word = rest.number(4)? as u16;
                    pioc.set_word(at, word);
                    if pioc.word(at) != word {
                        return None;
                    }
                }
            }
            b'g' => {
                if core::mem::take(&mut self.resume) {
                    pioc.set_config(config & KEEP | CLOCK);
                    pioc.pull_ups(true);
                }
            }
            b'd' => {
                let half = rest.number(1)?;
                out.digits(half, 1);
                if half > 1 {
                    return None;
                }
                for index in 0..16 {
                    out.digits(pioc.register(16 * half as usize + index).into(), 2);
                }
            }
            b'e' => {
                out.bytes(digits.get(..2)?);
                let from = rest.number(2)? as usize;
                let count = rest.0.len() / 2;
                if from + count > sfr::DATA_REGS {
                    return None;
                }
                for index in from..from + count {
                    pioc.set_register(index, rest.number(2)? as u8);
                }
            }
            b'c' => {
                let byte = rest.number(2)? as u8;
                if config & 1 << sfr::sys::DATA_MW_SR != 0 {
                    out.bytes(b"b");
                } else {
                    pioc.send(byte);
                }
            }
            b'r' => {
                if config & 1 << sfr::sys::DATA_SW_MR != 0 {
                    out.digits(pioc.receive().into(), 2);
                } else {
                    out.bytes(b"x");
                }
            }
            _ => return None,
        }
        Some(())
    }
}

#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
mod hardware {
    use super::{
        super::hardware::{is_taken, pull_up, regs, sram, started, sys_cfg},
        *,
    };
    use crate::{pac, tools};
    use core::ptr::addr_of_mut;

    struct Chip;

    impl Machine for Chip {
        fn taken(&self) -> bool {
            is_taken()
        }
        fn config(&self) -> u8 {
            sys_cfg()
        }
        fn set_config(&mut self, value: u8) {
            regs().sys_cfg().write_value(pac::pioc::regs::SysCfg(value));
        }
        fn port(&self) -> u8 {
            regs().port_io().read().0
        }
        fn register(&self, index: usize) -> u8 {
            regs().data_reg(index).read()
        }
        fn set_register(&mut self, index: usize, value: u8) {
            regs().data_reg(index).write_value(value);
        }
        fn word(&self, at: usize) -> u16 {
            // SAFETY: `answer` checks the place, and the PIOC's owner keeps the
            // linker out of its memory.
            unsafe { sram().add(at).read_volatile() }
        }
        fn set_word(&mut self, at: usize, value: u16) {
            // SAFETY: as in `word`.
            unsafe { sram().add(at).write_volatile(value) }
        }
        fn send(&mut self, byte: u8) {
            regs().ctrl_wr().write_value(byte);
        }
        fn receive(&mut self) -> u8 {
            regs().ctrl_rd().read()
        }
        fn pull_ups(&mut self, after: bool) {
            if after { started() } else { pull_up(0) }
        }
    }

    // In a section of its own, so that builds without this drop it.
    #[unsafe(link_section = ".data.weird_live")]
    static mut LIVE: Live = Live { resume: false };

    core::arch::global_asm!(
        r#"
    .section .text.weird_live_request, "ax", @progbits
    .globl weird_live_request
    .type weird_live_request, @function
weird_live_request:
    tail {request}
    .text
"#,
        request = sym request,
    );

    /// The host sent `packet`. Returns whether it was for a tool.
    unsafe extern "C" fn request(packet: *const u8, length: usize) -> bool {
        // SAFETY: the USB driver's packet. It calls with interrupts off.
        unsafe {
            tools::answer(packet, length, b'C', None, |body, out| {
                (*addr_of_mut!(LIVE)).answer(&mut Chip, body, out)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{borrow::ToOwned, format, string::String, vec, vec::Vec};

    struct Fake {
        taken: bool,
        config: u8,
        registers: [u8; 32],
        memory: Vec<u16>,
        sent: Vec<u8>,
        broken: bool,
    }
    impl Machine for Fake {
        fn taken(&self) -> bool {
            self.taken
        }
        fn config(&self) -> u8 {
            self.config
        }
        fn set_config(&mut self, value: u8) {
            self.config = value;
        }
        fn port(&self) -> u8 {
            0x43
        }
        fn register(&self, index: usize) -> u8 {
            self.registers[index]
        }
        fn set_register(&mut self, index: usize, value: u8) {
            self.registers[index] = value;
        }
        fn word(&self, at: usize) -> u16 {
            assert_eq!(self.config & CLOCK, 0);
            self.memory[at]
        }
        fn set_word(&mut self, at: usize, value: u16) {
            self.memory[at] = if self.broken { 0 } else { value };
        }
        fn send(&mut self, byte: u8) {
            self.sent.push(byte);
        }
        fn receive(&mut self) -> u8 {
            self.config &= !(1 << sfr::sys::DATA_SW_MR);
            7
        }
        fn pull_ups(&mut self, started: bool) {
            assert_eq!(started, self.config & CLOCK != 0);
        }
    }

    fn fake() -> (Live, Fake) {
        let fake = Fake {
            taken: true,
            config: 0x0c | CLOCK,
            registers: core::array::from_fn(|n| n as u8),
            memory: vec![0; super::super::PROGRAM_WORDS],
            sent: vec![],
            broken: false,
        };
        (Live { resume: false }, fake)
    }

    fn ask((live, fake): &mut (Live, Fake), body: &str) -> String {
        let mut to = [0; weird_link::LONGEST];
        let packet = format!("\x1b_C{body}\x1b\\");
        let length = weird_link::reply(packet.as_bytes(), &mut to, |body, out| {
            live.answer(fake, body, out)
        });
        let text = core::str::from_utf8(&to[..length]).unwrap();
        text.strip_prefix("\x1b_C")
            .and_then(|text| text.strip_suffix("\x1b\\"))
            .unwrap()
            .to_owned()
    }

    #[test]
    fn replaces_the_program() {
        let mut board = fake();
        assert_eq!(ask(&mut board, "q"), "q10d43");
        // Not while it runs.
        assert_eq!(ask(&mut board, "w0000001"), "?");
        assert_eq!(ask(&mut board, "l"), "l");
        assert_eq!(ask(&mut board, "l"), "l");
        assert_eq!(board.1.config, 0x0c | RESET);
        let words = "000100020003000400050006000700080009000a000b000c";
        assert_eq!(ask(&mut board, &format!("w7f4{words}")), "w7f4");
        assert_eq!(board.1.memory[0x7f4..], (1..=12).collect::<Vec<_>>()[..]);
        for wrong in [
            format!("w7f5{words}"),
            format!("w000{words}000d"),
            "w000".into(),
        ] {
            assert_eq!(ask(&mut board, &wrong), "?");
        }
        assert_eq!(ask(&mut board, "g"), "g");
        assert_eq!(board.1.config, 0x0c | CLOCK);

        // A program that the sketch stopped stays stopped.
        board.1.config = 0x0c;
        ask(&mut board, "l");
        ask(&mut board, "g");
        assert_eq!(board.1.config, 0x0c | RESET);
        board.1.broken = true;
        assert_eq!(ask(&mut board, "w0001234"), "?");
    }

    #[test]
    fn names_the_program_that_runs() {
        let mut board = fake();
        board.1.memory[..2].copy_from_slice(&[0x1234, 0xffff]);
        assert_eq!(ask(&mut board, "h000"), "h811c9dc5");
        assert_eq!(ask(&mut board, "h002"), "hafe51a94");
        assert_eq!(board.1.config, 0x0c | CLOCK);
        assert_eq!(ask(&mut board, "h801"), "?");
        board.1.config = 0x0c | RESET;
        assert_eq!(ask(&mut board, "h002"), "hafe51a94");
        assert_eq!(board.1.config, 0x0c | RESET);
    }

    #[test]
    fn shares_registers_and_the_mailbox() {
        let mut board = fake();
        assert_eq!(ask(&mut board, "d1"), "d1101112131415161718191a1b1c1d1e1f");
        assert_eq!(ask(&mut board, "d2"), "?");
        assert_eq!(ask(&mut board, "e1eabcd"), "e1e");
        assert_eq!(board.1.registers[29..], [29, 0xab, 0xcd]);
        assert_eq!(ask(&mut board, "e1f0102"), "?");
        assert_eq!(ask(&mut board, "c29"), "c");
        assert_eq!(board.1.sent, [0x29]);
        assert_eq!(ask(&mut board, "r"), "rx");
        board.1.config |= 1 << sfr::sys::DATA_MW_SR | 1 << sfr::sys::DATA_SW_MR;
        assert_eq!(ask(&mut board, "c29"), "cb");
        assert_eq!(ask(&mut board, "r"), "r07");
        board.1.taken = false;
        assert_eq!(ask(&mut board, "q"), "n");
    }
}
