//! The independent watchdog, in the backup domain.
//!
//! A 12-bit counter counts down from 4095 on the internal low-speed
//! oscillator (LSI) through a divider of 2 to 256, and resets the chip when it
//! reaches zero. A feed reloads it. Its register is in the backup domain;
//! the reset it causes turns it off.

use core::ptr::read_volatile;

use crate::rtc::{Timeout, settled, write};

const IWDG: *mut u16 = 0x4000_0034 as *mut u16;
const ENABLE: u16 = 1 << 8;
const DIVIDER: u16 = 7;
const FEED: u16 = 0xa << 12;
const RESET_CONTROL: *const u32 = 0x0300_0004 as *const u32;
const RESET_BY_IWDG: u32 = 1 << 29;

/// The LSI rate the timeout is computed from, as measured on the board
/// (the datasheet gives 40 kHz).
pub const LSI_HZ: u32 = 57_000;

/// The independent watchdog, taken from [`crate::Peripherals`].
pub struct Iwdg {
    _private: (),
}

impl Iwdg {
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }

    /// Start the watchdog with the shortest timeout of at least `timeout_ms`
    /// (up to about 18 s), and return that timeout in milliseconds.
    pub fn start(&mut self, timeout_ms: u32) -> Result<u32, Timeout> {
        let mut divider = 0;
        while divider < 7 && Self::timeout_ms(divider) < timeout_ms {
            divider += 1;
        }
        let base = self.register()? & !(DIVIDER | ENABLE | FEED);
        write(IWDG, base | divider)?;
        write(IWDG, base | divider | ENABLE)?;
        self.feed()?;
        Ok(Self::timeout_ms(divider))
    }

    /// Reload the counter.
    pub fn feed(&mut self) -> Result<(), Timeout> {
        write(IWDG, (self.register()? & !FEED) | FEED)
    }

    /// Stop the watchdog.
    pub fn stop(&mut self) -> Result<(), Timeout> {
        write(IWDG, self.register()? & !(ENABLE | FEED))
    }

    /// Whether the watchdog is running.
    pub fn is_running(&self) -> bool {
        self.register().is_ok_and(|value| value & ENABLE != 0)
    }

    /// Whether the last reset came from this watchdog.
    pub fn caused_reset() -> bool {
        // SAFETY: a read-only use of a fixed register of this part.
        unsafe { read_volatile(RESET_CONTROL) & RESET_BY_IWDG != 0 }
    }

    fn timeout_ms(divider: u16) -> u32 {
        4096 * (2 << divider) / (LSI_HZ / 1000)
    }

    /// The register once the backup domain has taken the last write; read
    /// any sooner, it still shows the value before it.
    fn register(&self) -> Result<u16, Timeout> {
        settled()?;
        // SAFETY: a fixed register of this part, owned through this handle.
        Ok(unsafe { read_volatile(IWDG) })
    }
}
