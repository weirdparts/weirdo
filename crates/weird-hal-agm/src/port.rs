//! GPIO1 to GPIO3, the processor's own GPIO ports (ARM PL061), on pins.
//!
//! A `gpio1` to `gpio3` core in the project's fabric carries chosen bits of a
//! port to and from pins: an output bit k drives pin `ok`, and pin `ik` feeds
//! an input bit k. A bit is one or the other. Each port can interrupt on edges or levels of its
//! inputs, through PLIC source [`crate::irq::GPIO0`] + N.

use core::ptr::{read_volatile, write_volatile};

const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;

const DIR: usize = 0x400;
const IS: usize = 0x404;
const IBE: usize = 0x408;
const IEV: usize = 0x40c;
const IE: usize = 0x410;
const RIS: usize = 0x414;
const IC: usize = 0x41c;
const AFSEL: usize = 0x420;

/// What raises a pin's interrupt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trigger {
    /// A low-to-high edge.
    Rising,
    /// A high-to-low edge.
    Falling,
    /// Either edge.
    Both,
    /// The input being high.
    High,
    /// The input being low.
    Low,
}

/// The processor's GPIO port `N`.
pub struct Port<const N: usize> {
    _private: (),
}

/// GPIO1.
pub type Port1 = Port<1>;
/// GPIO2.
pub type Port2 = Port<2>;
/// GPIO3.
pub type Port3 = Port<3>;

impl<const N: usize> Port<N> {
    const BASE: usize = 0x4001_4000 + 0x1000 * N;

    fn register(offset: usize) -> *mut u32 {
        (Self::BASE + offset) as *mut u32
    }

    fn modify(offset: usize, mask: u8, set: bool) {
        // SAFETY: a register of this port, owned through its handle.
        unsafe {
            let value = read_volatile(Self::register(offset));
            write_volatile(
                Self::register(offset),
                if set {
                    value | mask as u32
                } else {
                    value & !(mask as u32)
                },
            );
        }
    }

    /// Take the port, with the bits whose output lanes are routed (bit k of
    /// `lanes` for `ok`, the next bits for the inputs) set as outputs, low.
    ///
    /// # Safety
    /// The loaded fabric image must route those lanes, and no other handle
    /// to this port, and no timer sharing its lanes, may exist.
    pub unsafe fn new(lanes: u32) -> Self {
        let width = if N == 3 { 4 } else { 8 };
        let outputs = (lanes & ((1 << width) - 1)) as u8;
        // SAFETY: this port's registers and clock enable, owned from here on.
        unsafe {
            write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | 1 << (4 + N));
            write_volatile(Self::register(AFSEL), 0);
            write_volatile(Self::register(0x3fc), 0);
            write_volatile(Self::register(DIR), outputs as u32);
        }
        Self { _private: () }
    }

    /// Set the output bits in `mask` to the matching bits of `value`.
    pub fn write(&mut self, mask: u8, value: u8) {
        // SAFETY: the PL061 masked data address writes only the bits in `mask`.
        unsafe { write_volatile(Self::register((mask as usize) << 2), value as u32) }
    }

    /// The port's bits: inputs as the pins read, outputs as last written.
    pub fn read(&self) -> u8 {
        // SAFETY: the data register through an all-bits mask.
        unsafe { read_volatile(Self::register(0x3fc)) as u8 }
    }

    /// Interrupt on `trigger` for the bits in `mask`.
    pub fn listen(&mut self, mask: u8, trigger: Trigger) {
        Self::modify(IE, mask, false);
        Self::modify(IS, mask, matches!(trigger, Trigger::High | Trigger::Low));
        Self::modify(IBE, mask, trigger == Trigger::Both);
        Self::modify(
            IEV,
            mask,
            matches!(trigger, Trigger::Rising | Trigger::High),
        );
        self.clear(mask);
        Self::modify(IE, mask, true);
    }

    /// Stop the bits in `mask` from interrupting.
    pub fn unlisten(&mut self, mask: u8) {
        Self::modify(IE, mask, false);
    }

    /// The bits whose trigger has occurred, interrupting or not.
    pub fn pending(&self) -> u8 {
        // SAFETY: this port's raw interrupt status.
        unsafe { read_volatile(Self::register(RIS)) as u8 }
    }

    /// Clear the edge interrupts of the bits in `mask`. A level stays
    /// pending while it lasts.
    pub fn clear(&mut self, mask: u8) {
        // SAFETY: this port's interrupt clear register.
        unsafe { write_volatile(Self::register(IC), mask as u32) }
    }
}
