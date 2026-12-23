//! Sleep, stop and standby, the AWU wake-up timer and the PVD voltage detector.
//!
//! Register facts follow WCH's `ch32x035.h`, `ch32x035_pwr.c`, `ch32x035_awu.c`
//! and `core_riscv.h`, the PWR EVT examples and the QingKe V4 manual; the X035
//! metapac has no PWR block (PWR is at 0x4000_7000: CTLR, CSR).
//!
//! - `sleep` stops only the CPU clock (WFI). Every enabled interrupt wakes it,
//!   so USB, timers and the Embassy time driver keep running.
//! - `stop` also stops HCLK and the HSI. Only EXTI lines wake it: GPIO lines
//!   0–23, the PVD (line 26) and the AWU timer (line 27).
//! - `standby` additionally puts the regulator into low-power mode. WCH's
//!   standby example resumes after the WFI with SRAM intact; this module
//!   assumes that and returns like `stop`.
//!
//! While stopped or in standby, nothing counts HCLK: the Embassy time driver
//! (and so `millis()`) does not advance. The USB console is detached for the
//! whole call and reattached afterwards, so the host sees the CDC device leave
//! and re-enumerate; 1200-baud ROM entry is unavailable until it does. The
//! independent watchdog keeps counting, so both calls refuse to sleep past a
//! watchdog started through [`crate::watchdog`].

/// AWU (and IWDG) counter clock: the 48 MHz HSI divided by 1024, per the WCH
/// CH32X035 datasheet clock tree. Accuracy follows the HSI (about ±2.6 %).
pub const LSI_HZ: u32 = 46_875;
const WINDOW_MAX: u32 = 63;
/// AWU_PSC register values and dividers from WCH's `ch32x035_awu.h`.
const PRESCALERS: [(u8, u32); 15] = [
    (0x0, 1),
    (0x2, 2),
    (0x3, 4),
    (0x4, 8),
    (0x5, 16),
    (0x6, 32),
    (0x7, 64),
    (0x8, 128),
    (0x9, 256),
    (0xa, 512),
    (0xb, 1024),
    (0xc, 2048),
    (0xd, 4096),
    (0xe, 10240),
    (0xf, 61440),
];
/// Longest single AWU period, 63 × 61440 LSI cycles (about 82.6 s). Longer
/// timeouts are split into several periods.
pub const AWU_MAX_MS: u32 = (WINDOW_MAX as u64 * 61440 * 1000 / LSI_HZ as u64) as u32;

/// EXTI line of the PVD output.
pub const PVD_LINE: u8 = 26;
/// EXTI line of the AWU event.
pub const AWU_LINE: u8 = 27;
/// GPIO EXTI lines: line n serves pin n of one port.
pub const PIN_LINES: u8 = 24;

/// One AWU period: the prescaler register value, the window and the period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwuSetting {
    /// AWU_PSC value.
    pub prescaler: u8,
    /// AWU_WR value, 1..=63.
    pub window: u8,
    /// Nominal period at [`LSI_HZ`], in microseconds.
    pub period_us: u32,
}

/// The AWU setting closest to `ms`, preferring the finest prescaler.
pub fn awu_setting(ms: u32) -> Option<AwuSetting> {
    if ms == 0 || ms > AWU_MAX_MS {
        return None;
    }
    let ticks = u64::from(ms) * u64::from(LSI_HZ);
    let mut best: Option<(u64, AwuSetting)> = None;
    for (prescaler, divider) in PRESCALERS {
        let unit = u64::from(divider) * 1000;
        let window = ((ticks + unit / 2) / unit).clamp(1, u64::from(WINDOW_MAX));
        let error = (window * unit).abs_diff(ticks);
        if best.is_none_or(|(e, _)| error < e) {
            let period_us = window * u64::from(divider) * 1_000_000 / u64::from(LSI_HZ);
            best = Some((
                error,
                AwuSetting {
                    prescaler,
                    window: window as u8,
                    period_us: period_us as u32,
                },
            ));
        }
    }
    best.map(|(_, s)| s)
}

/// Wake edge of a GPIO line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Low to high.
    Rising,
    /// High to low.
    Falling,
    /// Either edge.
    Both,
}

