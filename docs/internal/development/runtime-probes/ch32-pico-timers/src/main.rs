//! ch32-pico timer self-test; needs no wiring. Pad levels are read from INDR
//! while the timers drive unconnected header pads.
//!
//! Commands over the USB console:
//! - `t`: every check below; lines are `<id> ok|FAIL|info <value>`, then
//!   `PASSED`/`FAILED <n>`.
//! - `w`: SysTick across the 32-bit carry of its 64-bit counter. Boot sets the
//!   counter 60 s before the carry, so send `w` within about 55 s of reset.
//! - `c`: `clock <us>`, for comparing elapsed time against the host's clock.
//!   Send it only while no test runs: input received during `t` or `w` is
//!   dropped (and reported), not queued.
//!
//! Pads: TIM2 PWM on PA0-PA3, PA12, PB3 (the status LED); TIM1 remap 0 pairs
//! PB9/PB6, PB10/PB7, PB11/PB8 with BKIN on PB5; TIM2 remap 0 pairs PA1/PA22
//! and PA2/PA23. Nothing else may be connected to them.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    chip::{Peri, pac},
    complementary_pwm::{
        AdvancedTimer, Alignment, ComplementaryPwm, Config, Error as CError, Output, Pins,
    },
    embedded_hal::pwm::SetDutyCycle,
    embedded_io_async::{Read, Write},
    pwm::{self, Pwm},
    time::{Duration, Instant, Ticker, Timer},
    usb::Console,
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

/// SysTick counts HCLK / 8 = 6 MHz; the low word carries at 2^32 counts.
const CARRY_US: u64 = (1 << 32) / 6;
const PRESET_S: u64 = 60;

struct Line {
    bytes: [u8; 96],
    len: usize,
}
impl core::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        self.bytes
            .get_mut(self.len..end)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

struct Report {
    console: Console,
    failures: u32,
}
impl Report {
    async fn print(&mut self, args: core::fmt::Arguments<'_>) {
        let mut line = Line {
            bytes: [0; 96],
            len: 0,
        };
        let _ = line.write_fmt(args);
        let _ = line.write_str("\r\n");
        let _ = self.console.write_all(&line.bytes[..line.len]).await;
    }
    async fn check(&mut self, id: u32, ok: bool, value: i64) {
        self.failures += u32::from(!ok);
        let verdict = if ok { "ok" } else { "FAIL" };
        self.print(format_args!("{id} {verdict} {value}")).await;
    }
    async fn info(&mut self, id: u32, value: i64) {
        self.print(format_args!("{id} info {value}")).await;
    }
}

fn indr(port: u8) -> u32 {
    pac::GPIO(usize::from(port)).indr().read().0
}
fn level(pad: u8) -> bool {
    indr(pad / 32) >> (pad % 32) & 1 != 0
}
fn high_percent(pad: u8) -> u32 {
    let mut high = 0;
    for _ in 0..100_000 {
        high += u32::from(level(pad));
    }
    high / 1000
}
/// Rising edges per second over `ms`.
fn frequency(pad: u8, ms: u64) -> u32 {
    let end = Instant::now() + Duration::from_millis(ms);
    let (mut edges, mut last) = (0, level(pad));
    while Instant::now() < end {
        let now = level(pad);
        edges += u32::from(now && !last);
        last = now;
    }
    (u64::from(edges) * 1000 / ms) as u32
}

