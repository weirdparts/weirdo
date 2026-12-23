//! Hardware check for `#[pioc::program]`: Rust-subset programs on the PIOC
//! of a ch32-pico, checked from the host. Needs no wiring: the PIOC drives
//! PC7, an unconnected pad while SJ1 is open, and the host reads it back
//! from INDR.
//!
//! The checks run each time a terminal opens the USB console (or on `t`).
//! Lines are `<id> ok|FAIL|info <value>`, then `PASSED`/`FAILED <n>`.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    chip::pac,
    embedded_io_async::{Read, Write},
    pioc::{Pioc, program},
    time::{Duration, Instant, Timer, with_timeout},
    usb::Console,
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[program]
mod probe {
    pub static mut A: u8 = 0;
    pub static mut B: u8 = 0;
    pub static mut R: u8 = 0;
    pub static mut W: u16 = 0;
    pub static mut WR: u16 = 0;
    pub static mut BUF: [u8; 4] = [0; 4];
    pub static mut COUNT: u8 = 0;
    pub static mut INIT: u16 = 0xBEEF;

    /// Reply A + B; R = A ^ B, then rotated left by 3.
    pub const ECHO: u8 = 1;
    /// WR = W * 4 + 1000.
    pub const WIDE: u8 = 2;
    /// Drive IO0 high or low; reply its input level.
    pub const HIGH: u8 = 3;
    pub const LOW: u8 = 4;
    /// delay_ms(100), then reply.
    pub const DELAY_MS: u8 = 5;
    /// delay_us(W), then reply.
    pub const DELAY_US: u8 = 6;
    /// 2000 periods of a square wave, 2405 clocks per half, then reply.
    pub const SQUARE: u8 = 7;
    /// Reply the sum of BUF, read with a variable index.
    pub const SUM: u8 = 8;
    /// Reply the number of commands so far, including this one.
    pub const COUNTER: u8 = 9;
    /// IO0.set(A bit 0) with BP1F; reply the input level.
    pub const SET: u8 = 10;

    fn main() -> ! {
        IO0.set_output();
        loop {
            let command = host::recv();
            COUNT += 1;
            let reply = match command {
                ECHO => {
                    R = rotl3(A ^ B);
                    A + B
                }
                WIDE => {
                    WR = W * 4 + 1000;
                    0
                }
                HIGH => {
                    IO0.set_high();
                    nop();
                    IO0.is_high() as u8
                }
                LOW => {
                    IO0.set_low();
                    nop();
                    IO0.is_high() as u8
                }
                DELAY_MS => {
                    delay_ms(100);
                    0
                }
                DELAY_US => {
                    delay_us(W);
                    0
                }
                SQUARE => {
                    for _ in 0..100 {
                        for _ in 0..40 {
                            IO0.toggle();
                            delay_cycles(2400);
                        }
                    }
                    IO0.set_low();
                    0
                }
                SUM => {
                    let mut sum = 0;
                    for i in 0..4 {
                        sum += BUF[i];
                    }
                    sum
                }
                COUNTER => COUNT,
                SET => {
                    IO0.set(A & 1 != 0);
                    nop();
                    IO0.is_high() as u8
                }
                _ => 0xFF,
            };
            host::reply(reply);
        }
    }

    fn rotl3(x: u8) -> u8 {
        (x << 3) | (x >> 5)
    }
}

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
}

fn pc7() -> bool {
    pac::GPIOC.indr().read().0 >> 7 & 1 != 0
}

