//! PWM outputs on TIM1, TIM2 and TIM3, with pads chosen at run time.
//!
//! Channels of one timer share its counter, so they share a frequency and one
//! AFIO remap. A pad with routes on several timers uses the first one that can
//! take it: TIM1 (remaps 2 and 3) or TIM3 first, as before TIM2 was offered,
//! then TIM2. TIM2 is refused while it runs the Embassy time driver
//! (`tim2-time-driver`). Duty is normalized: 0 is constant low and 65535
//! constant high.
use crate::tim;
pub use crate::tim::Timer;

/// True while TIM2 runs the time driver and is never driven here.
pub const TIM2_TIME_DRIVER: bool = cfg!(feature = "tim2-time-driver");

/// One way to drive a pad: a timer channel (0..=3) and the remaps (bit n =
/// remap n) that place it on the pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    /// Timer carrying the channel.
    pub timer: Timer,
    /// Channel, 0..=3.
    pub channel: u8,
    /// Remaps that put the channel on the pad.
    pub remaps: u8,
}

/// Plain-PWM routes as (pad, timer, channel, remaps), timer-major in
/// preference order: TIM1, TIM3, then TIM2. TIM1 remaps 0 and 1 put CH4 on the
/// USB D- pad and TIM3 remap 2 uses the SWD pads, so they are left out. The
/// tests check this table against [`tim`]; unbonded pads are filtered at use.
const ROUTES: [(u8, Timer, u8, u8); 32] = {
    use Timer::*;
    [
        (41, Tim1, 0, 0b100),
        (64, Tim1, 0, 0b1000),
        (42, Tim1, 1, 0b100),
        (65, Tim1, 1, 0b1000),
        (43, Tim1, 2, 0b100),
        (66, Tim1, 2, 0b1000),
        (44, Tim1, 3, 0b100),
        (67, Tim1, 3, 0b1000),
        (6, Tim3, 0, 0b1),
        (36, Tim3, 0, 0b10),
        (3, Tim3, 0, 0b1000),
        (7, Tim3, 1, 0b1),
        (37, Tim3, 1, 0b10),
        (4, Tim3, 1, 0b1000),
        (0, Tim2, 0, 0b101),
        (53, Tim2, 0, 0b1010),
        (48, Tim2, 0, 0b1_0000),
        (83, Tim2, 0, 0b110_0000),
        (1, Tim2, 1, 0b101),
        (47, Tim2, 1, 0b1010),
        (49, Tim2, 1, 0b1_0000),
        (12, Tim2, 1, 0b10_0000),
        (78, Tim2, 1, 0b100_0000),
        (2, Tim2, 2, 0b11),
        (35, Tim2, 2, 0b1100),
        (50, Tim2, 2, 0b1_0000),
        (13, Tim2, 2, 0b10_0000),
        (79, Tim2, 2, 0b100_0000),
        (3, Tim2, 3, 0b11),
        (36, Tim2, 3, 0b1100),
        (51, Tim2, 3, 0b1_0000),
        (64, Tim2, 3, 0b110_0000),
    ]
};

/// Routes for a pad of `package`, in preference order.
pub fn routes_for(package: tim::Package, pad: u8) -> impl Iterator<Item = Route> {
    let usable = tim::usable(package, pad);
    ROUTES
        .iter()
        .filter(move |r| usable && r.0 == pad)
        .map(|&(_, timer, channel, remaps)| Route {
            timer,
            channel,
            remaps,
        })
}

/// Routes for a pad of this part, in preference order.
pub fn routes(pad: u8) -> impl Iterator<Item = Route> {
    routes_for(tim::PACKAGE, pad)
}

/// True if any timer can drive the pad on this part, owned or not.
pub fn has_route(pad: u8) -> bool {
    routes(pad).next().is_some()
}

