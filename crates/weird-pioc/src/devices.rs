//! Devices to connect to the pins of a [`Sim`], such as LEDs, sensors and a
//! serial port. They answer like the real ones, and tell which limits of
//! their datasheets a program breaks.
use crate::{
    sim::{External, Sim},
    timing::rules,
};
use alloc::{format, string::String, vec::Vec};

mod dht22;
mod esc;
mod hx711;
pub use dht22::Dht22;
pub use esc::Esc;
pub use hx711::Hx711;

/// A device on a pin.
pub trait Device {
    /// Look at the pin and answer. Call it before every [`Sim::clock`].
    fn clock(&mut self, sim: &mut Sim);
    /// Whether nothing happens until the program changes the pin.
    fn idle(&self, now: u64) -> bool;
    /// The limits that the program broke, each only once.
    fn problems(&self) -> &[Problem];
}

/// A limit that a program broke.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Which limit it is.
    kind: &'static str,
    /// When, in clocks.
    pub at: u64,
    /// What the program did, and what the device needs.
    pub text: String,
}

/// What a device found wrong.
#[derive(Clone, Debug, Default)]
struct Problems(Vec<Problem>);

impl Problems {
    /// More would only repeat the first ones.
    const MOST: usize = 8;

    fn add(&mut self, kind: &'static str, at: u64, text: impl FnOnce() -> String) {
        if self.0.len() < Self::MOST && self.0.iter().all(|p| p.kind != kind) {
            let text = text();
            self.0.push(Problem { kind, at, text });
        }
    }
}

/// Turns clocks into times.
#[derive(Clone, Copy, Debug)]
struct Clock(u32);

impl Clock {
    fn ns(self, clocks: u64) -> u64 {
        clocks * 1_000_000_000 / u64::from(self.0)
    }
    fn of_us(self, us: u64) -> u64 {
        us * u64::from(self.0) / 1_000_000
    }
}

fn time(ns: u64) -> String {
    rules::time(ns * 1_000)
}

/// How long each part of a bit takes for addressable LEDs, in ns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LedTiming {
    /// The high and low time of a 0.
    pub zero: [(u64, u64); 2],
    /// The high and low time of a 1.
    pub one: [(u64, u64); 2],
    /// The shortest low time that shows the colors.
    pub latch: u64,
}

impl LedTiming {
    /// The datasheet of the WS2812B up to version 4.
    pub const WS2812B: Self = Self {
        zero: [(250, 550), (700, 1_000)],
        one: [(650, 950), (300, 600)],
        latch: 50_000,
    };
    /// The datasheet of the WS2812B V5.
    pub const WS2812B_V5: Self = Self {
        zero: [(220, 380), (580, 1_000)],
        one: [(580, 1_000), (580, 1_000)],
        latch: 280_000,
    };
    /// The datasheet of the SK6812.
    pub const SK6812: Self = Self {
        zero: [(150, 450), (750, 1_050)],
        one: [(450, 750), (450, 750)],
        latch: 80_000,
    };
    /// What LEDs of all these kinds read in practice, with some margin.
    pub const ANY: Self = Self {
        zero: [(150, 500), (520, 5_000)],
        one: [(550, 1_100), (250, 5_000)],
        latch: 280_000,
    };
}

/// A strip of addressable LEDs.
#[derive(Clone, Debug)]
pub struct Leds {
    pin: usize,
    count: usize,
    timing: LedTiming,
    clock: Clock,
    level: Option<bool>,
    since: u64,
    bits: Vec<bool>,
    latched: bool,
    frames: Vec<Vec<[u8; 3]>>,
    problems: Problems,
}

impl Leds {
    /// `count` LEDs that show no color yet.
    pub fn new(pin: usize, count: usize, timing: LedTiming, clock_hz: u32) -> Self {
        Self {
            pin,
            count,
            timing,
            clock: Clock(clock_hz),
            level: None,
            since: 0,
            bits: Vec::new(),
            latched: true,
            frames: Vec::new(),
            problems: Problems::default(),
        }
    }
    /// The colors that the strip showed, one after the other, as red, green
    /// and blue. Every frame has all of the LEDs.
    pub fn frames(&self) -> &[Vec<[u8; 3]>] {
        &self.frames
    }

