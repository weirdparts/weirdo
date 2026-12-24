//! GPTIMER0 to GPTIMER4, the processor's general-purpose timers.
//!
//! Each timer has four channels. A channel drives a PWM output or captures
//! the counter on an input edge. The fabric image carries the channel lines
//! to pads, so a handle comes from a `gptimer0` to `gptimer4` core in the
//! project's fabric. The counter and prescaler are used as 16 bits.

use core::ptr::{read_volatile, write_volatile};

const APB_RESET: *mut u32 = 0x0300_0040 as *mut u32;
const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;

const CR1: usize = 0;
const SMCR: usize = 0x08;
const DIER: usize = 0x0c;
const SR: usize = 0x10;
const EGR: usize = 0x14;
const CCER: usize = 0x20;
const CNT: usize = 0x24;
const PSC: usize = 0x28;
const ARR: usize = 0x2c;
const BDTR: usize = 0x44;

const CR1_CEN: u32 = 1;
const CR1_OPM: u32 = 1 << 3;
const CR1_ARPE: u32 = 1 << 7;
const SMS_ENCODER_X4: u32 = 3;
const OC_PWM2: u32 = 7 << 4;
const EGR_UG: u32 = 1;
const BDTR_MOE: u32 = 1 << 15;
const OC_PWM1_PRELOAD: u32 = 6 << 4 | 1 << 3;
const CC_INPUT: u32 = 1;

/// Input edge that captures the counter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    /// Low to high.
    Rising,
    /// High to low.
    Falling,
}

const fn register(number: usize, offset: usize) -> *mut u32 {
    (0x4002_0000 + 0x1000 * number + offset) as *mut u32
}

/// A GPTIMER whose number the program chooses while it runs.
pub struct AnyTimer {
    number: usize,
    clock_hz: u32,
}

/// GPTIMER `N`, with the methods of [`AnyTimer`].
pub struct Timer<const N: usize>(AnyTimer);

/// The processor's GPTIMER0.
pub type Timer0 = Timer<0>;
/// The processor's GPTIMER1.
pub type Timer1 = Timer<1>;
/// The processor's GPTIMER2.
pub type Timer2 = Timer<2>;
/// The processor's GPTIMER3.
pub type Timer3 = Timer<3>;
/// The processor's GPTIMER4.
pub type Timer4 = Timer<4>;

impl<const N: usize> Timer<N> {
    /// Reset the timer and hand the lanes in `lanes` to it: bit k for
    /// channel k's output, bit 4 + k for its input.
    ///
    /// # Safety
    /// The loaded fabric image must route those lanes, `clock_hz` must be the
    /// current system clock, and no other handle to this timer may exist.
    pub unsafe fn new(clock_hz: u32, lanes: u32) -> Self {
        // SAFETY: forwarded to the caller.
        Self(unsafe { AnyTimer::new(N, clock_hz, lanes) })
    }

    /// Whether a period ended since the last call. Taking it lowers the
    /// interrupt. Needs no handle, so an interrupt handler can call it.
    pub fn take_update() -> bool {
        // SAFETY: clears only this timer's update flag; the other flags are
        // written as ones, which leaves them.
        unsafe {
            let ended = read_volatile(register(N, SR)) & 1 != 0;
            write_volatile(register(N, SR), !1);
            ended
        }
    }
}

impl<const N: usize> core::ops::Deref for Timer<N> {
    type Target = AnyTimer;
    fn deref(&self) -> &AnyTimer {
        &self.0
    }
}

impl<const N: usize> core::ops::DerefMut for Timer<N> {
    fn deref_mut(&mut self) -> &mut AnyTimer {
        &mut self.0
    }
}

impl AnyTimer {
    const fn register(&self, offset: usize) -> *mut u32 {
        register(self.number, offset)
    }

    /// # Safety
    /// This timer must have been started, and `clock_hz` must be its clock.
    /// Two handles must not be used at the same time.
    pub const unsafe fn steal(number: usize, clock_hz: u32) -> Self {
        Self { number, clock_hz }
    }

    /// The channels driving their output, bit k for channel k.
    pub fn outputs(&self) -> u8 {
        // SAFETY: registers owned through this handle.
        let enabled = unsafe { read_volatile(self.register(CCER)) };
        (0..4).fold(0, |all, k| all | (enabled >> (4 * k) & 1) << k) as u8
    }