/// Statistics for two pads of one port, sampled together.
struct Pair {
    n: u32,
    a: u32,
    b: u32,
    both_low: u32,
    both_high: u32,
    rises: u32,
    rises_after_b: u32,
}
const ROUND: usize = 4096;
const ROUNDS: u32 = 16;
static mut CAPTURE: [u8; ROUND] = [0; ROUND];
/// Sample two pads of one port. Each round first stores the levels with a
/// loop whose cost does not depend on them, with interrupts masked, so every
/// sample covers the same time; statistics are computed afterwards. Counting
/// while sampling made high samples of `a` slower and under-counted them.
/// Rounds start at spread phases of the PWM period.
fn sample_pair(a: u8, b: u8) -> Pair {
    let gpio = pac::GPIO(usize::from(a / 32));
    let (sa, sb) = (u32::from(a % 32), u32::from(b % 32));
    // SAFETY: only this function touches the buffer, and never reentrantly.
    let buf = unsafe { &mut *core::ptr::addr_of_mut!(CAPTURE) };
    let mut s = Pair {
        n: 0,
        a: 0,
        b: 0,
        both_low: 0,
        both_high: 0,
        rises: 0,
        rises_after_b: 0,
    };
    for round in 0..ROUNDS {
        busy_wait_us(u64::from(round * 37 % 97));
        critical_section::with(|_| {
            for slot in buf.iter_mut() {
                let v = gpio.indr().read().0;
                *slot = ((v >> sa & 1) | (v >> sb & 1) << 1) as u8;
            }
        });
        let mut prev = buf[0];
        for &x in buf.iter() {
            let (ah, bh) = (x & 1 != 0, x & 2 != 0);
            s.a += u32::from(ah);
            s.b += u32::from(bh);
            s.both_low += u32::from(x == 0);
            s.both_high += u32::from(x == 3);
            if ah && prev & 1 == 0 {
                s.rises += 1;
                s.rises_after_b += u32::from(prev & 2 != 0);
            }
            prev = x;
        }
        s.n += ROUND as u32;
    }
    s
}
impl Pair {
    /// Fraction in 1/10000.
    fn part(&self, count: u32) -> i64 {
        i64::from(count) * 10_000 / i64::from(self.n)
    }
}

/// Configure a pad's 4-bit CFG field; for an output, `high` is its level and
/// for INPUT_PULL its pull direction.
fn set_pad(pad: u8, cfg: u32, high: bool) {
    let gpio = pac::GPIO(usize::from(pad / 32));
    let pin = u32::from(pad % 32);
    let shift = (pin % 8) * 4;
    critical_section::with(|_| {
        gpio.outdr().modify(|w| {
            w.0 = if high {
                w.0 | 1 << pin
            } else {
                w.0 & !(1 << pin)
            }
        });
        let set = |bits: u32| bits & !(0xf << shift) | cfg << shift;
        match pin / 8 {
            0 => gpio.cfglr().modify(|w| w.0 = set(w.0)),
            1 => gpio.cfghr().modify(|w| w.0 = set(w.0)),
            _ => gpio.cfgxr().modify(|w| w.0 = set(w.0)),
        }
    });
}
const OUTPUT_PP: u32 = 0b0011;
const INPUT_PULL: u32 = 0b1000;
const INPUT_FLOATING: u32 = 0b0100;

/// The raw 64-bit SysTick count, read like upstream's driver does.
fn systick() -> u64 {
    loop {
        let high = pac::SYSTICK.cnth().read();
        let low = pac::SYSTICK.cntl().read();
        if pac::SYSTICK.cnth().read() == high {
            return u64::from(high) << 32 | u64::from(low);
        }
    }
}

fn busy_wait_us(us: u64) {
    let end = Instant::now() + Duration::from_micros(us);
    while Instant::now() < end {}
}

struct Hardware {
    tim1: Option<AdvancedTimer>,
    tim2: Option<Peri<'static, weird_hal::chip::peripherals::TIM2>>,
    tim1_pins: Option<Pins>,
    tim2_pins: Option<Pins>,
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    // Nothing is scheduled yet: move SysTick to 60 s before its low word
    // carries, so `w` can watch the carry.
    critical_section::with(|_| {
        let counts = (1u64 << 32) - PRESET_S * 6_000_000;
        pac::SYSTICK.cnth().write_value(0);
        pac::SYSTICK.cntl().write_value(counts as u32);
    });
    let console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut r = Report {
        console,
        failures: 0,
    };
    let mut hw = Hardware {
        tim1: Some(AdvancedTimer::Tim1(p.TIM1)),
        tim2: Some(p.TIM2),
        tim1_pins: Some(Pins {
            main: [
                Some(p.PB9.into()),
                Some(p.PB10.into()),
                Some(p.PB11.into()),
                None,
            ],
            complementary: [Some(p.PB6.into()), Some(p.PB7.into()), Some(p.PB8.into())],
            break_input: Some(p.PB5.into()),
        }),
        tim2_pins: Some(Pins {
            main: [None, Some(p.PA1.into()), Some(p.PA2.into()), None],
            complementary: [None, Some(p.PA22.into()), Some(p.PA23.into())],
            break_input: None,
        }),
    };
    // TIM3 is a 1 MHz reference for the SysTick rate check.
    let _tim3 = p.TIM3;
    let mut command = [0u8; 1];
    loop {
        if !matches!(r.console.read(&mut command).await, Ok(1)) {
            continue;
        }
        match command[0] {
            b'c' => {
                let now = Instant::now().as_micros();
                r.print(format_args!("clock {now}")).await;
            }
            b'w' => {
                r.failures = 0;
                carry(&mut r).await;
                verdict(&mut r).await;
            }
            b't' => {
                r.failures = 0;
                timekeeping(&mut r).await;
                tim2_pwm(&mut r).await;
                complementary(&mut r, &mut hw).await;
                verdict(&mut r).await;
            }
            _ => {}
        }
    }
}