/// PVD threshold (PWR_CTLR PLS), falling-edge values from the datasheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PvdLevel {
    /// About 2.1 V.
    V2_1,
    /// About 2.3 V.
    V2_3,
    /// About 3.0 V.
    V3_0,
    /// About 4.0 V.
    V4_0,
}
impl PvdLevel {
    /// The level for exactly 2100, 2300, 3000 or 4000 mV.
    pub fn from_mv(mv: u32) -> Option<Self> {
        Some(match mv {
            2100 => Self::V2_1,
            2300 => Self::V2_3,
            3000 => Self::V3_0,
            4000 => Self::V4_0,
            _ => return None,
        })
    }
    /// PLS field value.
    pub fn bits(self) -> u32 {
        self as u32
    }
}

/// Low-power request error. Nothing was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No pin, timer or PVD wake source was configured.
    NoWake,
    /// The timeout is zero.
    Duration,
    /// Pad numbers whose pin is above 23 have no EXTI line.
    NoLine,
    /// Another port already uses this pin's EXTI line.
    Busy,
    /// The running watchdog would expire first: a timer wake shorter than its
    /// timeout is required.
    Watchdog,
}

/// Wake sources for `stop` and `standby`. Pins are pad IDs
/// (port * 32 + pin) that the caller owns and has configured as inputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wake {
    lines: u32,
    rising: u32,
    falling: u32,
    /// Two port bits per GPIO line.
    ports: u64,
    timeout_ms: u32,
    pvd: Option<PvdLevel>,
}
impl Wake {
    /// No wake source yet; add at least one.
    pub const fn new() -> Self {
        Self {
            lines: 0,
            rising: 0,
            falling: 0,
            ports: 0,
            timeout_ms: 0,
            pvd: None,
        }
    }
    /// Wake on an edge of `pad`. Pads sharing a pin number share one line.
    pub fn pin(mut self, pad: u8, edge: Edge) -> Result<Self, Error> {
        let (port, line) = (pad / 32, pad % 32);
        if line >= PIN_LINES || port > 2 {
            return Err(Error::NoLine);
        }
        let bit = 1 << line;
        if self.lines & bit != 0 && self.port(line) != port {
            return Err(Error::Busy);
        }
        self.lines |= bit;
        self.ports = self.ports & !(3 << (line * 2)) | u64::from(port) << (line * 2);
        if matches!(edge, Edge::Rising | Edge::Both) {
            self.rising |= bit;
        }
        if matches!(edge, Edge::Falling | Edge::Both) {
            self.falling |= bit;
        }
        Ok(self)
    }
    /// Wake after `ms` milliseconds, measured by the AWU at [`LSI_HZ`].
    pub fn after_ms(mut self, ms: u32) -> Result<Self, Error> {
        if ms == 0 {
            return Err(Error::Duration);
        }
        self.timeout_ms = ms;
        Ok(self)
    }
    /// Wake when VDD crosses `level` in either direction.
    pub fn pvd(mut self, level: PvdLevel) -> Self {
        self.pvd = Some(level);
        self
    }
    /// The timer wake, or 0 for none.
    pub fn timeout_ms(&self) -> u32 {
        self.timeout_ms
    }
    fn port(&self, line: u8) -> u8 {
        (self.ports >> (line * 2) & 3) as u8
    }
    /// EXTI lines this request enables.
    #[cfg_attr(not(target_arch = "riscv32"), allow(dead_code))]
    fn exti_lines(&self) -> u32 {
        self.lines
            | if self.pvd.is_some() { 1 << PVD_LINE } else { 0 }
            | if self.timeout_ms > 0 {
                1 << AWU_LINE
            } else {
                0
            }
    }
    #[cfg_attr(not(target_arch = "riscv32"), allow(dead_code))]
    fn validate(&self, watchdog_ms: Option<u32>) -> Result<(), Error> {
        if self.exti_lines() == 0 {
            return Err(Error::NoWake);
        }
        // Compare the rounded AWU period: the IWDG counts the same clock, and
        // its real timeout is a little longer than requested (48 kHz nominal).
        let period_ms = awu_setting(self.timeout_ms.min(AWU_MAX_MS))
            .map_or(u32::MAX, |a| a.period_us.div_ceil(1000));
        if let Some(limit) = watchdog_ms
            && (self.timeout_ms > AWU_MAX_MS || period_ms >= limit)
        {
            return Err(Error::Watchdog);
        }
        Ok(())
    }
}

