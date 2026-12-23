//! Factory welcome firmware for the ch32-pico.
//!
//! The LED flashes three times at boot, then blinks at 1 Hz. When a terminal
//! connects it prints a short banner (board, UID, firmware, VDD/VBUS, health
//! and how to get started) and any crash report from the previous boot.
//! `?` replies with one machine-readable line for `weirdo provision`:
//!
//! ```text
//! WEIRD-SELFTEST {"v":1,"board":"ch32-pico",...,"pass":true}
//! ```
//!
//! `h` prints the banner again. 1200-baud ROM entry, BOOT held through RESET
//! and crash-loop recovery come from `board::init()` and the USB console.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    chip::{
        adc::{self, Adc, AdcChannel, AnyAdcChannel, SampleTime},
        gpio::{Flex, Level, Speed},
    },
    crash,
    embedded_io_async::Write,
    time::{Duration, Instant, Timer, block_for, with_timeout},
    watchdog,
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

/// Reported as `fw`; bump when the banner or the self-test format changes.
const FIRMWARE: &str = "welcome/1";
/// PCB revision, `BOARD_REVISION` in the hardware repository's
/// `hardware/design.py`; the board definition does not carry one.
const BOARD_REV: &str = "A";
/// The board's hardware repository.
const DOCS_URL: &str = "https://github.com/fcjr/ch32-pico";
const VREFINT_MV: u32 = 1200;
/// R1/R2 on the ch32-pico: VBUS / 11.
const VBUS_DIVIDER: u32 = 11;
/// 3.3 V buck, ±5 %. VREFINT is uncalibrated.
const VDD_MV: (u32, u32) = (3135, 3465);
/// USB 5 V through an uncalibrated divider; no PD contract above 5 V.
const VBUS_MV: (u32, u32) = (4400, 5600);

/// Fixed-capacity text for `core::fmt` without allocation.
struct Text {
    bytes: [u8; 1024],
    len: usize,
}
impl Text {
    const fn new() -> Self {
        Self {
            bytes: [0; 1024],
            len: 0,
        }
    }
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
impl core::fmt::Write for Text {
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

/// JSON string contents: escapes quotes, backslashes and control bytes.
struct Escaped<'a>(&'a [u8]);
impl core::fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for &b in self.0 {
            match b {
                b'"' => f.write_str("\\\"")?,
                b'\\' => f.write_str("\\\\")?,
                0x20..=0x7e => f.write_char(b as char)?,
                _ => write!(f, "\\u{b:04x}")?,
            }
        }
        Ok(())
    }
}

struct Uid([u8; 12]);
impl core::fmt::Display for Uid {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

struct Health {
    vdd_mv: u32,
    vbus_mv: u32,
    led_high: bool,
    led_low: bool,
    flags: watchdog::ResetFlags,
    crashed: bool,
}
impl Health {
    fn vdd(&self) -> bool {
        (VDD_MV.0..=VDD_MV.1).contains(&self.vdd_mv)
    }
    fn vbus(&self) -> bool {
        (VBUS_MV.0..=VBUS_MV.1).contains(&self.vbus_mv)
    }
    fn led(&self) -> bool {
        self.led_high && !self.led_low
    }
    fn reset(&self) -> bool {
        !self.crashed && !self.flags.watchdog() && !self.flags.window_watchdog()
    }
    fn pass(&self) -> bool {
        self.vdd() && self.vbus() && self.led() && self.reset()
    }
}

fn reset_cause(f: watchdog::ResetFlags) -> &'static str {
    if f.watchdog() {
        "watchdog"
    } else if f.window_watchdog() {
        "window-watchdog"
    } else if f.low_power() {
        "low-power"
    } else if f.software() {
        "software"
    } else if f.pin() {
        "pin"
    } else if f.power_on() {
        "power-on"
    } else {
        "unknown"
    }
}

struct Board<'d> {
    led: Flex<'d>,
    vbus: AnyAdcChannel<weird_hal::chip::peripherals::ADC1>,
    adc: Adc<'d, weird_hal::chip::peripherals::ADC1>,
}
impl Board<'_> {
    fn led_on(&mut self, on: bool) {
        self.led
            .set_level(Level::from(on == board::STATUS_LED_ACTIVE_HIGH));
    }
    /// Average a few conversions: VDD from VREFINT, then VBUS through PB0.
    fn power(&mut self) -> (u32, u32) {
        let (mut vref, mut raw) = (0, 0);
        for _ in 0..8 {
            vref += u32::from(self.adc.convert(&mut adc::VrefInt, SampleTime::CYCLES11));
            raw += u32::from(self.adc.convert(&mut self.vbus, SampleTime::CYCLES11));
        }
        let vdd_mv = (VREFINT_MV * 4095 * 8).checked_div(vref).unwrap_or(0);
        (vdd_mv, raw * vdd_mv / (4095 * 8) * VBUS_DIVIDER)
    }
    /// Drive the LED pad high, then low, reading the pad back from INDR.
    fn led_readback(&mut self) -> (bool, bool) {
        let previous = self.led.get_output_level();
        self.led.set_high();
        block_for(Duration::from_micros(200));
        let high = self.led.is_high();
        self.led.set_low();
        block_for(Duration::from_micros(200));
        let low = self.led.is_high();
        self.led.set_level(previous);
        (high, low)
    }
    #[inline(never)]
    fn health(&mut self, crashed: bool) -> Health {
        let (vdd_mv, vbus_mv) = self.power();
        let (led_high, led_low) = self.led_readback();
        Health {
            vdd_mv,
            vbus_mv,
            led_high,
            led_low,
            flags: watchdog::reset_flags(),
            crashed,
        }
    }
}

