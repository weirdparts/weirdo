use super::{Clock, Device, Problem, Problems, time};
use crate::sim::Sim;
use alloc::{format, vec::Vec};

/// A motor controller that takes DShot.
#[derive(Clone, Debug)]
pub struct Esc {
    pin: usize,
    clock: Clock,
    /// How long a bit takes, in ns.
    bit: u64,
    level: bool,
    since: u64,
    rose: Option<u64>,
    bits: Vec<bool>,
    /// The throttle of each frame, 0 to 2047.
    pub throttles: Vec<u16>,
    problems: Problems,
}

impl Esc {
    /// One for DShot `kilobits`, such as 600.
    pub fn new(pin: usize, kilobits: u32, clock_hz: u32) -> Self {
        Self {
            pin,
            clock: Clock(clock_hz),
            bit: 1_000_000 / u64::from(kilobits.max(1)),
            level: false,
            since: 0,
            rose: None,
            bits: Vec::new(),
            throttles: Vec::new(),
            problems: Problems::default(),
        }
    }

    fn frame(&mut self, now: u64) {
        let count = self.bits.len();
        let word = self.bits.drain(..).fold(0u16, |w, b| w << 1 | u16::from(b));
        if count != 16 {
            self.problems.add("length", now, || {
                format!("a frame has {count} bits, not 16")
            });
            return;
        }
        let value = word >> 4;
        let sum = (value ^ value >> 4 ^ value >> 8) & 15;
        if word & 15 == sum {
            self.throttles.push(value >> 1);
        } else {
            self.problems.add("sum", now, || {
                let got = word & 15;
                format!("the checksum of a frame is {got}, but {sum} fits its bits")
            });
        }
    }
}

impl Device for Esc {
    fn clock(&mut self, sim: &mut Sim) {
        let now = sim.clocks();
        let level = sim.level(self.pin) && !sim.floating(self.pin);
        if level == self.level {
            let rests = !level && self.clock.ns(now - self.since) > 2 * self.bit;
            if rests && self.rose.take().is_some() {
                self.frame(now);
            }
            return;
        }
        let took = self.clock.ns(now - self.since);
        self.level = level;
        self.since = now;
        if level {
            if let Some(rose) = self.rose.replace(now) {
                let whole = self.clock.ns(now - rose);
                let bit = self.bit;
                // The controllers follow the speed only so far.
                if whole.abs_diff(bit) * 20 > bit {
                    self.problems.add("bit", rose, || {
                        format!("a bit takes {}, not {}", time(whole), time(bit))
                    });
                }
            }
            return;
        }
        let one = took * 16 > self.bit * 9;
        self.bits.push(one);
        let right = self.bit * if one { 6 } else { 3 } / 8;
        if took.abs_diff(right) * 10 > self.bit {
            self.problems.add(["0", "1"][usize::from(one)], now, || {
                let (took, right) = (time(took), time(right));
                format!("a {} is high for {took}, not {right}", u8::from(one))
            });
        }
    }
    fn idle(&self, _: u64) -> bool {
        self.rose.is_none()
    }
    fn problems(&self) -> &[Problem] {
        &self.problems.0
    }
}