async fn verdict(r: &mut Report) {
    let n = r.failures;
    if n == 0 {
        r.print(format_args!("PASSED 0")).await;
    } else {
        r.print(format_args!("FAILED {n}")).await;
    }
    // Commands sent while a test ran would otherwise run late: a queued `c`
    // reports the time it is read, not the time it was sent. Drop them.
    let (mut dropped, mut bytes) = (0usize, [0u8; 16]);
    while let Ok(n) = r.console.try_read(&mut bytes) {
        dropped += n;
    }
    if dropped > 0 {
        r.print(format_args!("dropped {dropped} bytes sent during the test"))
            .await;
    }
}

async fn timekeeping(r: &mut Report) {
    // 300: Instant never steps backwards over 100k reads.
    let (mut back, mut prev) = (0, Instant::now());
    for _ in 0..100_000 {
        let now = Instant::now();
        back += u32::from(now < prev);
        prev = now;
    }
    r.check(300, back == 0, back.into()).await;
    // 301: the SysTick counter against TIM3 counting HCLK / 8, the same rate.
    // Each sample reads both counters back to back with interrupts masked, so
    // the read latency is the same at both ends and cancels; only one count of
    // quantization per counter and end remains. (Timing the SysTick side with
    // Instant::now() would add the cost of the final now() calls to it alone.)
    let rcc = pac::RCC;
    rcc.apb1pcenr().modify(|w| w.0 |= 1 << 1);
    let tim3 = pac::TIM3;
    tim3.psc().write_value(7);
    tim3.atrlr().write_value(0xffff);
    tim3.swevgr().write(|w| w.set_ug(true));
    tim3.ctlr1().modify(|w| w.set_cen(true));
    let pair = || critical_section::with(|_| (systick(), tim3.cnt().read()));
    let (s0, t0) = pair();
    let (mut counts, mut last) = (0u64, t0);
    let diff = loop {
        // TIM3 wraps every 10.9 ms; this loop reads it every few microseconds.
        let (s, t) = pair();
        counts += u64::from(t.wrapping_sub(last));
        last = t;
        if s - s0 >= 3_000_000 {
            break (s - s0) as i64 - counts as i64;
        }
    };
    r.check(301, diff.abs() <= 2, diff).await;
    // 308: Instant is the SysTick count / 6, read between two raw reads.
    let mut outside = 0;
    for _ in 0..100 {
        let (before, now, after) =
            critical_section::with(|_| (systick(), Instant::now().as_ticks(), systick()));
        outside += u32::from(now < before / 6 || now > after / 6);
    }
    r.check(308, outside == 0, outside.into()).await;
    // 309: cost of one Instant::now(), in ns.
    let before = tim3.cnt().read();
    for _ in 0..200 {
        core::hint::black_box(Instant::now());
    }
    let ns = i64::from(tim3.cnt().read().wrapping_sub(before)) * 5 / 6;
    r.info(309, ns).await;
    tim3.ctlr1().modify(|w| w.set_cen(false));
    // 302-304: Timer::after neither early nor more than 1 ms late.
    for (id, ms) in [(302, 1u64), (303, 10), (304, 100)] {
        let start = Instant::now();
        Timer::after_millis(ms).await;
        let late = start.elapsed().as_micros() as i64 - ms as i64 * 1000;
        r.check(id, (0..1000).contains(&late), late).await;
    }
    // 305: three overlapping timers fire in deadline order, each on time.
    let start = Instant::now();
    let at = |ms: u64| async move {
        Timer::at(start + Duration::from_millis(ms)).await;
        start.elapsed().as_micros() as i64 - ms as i64 * 1000
    };
    let (a, b, c) = embassy_futures::join::join3(at(7), at(3), at(5)).await;
    let worst = a.max(b).max(c);
    r.check(305, a.min(b).min(c) >= 0 && worst < 1000, worst)
        .await;
    // 306: a Ticker keeps its 1 ms cadence without drift over 200 ticks.
    let mut ticker = Ticker::every(Duration::from_millis(1));
    let start = Instant::now();
    for _ in 0..200 {
        ticker.next().await;
    }
    let drift = start.elapsed().as_micros() as i64 - 200_000;
    r.check(306, drift.abs() < 1000, drift).await;
    // 307: wall-clock time since boot (info), and the remaining carry window.
    let now = Instant::now().as_micros();
    r.info(
        307,
        (now as i64 - (CARRY_US - PRESET_S * 1_000_000) as i64) / 1000,
    )
    .await;
}