/// Remap for a new channel whose route allows `candidate`, given the timer's
/// current remap and the remaps every open channel allows (`None` when idle).
/// Keeps the current remap where possible.
pub fn choose_remap(current: Option<(u8, u8)>, candidate: u8) -> Option<u8> {
    let allowed = match current {
        None => candidate,
        Some((remap, open)) => {
            let allowed = open & candidate;
            if allowed & 1 << remap != 0 {
                return Some(remap);
            }
            allowed
        }
    };
    (allowed != 0).then(|| allowed.trailing_zeros() as u8)
}

/// Prescaler, auto-reload and achieved whole Hz for `hz` from a `clock_hz` counter clock.
pub fn divider(clock_hz: u32, hz: u32) -> Option<(u16, u16, u32)> {
    if hz == 0 {
        return None;
    }
    let ticks = clock_hz / hz;
    let prescale = ticks.div_ceil(65536).max(1);
    let period = ticks / prescale;
    if period < 2 || prescale > 65536 {
        return None;
    }
    Some((
        (prescale - 1) as u16,
        (period - 1) as u16,
        clock_hz / (prescale * period),
    ))
}

/// Compare value for a normalized duty at auto-reload `top`.
pub fn compare(top: u16, duty: u16) -> u16 {
    if duty == u16::MAX {
        return top.saturating_add(1).max(top);
    }
    (u32::from(duty) * (u32::from(top) + 1) / 65535) as u16
}

