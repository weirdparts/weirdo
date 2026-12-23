//! TIMER0 and TIMER1, the processor's two dual countdown timers (ARM SP804).
//!
//! Each block has two 32-bit counters that count down on the peripheral bus
//! clock, optionally divided by 16 or 256, and flag when they reach zero.
//! Counters 0 and 1 are TIMER0's, 2 and 3 TIMER1's; both counters of a block
//! share its interrupt source ([`crate::irq::TIMER0`], [`crate::irq::TIMER1`]).
//! They need no pins.

use core::ptr::{read_volatile, write_volatile};

const APB_RESET: *mut u32 = 0x0300_0040 as *mut u32;
const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;

const LOAD: usize = 0x00;
const VALUE: usize = 0x04;
const CONTROL: usize = 0x08;
const CLEAR: usize = 0x0c;
const RAW: usize = 0x10;

const ONE_SHOT: u32 = 1;
const BITS_32: u32 = 1 << 1;
const INTERRUPT: u32 = 1 << 5;
const PERIODIC: u32 = 1 << 6;
const ENABLE: u32 = 1 << 7;

/// The bus clock divider in front of a counter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prescale {
    /// Every clock.
    By1 = 0,
    /// Every 16th clock.
    By16 = 1,
    /// Every 256th clock.
    By256 = 2,
}

/// What a counter does when it reaches zero.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Reload and count again.
    Periodic,
    /// Stop.
    OneShot,
}

/// Countdown counter `N`, 0 to 3.
pub struct Countdown<const N: usize> {
    _private: (),
}

impl<const N: usize> Countdown<N> {
    const BASE: usize = 0x4001_e000 + 0x1000 * (N / 2) + 0x20 * (N % 2);

    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }

    fn register(offset: usize) -> *mut u32 {
        (Self::BASE + offset) as *mut u32
    }

    /// Count `ticks` prescaled bus clocks (1 or more), flagging at zero, and
    /// with `interrupt` raise the block's interrupt then too.
    pub fn start(&mut self, ticks: u32, prescale: Prescale, mode: Mode, interrupt: bool) {
        let block = 1 << (14 + N / 2);
        // SAFETY: this counter's registers and its block's enable and reset
        // bits, owned through this handle; the other counter of a block is
        // unaffected by its sibling's registers.
        unsafe {
            if read_volatile(APB_ENABLE) & block == 0 {
                write_volatile(APB_RESET, read_volatile(APB_RESET) | block);
                write_volatile(APB_RESET, read_volatile(APB_RESET) & !block);
                write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | block);
            }
            write_volatile(Self::register(CONTROL), 0);
            write_volatile(Self::register(CLEAR), 1);
            write_volatile(Self::register(LOAD), ticks.max(1));
            write_volatile(
                Self::register(CONTROL),
                ENABLE
                    | BITS_32
                    | (prescale as u32) << 2
                    | match mode {
                        Mode::Periodic => PERIODIC,
                        Mode::OneShot => ONE_SHOT,
                    }
                    | if interrupt { INTERRUPT } else { 0 },
            );
        }
    }

    /// Stop counting.
    pub fn stop(&mut self) {
        // SAFETY: this counter's control register.
        unsafe { write_volatile(Self::register(CONTROL), 0) }
    }

    /// The count left.
    pub fn value(&self) -> u32 {
        // SAFETY: this counter's value register.
        unsafe { read_volatile(Self::register(VALUE)) }
    }

    /// Whether the counter has reached zero since the flag was last cleared.
    pub fn expired(&self) -> bool {
        // SAFETY: this counter's raw status register.
        unsafe { read_volatile(Self::register(RAW)) & 1 != 0 }
    }

    /// Clear the zero flag and, with it, the interrupt.
    pub fn clear(&mut self) {
        // SAFETY: this counter's interrupt clear register.
        unsafe { write_volatile(Self::register(CLEAR), 1) }
    }
}
