//! Requests of Weirdo IDE that a program answers over its own serial port.
//!
//! A request is one application string (ECMA-48 APC) in one USB packet, such as
//! `ESC _ W r0 ESC \`. The USB driver answers it before the program sees it. The
//! letter says whom it is for: the recorder in a circuit (`W`), the recorder of
//! pins (`P`) or the debugger (`D`).
#![no_std]

pub mod debug;

/// Define `weird_debug_entry`, the trap entry of a program with the debugger.
/// It saves a [`debug::Frame`] and calls `fn(&mut Frame, mcause, mtval)`.
#[macro_export]
macro_rules! debug_entry {
    ($trap:path) => {
        core::arch::global_asm!(
            r#"
    .section .text.weird_debug_entry, "ax", @progbits
    .globl weird_debug_entry
    .type weird_debug_entry, @function
    .align 2
weird_debug_entry:
    addi sp, sp, -144
    sw x1, 4(sp)
    .irp n, 3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    sw x\n, 4*\n(sp)
    .endr
    addi t0, sp, 144
    sw t0, 8(sp)
    csrr t0, mepc
    sw t0, 128(sp)
    csrr t0, mstatus
    sw t0, 132(sp)
    mv a0, sp
    csrr a1, mcause
    csrr a2, mtval
    call {trap}
    lw t0, 128(sp)
    csrw mepc, t0
    lw t0, 132(sp)
    csrw mstatus, t0
    lw x1, 4(sp)
    .irp n, 3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    lw x\n, 4*\n(sp)
    .endr
    addi sp, sp, 144
    mret
    .text
"#,
            trap = sym $trap,
        );
    };
}

const OPEN: &[u8] = b"\x1b_";
const CLOSE: &[u8] = b"\x1b\\";
/// The longest answer. A full packet would need an empty one after it.
pub const LONGEST: usize = 63;

/// Whom a packet from the host is for, if it is a request.
#[inline(always)]
pub fn request(packet: &[u8]) -> Option<u8> {
    let body = packet.strip_prefix(OPEN)?.strip_suffix(CLOSE)?;
    body.first().copied()
}

/// Write what `respond` answers to the body of `request`, or `?`, and return
/// its length.
pub fn reply(
    request: &[u8],
    reply: &mut [u8],
    respond: impl FnOnce(&[u8], &mut Writer) -> Option<()>,
) -> usize {
    let (open, body) = request[..request.len() - CLOSE.len()].split_at(OPEN.len() + 1);
    let mut out = Writer { to: reply, at: 0 };
    out.bytes(open);
    let start = out.at;
    if respond(body, &mut out).is_none() {
        out.at = start;
        out.bytes(b"?");
    }
    out.bytes(CLOSE);
    out.at
}

/// Reads numbers of a fixed count of hexadecimal digits.
pub struct Reader<'a>(pub &'a [u8]);

impl Reader<'_> {
    /// The next `digits` digits.
    pub fn number(&mut self, digits: usize) -> Option<u32> {
        let (text, rest) = self.0.split_at_checked(digits)?;
        self.0 = rest;
        text.iter().try_fold(0, |value, digit| {
            Some(value << 4 | char::from(*digit).to_digit(16)?)
        })
    }
}

/// Fills an answer, and drops what does not fit.
pub struct Writer<'a> {
    to: &'a mut [u8],
    at: usize,
}

impl Writer<'_> {
    /// Append `bytes`.
    pub fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            if let Some(to) = self.to.get_mut(self.at) {
                *to = *byte;
                self.at += 1;
            }
        }
    }
    /// Append `value` in eight digits.
    pub fn number(&mut self, value: u32) {
        self.digits(value, 8);
    }
    /// Append the lowest `count` digits of `value`.
    pub fn digits(&mut self, value: u32, count: usize) {
        for shift in (0..4 * count).step_by(4).rev() {
            self.bytes(&[b"0123456789abcdef"[(value >> shift & 15) as usize]]);
        }
    }
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_only_requests() {
        assert_eq!(request(b"\x1b_Wr0\x1b\\"), Some(b'W'));
        for text in [
            "",
            "\x1b_W",
            "\x1b[A",
            "hello\x1b\\",
            "\x1b_Wr0",
            "\x1b_\x1b\\",
        ] {
            assert_eq!(request(text.as_bytes()), None);
        }
        let ask = |text: &[u8], to: &mut [u8]| {
            reply(text, to, |body, out| {
                let value = Reader(body.strip_prefix(b"r")?).number(2)?;
                out.bytes(b"r");
                out.digits(value + 1, 2);
                Some(())
            })
        };
        let mut to = [0; LONGEST];
        let length = ask(b"\x1b_Pr0f\x1b\\", &mut to);
        assert_eq!(&to[..length], b"\x1b_Pr10\x1b\\");
        let length = ask(b"\x1b_Prx\x1b\\", &mut to);
        assert_eq!(&to[..length], b"\x1b_P?\x1b\\");
    }
}