async fn carry(r: &mut Report) {
    let now = Instant::now().as_micros();
    let left = CARRY_US as i64 - now as i64;
    r.info(400, left / 1000).await;
    if left < 3_000_000 {
        // Too late for this boot; the counter carries once every 716 s.
        r.check(401, false, left / 1000).await;
        return;
    }
    // Reach 1 s before the carry, then tick every 10 ms until 1 s after it
    // while a single timer, armed before the carry, waits for carry + 500 ms.
    let carry = Instant::from_micros(CARRY_US);
    Timer::at(carry - Duration::from_secs(1)).await;
    let lone = async {
        Timer::at(carry + Duration::from_millis(500)).await;
        Instant::now().as_micros() as i64 - (CARRY_US + 500_000) as i64
    };
    let ticks = async {
        let mut ticker = Ticker::every(Duration::from_millis(10));
        let (mut late, mut back, mut prev, mut count) = (0i64, 0u32, Instant::now(), 0u32);
        let start = prev;
        while prev.as_micros() < CARRY_US + 1_000_000 {
            ticker.next().await;
            count += 1;
            let expected = start.as_micros() + u64::from(count) * 10_000;
            late = late.max(Instant::now().as_micros() as i64 - expected as i64);
            for _ in 0..200 {
                let now = Instant::now();
                back += u32::from(now < prev);
                prev = now;
            }
        }
        (late, back, count)
    };
    let (lone, (late, back, count)) = embassy_futures::join::join(lone, ticks).await;
    r.check(402, (0..2000).contains(&lone), lone).await;
    r.check(403, late < 2000, late).await;
    r.check(404, back == 0, back.into()).await;
    r.check(405, (199..=201).contains(&count), count.into())
        .await;
    let high = pac::SYSTICK.cnth().read();
    r.check(406, high == 1, high.into()).await;
}