    fn check(&mut self, high: bool, now: u64) {
        let took = self.clock.ns(now - self.since);
        let one = if high {
            took > self.timing.zero[0].1.midpoint(self.timing.one[0].0)
        } else {
            self.bits.last() == Some(&true)
        };
        let bit = if one {
            self.timing.one
        } else {
            self.timing.zero
        };
        let (min, max) = bit[usize::from(!high)];
        if !(min..=max).contains(&took) {
            let (value, level) = (u8::from(one), if high { "high" } else { "low" });
            let kind = ["0 low", "0 high", "1 low", "1 high"];
            self.problems.add(
                kind[usize::from(one) * 2 + usize::from(high)],
                self.since,
                || {
                    format!(
                        "a {value} is {level} for {}, the LEDs need {} to {}",
                        time(took),
                        time(min),
                        time(max)
                    )
                },
            );
        }
        if high {
            self.bits.push(one);
        }
    }

    fn latch(&mut self, now: u64) {
        self.latched = true;
        if self.bits.is_empty() {
            return;
        }
        if !self.bits.len().is_multiple_of(24) {
            let bits = self.bits.len();
            self.problems.add("length", now, || {
                format!("the LEDs got {bits} bits, which is not 24 for each LED")
            });
        }
        // What a strip shows stays until new colors reach an LED.
        let mut frame = self.frames.last().cloned().unwrap_or_default();
        frame.resize(self.count, [0; 3]);
        for (led, bits) in frame.iter_mut().zip(self.bits.chunks_exact(24)) {
            let mut bytes = bits
                .chunks(8)
                .map(|bits| bits.iter().fold(0, |byte, bit| byte << 1 | u8::from(*bit)));
            let mut next = || bytes.next().unwrap_or_default();
            let (green, red, blue) = (next(), next(), next());
            *led = [red, green, blue];
        }
        self.frames.push(frame);
        self.bits.clear();
    }
}

impl Device for Leds {
    fn clock(&mut self, sim: &mut Sim) {
        let now = sim.clocks();
        let level = sim.level(self.pin) && !sim.floating(self.pin);
        let Some(before) = self.level else {
            self.level = Some(level);
            self.since = now;
            return;
        };
        if level != before {
            // The first time that the line is low starts a frame.
            if before || !self.latched {
                self.check(before, now);
            }
            self.latched = false;
            self.level = Some(level);
            self.since = now;
        } else if !level && !self.latched && self.clock.ns(now - self.since) >= self.timing.latch {
            self.latch(now);
        }
    }
    fn idle(&self, _: u64) -> bool {
        self.latched
    }
    fn problems(&self) -> &[Problem] {
        &self.problems.0
    }
}

/// CRC-8 of a 1-Wire ROM or scratchpad.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            crc >> 1 ^ if crc & 1 == 1 { 0x8c } else { 0 }
        })
    })
}

/// A DS18B20 thermometer, for a [`OneWire`] bus.
#[derive(Clone, Debug)]
pub struct Thermometer {
    /// The family, the serial number and the CRC.
    pub rom: [u8; 8],
    /// What the next measurement finds, in sixteenths of a degree Celsius.
    pub sixteenths: i16,
    /// How many measurements were started.
    pub measured: usize,
    scratchpad: [u8; 9],
    state: State,
    bits: u64,
    count: usize,
    /// When the measurement is over.
    ready: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    Rom,
    ReadRom,
    MatchRom,
    /// The bit, its complement, then the direction.
    Search(u8),
    Function,
    ReadScratchpad,
    WriteScratchpad,
    /// Reads give 0 until the measurement is over.
    Measuring,
}

