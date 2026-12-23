//! D12x watchdog, traced to Luban-Lite 77fbe30d (CMU v12, watchdog v10).
//! D12x user manual v1.7.4, section 11.2.1 specifies OSC24M / 750 = 32000 Hz.
//! Timeout accuracy follows the source oscillator; it is not a precision timer.
use super::{mmio, timer};
use crate::calculations::{WATCHDOG_HZ, watchdog_ticks};
const BASE: usize = 0x1900_0000;
const OP: usize = BASE + 0xe8;
const CLOCK: usize = 0x020c;

/// Exclusive watchdog register owner, acquired through `Peripherals`.
pub struct Instance {
    _private: (),
}
impl Instance {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }
    /// Start or reconfigure the watchdog. Dropping its owner does not stop it.
    /// Feeding must continue across application/VM soft resets.
    pub fn start(self, timeout_ms: u32) -> Result<Watchdog, (Self, Error)> {
        let Some(ticks) = watchdog_ticks(timeout_ms) else {
            return Err((self, Error::InvalidTimeout));
        };
        configure(ticks);
        if mmio::read(BASE + 0x48) != ticks || mmio::read(BASE) & 1 == 0 {
            return Err((self, Error::ConfigurationRejected));
        }
        Ok(Watchdog { instance: self })
    }
}
/// Watchdog setup error. Rejected setup returns ownership for inspection/retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Timeout is outside the supported 1..=60000 millisecond interval.
    InvalidTimeout,
    /// Read-back did not match the requested running configuration.
    ConfigurationRejected,
}
/// A running watchdog. There is deliberately no automatic feed or Drop disable.
pub struct Watchdog {
    instance: Instance,
}
impl Watchdog {
    /// Restart the expiry interval using the protected feed command pair.
    pub fn feed(&mut self) {
        feed();
    }
    /// Return register ownership without stopping the running watchdog.
    pub fn into_instance(self) -> Instance {
        self.instance
    }
}
fn feed() {
    critical_section::with(|_| {
        mmio::write(OP, 0xa1c5_5555);
        mmio::write(OP, 0xa1ca_aaaa);
        mmio::fence();
    });
}
fn configure(ticks: u32) {
    mmio::enable_clock(CLOCK, true);
    critical_section::with(|_| {
        mmio::write(OP, 0xa1c9_9999); // unlock protected configuration
        mmio::write(OP, 0xa1c6_6666);
        mmio::write(BASE, 0);
        mmio::write(BASE + 8, 0); // no IRQ; expiry requests reset
        mmio::write(BASE + 0x40, 0); // feed allowed throughout the interval
        mmio::write(BASE + 0x44, ticks);
        mmio::write(BASE + 0x48, ticks);
        mmio::write(OP, 0xa1c5_a5a0); // select configuration bank zero
        mmio::write(OP, 0xa1ca_5a50);
        mmio::write(OP, 0xa1c5_5555);
        mmio::write(OP, 0xa1ca_aaaa);
        mmio::write(BASE, 3); // run, including while a debugger pauses the CPU
        mmio::fence();
    });
}
/// Request a whole-chip reset via the watchdog, without returning to user code.
/// Pending filesystem writes must be flushed by the caller first.
pub fn reset() -> ! {
    // No ownership is returned: the whole machine, including all other owners,
    // is about to be reset. Disable interrupts so callbacks cannot feed it.
    critical_section::with(|_| {
        configure(WATCHDOG_HZ / 1000); // one millisecond
        loop {
            timer::delay_us(1000);
        }
    })
}
/// Read the WRI reset flags without acknowledging/clearing them.
/// Bits 0/1 are power-on, 8 reset pin, 9 debug, 10 watchdog, 11 thermal.
pub fn reset_flags() -> u32 {
    mmio::read(0x1900_f000)
}