async fn tim2_pwm(r: &mut Report) {
    // Steal TIM2 for the run-time PWM driver; the complementary checks take it
    // back afterwards.
    let tim2 = unsafe { weird_hal::chip::peripherals::TIM2::steal() };
    let mut pwm = Pwm::empty();
    r.check(10, pwm.add_tim2(tim2).is_ok() && !pwm::TIM2_TIME_DRIVER, 0)
        .await;
    // 11: a TIM3-only pad is unavailable without TIM3.
    let refused = pwm.open(6, 1000).err();
    r.check(11, refused == Some(pwm::Error::Unavailable), 0)
        .await;
    // 12-14: PA0 (CH1) and PA2 (CH3) at remap 0.
    let Ok(mut pa0) = pwm.open(0, 1000) else {
        r.check(12, false, 0).await;
        return;
    };
    pa0.set_duty(16384);
    let Ok(mut pa2) = pwm.open(2, 1000) else {
        r.check(12, false, 1).await;
        return;
    };
    let _ = pa2.set_duty_cycle_percent(75);
    busy_wait_us(2000);
    let (d0, d2) = (high_percent(0), high_percent(2));
    r.check(12, pa0.remap() == 0 && (20..=30).contains(&d0), d0.into())
        .await;
    r.check(13, (70..=80).contains(&d2), d2.into()).await;
    let hz = frequency(0, 100);
    r.check(14, (980..=1020).contains(&hz), hz.into()).await;
    // 15: PB3 (CH3 at remaps 2/3) is busy: CH3 already runs on PA2.
    let busy = pwm.open(35, 1000).err();
    r.check(15, busy == Some(pwm::Error::Busy), 0).await;
    // 16: PA3 has no TIM3 here, so it gets TIM2 CH4.
    let pa3 = pwm.open(3, 1000);
    let ok = pa3.as_ref().is_ok_and(|c| c.timer() == pwm::Timer::Tim2);
    r.check(16, ok, 0).await;
    if let Ok(c) = pa3 {
        pwm.close(c);
    }
    // 17-19: closing PA2 frees remap 2; opening PB3 moves the timer there
    // while PA0, CH1 at both remaps, keeps running.
    pwm.close(pa2);
    set_pad(2, INPUT_FLOATING, false);
    match pwm.open(35, 1000) {
        Ok(mut pb3) => {
            pb3.set_duty(49152);
            busy_wait_us(2000);
            let (d0, d3) = (high_percent(0), high_percent(35));
            r.check(17, pb3.remap() == 2, pb3.remap().into()).await;
            r.check(18, (20..=30).contains(&d0), d0.into()).await;
            r.check(19, (70..=80).contains(&d3), d3.into()).await;
            // 20: PA2 now conflicts with remap 2's PB3.
            let busy = pwm.open(2, 1000).err();
            r.check(20, busy == Some(pwm::Error::Busy), 0).await;
            pwm.close(pb3);
            set_pad(35, OUTPUT_PP, false);
        }
        Err(e) => r.check(17, false, e as i64).await,
    }
    // 21: another frequency is busy while PA0 runs.
    let busy = pwm.open(1, 2000).err();
    r.check(21, busy == Some(pwm::Error::Busy), 0).await;
    pwm.close(pa0);
    set_pad(0, INPUT_FLOATING, false);
    // 22-23: PA12, CH2 at remap 5 only, at 2 kHz once TIM2 is idle.
    match pwm.open(12, 2000) {
        Ok(mut pa12) => {
            pa12.set_duty(32768);
            busy_wait_us(2000);
            let d = high_percent(12);
            let hz = frequency(12, 100);
            r.check(22, pa12.remap() == 5 && (45..=55).contains(&d), d.into())
                .await;
            r.check(23, (1960..=2040).contains(&hz), hz.into()).await;
            pwm.close(pa12);
            set_pad(12, INPUT_FLOATING, false);
        }
        Err(e) => r.check(22, false, e as i64).await,
    }
}

/// Dead time in ns from a pair sampled at `hz`: both pads low twice per period.
fn measured_dead_ns(s: &Pair, hz: u32) -> i64 {
    s.part(s.both_low) * 100_000 / i64::from(hz) / 2
}

