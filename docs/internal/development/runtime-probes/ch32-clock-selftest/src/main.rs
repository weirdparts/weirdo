//! ch32-pico clock and wake self-test; needs no wiring. See
//! ../ch32-power-selftest/README.md for the procedure and result IDs.
//!
//! Send one byte over the USB console:
//! - `w`: AWU periods against the time driver at 48 MHz.
//! - `4`, `2`, `1`, `8`: reset and run the clock checks at 48, 24, 16 or 8 MHz.
//!   USB is off for that run; the status LED blinks five times at 1 Hz, then
//!   the chip resets back to 48 MHz with USB. Send `r` afterwards.
//! - `b`: stop until BOOT is pressed (PC17 rising) or 12 s pass.
//! - `r`: print the stored results. `f`: this boot's reset flags.
//!
//! Result lines are `<id> ok|FAIL|info <value>`.
#![no_std]
#![no_main]
use core::{fmt::Write as _, mem::MaybeUninit};
use weird_hal::{
    adc::Adc,
    chip::{
        self,
        gpio::{Level, Output, Speed},
        pac, rcc,
    },
    power::{self, Edge, Wake},
    pwm::Pwm,
    spi::Spi,
    time::{Duration, Instant},
    uart::Controller,
    usb::Console,
    watchdog,
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const MAGIC: u32 = 0x434c_4b54;
const SLOTS: usize = 32;
const INFO: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct Retained {
    magic: u32,
    /// HCLK for the next boot's clock checks, plus 1; or 0.
    request: u32,
    len: u32,
    items: [[u32; 3]; SLOTS],
}
impl Retained {
    const EMPTY: Self = Self {
        magic: MAGIC,
        request: 0,
        len: 0,
        items: [[0; 3]; SLOTS],
    };
    fn put(&mut self, id: u32, ok: u32, value: u32) {
        if let Some(slot) = self.items.get_mut(self.len as usize) {
            *slot = [id, ok, value];
            self.len += 1;
        }
    }
    fn check(&mut self, id: u32, ok: bool, value: u32) {
        self.put(id, ok.into(), value);
    }
    fn info(&mut self, id: u32, value: u32) {
        self.put(id, INFO, value);
    }
}

// Survives a software reset; only trusted after the magic and length match.
#[unsafe(link_section = ".uninit.weird_clock_selftest")]
static mut RETAINED: MaybeUninit<Retained> = MaybeUninit::uninit();
fn load() -> Retained {
    let r = unsafe { (&raw const RETAINED).cast::<Retained>().read_volatile() };
    if r.magic == MAGIC && r.len as usize <= SLOTS {
        r
    } else {
        Retained::EMPTY
    }
}
fn save(r: &Retained) {
    unsafe { (&raw mut RETAINED).cast::<Retained>().write_volatile(*r) }
}

fn hpre(hz: u32) -> Option<pac::rcc::vals::Hpre> {
    use pac::rcc::vals::Hpre;
    Some(match hz {
        48_000_000 => Hpre::DIV1,
        24_000_000 => Hpre::DIV2,
        16_000_000 => Hpre::DIV3,
        8_000_000 => Hpre::DIV6,
        _ => return None,
    })
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {}
}

/// AWU timing without sleeping: enable to first event, and first to second
/// event (if the AWU repeats), in microseconds of the time driver.
fn awu_periods(ms: u32) -> (u32, u32, u32) {
    let Some(setting) = power::awu_setting(ms) else {
        return (0, 0, 0);
    };
    let bit = 1 << power::AWU_LINE;
    let exti = pac::EXTI;
    critical_section::with(|_| {
        pac::RCC.apb1pcenr().modify(|w| w.set_pwren(true));
        pac::RCC.apb2pcenr().modify(|w| w.set_afioen(true));
        exti.ftenr().modify(|w| w.0 |= bit);
        exti.intenr().modify(|w| w.0 |= bit);
        exti.intfr().write(|w| w.0 = bit);
    });
    let awu = pac::AWU;
    awu.csr().write(|w| w.set_en(false));
    awu.psc()
        .write(|w| w.set_tbr(pac::awu::vals::Prescaler::from_bits(setting.prescaler)));
    awu.wr().write(|w| w.set_apr(setting.window));
    let start = Instant::now();
    awu.csr().write(|w| w.set_en(true));
    let event = || {
        let limit = Instant::now() + Duration::from_millis(u64::from(ms) * 3 + 100);
        while Instant::now() < limit {
            if exti.intfr().read().0 & bit != 0 {
                exti.intfr().write(|w| w.0 = bit);
                return Some(Instant::now());
            }
        }
        None
    };
    let first = event();
    let second = first.and_then(|_| event());
    awu.csr().write(|w| w.set_en(false));
    critical_section::with(|_| {
        exti.intenr().modify(|w| w.0 &= !bit);
        exti.ftenr().modify(|w| w.0 &= !bit);
    });
    let us = |a: Instant, b: Option<Instant>| b.map_or(0, |b| (b - a).as_micros() as u32);
    (
        setting.period_us,
        us(start, first),
        first.map_or(0, |f| us(f, second)),
    )
}

/// Clock-dependent checks, run without USB at the requested HCLK.
fn reduced(p: chip::Peripherals, hz: u32) -> ! {
    let mut r = Retained::EMPTY;
    let mut dog = watchdog::Instance::take()
        .and_then(|i| i.start(12_000).ok())
        .unwrap();
    let hclk = rcc::clocks().hclk.0;
    r.check(1, hclk == hz, hclk);
    r.info(2, u32::from(pac::RCC.cfgr0().read().hpre().to_bits()));
    r.info(3, u32::from(pac::FLASH.actlr().read().latency()));
    // The AWU counts HSI/1024 and the time driver HSI/HPRE: their ratio is 1.
    let (nominal, first, period) = awu_periods(1300);
    r.info(4, nominal);
    r.info(5, first);
    r.check(6, period.abs_diff(nominal) * 200 < nominal, period);
    dog.feed();
    // PWM: TIM3 remap 1 on PB4 at 1 kHz, edges counted from the pad.
    let mut pwm = Pwm::new(p.TIM1, p.TIM3);
    let _pb4 = p.PB4;
    if let Ok(mut channel) = pwm.open(36, 1000) {
        channel.set_duty(32768);
        wait_ms(5);
        let (mut edges, mut last) = (0u32, false);
        let end = Instant::now() + Duration::from_millis(100);
        while Instant::now() < end {
            let now = pac::GPIOB.indr().read().0 & 1 << 4 != 0;
            edges += u32::from(now && !last);
            last = now;
        }
        r.check(10, edges.abs_diff(100) <= 2, edges);
        r.check(11, channel.frequency() == 1000, channel.frequency());
        pwm.close(channel);
    } else {
        r.check(10, false, 0);
    }
    // SPI1: 64 bytes take 512 clocks of the achieved rate.
    if let Ok(mut spi) = Spi::new(p.SPI1, p.PA5.into(), p.PA7.into(), p.PA6.into()) {
        let achieved = spi.configure(250_000, 0, false).unwrap_or(0);
        r.info(20, achieved);
        let mut bytes = [0x55u8; 64];
        let start = Instant::now();
        let ok = spi.transfer_in_place(&mut bytes).is_ok();
        let took = start.elapsed().as_micros() as u32;
        let expected = (512 * 1_000_000u64)
            .checked_div(achieved.into())
            .unwrap_or(0) as u32;
        r.check(
            21,
            ok && took >= expected * 95 / 100 && took <= expected * 3 / 2 + 100,
            took,
        );
    }
    // USART1 on PB10/PB11 (header pins 1 and 2): 32 frames at 115200 baud.
    match Controller::from(p.USART1).open(42, 43, 115_200) {
        Ok(mut uart) => {
            let start = Instant::now();
            for _ in 0..32 {
                while !uart.write(0x55) {}
            }
            while !uart.idle() {}
            let took = start.elapsed().as_micros() as u32;
            r.check(30, took.abs_diff(2778) < 140, took);
            uart.close();
        }
        Err(_) => r.check(30, false, 0),
    }
    // ADC on VBUS sense (PB0 / 11): readings and conversion time.
    let mut adc = Adc::new(p.ADC1);
    let _pb0 = p.PB0;
    if let Some(channel) = adc.configure_pad(32) {
        let (mut sum, mut good) = (0u32, 0u32);
        let start = Instant::now();
        for _ in 0..64 {
            if let Ok(v) = adc.read(channel) {
                sum += u32::from(v);
                good += 1;
            }
        }
        let took = start.elapsed().as_micros() as u32;
        let mean = sum.checked_div(good).unwrap_or(0);
        r.check(35, good == 64 && (300..1200).contains(&mean), mean);
        r.info(36, took);
    }
    dog.feed();
    // Stop for 1 s and keep the reduced HPRE afterwards.
    let before = pac::RCC.cfgr0().read().hpre().to_bits();
    let start = Instant::now();
    let reason = power::stop(&Wake::new().after_ms(1000).unwrap());
    let paused = start.elapsed().as_micros() as u32;
    r.check(
        40,
        reason.is_ok_and(|w| w.timer()),
        reason.map_or(u32::MAX, |w| w.0),
    );
    let after = pac::RCC.cfgr0().read().hpre().to_bits();
    r.check(
        41,
        after == before && rcc::clocks().hclk.0 == hz,
        after.into(),
    );
    r.info(42, paused);
    dog.feed();
    // Five 1 Hz blinks for a stopwatch; the time driver measures the total.
    let mut led = Output::new(p.PB3, Level::Low, Speed::default());
    let start = Instant::now();
    for _ in 0..5 {
        led.set_high();
        wait_ms(500);
        led.set_low();
        wait_ms(500);
        dog.feed();
    }
    r.info(50, start.elapsed().as_micros() as u32);
    save(&r);
    watchdog::reset()
}

struct Out<'a>(&'a mut Console);
impl core::fmt::Write for Out<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let mut rest = s.as_bytes();
        let end = Instant::now() + Duration::from_millis(500);
        while !rest.is_empty() && Instant::now() < end {
            if let Ok(n) = self.0.try_write(rest) {
                rest = &rest[n..];
            }
        }
        Ok(())
    }
}
fn flush(console: &mut Console) {
    let end = Instant::now() + Duration::from_millis(500);
    while console.try_flush().is_err() && Instant::now() < end {}
    wait_ms(50);
}
fn print(console: &mut Console, r: &Retained) {
    let mut out = Out(console);
    for [id, ok, value] in &r.items[..r.len as usize] {
        let status = match ok {
            0 => "FAIL",
            1 => "ok",
            _ => "info",
        };
        let _ = writeln!(out, "{id} {status} {value}\r");
    }
    let failures = r.items[..r.len as usize]
        .iter()
        .filter(|i| i[1] == 0)
        .count();
    let _ = writeln!(
        out,
        "{} {failures}\r",
        if failures == 0 { "PASSED" } else { "FAILED" }
    );
}

