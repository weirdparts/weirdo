//! Embassy uses the free-running machine timer for elapsed time and a
//! one-shot countdown for alarms. TIMER1 is reserved as its IRQ is shared.
use crate::{
    countdown::{Countdown, Mode, Prescale},
    irq, system,
};
use core::{cell::RefCell, task::Waker};
use critical_section::Mutex;
use embassy_time_driver::Driver;
use embassy_time_queue_utils::Queue;
#[cfg(target_arch = "riscv32")]
use riscv as _; // single-hart critical sections

struct Clock {
    queue: Queue,
    alarm: Countdown<3>,
    epoch: u64,
    mhz: u32,
}

const TICKS_PER_US: u64 = embassy_time_driver::TICK_HZ / 1_000_000;

impl Clock {
    fn now(&self) -> u64 {
        system::mtime().wrapping_sub(self.epoch) * TICKS_PER_US / u64::from(self.mhz)
    }

    fn arm(&mut self) {
        self.alarm.stop();
        self.alarm.clear();
        loop {
            let now = self.now();
            let next = self.queue.next_expiration(now);
            if next == u64::MAX {
                return;
            }
            let Some(delta) = next.checked_sub(self.now()) else {
                continue;
            };
            // Long sleeps re-arm at each 32-bit boundary.
            let cycles = delta
                .saturating_mul(u64::from(self.mhz))
                .div_ceil(TICKS_PER_US);
            self.alarm.start(
                cycles.min(u64::from(u32::MAX)) as u32,
                Prescale::By1,
                Mode::OneShot,
                true,
            );
            return;
        }
    }
}

struct Time(Mutex<RefCell<Option<Clock>>>);
embassy_time_driver::time_driver_impl!(static TIME: Time = Time(Mutex::new(RefCell::new(None))));

impl Time {
    fn with<R>(&self, f: impl FnOnce(&mut Clock) -> R) -> R {
        critical_section::with(|cs| {
            let mut clock = self.0.borrow(cs).borrow_mut();
            f(clock
                .as_mut()
                .expect("call board::init() before using Embassy time"))
        })
    }
}

impl Driver for Time {
    fn now(&self) -> u64 {
        self.with(|c| c.now())
    }
    fn schedule_wake(&self, at: u64, waker: &Waker) {
        self.with(|c| {
            if c.queue.schedule_wake(at, waker) {
                c.arm();
            }
        });
    }
}

pub(crate) fn init(hz: u32) {
    critical_section::with(|cs| {
        let mut clock = TIME.0.borrow(cs).borrow_mut();
        assert!(clock.is_none());
        system::set_mtime_prescaler(0);
        *clock = Some(Clock {
            queue: Queue::new(),
            alarm: Countdown::new(),
            epoch: system::mtime(),
            mhz: hz / 1_000_000,
        });
    });
    // SAFETY: the time-driver feature removes both counters from Peripherals.
    unsafe { irq::Interrupt::new(irq::TIMER1) }.enable(|| TIME.with(Clock::arm));
}
