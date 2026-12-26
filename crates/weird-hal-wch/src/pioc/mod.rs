//! The PIOC: WCH's 8-bit RISC8B protocol co-processor ("eMCU").
//!
//! The PIOC runs one program of up to 2048 16-bit instructions at the
//! system clock, one instruction per clock (two for jumps). Its program
//! lives in the top 4 KiB of SRAM (0x2000_4000), which the application must
//! not use: board configuration `[pioc]` shrinks the linker's RAM to 16 KiB,
//! and [`Pioc::new`] refuses to start otherwise. It drives two pins: IO0 on
//! PC18 or, remapped, PC7 (LQFP48), and IO1 on PC19. PC18/PC19 are the SWD
//! pads; using them disables SWD until the [`Pioc`] is dropped.
//!
//! The host and the PIOC share 33 data registers and a one-byte mailbox in
//! each direction with handshake flags. The PIOC raises `SB_INT_REQ` (the
//! PIOC interrupt) to signal the host; async waits use that interrupt.
//! In Rust programs, [`Pioc::call`] calls a `#[command]` function and
//! [`Pioc::push`] and [`Pioc::pop`] use a `Queue`.
//!
//! Write programs in a Rust subset with [`#[program]`](program), or in
//! assembly with [`pioc!`](crate::pioc::pioc); both compile with your
//! firmware. Test them on the host with `weird_pioc::sim`, or use the
//! ready-made drivers: [`Ws2812`], [`OneWire`], [`NecTx`] and [`NecRx`].
pub use weird_pioc::{
    Command, Label, PROGRAM_WORDS, Program, Registers, Reply, Shared, SharedValue, ToHost, ToPioc,
    isa, sfr,
};

/// Compile an inline module written in a Rust subset into a PIOC program.
///
/// ```ignore
/// #[weird_hal::pioc::program]
/// mod blink {
///     pub static mut HALF_US: u8 = 100;
///     fn main() -> ! {
///         IO0.set_output();
///         loop {
///             IO0.toggle();
///             delay_us(HALF_US);
///         }
///     }
/// }
/// pioc.run(&blink::PROGRAM)?;
/// pioc.set(blink::HALF_US, 20);
/// ```
///
/// The language is documented in the [PIOC Rust reference](https://docs.weirdware.net/chips/ch32x035/pioc-language/).
pub use weird_pioc_macros::program;

/// Assemble PIOC code at compile time into a [`Program`]; re-exported as
/// [`pioc!`](crate::pioc::pioc). See `weird_pioc_macros` for the input forms.
///
/// ```ignore
/// const BLINK: Program<'static> = weird_hal::pioc::pioc!(
///     "       BS  SFR_PORT_DIR, SB_PORT_DIR0",
///     "loop:  BS  SFR_PORT_IO, SB_PORT_OUT0",
///     "       BC  SFR_PORT_IO, SB_PORT_OUT0",
///     "       JMP loop",
/// );
/// ```
#[macro_export]
#[doc(hidden)]
macro_rules! __weird_pioc_asm {
    ($($source:tt)*) => {
        $crate::pioc::__assemble!(@ $crate::pioc; $($source)*)
    };
}
#[doc(inline)]
pub use crate::__weird_pioc_asm as pioc;
#[doc(hidden)]
pub use weird_pioc_macros::pioc as __assemble;

/// The `smart-leds` driver traits [`Ws2812`] implements.
pub use smart_leds_trait;
/// Ready-made programs and their protocol logic.
pub use weird_pioc_programs as programs;

/// Host address of the PIOC program SRAM.
pub const SRAM_ADDRESS: usize = 0x2000_4000;
/// SRAM shared with the PIOC, in bytes.
pub const SRAM_BYTES: usize = 4096;

/// Pads (port * 32 + pin) and their PIOC roles.
pub const PC7: u8 = 2 * 32 + 7;
/// IO0 without the remap; also SWD SDIO.
pub const PC18: u8 = 2 * 32 + 18;
/// IO1; also SWD SDCK.
pub const PC19: u8 = 2 * 32 + 19;

/// PIOC error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The PIOC is already owned.
    Busy,
    /// The application's RAM or stack reaches the PIOC SRAM; configure `[pioc]`.
    SramNotReserved,
    /// A pin cannot carry that PIOC signal on this package.
    Pin,
    /// A pin needed by this program was not given.
    MissingPin,
    /// The program or data does not fit the 2048-word SRAM.
    TooLarge,
    /// SRAM read back differently at this word.
    Verify(u16),
    /// SRAM access needs the PIOC stopped.
    Running,
    /// The PIOC did not answer in time; it has been reset.
    Timeout,
    /// The programs assume a 48 MHz system clock.
    Clock,
    /// The program answered with an error code.
    Reply(u8),
}

/// The pin configuration: which IO0 route, and whether SWD is given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    /// IO0 is used.
    pub io0: bool,
    /// IO1 is used.
    pub io1: bool,
    /// IO0 is PC7 (AFIO PCFR1 bit 23).
    pub remap: bool,
    /// PC18 or PC19 is used, so SWD must be disabled.
    pub swd: bool,
}

/// Check pads for IO0 (PC18 or PC7) and IO1 (PC19). PC7 is bonded only on LQFP48.
pub fn route(io0: Option<u8>, io1: Option<u8>, lqfp48: bool) -> Result<Route, Error> {
    let remap = match io0 {
        None => false,
        Some(PC18) => false,
        Some(PC7) if lqfp48 => true,
        Some(_) => return Err(Error::Pin),
    };
    if io1.is_some_and(|p| p != PC19) {
        return Err(Error::Pin);
    }
    Ok(Route {
        io0: io0.is_some(),
        io1: io1.is_some(),
        remap,
        swd: io0 == Some(PC18) || io1.is_some(),
    })
}

impl Route {
    /// `SFR_SYS_CFG` IO enable bits for the owned pins.
    pub fn io_enable(self) -> u8 {
        u8::from(self.io0) << sfr::sys::MST_IO_EN0 | u8::from(self.io1) << sfr::sys::MST_IO_EN1
    }
}

/// Spin budget (at least one CPU clock each) covering `clocks` PIOC clocks
/// with a wide margin.
#[cfg_attr(not(all(target_arch = "riscv32", feature = "x035")), allow(dead_code))]
pub(crate) fn budget(clocks: u64) -> u64 {
    clocks.saturating_mul(2).saturating_add(100_000)
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware;
#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;
#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod drivers;
#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use drivers::*;
#[cfg(any(test, all(target_arch = "riscv32", feature = "x035", feature = "usb")))]
mod live;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routes_follow_the_package_and_swd_pads() {
        let r = route(Some(PC7), None, true).unwrap();
        assert!(r.remap && !r.swd && r.io_enable() == 0b0100);
        assert_eq!(route(Some(PC7), None, false), Err(Error::Pin));
        let r = route(Some(PC18), Some(PC19), false).unwrap();
        assert!(!r.remap && r.swd && r.io_enable() == 0b1100);
        let r = route(Some(PC7), Some(PC19), true).unwrap();
        assert!(r.remap && r.swd);
        assert_eq!(route(Some(PC19), None, true), Err(Error::Pin));
        assert_eq!(route(None, Some(PC18), true), Err(Error::Pin));
        assert_eq!(route(None, None, true).unwrap().io_enable(), 0);
        assert!(budget(u64::MAX) == u64::MAX);
    }
}