#[weird_hal::entry]
fn main() -> ! {
    weird_hal::crash::boot();
    let mut stored = load();
    let request = core::mem::take(&mut stored.request);
    save(&stored);
    let run = request & 1 != 0 && hpre(request & !1).is_some();
    let hz = if run { request & !1 } else { board::CPU_HZ };
    let p = chip::init(chip::Config {
        rcc: rcc::Config {
            ahb_pre: hpre(hz).unwrap(),
        },
        ..Default::default()
    });
    if run {
        reduced(p, hz)
    }
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut byte = [0];
    loop {
        if console.try_read(&mut byte) != Ok(1) {
            continue;
        }
        match byte[0] {
            b'f' => {
                let _ = writeln!(Out(&mut console), "9 info {}\r", watchdog::reset_flags().0);
            }
            b'r' => print(&mut console, &stored),
            b'w' => {
                let mut r = Retained::EMPTY;
                r.info(1, rcc::clocks().hclk.0);
                for (id, ms) in [(4, 1300), (7, 100), (10, 5000)] {
                    let (nominal, first, period) = awu_periods(ms);
                    r.info(id, nominal);
                    r.info(id + 1, first);
                    r.check(id + 2, period.abs_diff(nominal) * 200 < nominal, period);
                }
                print(&mut console, &r);
            }
            command @ (b'4' | b'2' | b'1' | b'8') => {
                let hz = match command {
                    b'4' => 48_000_000,
                    b'2' => 24_000_000,
                    b'1' => 16_000_000,
                    _ => 8_000_000,
                };
                stored = Retained::EMPTY;
                stored.request = hz | 1;
                save(&stored);
                let _ = writeln!(
                    Out(&mut console),
                    "clock run at {hz} Hz: USB leaves, the LED blinks 5 times, then send r\r"
                );
                flush(&mut console);
                watchdog::reset()
            }
            b'b' => {
                let _ = writeln!(
                    Out(&mut console),
                    "press BOOT within 12 s; USB leaves until then\r"
                );
                flush(&mut console);
                let wake = Wake::new()
                    .pin(81, Edge::Rising)
                    .and_then(|w| w.after_ms(12_000))
                    .unwrap();
                let start = Instant::now();
                let reason = power::stop(&wake);
                stored = Retained::EMPTY;
                stored.check(
                    60,
                    reason.is_ok_and(|w| w.pin(81) && !w.timer()),
                    reason.map_or(u32::MAX, |w| w.0),
                );
                stored.info(61, start.elapsed().as_micros() as u32);
                stored.info(62, pac::GPIOC.indr().read().0 >> 17 & 1);
                save(&stored);
            }
            _ => {}
        }
    }
}
