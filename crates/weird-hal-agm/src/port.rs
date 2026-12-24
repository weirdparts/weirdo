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

/// A GPIO port whose number the program chooses while it runs.
pub struct AnyPort {
    number: usize,
}

/// The processor's GPIO port `N`, with the methods of [`AnyPort`].
pub struct Port<const N: usize>(AnyPort);

/// GPIO1.
pub type Port1 = Port<1>;
/// GPIO2.
pub type Port2 = Port<2>;
/// GPIO3.
pub type Port3 = Port<3>;

impl<const N: usize> Port<N> {
    /// Take the port, with the bits whose output lanes are routed (bit k of
    /// `lanes` for `ok`, the next bits for the inputs) set as outputs, low.
    ///
    /// # Safety
    /// The loaded fabric image must route those lanes, and no other handle
    /// to this port, and no timer sharing its lanes, may exist.
    pub unsafe fn new(lanes: u32) -> Self {
        // SAFETY: forwarded to the caller.
        Self(unsafe { AnyPort::new(N, lanes) })
    }
}

impl<const N: usize> core::ops::Deref for Port<N> {
    type Target = AnyPort;
    fn deref(&self) -> &AnyPort {
        &self.0
    }
}

impl<const N: usize> core::ops::DerefMut for Port<N> {
    fn deref_mut(&mut self) -> &mut AnyPort {
        &mut self.0
    }
}

impl AnyPort {
    /// # Safety
    /// This port must have been started. Two handles must not be used at the
    /// same time.
    pub const unsafe fn steal(number: usize) -> Self {
        Self { number }
    }

    fn register(&self, offset: usize) -> *mut u32 {
        (0x4001_4000 + 0x1000 * self.number + offset) as *mut u32
    }

    fn modify(&self, offset: usize, mask: u8, set: bool) {
        // SAFETY: a register of this port, owned through its handle.
        unsafe {
            let value = read_volatile(self.register(offset));
            write_volatile(
                self.register(offset),
                if set {
                    value | mask as u32
                } else {
                    value & !(mask as u32)
                },
            );
        }
    }

    /// # Safety
    /// As [`Port::new`], for port `number`, 1 to 3.
    pub unsafe fn new(number: usize, lanes: u32) -> Self {
        let port = Self { number };
        let width = if number == 3 { 4 } else { 8 };
        let outputs = (lanes & ((1 << width) - 1)) as u8;
        // SAFETY: this port's registers and clock enable, owned from here on.
        unsafe {
            write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | 1 << (4 + number));
            write_volatile(port.register(AFSEL), 0);
            write_volatile(port.register(0x3fc), 0);
            write_volatile(port.register(DIR), outputs as u32);
        }
        port
    }

    /// Set the output bits in `mask` to the matching bits of `value`.
    pub fn write(&mut self, mask: u8, value: u8) {
        // SAFETY: the PL061 masked data address writes only the bits in `mask`.
        unsafe { write_volatile(self.register((mask as usize) << 2), value as u32) }
    }

    /// The port's bits: inputs as the pins read, outputs as last written.
    pub fn read(&self) -> u8 {
        // SAFETY: the data register through an all-bits mask.
        unsafe { read_volatile(self.register(0x3fc)) as u8 }
    }

    /// Interrupt on `trigger` for the bits in `mask`.
    pub fn listen(&mut self, mask: u8, trigger: Trigger) {
        self.modify(IE, mask, false);
        self.modify(IS, mask, matches!(trigger, Trigger::High | Trigger::Low));
        self.modify(IBE, mask, trigger == Trigger::Both);
        self.modify(
            IEV,
            mask,
            matches!(trigger, Trigger::Rising | Trigger::High),
        );
        self.clear(mask);
        self.modify(IE, mask, true);
    }

    /// Stop the bits in `mask` from interrupting.
    pub fn unlisten(&mut self, mask: u8) {
        self.modify(IE, mask, false);
    }

    /// The bits whose trigger has occurred, interrupting or not.
    pub fn pending(&self) -> u8 {
        // SAFETY: this port's raw interrupt status.
        unsafe { read_volatile(self.register(RIS)) as u8 }
    }

    /// Clear the edge interrupts of the bits in `mask`. A level stays
    /// pending while it lasts.
    pub fn clear(&mut self, mask: u8) {
        // SAFETY: this port's interrupt clear register.
        unsafe { write_volatile(self.register(IC), mask as u32) }
    }
}
