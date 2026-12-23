//! Complementary PWM on an advanced-control timer (TIM1, or TIM2 when it does
//! not run the time driver): CH1–CH4 with CH1N–CH3N, dead time, a break input
//! and edge- or centre-aligned counting, with pads chosen at run time.
//!
//! The pads passed in select the AFIO remap; every pad must belong to one
//! remap of the timer. Outputs are active high unless configured otherwise.
//! While the main output enable (MOE) is off, after `ComplementaryPwm::stop`
//! or a break, every enabled output drives its configured idle level.
use crate::tim;
pub use crate::tim::{Package, Signal, Timer};

/// Counter alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    /// Up-counting; outputs switch on at the period start.
    Edge,
    /// Up/down counting: pulses are centred in the period, and the high- and
    /// low-side switching points of all channels are symmetric. Usual for
    /// motor drive.
    Center,
}

/// Polarity and idle level of one output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// The output is low while active.
    pub active_low: bool,
    /// Level driven while outputs are stopped or after a break.
    pub idle_high: bool,
}

/// Timer configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// PWM frequency.
    pub frequency_hz: u32,
    /// Counter alignment.
    pub alignment: Alignment,
    /// Minimum gap, in ns, between one output of a pair turning off and the
    /// other turning on. The achieved value is never shorter.
    pub dead_time_ns: u32,
    /// The break input is active high; otherwise active low with the pad's
    /// pull-up. Port B pull-downs are ineffective on this chip, so an active-high
    /// break on PB5 needs an external pull-down.
    pub break_active_high: bool,
    /// After a break ends, restart the outputs at the next update event
    /// instead of waiting for `ComplementaryPwm::start`.
    pub automatic_restart: bool,
    /// CH1–CH4.
    pub main: [Output; 4],
    /// CH1N–CH3N.
    pub complementary: [Output; 3],
}

impl Default for Config {
    /// 20 kHz centre-aligned, 1 µs dead time, active-low break input with
    /// manual restart, active-high outputs idling low.
    fn default() -> Self {
        Self {
            frequency_hz: 20_000,
            alignment: Alignment::Center,
            dead_time_ns: 1000,
            break_active_high: false,
            automatic_restart: false,
            main: [Output::default(); 4],
            complementary: [Output::default(); 3],
        }
    }
}

/// Complementary PWM error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The pads do not all belong to one remap of the timer, a pad is not
    /// usable on this package, or no output pad was given.
    Route,
    /// TIM2 runs the time driver (`tim2-time-driver`).
    Unavailable,
    /// The frequency cannot be produced.
    Frequency,
    /// The dead time is longer than the timer can insert.
    DeadTime,
    /// The break input is still active, so the outputs cannot start.
    BreakActive,
}

/// The lowest remap of `timer` at which every `(signal, pad)` matches and is
/// usable on `package`.
pub fn route(package: Package, timer: Timer, pads: &[(Signal, u8)]) -> Option<u8> {
    if pads.is_empty() || !pads.iter().all(|&(_, pad)| tim::usable(package, pad)) {
        return None;
    }
    let mask = pads.iter().fold(0xff, |mask, &(signal, pad)| {
        mask & tim::remap_mask(timer, signal, pad)
    });
    (mask != 0).then(|| mask.trailing_zeros() as u8)
}

/// Prescaler, auto-reload and achieved Hz for a centre-aligned counter: one
/// period counts up to the auto-reload and back, 2 × ARR ticks. ARR stays
/// below 65535 so a compare of ARR + 1 is not needed for 100%.
pub fn center_divider(clock_hz: u32, hz: u32) -> Option<(u16, u16, u32)> {
    if hz == 0 {
        return None;
    }
    let half = clock_hz / hz / 2;
    let prescale = half.div_ceil(65534).max(1);
    let arr = half / prescale;
    if arr < 2 || prescale > 65536 {
        return None;
    }
    Some((
        (prescale - 1) as u16,
        arr as u16,
        clock_hz / (2 * arr * prescale),
    ))
}

