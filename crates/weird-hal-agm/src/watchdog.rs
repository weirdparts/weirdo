//! WATCHDOG0, the processor's programmable watchdog.
//!
//! The counter runs from the system clock and counts down from its load
//! value. The first time it reaches zero it raises its interrupt and reloads;
//! the second time, with the interrupt still raised, it resets the chip. A
//! feed clears the interrupt and reloads the counter.

use core::ptr::{read_volatile, write_volatile};

const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;
const APB_WATCHDOG0: u32 = 1 << 1;

const BASE: usize = 0x4001_1000;
const LOAD: *mut u32 = BASE as *mut u32;
const VALUE: *const u32 = (BASE + 0x4) as *const u32;
const CONTROL: *mut u32 = (BASE + 0x8) as *mut u32;
const INTCLR: *mut u32 = (BASE + 0xc) as *mut u32;
const LOCK: *mut u32 = (BASE + 0xc00) as *mut u32;

const UNLOCK: u32 = 0x1acc_e551;
const INTEN: u32 = 1;
const RESEN: u32 = 1 << 1;

/// WATCHDOG0, taken from [`crate::Peripherals`].
pub struct Watchdog {
    _private: (),
}

impl Watchdog {
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }

    /// Start the watchdog so the chip resets if no feed comes within
    /// `timeout_ms`. `clock_hz` is the current system clock.
    pub fn start(&mut self, clock_hz: u32, timeout_ms: u32) {
        let ticks = (clock_hz as u64 * timeout_ms as u64 / 2000).clamp(1, u32::MAX as u64) as u32;
        // SAFETY: fixed registers of this part, owned through this handle.
        unsafe {
            write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | APB_WATCHDOG0);
            write_volatile(LOCK, UNLOCK);
            write_volatile(CONTROL, 0);
            write_volatile(LOAD, ticks);
            write_volatile(INTCLR, 1);
            write_volatile(CONTROL, INTEN | RESEN);
            write_volatile(LOCK, 0);
        }
    }

    /// Restart the timeout.
    pub fn feed(&mut self) {
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(LOCK, UNLOCK);
            write_volatile(INTCLR, 1);
            write_volatile(LOCK, 0);
        }
    }

    /// Stop the watchdog.
    pub fn stop(&mut self) {
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(LOCK, UNLOCK);
            write_volatile(CONTROL, 0);
            write_volatile(LOCK, 0);
        }
    }

    /// Ticks left before the counter next reaches zero.
    pub fn remaining(&self) -> u32 {
        // SAFETY: a read-only register owned through this handle.
        unsafe { read_volatile(VALUE) }
    }
}