    /// Turn off channel `channel`'s output.
    pub fn release(&mut self, channel: usize) {
        // SAFETY: registers owned through this handle.
        unsafe {
            let enabled = read_volatile(self.register(CCER));
            write_volatile(self.register(CCER), enabled & !(1 << (4 * (channel & 3))));
        }
    }

    const fn ccmr(&self, channel: usize) -> *mut u32 {
        self.register(0x18 + 4 * (channel / 2))
    }

    const fn ccr(&self, channel: usize) -> *mut u32 {
        self.register(0x34 + 4 * channel)
    }

    /// # Safety
    /// As [`Timer::new`], for timer `number`, 0 to 4.
    pub unsafe fn new(number: usize, clock_hz: u32, lanes: u32) -> Self {
        let timer = Self { number, clock_hz };
        let enable = 1 << (16 + number);
        let port = 1 + number / 2;
        let first = 4 * (number as u32 % 2);
        // SAFETY: fixed registers of this part, owned through this handle.
        unsafe {
            write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | enable);
            write_volatile(APB_RESET, read_volatile(APB_RESET) | enable);
            write_volatile(APB_RESET, read_volatile(APB_RESET) & !enable);
            for channel in 0..4 {
                if lanes & (0x11 << channel) != 0 {
                    crate::uart::peripheral_lane((port, first + channel));
                }
            }
            write_volatile(timer.register(BDTR), BDTR_MOE);
        }
        timer
    }

    /// Run the counter at `hz` periods per second and return the number of
    /// counter ticks in one period. Duty cycles are kept as ticks, so set
    /// them again after this.
    pub fn set_frequency(&mut self, hz: u32) -> u32 {
        let total = (self.clock_hz / hz.max(1)).max(2);
        let prescale = total.div_ceil(0x1_0000).max(1);
        let period = (total / prescale).clamp(2, 0x1_0000);
        self.set_ticks(prescale, period);
        period
    }

    /// Run the counter at the system clock divided by `prescale` (1 to
    /// 65536), wrapping every `period` ticks (2 to 65536).
    pub fn set_ticks(&mut self, prescale: u32, period: u32) {
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(self.register(CR1), 0);
            write_volatile(self.register(PSC), prescale.clamp(1, 0x1_0000) - 1);
            write_volatile(self.register(ARR), period.clamp(2, 0x1_0000) - 1);
            write_volatile(self.register(EGR), EGR_UG);
            write_volatile(self.register(CR1), CR1_ARPE | CR1_CEN);
        }
    }

    /// Counter ticks per second.
    pub fn tick_hz(&self) -> u32 {
        // SAFETY: registers owned through this handle.
        self.clock_hz / (unsafe { read_volatile(self.register(PSC)) } + 1)
    }

    /// Ticks in one period.
    pub fn period(&self) -> u32 {
        // SAFETY: registers owned through this handle.
        unsafe { read_volatile(self.register(ARR)) + 1 }
    }

    /// The counter.
    pub fn count(&self) -> u32 {
        // SAFETY: registers owned through this handle.
        unsafe { read_volatile(self.register(CNT)) }
    }

    /// Drive channel `channel` (0 to 3) high for `per_mille` thousandths of
    /// each period.
    pub fn set_duty(&mut self, channel: usize, per_mille: u32) {
        let period = self.period();
        let share = per_mille.min(1000);
        self.set_high_ticks(
            channel,
            period / 1000 * share + period % 1000 * share / 1000,
        );
    }

    /// Drive channel `channel` high for the first `high` ticks of each period.
    pub fn set_high_ticks(&mut self, channel: usize, high: u32) {
        let channel = channel & 3;
        let shift = 8 * (channel % 2);
        // SAFETY: registers owned through this handle.
        unsafe {
            // A channel's direction only changes while the channel is off,
            // and its compare value only takes once it is an output.
            let enable = read_volatile(self.register(CCER)) & !(0xf << (4 * channel));
            write_volatile(self.register(CCER), enable);
            let mode = read_volatile(self.ccmr(channel)) & !(0xff << shift);
            write_volatile(self.ccmr(channel), mode | OC_PWM1_PRELOAD << shift);
            write_volatile(self.ccr(channel), high);
            write_volatile(self.register(CCER), enable | 1 << (4 * channel));
        }
    }

    /// Capture the counter into channel `channel` on each `edge` of its input.
    pub fn capture(&mut self, channel: usize, edge: Edge) {
        let channel = channel & 3;
        let shift = 8 * (channel % 2);
        let polarity = if edge == Edge::Falling { 2 } else { 0 };
        // SAFETY: registers owned through this handle.
        unsafe {
            let enable = read_volatile(self.register(CCER)) & !(0xf << (4 * channel));
            write_volatile(self.register(CCER), enable);
            let mode = read_volatile(self.ccmr(channel)) & !(0xff << shift);
            write_volatile(self.ccmr(channel), mode | CC_INPUT << shift);
            write_volatile(
                self.register(CCER),
                enable | (1 | polarity) << (4 * channel),
            );
            write_volatile(self.register(SR), !(1 << (1 + channel)));
        }
    }

    /// The counter at the latest edge on channel `channel`'s input since the
    /// last call, if there was one.
    pub fn take_capture(&mut self, channel: usize) -> Option<u32> {
        let channel = channel & 3;
        // SAFETY: registers owned through this handle.
        unsafe {
            if read_volatile(self.register(SR)) & 1 << (1 + channel) == 0 {
                return None;
            }
            // Reading the capture register clears the flag.
            Some(read_volatile(self.ccr(channel)))
        }
    }

    /// Raise interrupt [`irq::GPTIMER0`](crate::irq::GPTIMER0) + `N` at the
    /// end of every period, or stop.
    pub fn listen(&mut self, update: bool) {
        // SAFETY: registers owned through this handle.
        unsafe { write_volatile(self.register(DIER), update as u32) }
    }

    /// Count a quadrature encoder on inputs `in0` and `in1`: the counter
    /// steps once on every edge of either, up when `in0` leads and down when
    /// `in1` does, wrapping at 16 bits. Read it with [`count`](Self::count).
    pub fn start_encoder(&mut self) {
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(self.register(CR1), 0);
            write_volatile(self.register(CCER), 0);
            write_volatile(self.ccmr(0), CC_INPUT | CC_INPUT << 8);
            write_volatile(self.register(SMCR), SMS_ENCODER_X4);
            write_volatile(self.register(PSC), 0);
            write_volatile(self.register(ARR), 0xffff);
            write_volatile(self.register(EGR), EGR_UG);
            write_volatile(self.register(CNT), 0);
            write_volatile(self.register(CCER), 1 | 1 << 4);
            write_volatile(self.register(CR1), CR1_CEN);
        }
    }

    /// Drive channel `channel` high once, for `high` ticks after a delay of
    /// `delay` ticks (at least 1), then stop the counter. Set the tick with
    /// [`set_ticks`](Self::set_ticks) first.
    pub fn one_pulse(&mut self, channel: usize, delay: u32, high: u32) {
        let channel = channel & 3;
        let shift = 8 * (channel % 2);
        let delay = delay.clamp(1, 0xfffe);
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(self.register(CR1), 0);
            write_volatile(self.register(SMCR), 0);
            write_volatile(self.register(ARR), (delay + high.max(1)).min(0x1_0000) - 1);
            let enable = read_volatile(self.register(CCER)) & !(0xf << (4 * channel));
            write_volatile(self.register(CCER), enable);
            let mode = read_volatile(self.ccmr(channel)) & !(0xff << shift);
            write_volatile(self.ccmr(channel), mode | OC_PWM2 << shift);
            write_volatile(self.ccr(channel), delay);
            write_volatile(self.register(CCER), enable | 1 << (4 * channel));
            write_volatile(self.register(EGR), EGR_UG);
            write_volatile(self.register(SR), 0);
            write_volatile(self.register(CR1), CR1_OPM | CR1_CEN);
        }
    }

    /// Stop the counter. Outputs keep their level.
    pub fn stop(&mut self) {
        // SAFETY: registers owned through this handle.
        unsafe { write_volatile(self.register(CR1), 0) }
    }
}
