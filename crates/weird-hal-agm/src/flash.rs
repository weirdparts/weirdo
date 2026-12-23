//! The internal flash at run time: erase, program, and identify it.
//!
//! The flash is 256 KiB from [`BASE`], erased in 4 KiB sectors to all ones and
//! programmed a word at a time. A program booted from flash keeps its code and
//! its fabric image there, so erase only sectors it does not use. The routines
//! that start a flash operation and wait for it run from SRAM. Mask interrupts
//! while busy so a USB or other interrupt cannot fetch the trap entry from flash.

use core::ptr::{read_volatile, write_volatile};

/// Where the flash is mapped.
pub const BASE: u32 = 0x8000_0000;
/// Erase unit in bytes.
pub const SECTOR: u32 = 0x1000;

const KEYR: *mut u32 = 0x4000_1004 as *mut u32;
const SR: *mut u32 = 0x4000_100c as *mut u32;
const CR: *mut u32 = 0x4000_1010 as *mut u32;
const AR: *mut u32 = 0x4000_1014 as *mut u32;
const READ_CTRL: *mut u32 = 0x4000_102c as *mut u32;
const READ_DATA: *const u32 = 0x4000_1030 as *const u32;
const CLK_CNTL: *const u32 = 0x0300_000c as *const u32;

const SR_BSY: u32 = 1;
const SR_PGERR: u32 = 1 << 2;
const SR_WRPRTERR: u32 = 1 << 4;
const CR_PG: u32 = 1;
const CR_SER: u32 = 1 << 1;
const CR_STRT: u32 = 1 << 6;
const CR_LOCK: u32 = 1 << 7;
const CR_READ: u32 = 1 << 14;
const KEY1: u32 = 0x4567_0123;
const KEY2: u32 = 0xcdef_89ab;

/// A flash operation the controller refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The address is outside the flash, or not aligned.
    Address,
    /// Programming failed: the word was not erased.
    Program,
    /// The sector is write-protected.
    Protected,
}

/// The flash controller, taken from [`crate::Peripherals`].
pub struct Flash {
    _private: (),
}

/// Start the operation set up in CR and wait for it. The controller must not
/// be fetching code when it starts, so this runs from SRAM after an idle of
/// 256 cycles per step of the flash clock divider, as AGM's SDK does.
#[cfg_attr(target_arch = "riscv32", unsafe(link_section = ".data.flash_start"))]
#[inline(never)]
fn start_and_wait(extra: u32) {
    // SAFETY: the flash controller's registers; no flash is read meanwhile.
    unsafe {
        let divider = (read_volatile(CLK_CNTL) >> 8) & 0xf;
        for _ in 0..divider * 256 {
            core::hint::spin_loop();
        }
        write_volatile(CR, read_volatile(CR) | CR_STRT | extra);
        while read_volatile(SR) & SR_BSY != 0 {}
    }
}

/// Program one word and wait, from SRAM.
#[cfg_attr(target_arch = "riscv32", unsafe(link_section = ".data.flash_program"))]
#[inline(never)]
fn program_word(address: u32, value: u32) {
    // SAFETY: the caller has unlocked the controller and checked the address.
    unsafe {
        write_volatile(CR, read_volatile(CR) | CR_PG);
        write_volatile(address as *mut u32, value);
        while read_volatile(SR) & SR_BSY != 0 {}
        write_volatile(CR, read_volatile(CR) & !CR_PG);
    }
}

/// A read command to the flash device. The controller ignores control
/// writes while locked, so it is unlocked for the command and locked after.
fn raw_read(command: u32, bytes: u32, dummy: u32, address: Option<u32>) -> u32 {
    // SAFETY: the documented key sequence and a read-only command to the flash device.
    unsafe {
        let locked = read_volatile(CR) & CR_LOCK != 0;
        if locked {
            write_volatile(KEYR, KEY1);
            write_volatile(KEYR, KEY2);
        }
        if let Some(address) = address {
            write_volatile(AR, address);
        }
        write_volatile(
            READ_CTRL,
            command | bytes << 8 | dummy << 16 | u32::from(address.is_some()) << 31,
        );
        write_volatile(CR, read_volatile(CR) | CR_READ);
        crate::irq::critical(|| start_and_wait(0));
        write_volatile(CR, read_volatile(CR) & !CR_READ);
        let value = read_volatile(READ_DATA);
        if locked {
            write_volatile(CR, read_volatile(CR) | CR_LOCK);
        }
        value
    }
}

impl Flash {
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }

    fn unlock(&mut self) {
        // SAFETY: the documented key sequence.
        unsafe {
            if read_volatile(CR) & CR_LOCK != 0 {
                write_volatile(KEYR, KEY1);
                write_volatile(KEYR, KEY2);
            }
        }
    }

    fn lock(&mut self) {
        // SAFETY: sets the lock bit.
        unsafe { write_volatile(CR, read_volatile(CR) | CR_LOCK) }
    }

    fn status(&self) -> Result<(), Error> {
        // SAFETY: reads and clears the error flags.
        let sr = unsafe { read_volatile(SR) };
        unsafe { write_volatile(SR, sr & (SR_PGERR | SR_WRPRTERR)) };
        if sr & SR_WRPRTERR != 0 {
            Err(Error::Protected)
        } else if sr & SR_PGERR != 0 {
            Err(Error::Program)
        } else {
            Ok(())
        }
    }

    /// Erase the 4 KiB sector holding `address`.
    pub fn erase_sector(&mut self, address: u32) -> Result<(), Error> {
        if !(BASE..BASE + self.capacity()).contains(&address) {
            return Err(Error::Address);
        }
        self.unlock();
        // SAFETY: the controller's address and control registers.
        unsafe {
            write_volatile(AR, address);
            write_volatile(CR, read_volatile(CR) | CR_SER);
        }
        crate::irq::critical(|| start_and_wait(0));
        // SAFETY: as above.
        unsafe { write_volatile(CR, read_volatile(CR) & !CR_SER) };
        let result = self.status();
        self.lock();
        result
    }

    /// Program `words` from `address`, which must be word aligned and erased.
    pub fn program(&mut self, address: u32, words: &[u32]) -> Result<(), Error> {
        let end = address as u64 + 4 * words.len() as u64;
        if !address.is_multiple_of(4) || address < BASE || end > (BASE + self.capacity()) as u64 {
            return Err(Error::Address);
        }
        self.unlock();
        let mut result = Ok(());
        for (index, &word) in words.iter().enumerate() {
            crate::irq::critical(|| program_word(address + 4 * index as u32, word));
            result = self.status();
            if result.is_err() {
                break;
            }
        }
        self.lock();
        result
    }

    /// The flash device's 128-bit unique ID.
    pub fn unique_id(&self) -> [u32; 4] {
        // Each read returns the last four bytes of the ID read so far.
        core::array::from_fn(|n| raw_read(0x4b, 4 * (n as u32 + 1), 4, None))
    }

    /// The flash size in bytes, from the device's own description.
    pub fn capacity(&self) -> u32 {
        let bits = raw_read(0x5a, 4, 1, Some(0x34));
        (bits.wrapping_add(1)) / 8
    }

    /// The flash device's JEDEC manufacturer byte.
    pub fn manufacturer(&self) -> u8 {
        raw_read(0x9f, 1, 0, None) as u8
    }
}
