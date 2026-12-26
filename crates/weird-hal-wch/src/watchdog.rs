//! Independent watchdog (IWDG) and system reset.
//!
//! The X035 metapac has no IWDG block; registers follow WCH's `ch32x035.h`
//! (IWDG at 0x4000_3000: CTLR, PSCR, RLDR, STATR) and `ch32x035_iwdg.c`.
//! IWDG counts the internal LSI oscillator, so timeouts are approximate.

/// Nominal LSI frequency used to convert timeouts. WCH's IWDG example states
/// Div32 x 4000 = 2.7 s (about 47 kHz); see the validation record for the
/// period measured on hardware.
pub const LSI_HZ: u32 = 48_000;
const MAX_RELOAD: u32 = 0xfff;

/// Prescaler register value and reload for a timeout, using the finest divider.
pub fn ticks(timeout_ms: u32) -> Option<(u8, u16)> {
    if timeout_ms == 0 {
        return None;
    }
    (0u8..=6).find_map(|pr| {
        let divider = 4u64 << pr;
        let reload = (u64::from(timeout_ms) * u64::from(LSI_HZ)).div_ceil(1000 * divider);
        (reload <= u64::from(MAX_RELOAD)).then_some((pr, reload as u16))
    })
}

/// Watchdog setup error. A rejected setup returns ownership.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Timeout is zero or longer than the 256 x 4095 LSI-cycle maximum.
    InvalidTimeout,
}

/// Cause flags from RCC_RSTSCKR, latched until `clear_reset_flags()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetFlags(pub u32);
impl ResetFlags {
    /// NRST pin reset.
    pub fn pin(self) -> bool {
        self.0 & 1 << 26 != 0
    }
    /// Power-on or power-down reset.
    pub fn power_on(self) -> bool {
        self.0 & 1 << 27 != 0
    }
    /// Software reset, including ROM ISP's reset into the application.
    pub fn software(self) -> bool {
        self.0 & 1 << 28 != 0
    }
    /// Independent watchdog expiry.
    pub fn watchdog(self) -> bool {
        self.0 & 1 << 29 != 0
    }
    /// Window watchdog expiry.
    pub fn window_watchdog(self) -> bool {
        self.0 & 1 << 30 != 0
    }
    /// Low-power management reset.
    pub fn low_power(self) -> bool {
        self.0 & 1 << 31 != 0
    }
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::{Error, ResetFlags, ticks};
    use crate::pac;
    use core::cell::Cell;
    use critical_section::Mutex;

    const CTLR: *mut u32 = 0x4000_3000 as *mut u32;
    const PSCR: *mut u32 = 0x4000_3004 as *mut u32;
    const RLDR: *mut u32 = 0x4000_3008 as *mut u32;
    const STATR: *const u32 = 0x4000_300c as *const u32;
    static TAKEN: Mutex<Cell<bool>> = Mutex::new(Cell::new(false));
    // Timeout of the watchdog started by this boot, for low-power refusals.
    static TIMEOUT_MS: Mutex<Cell<u32>> = Mutex::new(Cell::new(0));

    /// Timeout of a watchdog started through [`Instance::start`], if any.
    pub(crate) fn running_timeout_ms() -> Option<u32> {
        let ms = critical_section::with(|cs| TIMEOUT_MS.borrow(cs).get());
        (ms != 0).then_some(ms)
    }

    fn write(register: *mut u32, value: u32) {
        // Fixed, aligned IWDG registers from WCH's ch32x035.h.
        unsafe { register.write_volatile(value) }
    }