#[inline(never)]
fn banner(t: &mut Text, uid: &Uid, h: &Health) -> core::fmt::Result {
    let pass = |ok: bool| if ok { "ok" } else { "FAIL" };
    write!(
        t,
        "\r\nHello from your {} (rev {BOARD_REV})!\r\n  chip      {}  UID {uid}\r\n  firmware  {FIRMWARE}\r\n  power     VDD {}.{:02} V ({}), VBUS {}.{:02} V ({})\r\n",
        board::MODEL,
        board::CHIP,
        h.vdd_mv / 1000,
        h.vdd_mv % 1000 / 10,
        pass(h.vdd()),
        h.vbus_mv / 1000,
        h.vbus_mv % 1000 / 10,
        pass(h.vbus()),
    )?;
    if h.pass() {
        t.write_str("  health    all checks passed\r\n")?;
    } else {
        write!(
            t,
            "  health    check failed: LED {}, reset {}\r\n",
            pass(h.led()),
            pass(h.reset())
        )?;
    }
    write!(
        t,
        "\r\nGet started (close this terminal first):\r\n  weirdo init app --board {}\r\n  cd app && weirdo sync && weirdo flash\r\nDocs: {DOCS_URL}\r\nType h for this message, ? for a self-test line.\r\n",
        board::MODEL
    )
}

#[inline(never)]
fn selftest(t: &mut Text, uid: &Uid, h: &Health, crash: Option<&[u8]>) -> core::fmt::Result {
    write!(
        t,
        "WEIRD-SELFTEST {{\"v\":1,\"board\":\"{}\",\"rev\":\"{BOARD_REV}\",\"fw\":\"{FIRMWARE}\",\"uid\":\"{uid}\",\"vdd_mv\":{},\"vbus_mv\":{},\"led\":{{\"high\":{},\"low\":{}}},\"reset_flags\":\"{:#010x}\",\"reset\":\"{}\",\"crash\":",
        board::MODEL,
        h.vdd_mv,
        h.vbus_mv,
        h.led_high,
        h.led_low,
        h.flags.0,
        reset_cause(h.flags),
    )?;
    match crash {
        Some(line) => write!(t, "\"{}\"", Escaped(line))?,
        None => t.write_str("null")?,
    }
    write!(
        t,
        ",\"checks\":{{\"vdd\":{{\"pass\":{},\"min\":{},\"max\":{}}},\"vbus\":{{\"pass\":{},\"min\":{},\"max\":{}}},\"led\":{{\"pass\":{}}},\"reset\":{{\"pass\":{}}}}},\"pass\":{}}}\r\n",
        h.vdd(),
        VDD_MV.0,
        VDD_MV.1,
        h.vbus(),
        VBUS_MV.0,
        VBUS_MV.1,
        h.led(),
        h.reset(),
        h.pass(),
    )
}

/// Bounded write: a terminal that closes mid-line must not stall the LED.
async fn send(console: &mut weird_hal::usb::Console, bytes: &[u8]) {
    let _ = with_timeout(Duration::from_millis(500), console.write_all(bytes)).await;
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut led = Flex::new(board::pin!(p, status_led));
    led.set_as_output(Speed::Low);
    let mut io = Board {
        led,
        vbus: board::pin!(p, vbus_sense).degrade_adc(),
        adc: Adc::new(
            p.ADC1,
            adc::Config {
                clkdiv: 7,
                ..Default::default()
            },
        ),
    };
    io.led_on(false);
    let uid = Uid(weird_hal::chip::signature::unique_id());
    // Three quick flashes mark every boot, so a RESET press is visible.
    for _ in 0..3 {
        io.led_on(true);
        Timer::after_millis(80).await;
        io.led_on(false);
        Timer::after_millis(80).await;
    }
    let mut lit = false;
    let mut next_blink = Instant::now();
    let mut connected_at = None;
    let mut greeted = false;
    // Taken on the first connection, like the templates, so an unattended
    // crash loop still reaches the ROM; kept for later self-test replies.
    let mut crash: Option<crash::Report> = None;
    let mut input = [0; 16];
    loop {
        Timer::after_millis(10).await;
        let now = Instant::now();
        if now >= next_blink {
            lit = !lit;
            io.led_on(lit);
            next_blink += Duration::from_millis(500);
            if next_blink < now {
                next_blink = now + Duration::from_millis(500);
            }
        }
        if !console.connected() {
            connected_at = None;
            greeted = false;
            continue;
        }
        let since = *connected_at.get_or_insert(now);
        // Let the host finish opening the port before printing.
        if now < since + Duration::from_millis(200) {
            continue;
        }
        if !greeted {
            greeted = true;
            if crash.is_none() {
                crash = crash::take_report();
            }
            let health = io.health(crash.is_some());
            io.led_on(lit);
            let mut t = Text::new();
            let _ = banner(&mut t, &uid, &health);
            send(&mut console, t.as_bytes()).await;
            if let Some(report) = &crash {
                send(&mut console, b"Previous boot crashed: ").await;
                send(&mut console, report.as_bytes()).await;
                send(&mut console, b"\r\n").await;
            }
        }
        let Ok(n) = console.try_read(&mut input) else {
            continue;
        };
        for &byte in &input[..n] {
            if byte != b'?' && byte != b'h' {
                continue;
            }
            let health = io.health(crash.is_some());
            io.led_on(lit);
            let mut t = Text::new();
            let _ = if byte == b'?' {
                selftest(&mut t, &uid, &health, crash.as_ref().map(|r| r.as_bytes()))
            } else {
                banner(&mut t, &uid, &health)
            };
            send(&mut console, t.as_bytes()).await;
        }
    }
}