/// EXTI lines pending at wake-up: configured pins, the timer, the PVD, and
/// lines already enabled by `gpio_irq` (their callbacks still run).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WakeReason(pub u32);
impl WakeReason {
    /// The AWU timer expired (the whole timeout, for split timeouts).
    pub fn timer(self) -> bool {
        self.0 & 1 << AWU_LINE != 0
    }
    /// VDD crossed the PVD threshold.
    pub fn pvd(self) -> bool {
        self.0 & 1 << PVD_LINE != 0
    }
    /// The line of `pad`'s pin number fired.
    pub fn pin(self, pad: u8) -> bool {
        pad % 32 < PIN_LINES && self.0 & 1 << (pad % 32) != 0
    }
    /// Pending GPIO lines.
    pub fn pins(self) -> u32 {
        self.0 & ((1 << PIN_LINES) - 1)
    }
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::{AWU_LINE, AWU_MAX_MS, Error, PvdLevel, Wake, WakeReason, awu_setting};
    use crate::pac;

    const PWR_CTLR: *mut u32 = 0x4000_7000 as *mut u32;
    const PWR_CSR: *const u32 = 0x4000_7004 as *const u32;
    const CTLR_PDDS: u32 = 1 << 1;
    const CTLR_PLS: u32 = 3 << 5;
    const CSR_PVDO: u32 = 1 << 2;

    fn pwr_ctlr(f: impl FnOnce(u32) -> u32) {
        // Fixed, aligned PWR register from WCH's ch32x035.h.
        unsafe { PWR_CTLR.write_volatile(f(PWR_CTLR.read_volatile())) }
    }
    fn enable_pwr() {
        pac::RCC.apb1pcenr().modify(|w| w.set_pwren(true));
        pac::RCC.apb2pcenr().modify(|w| w.set_afioen(true));
    }
    fn interrupts_enabled() -> bool {
        qingke::register::gintenr::read() & 0x8 != 0
    }

    /// Stop the CPU clock until the next enabled interrupt (WFI). Peripherals,
    /// USB and the time driver keep running. Returns at once, without
    /// sleeping, while interrupts are globally masked; returns `false` then.
    /// An interrupt that fires just before the WFI is serviced first, so loop on
    /// your own condition.
    pub fn sleep() -> bool {
        if !interrupts_enabled() {
            return false;
        }
        pac::PFIC.sctlr().modify(|w| {
            w.set_sleepdeep(false);
            w.set_wfitowfe(false);
        });
        unsafe { core::arch::asm!("wfi") };
        true
    }

    /// Sleep until an event (WFE): an EXTI line in event mode, an enabled
    /// interrupt, or an event latched since the last call.
    pub fn wait_for_event() {
        pac::PFIC.sctlr().modify(|w| {
            w.set_sleepdeep(false);
            w.set_wfitowfe(true);
        });
        unsafe { core::arch::asm!("wfi") };
    }

    /// Whether VDD is below `level` (PWR_CSR PVDO). Leaves the PVD at `level`.
    pub fn vdd_below(level: PvdLevel) -> bool {
        critical_section::with(|_| {
            enable_pwr();
            pwr_ctlr(|v| v & !CTLR_PLS | level.bits() << 5);
        });
        // WCH waits 10 us after a level change before reading PVDO.
        qingke::riscv::asm::delay(ch32_hal::rcc::clocks().hclk.0 / 100_000 + 1);
        let csr = unsafe { PWR_CSR.read_volatile() };
        csr & CSR_PVDO != 0
    }

    /// Enter stop mode until a source in `wake` fires.
    pub fn stop(wake: &Wake) -> Result<WakeReason, Error> {
        enter(wake, false)
    }

    /// Enter standby until a source in `wake` fires. On the X035 WCH's example
    /// resumes after standby with SRAM and registers kept; this has not been
    /// checked on hardware, see the CH32 power self-test.
    pub fn standby(wake: &Wake) -> Result<WakeReason, Error> {
        enter(wake, true)
    }

    fn enter(wake: &Wake, standby: bool) -> Result<WakeReason, Error> {
        wake.validate(crate::watchdog::running_timeout_ms())?;
        critical_section::with(|_| {
            let exti = pac::EXTI;
            let owned = exti.intenr().read().0;
            for line in 0..super::PIN_LINES {
                let bit = 1 << line;
                if wake.lines & bit != 0 && owned & bit != 0 && routed(line) != wake.port(line) {
                    return Err(Error::Busy);
                }
            }
            enable_pwr();
            #[cfg(feature = "usb")]
            let usb = crate::usb::detach();
            let mut remaining = wake.timeout_ms;
            let reason = loop {
                let step = remaining.min(AWU_MAX_MS);
                remaining -= step;
                let pending = once(wake, step, standby);
                if pending & !(1 << AWU_LINE) != 0 || remaining == 0 {
                    break pending;
                }
            };
            #[cfg(feature = "usb")]
            crate::usb::attach(usb);
            Ok(WakeReason(reason))
        })
    }

