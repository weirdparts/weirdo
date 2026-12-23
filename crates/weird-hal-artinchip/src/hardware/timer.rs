//! The D12x core counter, clocked at 4 MHz independently of the CPU PLL.

use super::mmio;
use crate::timing::{Counter, read_counter};

pub(crate) struct CoreTimer;
impl Counter for CoreTimer {
    fn high(&self) -> u32 {
        mmio::read(mmio::MTIME + 4)
    }
    fn low(&self) -> u32 {
        mmio::read(mmio::MTIME)
    }
}

/// Counter ticks per second with the standard D12x oscillator configuration.
pub const TICK_HZ: u32 = 4_000_000;

/// Read the 64-bit counter coherently across a low-word rollover.
pub fn now() -> u64 {
    read_counter(&CoreTimer)
}

/// Busy-wait for a short hardware setup delay.
pub fn delay_us(us: u32) {
    let start = now();
    // Add one tick because the first read can be just before a tick boundary.
    let ticks = u64::from(us) * 4 + u64::from(us != 0);
    while now().wrapping_sub(start) < ticks {
        core::hint::spin_loop();
    }
}

#[cfg(feature = "rt")]
pub(crate) fn set_compare(at: u64) {
    // Temporarily place the comparator far in the future to avoid a torn write.
    mmio::write(mmio::MTIMECMP + 4, u32::MAX);
    mmio::write(mmio::MTIMECMP, at as u32);
    mmio::write(mmio::MTIMECMP + 4, (at >> 32) as u32);
    mmio::fence();
}

/// Blocking `embedded-hal` delay backed by the core counter.
pub struct Delay;
impl embedded_hal::delay::DelayNs for Delay {
    fn delay_ns(&mut self, ns: u32) {
        let start = now();
        let ticks = u64::from(ns).div_ceil(250) + u64::from(ns != 0);
        while now().wrapping_sub(start) < ticks {
            core::hint::spin_loop();
        }
    }
    fn delay_us(&mut self, us: u32) {
        delay_us(us);
    }
    fn delay_ms(&mut self, ms: u32) {
        let start = now();
        let ticks = u64::from(ms) * 4_000 + u64::from(ms != 0);
        while now().wrapping_sub(start) < ticks {
            core::hint::spin_loop();
        }
    }
}