async fn run(r: &mut Report, pioc: &mut Pioc) {
    r.failures = 0;
    r.print(format_args!(
        "pioc-rust: {} words, {} commands",
        probe::PROGRAM.len(),
        10
    ))
    .await;
    pioc.run(&probe::PROGRAM).ok().expect("load");
    Timer::after(Duration::from_millis(1)).await;

    // 1: statics are initialized by the program.
    let init = pioc.get(probe::INIT);
    r.check(1, init == 0xBEEF, i64::from(init)).await;

    // 2: arithmetic and a called function.
    let mut bad = 0;
    for i in 0..64u16 {
        let (a, b) = ((i * 37 % 256) as u8, (i * 101 % 256) as u8);
        pioc.set(probe::A, a);
        pioc.set(probe::B, b);
        let sum = pioc.transact(probe::ECHO).await;
        let x = pioc.get(probe::R);
        bad += u32::from(sum != a.wrapping_add(b) || x != (a ^ b).rotate_left(3));
    }
    r.check(2, bad == 0, i64::from(bad)).await;

    // 3: u16 arithmetic through shared variables.
    let mut bad = 0;
    for w in [0u16, 1, 255, 256, 4000, 0x3fff, 0xffff] {
        pioc.set(probe::W, w);
        pioc.transact(probe::WIDE).await;
        bad += u32::from(pioc.get(probe::WR) != w.wrapping_mul(4).wrapping_add(1000));
    }
    r.check(3, bad == 0, i64::from(bad)).await;

    // 4, 5: pin drive, read back by the PIOC and by the host.
    let high = pioc.transact(probe::HIGH).await;
    r.check(4, high == 1 && pc7(), i64::from(high)).await;
    let low = pioc.transact(probe::LOW).await;
    r.check(5, low == 0 && !pc7(), i64::from(low)).await;

    // 6: delay_ms(100), timed by SysTick.
    let start = Instant::now();
    pioc.transact(probe::DELAY_MS).await;
    let us = start.elapsed().as_micros() as i64;
    r.check(6, (100_000..100_200).contains(&us), us).await;

    // 7: delay_us(W) with W = 20000 at run time.
    pioc.set(probe::W, 20_000);
    let start = Instant::now();
    pioc.transact(probe::DELAY_US).await;
    let us = start.elapsed().as_micros() as i64;
    r.check(7, (20_000..20_150).contains(&us), us).await;

    // 8: square wave frequency in mHz: 48 MHz / (2 * 2405) = 9979.2 Hz.
    pioc.drain();
    pioc.send(probe::SQUARE).await;
    let (mut edges, mut last) = (0u32, pc7());
    let window = Duration::from_millis(150);
    let start = Instant::now();
    while start.elapsed() < window {
        let now = pc7();
        edges += u32::from(now && !last);
        last = now;
    }
    let mhz = i64::from(edges) * 1_000_000 / window.as_millis() as i64;
    r.check(8, (9_930_000..10_030_000).contains(&mhz), mhz)
        .await;
    pioc.receive().await;

    // 9: array reads with a variable index.
    pioc.set(probe::BUF, [1, 20, 30, 200]);
    let sum = pioc.transact(probe::SUM).await;
    r.check(9, sum == 251, i64::from(sum)).await;

    // 10: every command was counted.
    let count = pioc.transact(probe::COUNTER).await;
    r.check(10, count == 64 + 7 + 7, i64::from(count)).await;

    // 11: IO0.set(value) through BP1F, both levels, read back both ways.
    let mut bad = 0;
    for v in [1u8, 0, 1, 0] {
        pioc.set(probe::A, v);
        let level = pioc.transact(probe::SET).await;
        bad += u32::from(level != v || pc7() != (v == 1));
    }
    r.check(11, bad == 0, i64::from(bad)).await;

    if r.failures == 0 {
        r.print(format_args!("PASSED")).await;
    } else {
        let n = r.failures;
        r.print(format_args!("FAILED {n}")).await;
    }
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut pioc = board::pioc!(p).ok().expect("PIOC unavailable");
    let mut r = Report {
        console,
        failures: 0,
    };
    let mut command = [0u8; 1];
    loop {
        while !r.console.connected() {
            Timer::after(Duration::from_millis(20)).await;
        }
        Timer::after(Duration::from_millis(300)).await;
        run(&mut r, &mut pioc).await;
        // Again on `t`, or when the terminal reconnects.
        while r.console.connected() {
            let read = with_timeout(Duration::from_millis(100), r.console.read(&mut command));
            if let Ok(Ok(1)) = read.await
                && command[0] == b't'
            {
                run(&mut r, &mut pioc).await;
            }
        }
    }
}
