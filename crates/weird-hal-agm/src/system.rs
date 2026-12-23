//! System control: why the chip last reset, how it booted, its clock, the
//! internal oscillator's trim, and the low-power modes.
//!
//! The PLL and the clock switch live in the fabric, which [`crate::fabric::start`]
//! sets up. [`stop`] runs the system clock from the internal oscillator and
//! moves it back to the PLL on waking.
//!
//! Standby is not offered. On the Diretta it either never ended (wake-up lines
//! and an RTC alarm did not wake it) or, with the RTC alarm interrupt enabled
//! or the independent watchdog running, returned at once without stopping.

use core::ptr::{read_volatile, write_volatile};

const BASE: usize = 0x0300_0000;
const BOOT_MODE: *const u32 = BASE as *const u32;
const RST_CNTL: *mut u32 = (BASE + 0x04) as *mut u32;
const PWR_CNTL: *mut u32 = (BASE + 0x08) as *mut u32;
const CLK_CNTL: *mut u32 = (BASE + 0x0c) as *mut u32;
const MISC_CNTL: *mut u32 = (BASE + 0x18) as *mut u32;
const WKP_RISE: *mut u32 = (BASE + 0x20) as *mut u32;
const WKP_FALL: *mut u32 = (BASE + 0x24) as *mut u32;
const WKP_PENDING: *mut u32 = (BASE + 0x28) as *mut u32;
const DEVICE_ID: *const u32 = (BASE + 0x100) as *const u32;

// Word 8 in the reserved diagnostic mailbox survives the jump to an
// application. Only consult it when the hardware has no pending flags.
const BOOT_CAUSE: *mut u32 = crate::DIAGNOSTIC.wrapping_add(8);
/// Reserved by the Diretta USB linker scripts above the stack. The ROM
/// clears the low diagnostic mailbox before the first stage can read it.
#[doc(hidden)]
pub const USB_MAILBOX: *mut [u32; 2] = (crate::SRAM_TOP - 16) as *mut [u32; 2];
const USB_REQUEST: [u32; 2] = [0x5542_3132, !0x5542_3132];
const CAUSE_TAG: u32 = 0x00d1_32ca;
const CAUSE_MASK: u32 = 0xfe00_0000;
const RESET_REMOVE: u32 = 1 << 24;
const RESET_SOFTWARE: u32 = 1;
const CLK_SOURCE: u32 = 0x3;
const CLK_HSE_ON: u32 = 1 << 2;
const CLK_PLL_ON: u32 = 1 << 5;
const CLK_PLL_READY: u32 = 1 << 6;
const MODE_SLEEP: u32 = 0;
const MODE_STOP: u32 = 1;

/// Why the chip last reset. Several flags can be set at once; they stay set
/// until [`clear_reset_cause`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ResetCause(pub u32);

impl ResetCause {
    /// Power-on.
    pub fn power_on(self) -> bool {
        self.0 & 1 << 27 != 0
    }
    /// The reset pin.
    pub fn pin(self) -> bool {
        self.0 & 1 << 26 != 0
    }
    /// A reset from the pin alone. Power-up can also set the pin flag.
    pub fn pin_only(self) -> bool {
        self.0 == 1 << 26
    }
    /// [`reset`] or the debugger.
    pub fn software(self) -> bool {
        self.0 & 1 << 28 != 0
    }
    /// WATCHDOG0.
    pub fn watchdog(self) -> bool {
        self.0 & 1 << 30 != 0
    }
    /// The independent watchdog.
    pub fn iwdg(self) -> bool {
        self.0 & 1 << 29 != 0
    }
    /// The low-power controller.
    pub fn low_power_reset(self) -> bool {
        self.0 & 1 << 31 != 0
    }
}

/// Where the boot ROM took the program from, as the BOOT pins chose.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BootMode {
    /// Internal flash.
    Flash,
    /// The ROM's UART loader.
    Loader,
    /// SRAM.
    Sram,
}

/// What the system clock runs from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClockSource {
    /// The internal oscillator.
    Internal,
    /// The external clock input.
    External,
    /// The fabric's PLL.
    Pll,
    /// The clock switch's fourth input, unconnected in weirdo images.
    Other,
}

/// Edges on a wake-up line that end stop mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WakeEdge {
    /// None: the line does not wake the chip.
    None,
    /// Low to high.
    Rising,
    /// High to low.
    Falling,
    /// Either.
    Both,
}

/// The wake-up line raised by the RTC alarm. Lines 0 to 7 are the external
/// interrupt inputs.
pub const WAKE_RTC_ALARM: u8 = 8;

fn read(register: *const u32) -> u32 {
    // SAFETY: a fixed system-control register of this part.
    unsafe { read_volatile(register) }
}

fn write(register: *mut u32, value: u32) {
    // SAFETY: a fixed system-control register of this part.
    unsafe { write_volatile(register, value) }
}

