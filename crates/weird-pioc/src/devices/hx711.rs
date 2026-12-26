use super::{Clock, Device, Problem, Problems, time};
use crate::sim::{External, Sim};
use alloc::format;

/// An HX711, which measures a load cell. Its data is on one pin, and the
/// program clocks it out with the other one.
#[derive(Clone, Debug)]
pub struct Hx711 {
    data: usize,
    clock: Clock,
    /// What it measures.
    pub value: i32,
    /// How many times the program read a value.
    pub reads: usize,
    high: bool,
    since: u64,
    /// The rising edges since the last value.
    edges: u32,
    /// When the next value is there.
    ready: u64,
    problems: Problems,
}

impl Hx711 {
    /// The time between two values, at 80 a second.
    const EVERY_US: u64 = 12_500;

    /// Its data is on the pin `data`.
    pub fn new(data: usize, value: i32, clock_hz: u32) -> Self {
        let clock = Clock(clock_hz);
        Self {
            data,
            clock,
            value,
            reads: 0,
            high: false,
            since: 0,
            edges: 0,
            ready: clock.of_us(500),
            problems: Problems::default(),
        }
    }
}

impl Device for Hx711 {
    fn clock(&mut self, sim: &mut Sim) {
        let now = sim.clocks();
        let pin = 1 - self.data;
        let high = sim.level(pin) && !sim.floating(pin);
        if high != self.high {
            let took = self.clock.ns(now - self.since);
            self.high = high;
            self.since = now;
            if self.edges > 0 && took < 200 {
                let level = if high { "low" } else { "high" };
                self.problems.add(level, now, || {
                    let took = time(took);
                    format!("the clock is {level} for {took}, the HX711 needs at least 200 ns")
                });
            }
            if high {
                if now < self.ready && self.edges == 0 {
                    self.problems.add("ready", now, || {
                        "the program reads before the data pin is low".into()
                    });
                }
                self.edges += 1;
                if self.edges == 25 {
                    self.reads += 1;
                    self.ready = now + self.clock.of_us(Self::EVERY_US);
                }
            } else if took > 60_000 {
                self.problems.add("sleep", now, || {
                    let took = time(took);
                    format!("the clock is high for {took}, which turns the HX711 off after 60 us")
                });
            }
        }
        // The pulses after the 24 bits choose the gain.
        if self.edges > 24 && !high && self.clock.ns(now - self.since) > 60_000 {
            self.edges = 0;
        }
        let level = match self.edges {
            0 => now < self.ready,
            n @ 1..=24 => self.value >> (24 - n) & 1 == 1,
            _ => true,
        };
        let external = if level { External::High } else { External::Low };
        sim.set_external(self.data, external);
    }
    fn idle(&self, now: u64) -> bool {
        self.edges == 0 && now > self.ready
    }
    fn problems(&self) -> &[Problem] {
        &self.problems.0
    }
}
