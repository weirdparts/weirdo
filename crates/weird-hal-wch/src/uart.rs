//! Interrupt-buffered USART1–USART4, 8N1, selected at run time.
//!
//! Each controller uses one of its AFIO routes with both TX and RX on GPIO the
//! caller owns. Received bytes go into a 64-byte ring from the USART interrupt,
//! so input survives a busy main loop. This module defines the USART1–USART4
//! interrupt handlers; do not also bind them with upstream async drivers.

/// RX ring capacity per controller.
pub const RX_BUFFER: usize = 64;

/// (TX pad, RX pad, AFIO remap) routes of USARTn, as port * 32 + pin. Routes
/// over the USB (PC16/PC17) and SWD (PC18/PC19) pads are not offered, and a
/// remap that repeats a pin pair is listed once.
pub fn routes(index: u8) -> &'static [(u8, u8, u8)] {
    match index {
        1 => &[(42, 43, 0), (10, 11, 1), (7, 34, 3)], // PB10/PB11, PA10/PA11, PA7/PB2
        2 => &[(2, 3, 0), (20, 19, 1), (15, 16, 2), (64, 65, 3)], // PA2/PA3, PA20/PA19, PA15/PA16, PC0/PC1
        3 => &[(35, 36, 0)],                                      // PB3/PB4
        4 => &[(32, 33, 0), (5, 9, 1), (41, 10, 3)],              // PB0/PB1, PA5/PA9, PB9/PA10
        _ => &[],
    }
}

/// AFIO remap of USARTn on (TX, RX).
pub fn route(index: u8, tx: u8, rx: u8) -> Option<u8> {
    routes(index)
        .iter()
        .find(|r| (r.0, r.1) == (tx, rx))
        .map(|r| r.2)
}

/// BRR value for 16x oversampling, if the rate is within the divider's range.
pub fn brr(clock_hz: u32, baud: u32) -> Option<u16> {
    let value = clock_hz.checked_add(baud / 2)?.checked_div(baud)?;
    (16..=0xffff).contains(&value).then_some(value as u16)
}

/// Open error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Baud rate outside the divider range.
    Baud,
    /// The pads are not a route of this controller.
    Route,
}