impl Thermometer {
    /// A thermometer with the serial number `serial`.
    pub fn new(serial: u8, celsius: f64) -> Self {
        let mut rom = [0x28, serial, 0, 0, 0, 0, 0, 0];
        rom[7] = crc8(&rom[..7]);
        // It starts with 85 °C, as a real one.
        let mut scratchpad = [0x50, 0x05, 0x4b, 0x46, 0x7f, 0xff, 0x0c, 0x10, 0];
        scratchpad[8] = crc8(&scratchpad[..8]);
        let sixteenths = celsius * 16.0;
        Self {
            rom,
            sixteenths: (sixteenths + if celsius < 0.0 { -0.5 } else { 0.5 }) as i16,
            measured: 0,
            scratchpad,
            state: State::Idle,
            bits: 0,
            count: 0,
            ready: 0,
        }
    }

    fn enter(&mut self, state: State) {
        self.state = state;
        self.bits = 0;
        self.count = 0;
    }
    /// The bit to send in a slot, or none to read one.
    fn sends(&self, now: u64) -> Option<bool> {
        let bit = |bytes: &[u8]| {
            let byte = bytes.get(self.count / 8).unwrap_or(&0xff);
            byte >> (self.count % 8) & 1 == 1
        };
        match self.state {
            State::Idle => Some(true),
            State::ReadRom | State::Search(0) => Some(bit(&self.rom)),
            State::Search(1) => Some(!bit(&self.rom)),
            State::ReadScratchpad => Some(bit(&self.scratchpad)),
            State::Measuring => Some(now >= self.ready),
            _ => None,
        }
    }
    fn sent(&mut self) {
        match self.state {
            State::ReadRom => {
                self.count += 1;
                if self.count == 64 {
                    self.enter(State::Function);
                }
            }
            State::Search(n) => self.state = State::Search(n + 1),
            State::ReadScratchpad => self.count += 1,
            _ => {}
        }
    }
    fn receive(&mut self, bit: bool, now: u64, clock: Clock) {
        if self.state == State::Search(2) {
            if bit != (self.rom[self.count / 8] >> (self.count % 8) & 1 == 1) {
                return self.enter(State::Idle);
            }
            self.count += 1;
            self.state = State::Search(0);
            if self.count == 64 {
                self.enter(State::Function);
            }
            return;
        }
        self.bits |= u64::from(bit) << self.count;
        self.count += 1;
        match (self.state, self.count) {
            (State::Rom, 8) => self.enter(match self.bits {
                0x33 => State::ReadRom,
                0x55 => State::MatchRom,
                0xcc => State::Function,
                0xf0 => State::Search(0),
                _ => State::Idle,
            }),
            (State::MatchRom, 64) => {
                let own = self.bits == u64::from_le_bytes(self.rom);
                self.enter(if own { State::Function } else { State::Idle });
            }
            (State::Function, 8) => match self.bits {
                0x44 => {
                    self.measured += 1;
                    let [low, high] = self.sixteenths.to_le_bytes();
                    self.scratchpad[..2].copy_from_slice(&[low, high]);
                    self.scratchpad[8] = crc8(&self.scratchpad[..8]);
                    // Each bit less takes half the time.
                    let less = 3 - (self.scratchpad[4] >> 5 & 3);
                    self.ready = now + clock.of_us(750_000 >> less);
                    self.enter(State::Measuring);
                }
                0xbe => self.enter(State::ReadScratchpad),
                0x4e => self.enter(State::WriteScratchpad),
                _ => self.enter(State::Idle),
            },
            (State::WriteScratchpad, 24) => {
                let bytes = self.bits.to_le_bytes();
                self.scratchpad[2..5].copy_from_slice(&bytes[..3]);
                self.scratchpad[4] |= 0x1f;
                self.scratchpad[8] = crc8(&self.scratchpad[..8]);
                self.enter(State::Idle);
            }
            _ => {}
        }
    }
}

