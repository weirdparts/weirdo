pub(crate) trait Counter {
    fn high(&self) -> u32;
    fn low(&self) -> u32;
}

pub(crate) fn read_counter(counter: &impl Counter) -> u64 {
    loop {
        let high = counter.high();
        let low = counter.low();
        if counter.high() == high {
            return (u64::from(high) << 32) | u64::from(low);
        }
    }
}

#[cfg(feature = "embassy-time-driver")]
pub(crate) trait Alarm {
    fn now(&self) -> u64;
    fn set(&self, at: u64);
}

#[cfg(feature = "embassy-time-driver")]
pub(crate) fn arm_next(alarm: &impl Alarm, mut next_expiration: impl FnMut(u64) -> u64) {
    loop {
        let at = next_expiration(alarm.now());
        alarm.set(at);
        // A deadline can pass between reading the counter and programming MTIMECMP.
        // Drain newly expired timers before leaving the critical section.
        if at == u64::MAX || at > alarm.now() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;
    struct Rollover {
        high_reads: Cell<u32>,
    }
    impl Counter for Rollover {
        fn high(&self) -> u32 {
            let reads = self.high_reads.get();
            self.high_reads.set(reads + 1);
            if reads == 0 { 5 } else { 6 }
        }
        fn low(&self) -> u32 {
            7
        }
    }
    #[test]
    fn retries_if_low_word_rolls_over() {
        let counter = Rollover {
            high_reads: Cell::new(0),
        };
        assert_eq!(read_counter(&counter), (6_u64 << 32) | 7);
        assert_eq!(counter.high_reads.get(), 4);
    }

    #[cfg(feature = "embassy-time-driver")]
    #[test]
    fn handles_deadline_passing_during_arm_and_disarms_empty_queue() {
        use core::cell::RefCell;
        struct Mock {
            now: Cell<u64>,
            writes: RefCell<std::vec::Vec<u64>>,
        }
        impl Alarm for Mock {
            fn now(&self) -> u64 {
                self.now.get()
            }
            fn set(&self, at: u64) {
                self.writes.borrow_mut().push(at);
                if at == 11 {
                    self.now.set(12);
                }
            }
        }
        let alarm = Mock {
            now: Cell::new(10),
            writes: RefCell::new(std::vec![]),
        };
        let mut woke = false;
        arm_next(&alarm, |now| {
            if now >= 11 {
                woke = true;
                u64::MAX
            } else {
                11
            }
        });
        assert!(woke);
        assert_eq!(*alarm.writes.borrow(), [11, u64::MAX]);
    }
}
