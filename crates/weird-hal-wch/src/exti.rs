//! Edge-interrupt callbacks on EXTI lines 0–23.
//!
//! Line n serves pin n of one port at a time; lines 16–23 carry PA16–PA23 on
//! LQFP48. A single handler, installed with [`set_handler`], receives the line
//! number from interrupt context with interrupts masked. This module defines
//! the EXTI7_0, EXTI15_8 and EXTI25_16 interrupt handlers, so it cannot be
//! combined with upstream's async `exti` feature.

/// Number of GPIO EXTI lines.
pub const LINES: usize = 24;

/// Listen error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Pin numbers above 23 have no line.
    NoLine,
    /// Another port's pin already uses this line.
    Busy,
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::Error;
    use super::LINES;
    use crate::pac;
    use ch32_hal::interrupt::typelevel::{EXTI7_0, EXTI15_8, EXTI25_16, Interrupt};
    use core::cell::Cell;
    use critical_section::Mutex;

    type Handler = Option<fn(u8)>;
    static HANDLER: Mutex<Cell<Handler>> = Mutex::new(Cell::new(None));

    /// Set the global interrupt enable (GINTENR), returning the previous state.
    /// USB service and 1200-baud ROM entry stop while interrupts are disabled.
    pub fn set_interrupts(enabled: bool) -> bool {
        let previous = qingke::register::gintenr::set_disable() & 0x8 != 0;
        if enabled {
            // Restores the state the startup code established.
            unsafe { qingke::register::gintenr::set_enable() }
        }
        previous
    }

    /// Install the dispatch function for every line.
    pub fn set_handler(handler: fn(u8)) {
        critical_section::with(|cs| HANDLER.borrow(cs).set(Some(handler)));
    }

    /// EXTICR register index and field shift for a line.
    fn field(line: usize) -> (usize, usize) {
        (line / 16, line % 16 * 2)
    }

    /// Route `pad` (port * 32 + pin) to its line and enable the selected edges.
    /// The caller owns the pad and configures it as an input.
    pub fn listen(pad: u8, rising: bool, falling: bool) -> Result<(), Error> {
        let (port, line) = (u32::from(pad / 32), usize::from(pad % 32));
        if line >= LINES {
            return Err(Error::NoLine);
        }
        let bit = 1 << line;
        let (register, shift) = field(line);
        critical_section::with(|_| {
            let exti = pac::EXTI;
            let routed = pac::AFIO.exticr(register).read().0 >> shift & 3;
            if exti.intenr().read().0 & bit != 0 && routed != port {
                return Err(Error::Busy);
            }
            pac::RCC.apb2pcenr().modify(|w| w.set_afioen(true));
            pac::AFIO
                .exticr(register)
                .modify(|w| w.0 = w.0 & !(3 << shift) | port << shift);
            exti.rtenr()
                .modify(|w| w.0 = if rising { w.0 | bit } else { w.0 & !bit });
            exti.ftenr()
                .modify(|w| w.0 = if falling { w.0 | bit } else { w.0 & !bit });
            exti.intfr().write(|w| w.0 = bit);
            exti.intenr().modify(|w| w.0 |= bit);
            if line < 8 {
                EXTI7_0::unpend();
                unsafe { EXTI7_0::enable() }
            } else if line < 16 {
                EXTI15_8::unpend();
                unsafe { EXTI15_8::enable() }
            } else {
                EXTI25_16::unpend();
                unsafe { EXTI25_16::enable() }
            }
            Ok(())
        })
    }

    /// Stop the line if `pad` currently owns it.
    pub fn unlisten(pad: u8) {
        let (port, line) = (u32::from(pad / 32), usize::from(pad % 32));
        if line >= LINES {
            return;
        }
        let (register, shift) = field(line);
        critical_section::with(|_| {
            if pac::AFIO.exticr(register).read().0 >> shift & 3 == port {
                let bit = !(1 << line);
                let exti = pac::EXTI;
                exti.intenr().modify(|w| w.0 &= bit);
                exti.rtenr().modify(|w| w.0 &= bit);
                exti.ftenr().modify(|w| w.0 &= bit);
            }
        });
    }

    fn dispatch(mask: u32) {
        let exti = pac::EXTI;
        let pending = exti.intfr().read().0 & exti.intenr().read().0 & mask;
        exti.intfr().write(|w| w.0 = pending);
        // Callbacks run masked even where QingKe interrupt nesting is enabled.
        critical_section::with(|cs| {
            if let Some(handler) = HANDLER.borrow(cs).get() {
                for line in 0..LINES as u8 {
                    if pending & 1 << line != 0 {
                        handler(line);
                    }
                }
            }
        });
    }
    #[ch32_hal::interrupt]
    fn EXTI7_0() {
        dispatch(0x00ff)
    }
    #[ch32_hal::interrupt]
    fn EXTI15_8() {
        dispatch(0xff00)
    }
    #[ch32_hal::interrupt]
    fn EXTI25_16() {
        dispatch(0x00ff_0000)
    }
}