/// A 1-Wire bus with a pull-up and its devices, with the times of the
/// DS18B20's datasheet.
#[derive(Clone, Debug)]
pub struct OneWire {
    pin: usize,
    clock: Clock,
    /// What is on the bus.
    pub devices: Vec<Thermometer>,
    /// How many times the program reset the bus.
    pub resets: usize,
    low: bool,
    /// When the program last pulled the bus low and let it go.
    fell: u64,
    rose: u64,
    /// After a reset until its first slot.
    fresh: bool,
    /// The devices hold the bus low in between.
    hold: (u64, u64),
    /// When the devices read the bus.
    sample: Option<u64>,
    problems: Problems,
}

impl OneWire {
    /// The devices look at the bus this long after a slot starts, in µs.
    const SAMPLE: u64 = 30;
    /// A 0 from a device is only sure to be there for so long, in µs.
    const VALID: u64 = 15;

    /// A bus without devices.
    pub fn new(pin: usize, clock_hz: u32) -> Self {
        Self {
            pin,
            clock: Clock(clock_hz),
            devices: Vec::new(),
            resets: 0,
            low: false,
            fell: 0,
            rose: 0,
            fresh: false,
            hold: (0, 0),
            sample: None,
            problems: Problems::default(),
        }
    }

    fn fall(&mut self, now: u64) {
        let apart = self.clock.ns(now - self.rose);
        if self.fresh {
            if apart < 480_000 {
                self.problems.add("presence", self.rose, || {
                    let took = time(apart);
                    format!("the first bit comes {took} after the reset, wait at least 480 us")
                });
            }
            self.fresh = false;
        } else if self.resets > 0 && self.rose > self.fell {
            let slot = self.clock.ns(now - self.fell);
            if slot < 61_000 {
                self.problems.add("slot", self.fell, || {
                    let took = time(slot);
                    format!("a bit takes {took} until the next one, at least 61 us")
                });
            } else if apart < 1_000 {
                self.problems.add("recovery", self.rose, || {
                    let took = time(apart);
                    format!("the bus is high for {took} between two bits, at least 1 us")
                });
            }
        }
        self.fell = now;
        let mut pull = false;
        for device in &mut self.devices {
            match device.sends(now) {
                Some(bit) => {
                    pull |= !bit;
                    device.sent();
                }
                None => self.sample = Some(now + self.clock.of_us(Self::SAMPLE)),
            }
        }
        if pull {
            self.hold = (now, now + self.clock.of_us(Self::VALID));
        }
    }

    fn rise(&mut self, now: u64) {
        self.rose = now;
        let took = self.clock.ns(now - self.fell);
        if took >= 480_000 {
            self.resets += 1;
            self.fresh = true;
            self.sample = None;
            for device in &mut self.devices {
                device.enter(State::Rom);
            }
            if !self.devices.is_empty() {
                let of_us = |us| now + self.clock.of_us(us);
                self.hold = (of_us(30), of_us(150));
            }
        } else if took > 120_000 {
            self.problems.add("reset", self.fell, || {
                let took = time(took);
                format!("the bus is low for {took}, a reset takes at least 480 us and a 0 at most 120 us")
            });
        } else if !(1_000..=15_000).contains(&took) && took < 60_000 {
            self.problems.add("low", self.fell, || {
                let took = time(took);
                format!(
                    "the bus is low for {took}, a 0 takes 60 to 120 us, a 1 or a read 1 to 15 us"
                )
            });
        }
    }
}

impl Device for OneWire {
    fn clock(&mut self, sim: &mut Sim) {
        let now = sim.clocks();
        let low = sim.driven(self.pin) == Some(false);
        if low != self.low {
            self.low = low;
            if low {
                self.fall(now);
            } else {
                self.rise(now);
            }
        }
        let held = (self.hold.0..self.hold.1).contains(&now);
        let external = if held {
            External::Low
        } else {
            External::PullUp
        };
        sim.set_external(self.pin, external);
        if self.sample.is_some_and(|at| at <= now) {
            self.sample = None;
            for device in &mut self.devices {
                if device.sends(now).is_none() {
                    device.receive(!low && !held, now, self.clock);
                }
            }
        }
    }
    fn idle(&self, now: u64) -> bool {
        now >= self.hold.1 && self.sample.is_none()
    }
    fn problems(&self) -> &[Problem] {
        &self.problems.0
    }
}

