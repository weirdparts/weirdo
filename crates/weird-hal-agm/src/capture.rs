//! Lets the IDE record the circuit's signals over the program's own serial
//! port. Its requests are application strings (ECMA-48 APC) of one USB packet,
//! which this driver answers before the program sees them. They only reach the
//! registers of the `weird_capture` core.

const OPEN: &[u8] = b"\x1b_W";
const CLOSE: &[u8] = b"\x1b\\";
const BUS: usize = 0x6000_0000;
const SPAN: usize = 0x100;
const SLOTS: usize = 8;
/// High half of the core's status register.
const ID: u32 = 0xca97;
const ADDRESS: usize = 4;
/// Samples in one answer, eight digits each.
const MOST: u32 = 6;

/// Whether a packet from the host is a request.
pub(crate) fn is_request(packet: &[u8]) -> bool {
    packet.starts_with(OPEN) && packet.ends_with(CLOSE)
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn number(&mut self, digits: usize) -> Option<u32> {
        let (text, rest) = self.0.split_at_checked(digits)?;
        self.0 = rest;
        text.iter().try_fold(0, |value, digit| {
            Some(value << 4 | char::from(*digit).to_digit(16)?)
        })
    }
}

struct Writer<'a> {
    to: &'a mut [u8],
    at: usize,
}

impl Writer<'_> {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            if let Some(to) = self.to.get_mut(self.at) {
                *to = *byte;
                self.at += 1;
            }
        }
    }
    fn number(&mut self, value: u32) {
        for shift in (0..32).step_by(4).rev() {
            self.bytes(&[b"0123456789abcdef"[(value >> shift & 15) as usize]]);
        }
    }
}

/// The registers of the capture core.
pub(crate) trait Registers {
    fn read(&mut self, register: usize) -> u32;
    fn write(&mut self, register: usize, value: u32);
}

/// Answer `request` in `reply` and return its length.
///
/// - `r` and a register, in one digit: its value.
/// - `w`, a register and eight digits: write it.
/// - `s`, a sample's address in three digits and a count: the samples from there.
///
/// The answer starts with the request, without the digits to write. `?` stands
/// for a request that isn't one of these, and `n` says that the circuit records
/// nothing.
pub(crate) fn answer(
    request: &[u8],
    registers: Option<&mut dyn Registers>,
    reply: &mut [u8],
) -> usize {
    let body = &request[OPEN.len()..request.len() - CLOSE.len()];
    let mut out = Writer { to: reply, at: 0 };
    out.bytes(OPEN);
    let start = out.at;
    if let Some(registers) = registers {
        if respond(body, registers, &mut out).is_none() {
            out.at = start;
            out.bytes(b"?");
        }
    } else {
        out.bytes(b"n");
    }
    out.bytes(CLOSE);
    out.at
}

fn respond(body: &[u8], registers: &mut dyn Registers, out: &mut Writer) -> Option<()> {
    let (kind, digits) = body.split_first()?;
    let mut rest = Reader(digits);
    let echo = if *kind == b's' { 5 } else { 2 };
    out.bytes(body.get(..echo)?);
    match kind {
        b'r' => {
            let register = rest.number(1)? as usize & 7;
            out.number(registers.read(register));
        }
        b'w' => {
            let register = rest.number(1)? as usize & 7;
            registers.write(register, rest.number(8)?);
        }
        b's' => {
            let from = rest.number(3)?;
            for at in from..from + rest.number(1)?.min(MOST) {
                registers.write(ADDRESS, at);
                out.number(registers.read(ADDRESS));
            }
        }
        _ => return None,
    }
    Some(())
}

struct Core(*mut u32);

impl Core {
    /// The circuit's capture core. An unused slot reads as 0.
    ///
    /// # Safety
    /// The loaded circuit must have cores on the processor's bus.
    unsafe fn find() -> Option<Self> {
        (0..SLOTS)
            .map(|slot| (BUS + slot * SPAN) as *mut u32)
            // SAFETY: forwarded to the caller. Reading a core changes nothing.
            .find(|base| unsafe { base.read_volatile() } >> 16 == ID)
            .map(Self)
    }
}

impl Registers for Core {
    fn read(&mut self, register: usize) -> u32 {
        // SAFETY: one of the capture core's eight registers.
        unsafe { self.0.add(register).read_volatile() }
    }
    fn write(&mut self, register: usize, value: u32) {
        // SAFETY: as above; nothing else in the program uses this core.
        unsafe { self.0.add(register).write_volatile(value) }
    }
}

/// [`answer`] with the loaded circuit.
///
/// # Safety
/// As for [`Core::find`].
pub(crate) unsafe fn answer_from_circuit(request: &[u8], reply: &mut [u8]) -> usize {
    // SAFETY: forwarded to the caller.
    let mut core = unsafe { Core::find() };
    let registers = core.as_mut().map(|core| core as &mut dyn Registers);
    answer(request, registers, reply)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{borrow::ToOwned, format};

    #[derive(Default)]
    struct Fake([u32; 8]);
    impl Registers for Fake {
        fn read(&mut self, register: usize) -> u32 {
            if register == ADDRESS {
                return self.0[ADDRESS] * 0x11;
            }
            self.0[register]
        }
        fn write(&mut self, register: usize, value: u32) {
            self.0[register] = value;
        }
    }

    #[test]
    fn requests_read_and_write_the_recorder() {
        let mut core = Fake::default();
        let mut ask = |body: &str| {
            let request = format!("\x1b_W{body}\x1b\\");
            assert!(is_request(request.as_bytes()));
            let mut reply = [0; 63];
            let length = answer(request.as_bytes(), Some(&mut core), &mut reply);
            let reply = core::str::from_utf8(&reply[..length]).unwrap();
            assert!(is_request(reply.as_bytes()));
            reply[3..length - 2].to_owned()
        };
        assert_eq!(ask("w10000beef"), "w1");
        assert_eq!(ask("r1"), "r10000beef");
        assert_eq!(ask("s0fe2"), "s0fe2000010de000010ef");
        // The most that is asked for still fits one packet.
        assert_eq!(ask("s000f").len(), 5 + 8 * MOST as usize);
        for wrong in ["", "x", "r", "rz", "w1beef", "s0"] {
            assert_eq!(ask(wrong), "?");
        }
        let mut reply = [0; 63];
        let length = answer(b"\x1b_Wr0\x1b\\", None, &mut reply);
        assert_eq!(&reply[..length], b"\x1b_Wn\x1b\\");
        for text in ["", "\x1b_W", "\x1b[A", "hello\x1b\\", "\x1b_Wr0"] {
            assert!(!is_request(text.as_bytes()));
        }
    }
}