    /// Exclusive IWDG owner.
    pub struct Instance {
        _private: (),
    }
    impl Instance {
        /// Claim the watchdog once per boot.
        pub fn take() -> Option<Self> {
            critical_section::with(|cs| {
                let taken = TAKEN.borrow(cs);
                (!taken.replace(true)).then_some(Self { _private: () })
            })
        }
        /// Start the watchdog. It cannot be stopped until the next reset.
        pub fn start(self, timeout_ms: u32) -> Result<Watchdog, (Self, Error)> {
            let Some((prescaler, reload)) = ticks(timeout_ms) else {
                return Err((self, Error::InvalidTimeout));
            };
            critical_section::with(|cs| {
                TIMEOUT_MS.borrow(cs).set(timeout_ms);
                write(CTLR, 0x5555);
                // Previous prescaler/reload updates must finish first.
                while unsafe { STATR.read_volatile() } & 3 != 0 {}
                write(PSCR, prescaler.into());
                write(RLDR, reload.into());
                write(CTLR, 0xaaaa);
                write(CTLR, 0xcccc);
            });
            Ok(Watchdog { instance: self })
        }
    }

    /// A running watchdog. Dropping it does not stop or feed it.
    pub struct Watchdog {
        instance: Instance,
    }
    impl Watchdog {
        /// Reload the counter.
        pub fn feed(&mut self) {
            write(CTLR, 0xaaaa);
        }
        /// Return the owner; the watchdog keeps running.
        pub fn into_instance(self) -> Instance {
            self.instance
        }
    }

    /// Feed a running watchdog while the debugger has stopped the program.
    #[cfg_attr(not(feature = "usb"), allow(dead_code))]
    pub(crate) fn keep() {
        if running_timeout_ms().is_some() {
            write(CTLR, 0xaaaa);
        }
    }

    /// Request a whole-chip reset with WCH's keyed PFIC_CFGR sequence.
    pub fn reset() -> ! {
        critical_section::with(|_| {
            pac::PFIC.cfgr().write(|w| {
                w.set_keycode(pac::pfic::vals::Keycode::KEY3);
                w.set_resetsys(true);
            });
            loop {
                core::hint::spin_loop();
            }
        })
    }

    // Flags captured by the early-boot crash check, which clears the register
    // so the next boot sees only its own cause.
    static BOOT_FLAGS: Mutex<Cell<Option<u32>>> = Mutex::new(Cell::new(None));

    /// Read, remember and clear the hardware flags. Called once at boot.
    #[cfg_attr(not(feature = "usb"), allow(dead_code))]
    pub(crate) fn capture_reset_flags() -> ResetFlags {
        let raw = pac::RCC.rstsckr().read().0;
        pac::RCC.rstsckr().modify(|w| w.set_rmvf(true));
        critical_section::with(|cs| BOOT_FLAGS.borrow(cs).set(Some(raw)));
        ResetFlags(raw)
    }

    /// Reset-cause flags for this boot (as captured at startup, if the
    /// generated `board::init()` ran), until [`clear_reset_flags`].
    pub fn reset_flags() -> ResetFlags {
        critical_section::with(|cs| BOOT_FLAGS.borrow(cs).get())
            .map_or_else(|| ResetFlags(pac::RCC.rstsckr().read().0), ResetFlags)
    }

    /// Clear the latched reset-cause flags.
    pub fn clear_reset_flags() {
        pac::RCC.rstsckr().modify(|w| w.set_rmvf(true));
        critical_section::with(|cs| {
            let flags = BOOT_FLAGS.borrow(cs);
            if flags.get().is_some() {
                flags.set(Some(0));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeouts_select_the_finest_prescaler_that_fits() {
        assert_eq!(ticks(0), None);
        assert_eq!(ticks(1), Some((0, 12)));
        assert_eq!(ticks(250), Some((0, 3000)));
        assert_eq!(ticks(1000), Some((2, 3000)));
        let longest = 4095 * 256 * 1000 / LSI_HZ;
        assert_eq!(ticks(longest), Some((6, 4095)));
        assert_eq!(ticks(longest + 1), None);
    }

    #[test]
    fn reset_flags_decode_rcc_bits() {
        let flags = ResetFlags(1 << 29 | 1 << 27);
        assert!(flags.watchdog() && flags.power_on());
        assert!(
            !flags.software() && !flags.pin() && !flags.window_watchdog() && !flags.low_power()
        );
    }
}