    fn routed(line: u8) -> u8 {
        let (register, shift) = (usize::from(line / 16), u32::from(line % 16) * 2);
        (pac::AFIO.exticr(register).read().0 >> shift & 3) as u8
    }

    /// One deep sleep, inside the caller's critical section. Returns the
    /// pending EXTI lines of this request and of lines `gpio_irq` owns.
    fn once(wake: &Wake, step_ms: u32, standby: bool) -> u32 {
        let exti = pac::EXTI;
        let saved = (
            exti.intenr().read().0,
            exti.evenr().read().0,
            exti.rtenr().read().0,
            exti.ftenr().read().0,
        );
        let wanted = wake.exti_lines() & if step_ms == 0 { !(1 << AWU_LINE) } else { !0 };
        // Lines already enabled keep their owner's routing, edges and flags.
        let added = wanted & !saved.0;
        let mut rising = wake.rising;
        let mut falling = wake.falling;
        for line in 0..super::PIN_LINES {
            if added & 1 << line != 0 {
                let (register, shift) = (usize::from(line / 16), u32::from(line % 16) * 2);
                let port = u32::from(wake.port(line));
                pac::AFIO
                    .exticr(register)
                    .modify(|w| w.0 = w.0 & !(3 << shift) | port << shift);
            }
        }
        if let Some(level) = wake.pvd {
            pwr_ctlr(|v| v & !CTLR_PLS | level.bits() << 5);
            rising |= 1 << super::PVD_LINE;
            falling |= 1 << super::PVD_LINE;
        }
        // WCH's AWU example triggers line 27 on the falling edge.
        falling |= 1 << AWU_LINE;
        exti.rtenr().write(|w| w.0 = saved.2 | rising & added);
        exti.ftenr().write(|w| w.0 = saved.3 | falling & added);
        exti.intfr().write(|w| w.0 = added);
        // Interrupt-enabled lines also latch INTFR; their PFIC vectors stay
        // masked here, and the flags are cleared again before interrupts return.
        exti.intenr().write(|w| w.0 = saved.0 | added);
        // As WCH's __WFE does in deep sleep: every enabled line is also an event.
        exti.evenr().write(|w| w.0 = saved.1 | saved.0 | added);
        if let Some(awu) = awu_setting(step_ms) {
            let r = pac::AWU;
            r.csr().write(|w| w.set_en(false));
            r.psc()
                .write(|w| w.set_tbr(pac::awu::vals::Prescaler::from_bits(awu.prescaler)));
            r.wr().write(|w| w.set_apr(awu.window));
            r.csr().write(|w| w.set_en(true));
        }
        let clock = (
            pac::RCC.cfgr0().read().hpre(),
            pac::FLASH.actlr().read().latency(),
        );
        pwr_ctlr(|v| {
            if standby {
                v | CTLR_PDDS
            } else {
                v & !CTLR_PDDS
            }
        });
        let pfic = pac::PFIC;
        pfic.sctlr().modify(|w| w.set_sleepdeep(true));
        // WCH's __WFE sequence: SEV then a WFE consumes any stale event, then
        // a second WFE waits. WFITOWFE applies to the next WFI only.
        pfic.sctlr().modify(|w| w.set_setevent(true));
        pfic.sctlr().modify(|w| w.set_wfitowfe(true));
        unsafe { core::arch::asm!("wfi") };
        pfic.sctlr().modify(|w| w.set_wfitowfe(true));
        unsafe { core::arch::asm!("wfi") };
        pfic.sctlr().modify(|w| {
            w.set_sleepdeep(false);
            w.set_wfitowfe(false);
        });
        pwr_ctlr(|v| v & !CTLR_PDDS);
        restore_clock(clock.0, clock.1);
        let pending = exti.intfr().read().0 & (wanted | saved.0);
        pac::AWU.csr().write(|w| w.set_en(false));
        exti.intenr().write(|w| w.0 = saved.0);
        exti.evenr().write(|w| w.0 = saved.1);
        exti.rtenr().write(|w| w.0 = saved.2);
        exti.ftenr().write(|w| w.0 = saved.3);
        exti.intfr().write(|w| w.0 = added);
        pending
    }

