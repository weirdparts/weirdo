use super::{mmio, timer};
use crate::timing::{Alarm, arm_next};
use core::{cell::RefCell, task::Waker};
use critical_section::Mutex;
use embassy_time_driver::Driver;
use embassy_time_queue_utils::Queue;

struct TimerDriver {
    queue: Mutex<RefCell<Queue>>,
}
embassy_time_driver::time_driver_impl!(static DRIVER: TimerDriver = TimerDriver {
    queue: Mutex::new(RefCell::new(Queue::new())),
});

impl Alarm for timer::CoreTimer {
    fn now(&self) -> u64 {
        timer::now()
    }
    fn set(&self, at: u64) {
        timer::set_compare(at);
    }
}

impl Driver for TimerDriver {
    // The core counter is running before this SRAM image is entered; no reset
    // of its epoch is performed, including when the HAL is initialized later.
    fn now(&self) -> u64 {
        timer::now()
    }
    fn schedule_wake(&self, at: u64, waker: &Waker) {
        critical_section::with(|cs| {
            let mut queue = self.queue.borrow(cs).borrow_mut();
            if queue.schedule_wake(at, waker) {
                arm_next(&timer::CoreTimer, |now| queue.next_expiration(now));
            }
        });
    }
}

pub(crate) fn init() {
    critical_section::with(|cs| {
        let mut queue = DRIVER.queue.borrow(cs).borrow_mut();
        arm_next(&timer::CoreTimer, |now| queue.next_expiration(now));
        mmio::enable_irq(7);
    });
}

pub(crate) fn on_interrupt() {
    critical_section::with(|cs| {
        let mut queue = DRIVER.queue.borrow(cs).borrow_mut();
        arm_next(&timer::CoreTimer, |now| queue.next_expiration(now));
    });
}