/// Why the chip last reset, including flags passed on by the USB loader.
pub fn reset_cause() -> ResetCause {
    decode_reset_cause(read(RST_CNTL), || read(BOOT_CAUSE))
}

fn decode_reset_cause(control: u32, forwarded: impl FnOnce() -> u32) -> ResetCause {
    let flags = control & CAUSE_MASK;
    if flags != 0 {
        return ResetCause(flags);
    }
    let saved = forwarded();
    if saved & !CAUSE_MASK == CAUSE_TAG {
        ResetCause(saved & CAUSE_MASK)
    } else {
        ResetCause(0)
    }
}

/// Pass the flags consumed by the first stage to the application. Write
/// after the download, since a flat SRAM image can span the mailbox.
#[doc(hidden)]
pub fn forward_reset_cause(cause: ResetCause) {
    write(BOOT_CAUSE, CAUSE_TAG | (cause.0 & CAUSE_MASK));
}

/// Clear the reset flags, so the next reset's are seen alone.
pub fn clear_reset_cause() {
    write(BOOT_CAUSE, 0);
    write(RST_CNTL, read(RST_CNTL) | RESET_REMOVE);
}

/// # Safety
/// The USB application linker must reserve `USB_MAILBOX` above the stack.
pub(crate) unsafe fn reset_to_usb_loader() -> ! {
    clear_reset_cause();
    // SAFETY: the caller owns the reserved words until reset.
    unsafe { USB_MAILBOX.write_volatile(USB_REQUEST) };
    reset()
}

/// A 1200-baud request is valid only for a software reset.
#[doc(hidden)]
pub fn requested_usb(cause: ResetCause, word: [u32; 2]) -> bool {
    cause.0 == 1 << 28 && word == USB_REQUEST
}

/// Reset the whole chip, fabric included.
pub fn reset() -> ! {
    write(RST_CNTL, read(RST_CNTL) | RESET_SOFTWARE);
    loop {
        core::hint::spin_loop();
    }
}

/// How the chip booted.
pub fn boot_mode() -> BootMode {
    match read(BOOT_MODE) & 3 {
        1 => BootMode::Loader,
        3 => BootMode::Sram,
        _ => BootMode::Flash,
    }
}

/// The device ID, `0x4020_0001` on this part.
pub fn device_id() -> u32 {
    read(DEVICE_ID)
}

/// What the system clock runs from now.
pub fn clock_source() -> ClockSource {
    match read(CLK_CNTL) & CLK_SOURCE {
        0 => ClockSource::Internal,
        1 => ClockSource::External,
        2 => ClockSource::Pll,
        _ => ClockSource::Other,
    }
}

/// The internal oscillator setting, 0 to 15. Reset leaves 0.
pub fn oscillator_trim() -> u8 {
    (read(MISC_CNTL) & 0xf) as u8
}

/// Set the internal oscillator. Measured on the Diretta, 0 to 7 all give
/// about 14.6 MHz and 8 to 15 about 29.2 MHz. Change it only while the system
/// clock runs from the oscillator itself ([`use_internal_clock`]); the PLL
/// was not tried at other settings.
pub fn set_oscillator_trim(trim: u8) {
    write(MISC_CNTL, (read(MISC_CNTL) & !0xf) | (trim as u32 & 0xf));
}

/// Choose the edges on wake-up `line` (0 to 7, or [`WAKE_RTC_ALARM`]) that
/// end [`stop`].
pub fn set_wake(line: u8, edge: WakeEdge) {
    let bit = 1 << line;
    let (rise, fall) = match edge {
        WakeEdge::None => (false, false),
        WakeEdge::Rising => (true, false),
        WakeEdge::Falling => (false, true),
        WakeEdge::Both => (true, true),
    };
    write(WKP_RISE, read(WKP_RISE) & !bit | if rise { bit } else { 0 });
    write(WKP_FALL, read(WKP_FALL) & !bit | if fall { bit } else { 0 });
}

/// The wake-up lines that have fired since the last call, as a bit mask, and
/// clear them.
pub fn take_wakes() -> u32 {
    let pending = read(WKP_PENDING);
    write(WKP_PENDING, pending);
    pending
}

fn wait_for_interrupt(mode: u32) {
    write(PWR_CNTL, read(PWR_CNTL) & !3 | mode);
    // SAFETY: `wfi` only pauses the core until an interrupt or wake-up.
    #[cfg(target_arch = "riscv32")]
    unsafe {
        core::arch::asm!("wfi")
    };
}

/// Pause the core until an interrupt. Clocks and peripherals keep running.
pub fn sleep() {
    wait_for_interrupt(MODE_SLEEP);
}

/// Run the system clock from the internal oscillator, and turn the PLL off.
pub fn use_internal_clock() {
    write(CLK_CNTL, read(CLK_CNTL) & !CLK_SOURCE);
    write(CLK_CNTL, read(CLK_CNTL) & !(CLK_HSE_ON | CLK_PLL_ON));
}