/// Compare value for normalized `duty`: edge-aligned PWM is active while the
/// counter is below it (0..=ARR + 1), centre-aligned likewise up to ARR.
pub fn compare(alignment: Alignment, arr: u16, duty: u16) -> u16 {
    match alignment {
        Alignment::Edge => crate::pwm::compare(arr, duty),
        Alignment::Center => (u32::from(duty) * u32::from(arr) / 65535) as u16,
    }
}

/// CKD field (0..=2), DTG byte and achieved nanoseconds for at least `ns` of
/// dead time from a `clock_hz` timer clock. DTG encodes DT in units of
/// t_DTS = 2^CKD clock ticks: 0..=127 × 1, 64..=127 × 2, 32..=63 × 8 or
/// 32..=63 × 16.
pub fn dead_time(clock_hz: u32, ns: u32) -> Option<(u8, u8, u32)> {
    let wanted = (u64::from(ns) * u64::from(clock_hz)).div_ceil(1_000_000_000);
    let mut best: Option<(u8, u8, u64)> = None;
    for ckd in 0u8..3 {
        let t = wanted.div_ceil(1 << ckd);
        let (dtg, units) = match t {
            0..=127 => (t as u8, t),
            128..=254 => {
                let k = t.div_ceil(2);
                (0x80 | (k - 64) as u8, 2 * k)
            }
            255..=504 => {
                let k = t.div_ceil(8);
                (0xc0 | (k - 32) as u8, 8 * k)
            }
            505..=1008 => {
                let k = t.div_ceil(16);
                (0xe0 | (k - 32) as u8, 16 * k)
            }
            _ => continue,
        };
        let ticks = units << ckd;
        if best.is_none_or(|(_, _, b)| ticks < b) {
            best = Some((ckd, dtg, ticks));
        }
    }
    best.map(|(ckd, dtg, ticks)| {
        let ns = (ticks * 1_000_000_000).div_ceil(u64::from(clock_hz));
        (ckd, dtg, ns as u32)
    })
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::{Alignment, Config, Error, center_divider, compare, dead_time, route};
    use crate::pac::{self, timer::Adtm, timer::vals};
    use crate::tim::{PACKAGE, Signal, Timer};
    use ch32_hal::{
        Peri,
        gpio::{AnyPin, Pin as _},
        peripherals,
    };

    fn clock() -> u32 {
        ch32_hal::rcc::clocks().hclk.0
    }
    fn pad(pin: &Peri<'static, AnyPin>) -> u8 {
        pin.port() * 32 + pin.pin()
    }

    /// An advanced-control timer token.
    pub enum AdvancedTimer {
        /// TIM1.
        Tim1(Peri<'static, peripherals::TIM1>),
        /// TIM2; refused while it runs the time driver.
        Tim2(Peri<'static, peripherals::TIM2>),
    }
    impl From<Peri<'static, peripherals::TIM1>> for AdvancedTimer {
        fn from(tim: Peri<'static, peripherals::TIM1>) -> Self {
            Self::Tim1(tim)
        }
    }
    impl From<Peri<'static, peripherals::TIM2>> for AdvancedTimer {
        fn from(tim: Peri<'static, peripherals::TIM2>) -> Self {
            Self::Tim2(tim)
        }
    }
    impl AdvancedTimer {
        fn timer(&self) -> Timer {
            match self {
                Self::Tim1(_) => Timer::Tim1,
                Self::Tim2(_) => Timer::Tim2,
            }
        }
    }

    /// Pads by function. Unused functions stay `None`.
    #[derive(Default)]
    pub struct Pins {
        /// CH1–CH4.
        pub main: [Option<Peri<'static, AnyPin>>; 4],
        /// CH1N–CH3N.
        pub complementary: [Option<Peri<'static, AnyPin>>; 3],
        /// BKIN. When given, the break input is enabled.
        pub break_input: Option<Peri<'static, AnyPin>>,
    }
    impl Pins {
        fn signals(&self) -> impl Iterator<Item = (Signal, u8)> + '_ {
            let main = (0..4u8)
                .filter_map(|n| Some((Signal::Ch(n), pad(self.main[usize::from(n)].as_ref()?))));
            let comp = (0..3u8).filter_map(|n| {
                Some((
                    Signal::ChN(n),
                    pad(self.complementary[usize::from(n)].as_ref()?),
                ))
            });
            main.chain(comp)
                .chain(self.break_input.as_ref().map(|p| (Signal::Bkin, pad(p))))
        }
    }

    /// Ownership returned when the configuration is refused.
    pub type Refused = (Error, AdvancedTimer, Pins);

    /// A running advanced timer. Channels start disabled at 0% duty.
    pub struct ComplementaryPwm {
        tim: AdvancedTimer,
        pins: Pins,
        remap: u8,
        alignment: Alignment,
        arr: u16,
        hz: u32,
        dead_ns: u32,
        duty: [u16; 4],
    }

    impl ComplementaryPwm {
        /// Configure the timer and pads and set MOE. No output is driven until
        /// [`ComplementaryPwm::enable`].
        #[allow(clippy::result_large_err, reason = "ownership is returned on refusal")]
        pub fn new(
            tim: impl Into<AdvancedTimer>,
            pins: Pins,
            config: &Config,
        ) -> Result<Self, Refused> {
            let tim = tim.into();
            let timer = tim.timer();
            if timer == Timer::Tim2 && crate::pwm::TIM2_TIME_DRIVER {
                return Err((Error::Unavailable, tim, pins));
            }
            let mut signals = [(Signal::Bkin, 0); 8];
            let mut count = 0;
            for s in pins.signals() {
                signals[count] = s;
                count += 1;
            }
            let outputs = signals[..count].iter().any(|&(s, _)| s != Signal::Bkin);
            let Some(remap) = route(PACKAGE, timer, &signals[..count]).filter(|_| outputs) else {
                return Err((Error::Route, tim, pins));
            };
            let divider = match config.alignment {
                Alignment::Edge => crate::pwm::divider(clock(), config.frequency_hz),
                Alignment::Center => center_divider(clock(), config.frequency_hz),
            };
            let Some((prescale, arr, hz)) = divider else {
                return Err((Error::Frequency, tim, pins));
            };
            let Some((ckd, dtg, dead_ns)) = dead_time(clock(), config.dead_time_ns) else {
                return Err((Error::DeadTime, tim, pins));
            };
            let r = regs(timer);
            critical_section::with(|_| {
                crate::pwm::enable(timer);
                pac::AFIO.pcfr1().modify(|w| match timer {
                    Timer::Tim2 => w.set_tim2_rm(remap),
                    _ => w.set_tim1_rm(remap),
                });
            });
            r.psc().write_value(prescale);
            r.atrlr().write_value(arr);
            r.ctlr1().write(|w| {
                w.set_arpe(true);
                w.set_ckd(vals::Ckd::from_bits(ckd));
                w.set_cms(match config.alignment {
                    Alignment::Edge => vals::Cms::EDGEALIGNED,
                    Alignment::Center => vals::Cms::CENTERALIGNED1,
                });
            });
            r.ctlr2().write(|w| {
                for (n, o) in config.main.iter().enumerate() {
                    w.set_ois(n, o.idle_high);
                }
                for (n, o) in config.complementary.iter().enumerate() {
                    w.set_oisn(n, o.idle_high);
                }
            });
            for n in 0..4 {
                r.chcvr(n).write_value(0);
                r.chctlr_output(n >> 1).modify(|w| {
                    w.set_ocm(n & 1, vals::Ocm::PWMMODE1);
                    w.set_ocpe(n & 1, true);
                });
            }
            r.ccer().write(|w| {
                for (n, o) in config.main.iter().enumerate() {
                    w.set_ccp(n, o.active_low);
                }
                for (n, o) in config.complementary.iter().enumerate() {
                    w.set_ccnp(n, o.active_low);
                }
            });
            let brk = pins.break_input.is_some();
            r.bdtr().write(|w| {
                w.set_dtg(dtg);
                // Stopped outputs drive their idle levels instead of floating.
                w.set_ossi(true);
                w.set_bke(brk);
                w.set_bkp(config.break_active_high);
                w.set_aoe(config.automatic_restart);
            });
            r.swevgr().write(|w| w.set_ug(true));
            r.intfr().write_value(pac::timer::regs::Intfr(0));
            r.ctlr1().modify(|w| w.set_cen(true));
            if let Some(p) = &pins.break_input {
                crate::pad::configure(pad(p), crate::pad::INPUT_PULL);
                crate::pad::pull_up(pad(p), !config.break_active_high);
            }
            for p in pins.main.iter().chain(&pins.complementary).flatten() {
                crate::pad::configure(pad(p), crate::pad::AF_PUSH_PULL);
            }
            let mut this = Self {
                tim,
                pins,
                remap,
                alignment: config.alignment,
                arr,
                hz,
                dead_ns,
                duty: [0; 4],
            };
            // A break input already active leaves MOE clear; start() reports it.
            let _ = this.start();
            Ok(this)
        }

        fn regs(&self) -> Adtm {
            regs(self.tim.timer())
        }

        /// Enable channel `n` (0..=3) on each of its pads given at creation.
        pub fn enable(&mut self, n: usize) {
            if n > 3 {
                return;
            }
            let (main, comp) = self.has(n);
            self.regs().ccer().modify(|w| {
                w.set_cce(n, main);
                if n < 3 {
                    w.set_ccne(n, comp);
                }
            });
        }
        /// Disable channel `n`: its pads are no longer driven by the timer.
        pub fn disable(&mut self, n: usize) {
            if n > 3 {
                return;
            }
            self.regs().ccer().modify(|w| {
                w.set_cce(n, false);
                if n < 3 {
                    w.set_ccne(n, false);
                }
            });
        }
        fn has(&self, n: usize) -> (bool, bool) {
            (
                self.pins.main.get(n).is_some_and(Option::is_some),
                self.pins.complementary.get(n).is_some_and(Option::is_some),
            )
        }
        /// Set normalized duty (0..=65535) of channel `n`, taking effect at
        /// the next update event. The complementary output is its inverse,
        /// less the dead time.
        pub fn set_duty(&mut self, n: usize, duty: u16) {
            if n > 3 {
                return;
            }
            self.duty[n] = duty;
            self.regs()
                .chcvr(n)
                .write_value(compare(self.alignment, self.arr, duty));
        }
        /// Normalized duty of channel `n`.
        pub fn duty(&self, n: usize) -> u16 {
            self.duty.get(n).copied().unwrap_or(0)
        }
        /// Borrow channel `n` (0..=3) as an `embedded-hal` PWM output.
        pub fn channel(&mut self, n: usize) -> DutyChannel<'_> {
            DutyChannel {
                pwm: self,
                n: n.min(3),
            }
        }
        /// Change the frequency, keeping every channel's normalized duty.
        /// Returns the achieved frequency.
        pub fn set_frequency(&mut self, hz: u32) -> Result<u32, Error> {
            let (prescale, arr, achieved) = match self.alignment {
                Alignment::Edge => crate::pwm::divider(clock(), hz),
                Alignment::Center => center_divider(clock(), hz),
            }
            .ok_or(Error::Frequency)?;
            let r = self.regs();
            r.psc().write_value(prescale);
            r.atrlr().write_value(arr);
            self.arr = arr;
            self.hz = achieved;
            for n in 0..4 {
                r.chcvr(n)
                    .write_value(compare(self.alignment, arr, self.duty[n]));
            }
            Ok(achieved)
        }
        /// Achieved frequency in whole Hz.
        pub fn frequency(&self) -> u32 {
            self.hz
        }
        /// Change the dead time; returns the achieved value in ns, never less
        /// than `ns`.
        pub fn set_dead_time(&mut self, ns: u32) -> Result<u32, Error> {
            let (ckd, dtg, achieved) = dead_time(clock(), ns).ok_or(Error::DeadTime)?;
            let r = self.regs();
            critical_section::with(|_| {
                r.ctlr1().modify(|w| w.set_ckd(vals::Ckd::from_bits(ckd)));
                r.bdtr().modify(|w| w.set_dtg(dtg));
            });
            self.dead_ns = achieved;
            Ok(achieved)
        }
        /// Achieved dead time in ns.
        pub fn dead_time_ns(&self) -> u32 {
            self.dead_ns
        }
        /// AFIO remap selected by the pads.
        pub fn remap(&self) -> u8 {
            self.remap
        }
        /// Clear MOE: every enabled output drives its idle level at once.
        pub fn stop(&mut self) {
            self.regs().bdtr().modify(|w| w.set_moe(false));
        }
        /// Clear a recorded break and set MOE. Fails while the break input is
        /// active.
        pub fn start(&mut self) -> Result<(), Error> {
            let r = self.regs();
            r.intfr().modify(|w| w.set_bif(false));
            r.bdtr().modify(|w| w.set_moe(true));
            if r.bdtr().read().moe() {
                Ok(())
            } else {
                Err(Error::BreakActive)
            }
        }
        /// True while MOE is set: outputs follow the PWM.
        pub fn running(&self) -> bool {
            self.regs().bdtr().read().moe()
        }
        /// True if a break has occurred since the last `ComplementaryPwm::start`
        /// or call to this, clearing the record.
        pub fn take_break(&mut self) -> bool {
            let r = self.regs();
            let seen = r.intfr().read().bif();
            if seen {
                r.intfr().modify(|w| w.set_bif(false));
            }
            seen
        }
        /// Stop the counter and return the timer and pads. Outputs keep driving
        /// their idle levels until the pads are reconfigured.
        pub fn free(self) -> (AdvancedTimer, Pins) {
            let r = self.regs();
            r.bdtr().modify(|w| w.set_moe(false));
            r.ctlr1().modify(|w| w.set_cen(false));
            (self.tim, self.pins)
        }
    }

    fn regs(timer: Timer) -> Adtm {
        match timer {
            Timer::Tim2 => pac::TIM2,
            _ => pac::TIM1,
        }
    }

    /// One channel of a [`ComplementaryPwm`] as an `embedded-hal` output.
    pub struct DutyChannel<'a> {
        pwm: &'a mut ComplementaryPwm,
        n: usize,
    }
    impl embedded_hal::pwm::ErrorType for DutyChannel<'_> {
        type Error = core::convert::Infallible;
    }
    /// Duty in 1/65535 steps, independent of the frequency.
    impl embedded_hal::pwm::SetDutyCycle for DutyChannel<'_> {
        fn max_duty_cycle(&self) -> u16 {
            u16::MAX
        }
        fn set_duty_cycle(&mut self, duty: u16) -> Result<(), Self::Error> {
            self.pwm.set_duty(self.n, duty);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_select_one_remap() {
        use Signal::*;
        let lqfp = Package::Lqfp48;
        // TIM1 CH1/CH1N on PB9/PB6 fit remaps 0 and 2; CH4 on PB12 only 2.
        assert_eq!(
            route(lqfp, Timer::Tim1, &[(Ch(0), 41), (ChN(0), 38)]),
            Some(0)
        );
        let three = [
            (Ch(0), 41),
            (Ch(1), 42),
            (Ch(2), 43),
            (ChN(0), 38),
            (ChN(1), 39),
            (ChN(2), 40),
            (Bkin, 37),
            (Ch(3), 44),
        ];
        assert_eq!(route(lqfp, Timer::Tim1, &three), Some(2));
        assert_eq!(route(lqfp, Timer::Tim1, &[(ChN(0), 7), (Bkin, 6)]), Some(1));
        // Mixed remaps are refused.
        assert_eq!(route(lqfp, Timer::Tim1, &[(ChN(0), 7), (Bkin, 37)]), None);
        // TIM2 remap 0 pairs on port A; remap 5 on PA12/PB12.
        assert_eq!(
            route(lqfp, Timer::Tim2, &[(Ch(1), 1), (ChN(1), 22)]),
            Some(0)
        );
        assert_eq!(
            route(lqfp, Timer::Tim2, &[(Ch(1), 12), (ChN(1), 44), (Bkin, 36)]),
            Some(5)
        );
        // PA21 is RST, PC18/PC19 SWD, PC1 not bonded on LQFP48.
        assert_eq!(route(lqfp, Timer::Tim2, &[(ChN(0), 21)]), None);
        assert_eq!(route(lqfp, Timer::Tim2, &[(Ch(0), 83)]), None);
        assert_eq!(route(lqfp, Timer::Tim2, &[(ChN(0), 65)]), None);
        // QFN28: PB5 shares PB1's pad, so TIM1 BKIN there is refused.
        assert_eq!(
            route(Package::Qfn28, Timer::Tim1, &[(Ch(0), 41), (Bkin, 37)]),
            None
        );
        assert_eq!(
            route(Package::Qfn28, Timer::Tim1, &[(Ch(0), 64), (Ch(3), 67)]),
            Some(3)
        );
        assert_eq!(route(lqfp, Timer::Tim1, &[]), None);
    }

    #[test]
    fn center_aligned_periods_count_up_and_down() {
        // 20 kHz: 2400 ticks, ARR 1200.
        assert_eq!(center_divider(48_000_000, 20_000), Some((0, 1200, 20_000)));
        assert_eq!(center_divider(48_000_000, 1000), Some((0, 24_000, 1000)));
        let (psc, arr, hz) = center_divider(48_000_000, 100).unwrap();
        assert!(arr < 65535 && psc == 3 && hz == 100);
        assert_eq!(
            center_divider(48_000_000, 12_000_000),
            Some((0, 2, 12_000_000))
        );
        assert_eq!(center_divider(48_000_000, 13_000_000), None);
        assert_eq!(center_divider(48_000_000, 0), None);
        assert_eq!(compare(Alignment::Center, 1200, 65535), 1200);
        assert_eq!(compare(Alignment::Center, 1200, 32768), 600);
        assert_eq!(compare(Alignment::Center, 1200, 0), 0);
        assert_eq!(compare(Alignment::Edge, 2399, 65535), 2400);
    }

    #[test]
    fn dead_time_is_never_shorter_than_requested() {
        let clk = 48_000_000;
        // 0, one tick (20.8 ns) and the encodings' boundaries.
        assert_eq!(dead_time(clk, 0), Some((0, 0, 0)));
        assert_eq!(dead_time(clk, 20), Some((0, 1, 21)));
        assert_eq!(dead_time(clk, 2000), Some((0, 96, 2000)));
        // 128 ticks: 64 × 2.
        assert_eq!(dead_time(clk, 2666), Some((0, 0x80, 2667)));
        // 480 ticks = 60 × 8: 10 µs exactly.
        assert_eq!(dead_time(clk, 10_000), Some((0, 0xc0 | 28, 10_000)));
        // 960 ticks = 60 × 16.
        assert_eq!(dead_time(clk, 20_000), Some((0, 0xe0 | 28, 20_000)));
        // Beyond 1008 ticks CKD divides t_DTS: 40 µs = 1920 ticks = 2 × 960.
        assert_eq!(dead_time(clk, 40_000), Some((1, 0xe0 | 28, 40_000)));
        // The ceiling: 63 × 16 × 4 ticks = 84 µs.
        assert_eq!(dead_time(clk, 84_000), Some((2, 0xff, 84_000)));
        assert_eq!(dead_time(clk, 84_001), None);
        for ns in (0..84_000).step_by(37) {
            let (ckd, dtg, got) = dead_time(clk, ns).unwrap();
            assert!(got >= ns && ckd < 3, "{ns}");
            let units = match dtg {
                0..=0x7f => u32::from(dtg),
                0x80..=0xbf => (64 + u32::from(dtg & 0x3f)) * 2,
                0xc0..=0xdf => (32 + u32::from(dtg & 0x1f)) * 8,
                _ => (32 + u32::from(dtg & 0x1f)) * 16,
            };
            let ticks = units << ckd;
            assert_eq!(
                got,
                (u64::from(ticks) * 1_000_000_000).div_ceil(48_000_000) as u32
            );
            // Within one encoding step of the request.
            assert!(u64::from(got - ns) * 48 <= 66 * 1000, "{ns} -> {got}");
        }
    }
}