/// PWM open error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The pad has no TIM1/TIM2/TIM3 output on this part.
    NoRoute,
    /// The pad's timers are not owned by this `Pwm`. TIM2 is never owned
    /// while it runs the time driver.
    Unavailable,
    /// The timer runs other channels at another remap or frequency.
    Busy,
    /// The frequency cannot be produced.
    Frequency,
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::{Error, Route, choose_remap, compare, divider, routes};
    use crate::pac::{self, timer::Adtm, timer::Gptm, timer::vals::Ocm};
    use crate::tim::Timer;
    use ch32_hal::{Peri, peripherals};
    use core::cell::Cell;
    use critical_section::Mutex;

    #[derive(Clone, Copy)]
    struct State {
        open: u8,
        /// Remaps each open channel allows.
        masks: [u8; 4],
        remap: u8,
        prescale: u16,
        top: u16,
        hz: u32,
    }
    impl State {
        const IDLE: Self = Self {
            open: 0,
            masks: [0; 4],
            remap: 0,
            prescale: 0,
            top: 0,
            hz: 0,
        };
        fn allowed(&self) -> u8 {
            (0..4)
                .filter(|&n| self.open & 1 << n != 0)
                .fold(0xff, |mask, n| mask & self.masks[n])
        }
    }
    // TIM1, TIM2, TIM3.
    static TIMERS: [Mutex<Cell<State>>; 3] = [const { Mutex::new(Cell::new(State::IDLE)) }; 3];
    fn index(timer: Timer) -> usize {
        match timer {
            Timer::Tim1 => 0,
            Timer::Tim2 => 1,
            Timer::Tim3 => 2,
        }
    }
    fn state(timer: Timer) -> State {
        critical_section::with(|cs| TIMERS[index(timer)].borrow(cs).get())
    }

    fn regs(timer: Timer) -> Gptm {
        // The advanced timers' general-purpose registers share TIM3's offsets.
        match timer {
            Timer::Tim1 => unsafe { Gptm::from_ptr(pac::TIM1.as_ptr()) },
            Timer::Tim2 => unsafe { Gptm::from_ptr(pac::TIM2.as_ptr()) },
            Timer::Tim3 => pac::TIM3,
        }
    }
    fn clock() -> u32 {
        ch32_hal::rcc::clocks().hclk.0
    }
    fn set_remap(timer: Timer, remap: u8) {
        pac::AFIO.pcfr1().modify(|w| match timer {
            Timer::Tim1 => w.set_tim1_rm(remap),
            Timer::Tim2 => w.set_tim2_rm(remap),
            Timer::Tim3 => w.set_tim3_rm(remap),
        });
    }
    /// Clock and reset a timer; AFIO is clocked too.
    pub(crate) fn enable(timer: Timer) {
        // TIM1EN/RST is APB2 bit 11, TIM2 APB1 bit 0, TIM3 APB1 bit 1; AFIOEN APB2 bit 0.
        let rcc = pac::RCC;
        rcc.apb2pcenr().modify(|w| w.0 |= 1);
        match timer {
            Timer::Tim1 => {
                rcc.apb2pcenr().modify(|w| w.0 |= 1 << 11);
                rcc.apb2prstr().modify(|w| w.0 |= 1 << 11);
                rcc.apb2prstr().modify(|w| w.0 &= !(1 << 11));
            }
            Timer::Tim2 | Timer::Tim3 => {
                let bit = if timer == Timer::Tim2 { 1 } else { 1 << 1 };
                rcc.apb1pcenr().modify(|w| w.0 |= bit);
                rcc.apb1prstr().modify(|w| w.0 |= bit);
                rcc.apb1prstr().modify(|w| w.0 &= !bit);
            }
        }
    }

    /// Owner of the PWM timers.
    pub struct Pwm {
        tim1: Option<Peri<'static, peripherals::TIM1>>,
        tim2: Option<Peri<'static, peripherals::TIM2>>,
        tim3: Option<Peri<'static, peripherals::TIM3>>,
    }
    /// One running output. Closing it through [`Pwm::close`] stops the output.
    pub struct Channel {
        timer: Timer,
        channel: u8,
        pad: u8,
        duty: u16,
    }

    impl Pwm {
        /// Take TIM1 and TIM3. No clock or pad changes until a channel opens.
        pub fn new(
            tim1: Peri<'static, peripherals::TIM1>,
            tim3: Peri<'static, peripherals::TIM3>,
        ) -> Self {
            let mut pwm = Self::empty();
            pwm.add_tim1(tim1);
            pwm.add_tim3(tim3);
            pwm
        }
        /// Own no timers yet; add them with the `add_*` methods.
        pub const fn empty() -> Self {
            Self {
                tim1: None,
                tim2: None,
                tim3: None,
            }
        }
        /// Offer TIM1 to [`Pwm::open`].
        pub fn add_tim1(&mut self, tim1: Peri<'static, peripherals::TIM1>) {
            self.tim1 = Some(tim1);
        }
        /// Offer TIM3 to [`Pwm::open`].
        pub fn add_tim3(&mut self, tim3: Peri<'static, peripherals::TIM3>) {
            self.tim3 = Some(tim3);
        }
        /// Offer TIM2 to [`Pwm::open`]. Refused, returning the token, while
        /// TIM2 runs the time driver (`time-driver-tim2`).
        #[allow(clippy::result_large_err, reason = "ownership is returned on refusal")]
        pub fn add_tim2(
            &mut self,
            tim2: Peri<'static, peripherals::TIM2>,
        ) -> Result<(), Peri<'static, peripherals::TIM2>> {
            if super::TIM2_TIME_DRIVER {
                return Err(tim2);
            }
            self.tim2 = Some(tim2);
            Ok(())
        }
        fn owns(&self, timer: Timer) -> bool {
            match timer {
                Timer::Tim1 => self.tim1.is_some(),
                Timer::Tim2 => self.tim2.is_some() && !super::TIM2_TIME_DRIVER,
                Timer::Tim3 => self.tim3.is_some(),
            }
        }

        /// Start a constant-low output on an owned pad.
        pub fn open(&mut self, pad: u8, hz: u32) -> Result<Channel, Error> {
            let (prescale, top, achieved) = divider(clock(), hz).ok_or(Error::Frequency)?;
            let mut error = Error::NoRoute;
            for route in routes(pad) {
                if !self.owns(route.timer) {
                    if error == Error::NoRoute {
                        error = Error::Unavailable;
                    }
                    continue;
                }
                if start(route, prescale, top, achieved).is_err() {
                    error = Error::Busy;
                    continue;
                }
                crate::pad::configure(pad, crate::pad::AF_PUSH_PULL);
                return Ok(Channel {
                    timer: route.timer,
                    channel: route.channel,
                    pad,
                    duty: 0,
                });
            }
            Err(error)
        }
        /// Stop the output. The pad stays in alternate-function mode until the
        /// caller reconfigures it.
        pub fn close(&mut self, channel: Channel) {
            critical_section::with(|cs| {
                let cell = TIMERS[index(channel.timer)].borrow(cs);
                let mut t = cell.get();
                let n = usize::from(channel.channel & 3);
                let r = regs(channel.timer);
                r.ccer().modify(|w| w.set_cce(n, false));
                t.open &= !(1 << n);
                t.masks[n] = 0;
                if t.open == 0 {
                    r.ctlr1().modify(|w| w.set_cen(false));
                }
                cell.set(t);
            });
        }
    }

    /// Claim `route`'s channel, starting its timer if idle.
    fn start(route: Route, prescale: u16, top: u16, hz: u32) -> Result<(), ()> {
        critical_section::with(|cs| {
            let cell = TIMERS[index(route.timer)].borrow(cs);
            let mut t = cell.get();
            let r = regs(route.timer);
            let n = usize::from(route.channel & 3);
            if t.open == 0 {
                let remap = choose_remap(None, route.remaps).ok_or(())?;
                enable(route.timer);
                set_remap(route.timer, remap);
                r.psc().write_value(prescale);
                r.atrlr().write_value(top);
                r.ctlr1().modify(|w| w.set_arpe(true));
                r.swevgr().write(|w| w.set_ug(true));
                if route.timer != Timer::Tim3 {
                    // Advanced timers gate every output on MOE.
                    unsafe { Adtm::from_ptr(r.as_ptr()) }
                        .bdtr()
                        .modify(|w| w.set_moe(true));
                }
                r.ctlr1().modify(|w| w.set_cen(true));
                t = State {
                    remap,
                    prescale,
                    top,
                    hz,
                    ..State::IDLE
                };
            } else {
                if (t.prescale, t.top) != (prescale, top) || t.open & 1 << n != 0 {
                    return Err(());
                }
                let remap = choose_remap(Some((t.remap, t.allowed())), route.remaps).ok_or(())?;
                if remap != t.remap {
                    // Every open channel stays on its pad at the new remap.
                    set_remap(route.timer, remap);
                    t.remap = remap;
                }
            }
            r.chcvr(n).write_value(0);
            r.chctlr_output(n >> 1 & 1).modify(|w| {
                w.set_ocm(n & 1, Ocm::PWMMODE1);
                w.set_ocpe(n & 1, true);
            });
            r.ccer().modify(|w| w.set_cce(n, true));
            t.open |= 1 << n;
            t.masks[n] = route.remaps;
            cell.set(t);
            Ok(())
        })
    }

    impl Channel {
        /// Pad driven by this channel.
        pub fn pad(&self) -> u8 {
            self.pad
        }
        /// Timer driving this channel.
        pub fn timer(&self) -> Timer {
            self.timer
        }
        /// Current AFIO remap of this channel's timer.
        pub fn remap(&self) -> u8 {
            state(self.timer).remap
        }
        /// Achieved frequency in whole Hz.
        pub fn frequency(&self) -> u32 {
            state(self.timer).hz
        }
        /// Set normalized duty.
        pub fn set_duty(&mut self, duty: u16) {
            self.duty = duty;
            let top = state(self.timer).top;
            regs(self.timer)
                .chcvr(usize::from(self.channel & 3))
                .write_value(compare(top, duty));
        }
        /// Change the shared counter's frequency, keeping normalized duty.
        /// Busy while another channel of this timer is open.
        pub fn set_frequency(&mut self, hz: u32) -> Result<u32, Error> {
            let (prescale, top, achieved) = divider(clock(), hz).ok_or(Error::Frequency)?;
            critical_section::with(|cs| {
                let cell = TIMERS[index(self.timer)].borrow(cs);
                let mut t = cell.get();
                if t.open != 1 << self.channel {
                    return Err(Error::Busy);
                }
                let r = regs(self.timer);
                r.psc().write_value(prescale);
                r.atrlr().write_value(top);
                r.chcvr(usize::from(self.channel & 3))
                    .write_value(compare(top, self.duty));
                r.swevgr().write(|w| w.set_ug(true));
                (t.prescale, t.top, t.hz) = (prescale, top, achieved);
                cell.set(t);
                Ok(achieved)
            })
        }
    }

    impl embedded_hal::pwm::ErrorType for Channel {
        type Error = core::convert::Infallible;
    }
    /// Duty in 1/65535 steps, independent of the frequency.
    impl embedded_hal::pwm::SetDutyCycle for Channel {
        fn max_duty_cycle(&self) -> u16 {
            u16::MAX
        }
        fn set_duty_cycle(&mut self, duty: u16) -> Result<(), Self::Error> {
            self.set_duty(duty);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tim::Package;
    use std::vec::Vec;

    #[test]
    fn dividers_keep_resolution_and_report_achieved_rates() {
        assert_eq!(divider(48_000_000, 1000), Some((0, 47_999, 1000)));
        assert_eq!(divider(48_000_000, 50), Some((14, 63_999, 50)));
        assert_eq!(divider(48_000_000, 24_000_000), Some((0, 1, 24_000_000)));
        assert_eq!(divider(48_000_000, 30_000_000), None);
        assert_eq!(divider(48_000_000, 0), None);
        assert!(divider(48_000_000, 1).is_some());
    }

    #[test]
    fn duty_extremes_are_constant_levels() {
        assert_eq!(compare(47_999, 0), 0);
        assert_eq!(compare(47_999, 65535), 48_000);
        assert_eq!(compare(47_999, 32768), 24_000);
        assert_eq!(compare(65535, 65535), 65535);
    }

    fn first(package: Package, pad: u8) -> Option<(Timer, u8, u8)> {
        routes_for(package, pad)
            .next()
            .map(|r| (r.timer, r.channel, r.remaps))
    }

    #[test]
    fn tim1_and_tim3_routes_are_unchanged_and_preferred() {
        use Package::*;
        for (pad, channel) in [(41, 0), (42, 1), (43, 2)] {
            assert_eq!(first(Lqfp48, pad), Some((Timer::Tim1, channel, 0b100)));
        }
        assert_eq!(first(Lqfp48, 44), Some((Timer::Tim1, 3, 0b100)));
        assert_eq!(first(Qfn28, 64), Some((Timer::Tim1, 0, 0b1000)));
        assert_eq!(first(Qfn28, 67), Some((Timer::Tim1, 3, 0b1000)));
        assert_eq!(first(Lqfp48, 6), Some((Timer::Tim3, 0, 0b1)));
        assert_eq!(first(Lqfp48, 7), Some((Timer::Tim3, 1, 0b1)));
        assert_eq!(first(Lqfp48, 36), Some((Timer::Tim3, 0, 0b10)));
        assert_eq!(first(Lqfp48, 37), Some((Timer::Tim3, 1, 0b10)));
        assert_eq!(first(Lqfp48, 3), Some((Timer::Tim3, 0, 0b1000)));
        assert_eq!(first(Lqfp48, 4), Some((Timer::Tim3, 1, 0b1000)));
        assert_eq!(first(Qfn28, 37), None); // PB5 shares PB1's pad
    }

    #[test]
    fn tim2_adds_routes_and_backs_up_shared_pads() {
        use Package::*;
        assert_eq!(first(Lqfp48, 0), Some((Timer::Tim2, 0, 0b101)));
        assert_eq!(first(Lqfp48, 1), Some((Timer::Tim2, 1, 0b101)));
        assert_eq!(first(Lqfp48, 2), Some((Timer::Tim2, 2, 0b11)));
        assert_eq!(first(Lqfp48, 35), Some((Timer::Tim2, 2, 0b1100)));
        assert_eq!(first(Lqfp48, 12), Some((Timer::Tim2, 1, 0b10_0000)));
        assert_eq!(first(Lqfp48, 13), Some((Timer::Tim2, 2, 0b10_0000)));
        assert_eq!(first(Lqfp48, 78), Some((Timer::Tim2, 1, 0b100_0000)));
        assert_eq!(first(Lqfp48, 79), Some((Timer::Tim2, 2, 0b100_0000)));
        let pa3: Vec<_> = routes_for(Lqfp48, 3).map(|r| r.timer).collect();
        assert_eq!(pa3, [Timer::Tim3, Timer::Tim2]);
        let pc0: Vec<_> = routes_for(Qfn28, 64).map(|r| (r.timer, r.remaps)).collect();
        assert_eq!(pc0, [(Timer::Tim1, 0b1000), (Timer::Tim2, 0b110_0000)]);
        // Not bonded on QFN28, or not bonded at all on LQFP48.
        assert_eq!(first(Qfn28, 12), None);
        assert_eq!(first(Lqfp48, 47), None);
        assert_eq!(first(Lqfp48, 64), None);
    }

    #[test]
    fn usb_swd_and_reset_pads_are_never_routed() {
        for package in [Package::Qfn28, Package::Lqfp48] {
            for pad in [21, 80, 81, 82, 83] {
                assert_eq!(first(package, pad), None);
            }
        }
        // No offered route enables a CHxN output, so PA21 (RST) at TIM2 remap
        // 0 and the USB/SWD pads at TIM1 remaps 0/1 and TIM3 remap 2 stay idle.
        for pad in 0..96 {
            for route in routes_for(Package::Lqfp48, pad) {
                if route.timer == Timer::Tim1 {
                    assert_eq!(route.remaps & 0b11, 0);
                }
                if route.timer == Timer::Tim3 {
                    assert_eq!(route.remaps & 0b100, 0);
                }
            }
        }
    }

    #[test]
    fn route_table_matches_the_timer_tables() {
        use crate::tim::Signal;
        let offered = |timer| match timer {
            Timer::Tim1 => 0b1100,
            Timer::Tim2 => 0b111_1111,
            Timer::Tim3 => 0b1011,
        };
        let mut derived = Vec::new();
        for timer in [Timer::Tim1, Timer::Tim3, Timer::Tim2] {
            for channel in 0..4 {
                for pad in 0..96 {
                    let remaps = tim::remap_mask(timer, Signal::Ch(channel), pad) & offered(timer);
                    if remaps != 0 {
                        derived.push((pad, timer, channel, remaps));
                    }
                }
            }
        }
        let mut table = ROUTES.to_vec();
        let key = |r: &(u8, Timer, u8, u8)| (r.1 as u8, r.2, r.0);
        table.sort_by_key(key);
        derived.sort_by_key(key);
        assert_eq!(table, derived);
    }

    #[test]
    fn remaps_follow_every_open_channel() {
        // Idle: the lowest allowed remap.
        assert_eq!(choose_remap(None, 0b101), Some(0));
        assert_eq!(choose_remap(None, 0b1100), Some(2));
        // PA0 open at remap 0 (allows 0 and 2); PA2 (0, 1) keeps remap 0.
        assert_eq!(choose_remap(Some((0, 0b101)), 0b11), Some(0));
        // PA0 at remap 0; PB3 (2, 3) moves the timer to remap 2.
        assert_eq!(choose_remap(Some((0, 0b101)), 0b1100), Some(2));
        // PA0 and PA2 open (remap 0 only); PB3 is refused.
        assert_eq!(choose_remap(Some((0, 0b1)), 0b1100), None);
        // A route that only fits another remap is refused while one channel runs.
        assert_eq!(choose_remap(Some((2, 0b100)), 0b1000), None);
    }
}