async fn complementary(r: &mut Report, hw: &mut Hardware) {
    let (Some(tim1), Some(pins)) = (hw.tim1.take(), hw.tim1_pins.take()) else {
        r.check(100, false, 0).await;
        return;
    };
    let edge = Config {
        frequency_hz: 10_000,
        alignment: Alignment::Edge,
        dead_time_ns: 2000,
        ..Config::default()
    };
    let mut c = match ComplementaryPwm::new(tim1, pins, &edge) {
        Ok(c) => c,
        Err((e, tim, pins)) => {
            r.check(100, false, e as i64).await;
            hw.tim1 = Some(tim);
            hw.tim1_pins = Some(pins);
            return;
        }
    };
    // PB9-PB11, PB6-PB8 and PB5 fit remaps 0 and 2; the lowest is used.
    r.check(100, c.remap() == 0 && c.running(), c.remap().into())
        .await;
    for n in 0..3 {
        c.set_duty(n, 32768);
        c.enable(n);
    }
    // 135: the sampler itself: without dead time, both outputs of a 50% pair
    // are high half the time and never together or both low.
    let _ = c.set_dead_time(0);
    busy_wait_us(500);
    let s = sample_pair(41, 38);
    let ok = (s.part(s.a) - 5000).abs() <= 40
        && (s.part(s.b) - 5000).abs() <= 40
        && s.part(s.both_low + s.both_high) <= 10;
    r.check(135, ok, s.part(s.a) * 10_000 + s.part(s.b)).await;
    // 101-115: dead time on CH1/CH1N (PB9/PB6) across the DTG encodings and
    // CKD; the pair is never high together.
    let mut id = 101;
    for ns in [2000, 2666, 10_000, 20_000, 40_000] {
        let got = c.set_dead_time(ns).unwrap_or(0);
        busy_wait_us(500);
        let s = sample_pair(41, 38);
        let dead = measured_dead_ns(&s, c.frequency());
        let tolerance = 200 + i64::from(got) / 50;
        r.check(id, (dead - i64::from(got)).abs() <= tolerance, dead)
            .await;
        r.check(id + 1, s.both_high == 0, s.both_high.into()).await;
        // Each output is high for half a period less one dead time.
        let expect = 5000 - i64::from(got) / 10;
        let worst = (s.part(s.a) - expect)
            .abs()
            .max((s.part(s.b) - expect).abs());
        r.check(id + 2, worst <= 40, s.part(s.a) * 10_000 + s.part(s.b))
            .await;
        id += 3;
    }
    // 116-117: the other two pairs carry their own dead time.
    let _ = c.set_dead_time(5000);
    busy_wait_us(500);
    for (n, (a, b)) in [(42u8, 39u8), (43, 40)].into_iter().enumerate() {
        let s = sample_pair(a, b);
        let dead = measured_dead_ns(&s, c.frequency());
        let ok = (dead - 5000).abs() <= 300 && s.both_high == 0;
        r.check(116 + n as u32, ok, dead).await;
    }
    // 118: frequency of CH1 at 10 kHz.
    let hz = frequency(41, 50);
    r.check(118, (9800..=10_200).contains(&hz), hz.into()).await;
    // 119-121: stop() drives the idle levels (both low); start() resumes.
    c.stop();
    busy_wait_us(100);
    let s = sample_pair(41, 38);
    r.check(119, !c.running() && s.a == 0 && s.b == 0, s.part(s.a + s.b))
        .await;
    let started = c.start();
    busy_wait_us(500);
    let s = sample_pair(41, 38);
    r.check(120, started.is_ok() && s.rises > 0, s.rises.into())
        .await;
    r.check(121, !c.take_break(), 0).await;
    // 122-126: drive BKIN (PB5, active low, pulled up) low as a GPIO output:
    // the break input sees the pad, clears MOE and latches BIF.
    set_pad(37, OUTPUT_PP, false);
    busy_wait_us(100);
    let s = sample_pair(41, 38);
    r.check(122, !c.running() && s.a + s.b == 0, s.part(s.a + s.b))
        .await;
    r.check(123, c.take_break(), 0).await;
    r.check(124, c.start() == Err(CError::BreakActive), 0).await;
    set_pad(37, INPUT_PULL, true);
    busy_wait_us(100);
    r.check(125, !c.running(), 0).await;
    let started = c.start();
    busy_wait_us(500);
    let s = sample_pair(41, 38);
    r.check(126, started.is_ok() && s.rises > 0, s.rises.into())
        .await;
    // 127-129: centre alignment puts a shorter pulse in the middle of a longer
    // one, so CH1 (25%) rises while CH2 (75%) is already high. With edge
    // alignment both rise together.
    let (tim, pins) = c.free();
    let mut config = Config {
        frequency_hz: 10_000,
        alignment: Alignment::Center,
        dead_time_ns: 0,
        ..Config::default()
    };
    config.complementary[0].idle_high = true;
    let Ok(mut c) = ComplementaryPwm::new(tim, pins, &config) else {
        r.check(127, false, 0).await;
        return;
    };
    c.set_duty(0, 16384);
    c.set_duty(1, 49152);
    c.enable(0);
    c.enable(1);
    busy_wait_us(500);
    let s = sample_pair(41, 42);
    r.check(
        127,
        s.rises > 0 && s.rises_after_b * 10 >= s.rises * 9,
        s.rises_after_b.into(),
    )
    .await;
    let hz = frequency(41, 50);
    r.check(128, (9800..=10_200).contains(&hz), hz.into()).await;
    let (tim, pins) = c.free();
    let mut edge_config = config;
    edge_config.alignment = Alignment::Edge;
    let Ok(mut c) = ComplementaryPwm::new(tim, pins, &edge_config) else {
        r.check(129, false, 0).await;
        return;
    };
    c.set_duty(0, 16384);
    c.set_duty(1, 49152);
    c.enable(0);
    c.enable(1);
    busy_wait_us(500);
    let s = sample_pair(41, 42);
    r.check(
        129,
        s.rises > 0 && s.rises_after_b * 10 <= s.rises,
        s.rises_after_b.into(),
    )
    .await;
    // 130: idle levels: CH1N was configured to idle high.
    c.stop();
    busy_wait_us(100);
    let s = sample_pair(41, 38);
    r.check(130, s.a == 0 && s.b == s.n, s.part(s.b)).await;
    // 131-132: inverted polarity on both outputs of CH1, no dead time.
    let (tim, pins) = c.free();
    let mut inverted = edge_config;
    inverted.main[0].active_low = true;
    inverted.complementary[0].active_low = true;
    inverted.complementary[0].idle_high = false;
    let Ok(mut c) = ComplementaryPwm::new(tim, pins, &inverted) else {
        r.check(131, false, 0).await;
        return;
    };
    c.set_duty(0, 16384);
    c.enable(0);
    busy_wait_us(500);
    let s = sample_pair(41, 38);
    r.check(131, (7450..=7550).contains(&s.part(s.a)), s.part(s.a))
        .await;
    r.check(132, (2450..=2550).contains(&s.part(s.b)), s.part(s.b))
        .await;
    // 133-134: automatic restart once a break input releases.
    let (tim, pins) = c.free();
    let mut auto = edge_config;
    auto.automatic_restart = true;
    auto.dead_time_ns = 1000;
    auto.complementary[0].idle_high = false;
    let Ok(mut c) = ComplementaryPwm::new(tim, pins, &auto) else {
        r.check(133, false, 0).await;
        return;
    };
    c.set_duty(0, 32768);
    c.enable(0);
    set_pad(37, OUTPUT_PP, false);
    busy_wait_us(100);
    let stopped = !c.running();
    set_pad(37, INPUT_PULL, true);
    busy_wait_us(500);
    r.check(133, stopped && c.running(), 0).await;
    let s = sample_pair(41, 38);
    r.check(134, s.rises > 0 && s.both_high == 0, s.rises.into())
        .await;
    let (tim, pins) = c.free();
    for pad in [41, 42, 43, 38, 39, 40] {
        set_pad(pad, INPUT_FLOATING, false);
    }
    hw.tim1 = Some(tim);
    hw.tim1_pins = Some(pins);
    // 140-145: TIM2 remap 0, CH2/CH2N on PA1/PA22 and CH3/CH3N on PA2/PA23.
    let (Some(tim2), Some(pins)) = (hw.tim2.take(), hw.tim2_pins.take()) else {
        r.check(140, false, 0).await;
        return;
    };
    let config = Config {
        frequency_hz: 10_000,
        alignment: Alignment::Center,
        dead_time_ns: 3000,
        ..Config::default()
    };
    let mut c = match ComplementaryPwm::new(tim2, pins, &config) {
        Ok(c) => c,
        Err((e, tim, pins)) => {
            r.check(140, false, e as i64).await;
            if let AdvancedTimer::Tim2(tim) = tim {
                hw.tim2 = Some(tim);
            }
            hw.tim2_pins = Some(pins);
            return;
        }
    };
    r.check(140, c.remap() == 0, c.remap().into()).await;
    for n in 1..3 {
        c.set_duty(n, 32768);
        c.enable(n);
    }
    busy_wait_us(500);
    let mut id = 141;
    for (a, b) in [(1u8, 22u8), (2, 23)] {
        let s = sample_pair(a, b);
        let dead = measured_dead_ns(&s, c.frequency());
        r.check(id, (dead - 3000).abs() <= 260, dead).await;
        r.check(id + 1, s.both_high == 0, s.both_high.into()).await;
        id += 2;
    }
    let hz = frequency(1, 50);
    r.check(145, (9800..=10_200).contains(&hz), hz.into()).await;
    let (tim, pins) = c.free();
    for pad in [1, 2, 22, 23] {
        set_pad(pad, INPUT_FLOATING, false);
    }
    if let AdvancedTimer::Tim2(tim) = tim {
        hw.tim2 = Some(tim);
    }
    hw.tim2_pins = Some(pins);
    // 146: Output is plain data; idle and polarity default to active high,
    // idle low.
    r.check(
        146,
        Output::default()
            == Output {
                active_low: false,
                idle_high: false,
            },
        0,
    )
    .await;
}
