//! CRC0, the processor's CRC unit.
//!
//! The polynomial, initial value and width are set once; bytes written then
//! update the running value. [`Crc::crc32`] gives the common CRC-32 (zip,
//! Ethernet).

use core::ptr::{read_volatile, write_volatile};

const AHB_ENABLE: *mut u32 = 0x0300_0070 as *mut u32;
const AHB_CRC0: u32 = 1 << 2;

const BASE: usize = 0x4100_2000;
const DR: *mut u32 = BASE as *mut u32;
const DR8: *mut u8 = BASE as *mut u8;
const CR: *mut u32 = (BASE + 0x8) as *mut u32;
const INIT: *mut u32 = (BASE + 0x10) as *mut u32;
const POL: *mut u32 = (BASE + 0x14) as *mut u32;

const CR_RESET: u32 = 1;
const CR_REVERSE_IN_BYTE: u32 = 1 << 5;
const CR_REVERSE_OUT: u32 = 1 << 7;

/// Polynomial width.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Width {
    /// 32 bits.
    Bits32 = 0,
    /// 16 bits.
    Bits16 = 1,
    /// 8 bits.
    Bits8 = 2,
    /// 7 bits.
    Bits7 = 3,
}

/// CRC0, taken from [`crate::Peripherals`].
pub struct Crc {
    initial: u32,
}

impl Crc {
    pub(crate) const fn new() -> Self {
        Self { initial: 0 }
    }

    /// Select the polynomial (without its top bit), its width and the
    /// starting value, and start over. `reflect` reverses the bits of each
    /// input byte and of the result. A reset puts `INIT` back to all ones,
    /// so the starting value is written after it.
    pub fn configure(&mut self, polynomial: u32, width: Width, initial: u32, reflect: bool) {
        let reverse = if reflect {
            CR_REVERSE_IN_BYTE | CR_REVERSE_OUT
        } else {
            0
        };
        // SAFETY: fixed registers of this part, owned through this handle.
        unsafe {
            write_volatile(AHB_ENABLE, read_volatile(AHB_ENABLE) | AHB_CRC0);
            write_volatile(POL, polynomial);
            write_volatile(CR, (width as u32) << 3 | reverse | CR_RESET);
            write_volatile(INIT, initial);
        }
        self.initial = initial;
    }

    /// Start over from the initial value.
    pub fn reset(&mut self) {
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(CR, read_volatile(CR) | CR_RESET);
            write_volatile(INIT, self.initial);
        }
    }

    /// Add `data` to the running value.
    pub fn write(&mut self, data: &[u8]) {
        for &byte in data {
            // SAFETY: registers owned through this handle.
            unsafe { write_volatile(DR8, byte) }
        }
    }

    /// The running value.
    pub fn value(&self) -> u32 {
        // SAFETY: registers owned through this handle.
        unsafe { read_volatile(DR) }
    }

    /// CRC-32 of `data` as zip and Ethernet compute it.
    pub fn crc32(&mut self, data: &[u8]) -> u32 {
        // DR retains the previous result until the first byte is written.
        // An absent FPGA image has the standard empty CRC-32 of zero.
        if data.is_empty() {
            return 0;
        }
        self.configure(0x04c1_1db7, Width::Bits32, 0xffff_ffff, true);
        self.write(data);
        !self.value()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_crc_does_not_read_a_stale_hardware_result() {
        assert_eq!(Crc::new().crc32(&[]), 0);
    }
}