    /// The HSI restarts on wake. Reapply HPRE as WCH's examples do with
    /// SystemInit, raising flash latency first.
    fn restore_clock(hpre: pac::rcc::vals::Hpre, latency: u8) {
        pac::RCC.ctlr().modify(|w| w.set_hsion(true));
        if pac::RCC.cfgr0().read().hpre() != hpre {
            pac::FLASH.actlr().modify(|w| w.set_latency(0b10));
            pac::RCC.cfgr0().modify(|w| w.set_hpre(hpre));
        }
        pac::FLASH.actlr().modify(|w| w.set_latency(latency));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn awu_periods_pick_the_closest_prescaler() {
        assert_eq!(awu_setting(0), None);
        assert_eq!(
            awu_setting(1),
            Some(AwuSetting {
                prescaler: 0,
                window: 47,
                period_us: 1002
            })
        );
        // WCH's example: window 25 at /10240 is about 5.46 s.
        let s = awu_setting(5461).unwrap();
        assert_eq!((s.prescaler, s.window), (0xe, 25));
        assert_eq!(s.period_us, 5_461_333);
        assert_eq!(AWU_MAX_MS, 82_575);
        let longest = awu_setting(AWU_MAX_MS).unwrap();
        assert_eq!((longest.prescaler, longest.window), (0xf, 63));
        assert_eq!(awu_setting(AWU_MAX_MS + 1), None);
        for ms in [2, 10, 100, 250, 1000, 2000, 5000, 20_000, 60_000] {
            let s = awu_setting(ms).unwrap();
            let error = s.period_us.abs_diff(ms * 1000) as f64 / f64::from(ms * 1000);
            assert!(error < 0.05, "{ms} ms -> {s:?}");
            assert!((1..=63).contains(&s.window));
        }
        // 1 s: window 46 at /1024 is the closest the 6-bit window allows.
        let second = awu_setting(1000).unwrap();
        assert_eq!((second.prescaler, second.window), (0xb, 46));
        assert_eq!(second.period_us, 1_004_885);
    }

    #[test]
    fn wake_sources_are_checked_before_sleeping() {
        assert_eq!(Wake::new().validate(None), Err(Error::NoWake));
        assert_eq!(Wake::new().after_ms(0), Err(Error::Duration));
        assert_eq!(Wake::new().pin(24, Edge::Rising), Err(Error::NoLine));
        assert_eq!(Wake::new().pin(96, Edge::Rising), Err(Error::NoLine));
        // PA1 and PB1 share line 1.
        let w = Wake::new().pin(1, Edge::Falling).unwrap();
        assert_eq!(w.pin(33, Edge::Rising), Err(Error::Busy));
        let w = w.pin(1, Edge::Rising).unwrap().pin(81, Edge::Both).unwrap();
        assert_eq!(w.lines, 1 << 1 | 1 << 17);
        assert_eq!((w.port(1), w.port(17)), (0, 2));
        assert_eq!((w.rising, w.falling), (1 << 1 | 1 << 17, 1 << 1 | 1 << 17));
        w.validate(None).unwrap();
        assert_eq!(w.exti_lines(), 1 << 1 | 1 << 17);
        // A running watchdog needs a timer wake shorter than its timeout.
        assert_eq!(w.validate(Some(2000)), Err(Error::Watchdog));
        let timed = w.after_ms(1900).unwrap();
        timed.validate(Some(2000)).unwrap();
        // 1999 ms rounds up to a 2009.8 ms AWU period.
        assert_eq!(
            w.after_ms(1999).unwrap().validate(Some(2000)),
            Err(Error::Watchdog)
        );
        assert_eq!(
            w.after_ms(100_000).unwrap().validate(Some(30_000)),
            Err(Error::Watchdog)
        );
        assert_eq!(timed.exti_lines() >> AWU_LINE, 1);
        let pvd = Wake::new().pvd(PvdLevel::V3_0);
        pvd.validate(None).unwrap();
        assert_eq!(pvd.exti_lines(), 1 << PVD_LINE);
    }

    #[test]
    fn wake_reasons_and_pvd_levels_decode() {
        let r = WakeReason(1 << AWU_LINE | 1 << 17);
        assert!(r.timer() && !r.pvd() && r.pin(81) && r.pin(17) && !r.pin(1));
        assert_eq!(r.pins(), 1 << 17);
        assert!(!WakeReason(1 << 24).pin(24));
        assert_eq!(PvdLevel::from_mv(3000), Some(PvdLevel::V3_0));
        assert_eq!(PvdLevel::from_mv(3300), None);
        assert_eq!(PvdLevel::V4_0.bits(), 3);
    }
}
