use super::{Clock, Device, Problem, Problems, time};
use crate::sim::{External, Sim};
use alloc::{format, vec::Vec};

/// A DHT22 (AM2302), which measures temperature and humidity.
#[derive(Clone, Debug)]
pub struct Dht22 {
    pin: usize,
    clock: Clock,
    /// What it sends: humidity, temperature and their sum.
    pub bytes: [u8; 5],
    /// How often it answered.
    pub answers: usize,
    low: bool,
    since: u64,
    /// The levels that it still sends, each until a clock.
    sends: Vec<(bool, u64)>,
    problems: Problems,
}

impl Dht22 {
    /// A sensor in air of `celsius` with a relative humidity of `percent`.
    pub fn new(pin: usize, celsius: f64, percent: f64, clock_hz: u32) -> Self {
        let tenths = |value: f64| (value * 10.0 + 0.5) as u16;
        let below = if celsius < 0.0 { 0x8000 } else { 0 };
        let [t1, t0] = (tenths(celsius.max(-celsius)) | below).to_be_bytes();
        let [h1, h0] = tenths(percent).to_be_bytes();
        let sum = [h1, h0, t1, t0].into_iter().fold(0, u8::wrapping_add);
        Self {
            pin,
            clock: Clock(clock_hz),
            bytes: [h1, h0, t1, t0, sum],
            answers: 0,
            low: false,
            since: 0,
            sends: Vec::new(),
            problems: Problems::default(),
        }
    }

    fn answer(&mut self, now: u64) {
        self.answers += 1;
        let mut at = now;
        let mut then = |level: bool, us: u64| {
            at += self.clock.of_us(us);
            self.sends.push((level, at));
        };
        then(true, 30);
        then(false, 80);
        then(true, 80);
        for byte in self.bytes {
            for bit in (0..8).rev() {
                then(false, 50);
                then(true, if byte >> bit & 1 == 1 { 70 } else { 26 });
            }
        }
        then(false, 50);
        self.sends.reverse();
    }
}

impl Device for Dht22 {
    fn clock(&mut self, sim: &mut Sim) {
        let now = sim.clocks();
        let low = sim.driven(self.pin) == Some(false);
        if low != self.low {
            let took = self.clock.ns(now - self.since);
            self.low = low;
            self.since = now;
            if low && !self.sends.is_empty() {
                self.problems.add("early", now, || {
                    "the program pulls the line low while the DHT22 answers".into()
                });
            } else if !low && took >= 800_000 {
                self.answer(now);
            } else if !low {
                self.problems.add("start", now, || {
                    let took = time(took);
                    format!("the line is low for {took}, the DHT22 answers after at least 800 us")
                });
            }
        }
        while self.sends.last().is_some_and(|(_, until)| *until <= now) {
            self.sends.pop();
        }
        let external = match self.sends.last() {
            Some((false, _)) => External::Low,
            _ => External::PullUp,
        };
        sim.set_external(self.pin, external);
    }
    fn idle(&self, _: u64) -> bool {
        self.sends.is_empty()
    }
    fn problems(&self) -> &[Problem] {
        &self.problems.0
    }
}