/// Wait for the PLL to lock with it turned on, restarting it every 5000 polls
/// as AGM's SDK does; false if it has not locked after 2,000,000.
pub(crate) fn wait_for_pll() -> bool {
    for spin in 1..=2_000_000u32 {
        if read(CLK_CNTL) & CLK_PLL_READY != 0 {
            return true;
        }
        if spin % 5000 == 0 {
            write(CLK_CNTL, read(CLK_CNTL) & !CLK_PLL_ON);
            write(CLK_CNTL, read(CLK_CNTL) | CLK_PLL_ON);
        }
    }
    false
}

/// Turn the fabric's PLL on and run the system clock from it. Returns false,
/// leaving the clock where it was, if the PLL does not lock; it cannot
/// without a fabric image that has one.
pub fn use_pll() -> bool {
    write(CLK_CNTL, read(CLK_CNTL) | CLK_HSE_ON | CLK_PLL_ON);
    if !wait_for_pll() {
        return false;
    }
    write(CLK_CNTL, read(CLK_CNTL) & !CLK_SOURCE | 2);
    true
}

/// Stop the clocks until a wake-up line set with [`set_wake`] fires, then
/// put the system clock back on the PLL if it was there. SRAM, registers and
/// the fabric image are kept.
pub fn stop() {
    let on_pll = clock_source() == ClockSource::Pll;
    use_internal_clock();
    wait_for_interrupt(MODE_STOP);
    write(PWR_CNTL, read(PWR_CNTL) & !3);
    if on_pll {
        use_pll();
    }
}

const DBG_CNTL: *mut u32 = (BASE + 0x1c) as *mut u32;
const MTIME_PSC: *mut u32 = (BASE + 0x30) as *mut u32;
const MTIME_DEBUG_STOP: u32 = 1 << 31;
const MTIME_LO: *const u32 = 0x0200_bff8 as *const u32;
const MTIME_HI: *const u32 = 0x0200_bffc as *const u32;

/// The machine timer (`mtime`), counting system clocks divided by
/// [`set_mtime_prescaler`].
pub fn mtime() -> u64 {
    loop {
        let (high, low, again) = (read(MTIME_HI), read(MTIME_LO), read(MTIME_HI));
        if high == again {
            return (high as u64) << 32 | low as u64;
        }
    }
}

/// The machine timer's prescaler.
pub fn mtime_prescaler() -> u16 {
    read(MTIME_PSC) as u16
}

/// Set the machine timer's prescaler.
pub fn set_mtime_prescaler(prescaler: u16) {
    write(MTIME_PSC, read(MTIME_PSC) & !0xffff | prescaler as u32);
}

/// What stops while a debugger has the core halted.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DebugFreeze {
    /// The machine timer.
    pub mtime: bool,
    /// The independent watchdog.
    pub iwdg: bool,
    /// The RTC.
    pub rtc: bool,
}

/// Choose which counters stop while the core is halted by a debugger.
pub fn set_debug_freeze(freeze: DebugFreeze) {
    let dbg = read(DBG_CNTL) & !(3 << 3)
        | if freeze.iwdg { 1 << 3 } else { 0 }
        | if freeze.rtc { 1 << 4 } else { 0 };
    write(DBG_CNTL, dbg);
    let psc = read(MTIME_PSC) & !MTIME_DEBUG_STOP;
    write(
        MTIME_PSC,
        psc | if freeze.mtime { MTIME_DEBUG_STOP } else { 0 },
    );
}

/// Keep the debug port working in stop mode.
pub fn keep_debug_in_stop(keep: bool) {
    write(
        DBG_CNTL,
        read(DBG_CNTL) & !(1 << 1) | if keep { 1 << 1 } else { 0 },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_isolated_pin_reset_counts_as_a_tap() {
        for flags in 0..128 {
            let cause = ResetCause(flags << 25);
            assert_eq!(cause.pin_only(), flags == 2);
        }
        let cold = ResetCause(0x0c00_0000);
        assert!(cold.pin() && cold.power_on() && !cold.pin_only());
    }

    #[test]
    fn usb_request_requires_a_deliberate_software_reset() {
        for flags in 0..128 {
            let cause = ResetCause(flags << 25);
            assert_eq!(requested_usb(cause, USB_REQUEST), cause.0 == 0x1000_0000);
            assert!(!requested_usb(cause, [0; 2]));
            assert!(!requested_usb(cause, [USB_REQUEST[0], 0]));
        }
    }

    #[test]
    fn hardware_reset_supersedes_the_loaders_saved_flags() {
        let pin = 1 << 26;
        let cold = 0x0c00_0000;
        assert_eq!(decode_reset_cause(cold, || panic!()), ResetCause(cold));
        assert_eq!(decode_reset_cause(0, || CAUSE_TAG | pin), ResetCause(pin));
        assert_eq!(decode_reset_cause(0, || 0), ResetCause(0));
        assert_eq!(decode_reset_cause(0, || u32::MAX), ResetCause(0));
    }
}