/// A framing, noise, parity or overrun error, or a full RX ring, lost input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiveError;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::{Error, RX_BUFFER, ReceiveError, brr, route};
    use crate::pac::{self, usart::Usart};
    use ch32_hal::{
        Peri,
        interrupt::typelevel::{Interrupt, USART1, USART2, USART3, USART4},
        peripherals,
    };
    use core::cell::RefCell;
    use critical_section::Mutex;

    struct Ring {
        bytes: [u8; RX_BUFFER],
        head: u8,
        len: u8,
        error: bool,
    }
    static RINGS: [Mutex<RefCell<Ring>>; 4] = [const {
        Mutex::new(RefCell::new(Ring {
            bytes: [0; RX_BUFFER],
            head: 0,
            len: 0,
            error: false,
        }))
    }; 4];

    fn regs(index: u8) -> Usart {
        match index {
            1 => pac::USART1,
            2 => pac::USART2,
            3 => pac::USART3,
            _ => pac::USART4,
        }
    }
    fn interrupt(index: u8, enable: bool) {
        macro_rules! set {
            ($irq:ty) => {
                if enable {
                    <$irq>::unpend();
                    // The ring is initialized and owned by this module.
                    unsafe { <$irq>::enable() }
                } else {
                    <$irq>::disable()
                }
            };
        }
        match index {
            1 => set!(USART1),
            2 => set!(USART2),
            3 => set!(USART3),
            _ => set!(USART4),
        }
    }
    /// Reset the controller and set its clock. USART1 is APB2 bit 14;
    /// USART2–4 are APB1 bits 17–19, for both enable and reset registers.
    fn clock(index: u8, on: bool) {
        let rcc = pac::RCC;
        let set = |bits: &mut u32, bit: u32, value: bool| {
            *bits = if value { *bits | bit } else { *bits & !bit }
        };
        if index == 1 {
            let bit = 1 << 14;
            rcc.apb2prstr().modify(|w| set(&mut w.0, bit, true));
            rcc.apb2prstr().modify(|w| set(&mut w.0, bit, false));
            rcc.apb2pcenr().modify(|w| set(&mut w.0, bit, on));
        } else {
            let bit = 1 << (15 + u32::from(index));
            rcc.apb1prstr().modify(|w| set(&mut w.0, bit, true));
            rcc.apb1prstr().modify(|w| set(&mut w.0, bit, false));
            rcc.apb1pcenr().modify(|w| set(&mut w.0, bit, on));
        }
    }

    /// An unused USART controller.
    pub struct Controller(u8);
    macro_rules! controller {
        ($($p:ident = $n:literal),*) => {$(
            impl From<Peri<'static, peripherals::$p>> for Controller {
                fn from(_: Peri<'static, peripherals::$p>) -> Self {
                    Self($n)
                }
            }
        )*};
    }
    controller!(USART1 = 1, USART2 = 2, USART3 = 3, USART4 = 4);
    impl Controller {
        /// USART number, 1..=4.
        pub fn index(&self) -> u8 {
            self.0
        }
        /// Configure the route's pads and start 8N1 at `baud`. The caller must
        /// own the TX and RX pads.
        pub fn open(self, tx: u8, rx: u8, baud: u32) -> Result<Uart, (Self, Error)> {
            let Some(remap) = route(self.0, tx, rx) else {
                return Err((self, Error::Route));
            };
            let Some(divider) = brr(ch32_hal::rcc::clocks().hclk.0, baud) else {
                return Err((self, Error::Baud));
            };
            let index = self.0;
            critical_section::with(|cs| {
                let mut ring = RINGS[usize::from(index - 1)].borrow_ref_mut(cs);
                (ring.head, ring.len, ring.error) = (0, 0, false);
                clock(index, true);
                pac::RCC.apb2pcenr().modify(|w| w.set_afioen(true));
                pac::AFIO.pcfr1().modify(|w| match index {
                    1 => w.set_usart1_rm(remap),
                    2 => w.set_usart2_rm(remap),
                    3 => w.set_usart3_rm(remap),
                    _ => w.set_usart4_rm(remap),
                });
            });
            crate::pad::pull_up(rx, true);
            crate::pad::configure(rx, crate::pad::INPUT_PULL);
            crate::pad::configure(tx, crate::pad::AF_PUSH_PULL);
            let r = regs(index);
            r.brr().write(|w| w.0 = u32::from(divider));
            r.ctlr1().write(|w| {
                w.set_ue(true);
                w.set_te(true);
                w.set_re(true);
                w.set_rxneie(true);
            });
            interrupt(index, true);
            Ok(Uart(index))
        }
    }

    /// A running UART.
    pub struct Uart(u8);
    impl Uart {
        /// Next received byte. A framing, noise, parity or overrun error is
        /// reported once, after the bytes buffered before it.
        pub fn read(&mut self) -> Result<Option<u8>, ReceiveError> {
            critical_section::with(|cs| {
                let mut ring = RINGS[usize::from(self.0 - 1)].borrow_ref_mut(cs);
                if ring.len == 0 {
                    if ring.error {
                        ring.error = false;
                        return Err(ReceiveError);
                    }
                    return Ok(None);
                }
                let byte = ring.bytes[usize::from(ring.head)];
                ring.head = (ring.head + 1) % RX_BUFFER as u8;
                ring.len -= 1;
                Ok(Some(byte))
            })
        }
        /// Queue one byte if the transmit register is empty.
        pub fn write(&mut self, byte: u8) -> bool {
            let r = regs(self.0);
            if !r.statr().read().txe() {
                return false;
            }
            r.datar().write(|w| w.set_dr(byte.into()));
            true
        }
        /// Whether the last stop bit has left the pin.
        pub fn idle(&self) -> bool {
            regs(self.0).statr().read().tc()
        }
        /// Stop the controller and its interrupt, discarding buffered input.
        /// Pads stay configured until the caller changes them.
        pub fn close(self) -> Controller {
            interrupt(self.0, false);
            regs(self.0).ctlr1().write(|w| w.0 = 0);
            clock(self.0, false);
            Controller(self.0)
        }
    }

    fn on_irq(index: u8) {
        let r = regs(index);
        critical_section::with(|cs| {
            let mut ring = RINGS[usize::from(index - 1)].borrow_ref_mut(cs);
            loop {
                let status = r.statr().read();
                if !status.rxne() && !status.ore() {
                    break;
                }
                // Reading DATAR after STATR clears RXNE and the error flags.
                let byte = r.datar().read().dr() as u8;
                // A damaged byte is dropped; an overrun lost an earlier one.
                let damaged = status.fe() || status.ne() || status.pe();
                if damaged || status.ore() {
                    ring.error = true;
                }
                if damaged || !status.rxne() {
                    continue;
                }
                if usize::from(ring.len) == RX_BUFFER {
                    ring.error = true;
                } else {
                    let at = (usize::from(ring.head) + usize::from(ring.len)) % RX_BUFFER;
                    ring.bytes[at] = byte;
                    ring.len += 1;
                }
            }
        });
    }
    #[ch32_hal::interrupt]
    fn USART1() {
        on_irq(1)
    }
    #[ch32_hal::interrupt]
    fn USART2() {
        on_irq(2)
    }
    #[ch32_hal::interrupt]
    fn USART3() {
        on_irq(3)
    }
    #[ch32_hal::interrupt]
    fn USART4() {
        on_irq(4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_pair_tx_and_rx_with_their_remap() {
        assert_eq!(route(2, 2, 3), Some(0));
        assert_eq!(route(2, 15, 16), Some(2));
        assert_eq!(route(4, 5, 9), Some(1));
        assert_eq!(route(2, 3, 2), None);
        assert_eq!(route(0, 2, 3), None);
        assert_eq!(route(5, 2, 3), None);
        // USB and SWD pads never appear.
        for index in 1..=4 {
            for &(tx, rx, _) in routes(index) {
                assert!(!(80..=83).contains(&tx) && !(80..=83).contains(&rx));
            }
        }
    }

    #[test]
    fn baud_divider_bounds() {
        assert_eq!(brr(48_000_000, 115_200), Some(417));
        assert_eq!(brr(48_000_000, 3_000_000), Some(16));
        assert_eq!(brr(48_000_000, 4_000_000), None);
        assert_eq!(brr(48_000_000, 700), None);
        assert_eq!(brr(48_000_000, 0), None);
    }
}