/// The receiving end of a serial port with 8 data bits and no parity.
#[derive(Clone, Debug)]
pub struct Receiver {
    pin: usize,
    clock: Clock,
    baud: u32,
    /// What it received.
    pub bytes: Vec<u8>,
    before: bool,
    /// When the byte started, and its bits so far.
    byte: Option<(u64, u32, u16)>,
    problems: Problems,
}

impl Receiver {
    /// A receiver for `baud` bits a second.
    pub fn new(pin: usize, baud: u32, clock_hz: u32) -> Self {
        Self {
            pin,
            clock: Clock(clock_hz),
            baud,
            bytes: Vec::new(),
            before: false,
            byte: None,
            problems: Problems::default(),
        }
    }
}

impl Device for Receiver {
    fn clock(&mut self, sim: &mut Sim) {
        let now = sim.clocks();
        let level = sim.level(self.pin) || sim.floating(self.pin);
        let Some((start, count, bits)) = self.byte else {
            if self.before && !level {
                self.byte = Some((now, 0, 0));
            }
            self.before = level;
            return;
        };
        self.before = level;
        let half = u64::from(count) * 2 + 1;
        if now < start + half * u64::from(self.clock.0) / (2 * u64::from(self.baud)) {
            return;
        }
        let bits = bits | u16::from(level) << count;
        self.byte = Some((start, count + 1, bits));
        // A start bit that is gone in its middle was a glitch.
        if count == 0 && level {
            self.byte = None;
        } else if count == 9 {
            self.byte = None;
            if level {
                self.bytes.push((bits >> 1) as u8);
            } else {
                self.problems.add("stop", start, || {
                    let baud = self.baud;
                    format!("a byte has no stop bit at {baud} baud")
                });
            }
        }
    }
    fn idle(&self, _: u64) -> bool {
        self.byte.is_none()
    }
    fn problems(&self) -> &[Problem] {
        &self.problems.0
    }
}

/// Levels of a pin, each for a number of clocks.
pub type Pulses = Vec<(bool, u64)>;

/// What a serial port sends, with 8 data bits and no parity.
pub fn serial(bytes: &[u8], baud: u32, clock_hz: u32) -> Pulses {
    let at = |bit: usize| bit as u64 * u64::from(clock_hz) / u64::from(baud.max(1));
    let bits = bytes.iter().flat_map(|byte| {
        let data = (0..8).map(move |n| byte >> n & 1 == 1);
        [false].into_iter().chain(data).chain([true])
    });
    bits.enumerate()
        .map(|(n, bit)| (bit, at(n + 1) - at(n)))
        .collect()
}

/// What an infrared receiver sends for a button of a NEC remote control, or
/// for a button that stays down.
pub fn nec(button: Option<(u16, u8)>, clock_hz: u32) -> Pulses {
    let units = |n: u64| n * u64::from(clock_hz) * 9 / 16_000;
    let mut out = alloc::vec![(false, units(16))];
    if let Some((address, command)) = button {
        let [low, high] = address.to_le_bytes();
        let high = if high == 0 { !low } else { high };
        out.push((true, units(8)));
        for byte in [low, high, command, !command] {
            for n in 0..8 {
                out.push((false, units(1)));
                out.push((true, units(if byte >> n & 1 == 1 { 3 } else { 1 })));
            }
        }
    } else {
        out.push((true, units(4)));
    }
    out.extend([(false, units(1)), (true, units(1))]);
    out
}

/// The next levels of IO0 and IO1 when an encoder turns by one step, from the
/// `place` that it is at.
pub fn quadrature(place: i32) -> [bool; 2] {
    // Only one of them changes at a time.
    match place.rem_euclid(4) {
        0 => [false, false],
        1 => [true, false],
        2 => [true, true],
        _ => [false, true],
    }
}
