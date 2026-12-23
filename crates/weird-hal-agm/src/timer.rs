//! GPTIMER0 to GPTIMER4, the processor's general-purpose timers.
//!
//! Each timer has four channels. A channel drives a PWM output or captures
//! the counter on an input edge. The fabric image carries the channel lines
//! to pads, so a handle comes from a `gptimer0` to `gptimer4` core in the
//! project's fabric. The counter and prescaler are used as 16 bits.

use core::ptr::{read_volatile, write_volatile};

const APB_RESET: *mut u32 = 0x0300_0040 as *mut u32;
const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;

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

/// GPTIMER `N`.
pub struct Timer<const N: usize> {
    clock_hz: u32,
}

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
    const BASE: usize = 0x4002_0000 + 0x1000 * N;
    const CR1: *mut u32 = Self::BASE as *mut u32;
    const SMCR: *mut u32 = (Self::BASE + 0x08) as *mut u32;
    const DIER: *mut u32 = (Self::BASE + 0x0c) as *mut u32;
    const SR: *mut u32 = (Self::BASE + 0x10) as *mut u32;
    const EGR: *mut u32 = (Self::BASE + 0x14) as *mut u32;
    const CCER: *mut u32 = (Self::BASE + 0x20) as *mut u32;
    const CNT: *mut u32 = (Self::BASE + 0x24) as *mut u32;
    const PSC: *mut u32 = (Self::BASE + 0x28) as *mut u32;
    const ARR: *mut u32 = (Self::BASE + 0x2c) as *mut u32;
    const BDTR: *mut u32 = (Self::BASE + 0x44) as *mut u32;

    const fn ccmr(channel: usize) -> *mut u32 {
        (Self::BASE + 0x18 + 4 * (channel / 2)) as *mut u32
    }

    const fn ccr(channel: usize) -> *mut u32 {
        (Self::BASE + 0x34 + 4 * channel) as *mut u32
    }

    /// Reset the timer and hand the lanes in `lanes` to it: bit k for
    /// channel k's output, bit 4 + k for its input.
    ///
    /// # Safety
    /// The loaded fabric image must route those lanes, `clock_hz` must be the
    /// current system clock, and no other handle to this timer may exist.
    pub unsafe fn new(clock_hz: u32, lanes: u32) -> Self {
        let enable = 1 << (16 + N);
        let port = 1 + N / 2;
        let first = 4 * (N as u32 % 2);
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
            write_volatile(Self::BDTR, BDTR_MOE);
        }
        Self { clock_hz }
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
            write_volatile(Self::CR1, 0);
            write_volatile(Self::PSC, prescale.clamp(1, 0x1_0000) - 1);
            write_volatile(Self::ARR, period.clamp(2, 0x1_0000) - 1);
            write_volatile(Self::EGR, EGR_UG);
            write_volatile(Self::CR1, CR1_ARPE | CR1_CEN);
        }
    }

    /// Counter ticks per second.
    pub fn tick_hz(&self) -> u32 {
        // SAFETY: registers owned through this handle.
        self.clock_hz / (unsafe { read_volatile(Self::PSC) } + 1)
    }

    /// Ticks in one period.
    pub fn period(&self) -> u32 {
        // SAFETY: registers owned through this handle.
        unsafe { read_volatile(Self::ARR) + 1 }
    }

    /// The counter.
    pub fn count(&self) -> u32 {
        // SAFETY: registers owned through this handle.
        unsafe { read_volatile(Self::CNT) }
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
            let enable = read_volatile(Self::CCER) & !(0xf << (4 * channel));
            write_volatile(Self::CCER, enable);
            let mode = read_volatile(Self::ccmr(channel)) & !(0xff << shift);
            write_volatile(Self::ccmr(channel), mode | OC_PWM1_PRELOAD << shift);
            write_volatile(Self::ccr(channel), high);
            write_volatile(Self::CCER, enable | 1 << (4 * channel));
        }
    }

    /// Capture the counter into channel `channel` on each `edge` of its input.
    pub fn capture(&mut self, channel: usize, edge: Edge) {
        let channel = channel & 3;
        let shift = 8 * (channel % 2);
        let polarity = if edge == Edge::Falling { 2 } else { 0 };
        // SAFETY: registers owned through this handle.
        unsafe {
            let enable = read_volatile(Self::CCER) & !(0xf << (4 * channel));
            write_volatile(Self::CCER, enable);
            let mode = read_volatile(Self::ccmr(channel)) & !(0xff << shift);
            write_volatile(Self::ccmr(channel), mode | CC_INPUT << shift);
            write_volatile(Self::CCER, enable | (1 | polarity) << (4 * channel));
            write_volatile(Self::SR, !(1 << (1 + channel)));
        }
    }

    /// The counter at the latest edge on channel `channel`'s input since the
    /// last call, if there was one.
    pub fn take_capture(&mut self, channel: usize) -> Option<u32> {
        let channel = channel & 3;
        // SAFETY: registers owned through this handle.
        unsafe {
            if read_volatile(Self::SR) & 1 << (1 + channel) == 0 {
                return None;
            }
            // Reading the capture register clears the flag.
            Some(read_volatile(Self::ccr(channel)))
        }
    }

    /// Raise interrupt [`irq::GPTIMER0`](crate::irq::GPTIMER0) + `N` at the
    /// end of every period, or stop.
    pub fn listen(&mut self, update: bool) {
        // SAFETY: registers owned through this handle.
        unsafe { write_volatile(Self::DIER, update as u32) }
    }

    /// Whether a period ended since the last call. Taking it lowers the
    /// interrupt. Needs no handle, so an interrupt handler can call it.
    pub fn take_update() -> bool {
        // SAFETY: clears only this timer's update flag; the other flags are
        // written as ones, which leaves them.
        unsafe {
            let ended = read_volatile(Self::SR) & 1 != 0;
            write_volatile(Self::SR, !1);
            ended
        }
    }

    /// Count a quadrature encoder on inputs `in0` and `in1`: the counter
    /// steps once on every edge of either, up when `in0` leads and down when
    /// `in1` does, wrapping at 16 bits. Read it with [`Timer::count`].
    pub fn start_encoder(&mut self) {
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(Self::CR1, 0);
            write_volatile(Self::CCER, 0);
            write_volatile(Self::ccmr(0), CC_INPUT | CC_INPUT << 8);
            write_volatile(Self::SMCR, SMS_ENCODER_X4);
            write_volatile(Self::PSC, 0);
            write_volatile(Self::ARR, 0xffff);
            write_volatile(Self::EGR, EGR_UG);
            write_volatile(Self::CNT, 0);
            write_volatile(Self::CCER, 1 | 1 << 4);
            write_volatile(Self::CR1, CR1_CEN);
        }
    }

    /// Drive channel `channel` high once, for `high` ticks after a delay of
    /// `delay` ticks (at least 1), then stop the counter. Set the tick with
    /// [`Timer::set_ticks`] first.
    pub fn one_pulse(&mut self, channel: usize, delay: u32, high: u32) {
        let channel = channel & 3;
        let shift = 8 * (channel % 2);
        let delay = delay.clamp(1, 0xfffe);
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(Self::CR1, 0);
            write_volatile(Self::SMCR, 0);
            write_volatile(Self::ARR, (delay + high.max(1)).min(0x1_0000) - 1);
            let enable = read_volatile(Self::CCER) & !(0xf << (4 * channel));
            write_volatile(Self::CCER, enable);
            let mode = read_volatile(Self::ccmr(channel)) & !(0xff << shift);
            write_volatile(Self::ccmr(channel), mode | OC_PWM2 << shift);
            write_volatile(Self::ccr(channel), delay);
            write_volatile(Self::CCER, enable | 1 << (4 * channel));
            write_volatile(Self::EGR, EGR_UG);
            write_volatile(Self::SR, 0);
            write_volatile(Self::CR1, CR1_OPM | CR1_CEN);
        }
    }

    /// Stop the counter. Outputs keep their level.
    pub fn stop(&mut self) {
        // SAFETY: registers owned through this handle.
        unsafe { write_volatile(Self::CR1, 0) }
    }
}
