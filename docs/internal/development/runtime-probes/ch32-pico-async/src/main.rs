//! ch32-pico async bus checks that need no wiring. SPI1 runs on DMA with
//! MISO (PA6) held by its input pull; MOSI (PA7) is sampled from INDR by a
//! future polled alongside the transfer, which also shows the executor runs
//! while DMA works. I2C1 has no pull-ups, so the async master must fail fast;
//! the target is driven by bit-banging a controller on its own pads.
//! Send 't' over USB; lines are "<id> ok|FAIL|info <value>", then PASSED/FAILED.
#![no_std]
#![no_main]
use core::cell::{Cell, RefCell};
use core::fmt::Write as _;
use critical_section::Mutex;
use embassy_futures::{
    select::{Either, select},
    yield_now,
};
use weird_hal::{
    chip::{Peri, gpio::AnyPin, peripherals},
    embedded_hal_async::{i2c::I2c as _, spi::SpiBus},
    embedded_io_async::{Read, Write},
    i2c::{Handler, I2c, Target},
    spi::Spi,
    time::{Duration, Instant, Timer, block_for},
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const GPIOA: usize = 0x4001_0800;
const SPI1_CTLR2: usize = 0x4001_3004;
const DMA1_CH2_CFGR: usize = 0x4002_001c;
const DMA1_CH3_CFGR: usize = 0x4002_0030;
const I2C1_OADDR1: usize = 0x4000_5408;

fn read(address: usize) -> u32 {
    // SAFETY: an aligned MMIO register of this chip.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn write(address: usize, value: u32) {
    // SAFETY: as above; only pads this probe owns are changed.
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}
fn level(pad: u32) -> bool {
    read(GPIOA + 0x08) >> pad & 1 != 0
}
fn set_cfg(pad: u32, cfg: u32) {
    let register = GPIOA + if pad < 8 { 0 } else { 4 };
    let shift = pad % 8 * 4;
    write(register, read(register) & !(0xf << shift) | cfg << shift);
}
fn set_out(pad: u32, high: bool) {
    let outdr = GPIOA + 0x0c;
    let bit = 1 << pad;
    write(
        outdr,
        if high {
            read(outdr) | bit
        } else {
            read(outdr) & !bit
        },
    );
}
const INPUT_PULL: u32 = 0b1000;
const OUTPUT_PP: u32 = 0b0011;
const AF_PP: u32 = 0b1011;
fn pull_miso(up: bool) {
    set_cfg(6, INPUT_PULL);
    set_out(6, up);
    block_for(Duration::from_millis(1));
}

struct Report {
    line: [u8; 64],
    len: usize,
    failures: u32,
}
impl core::fmt::Write for Report {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        self.line
            .get_mut(self.len..end)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}
impl Report {
    async fn emit(
        &mut self,
        console: &mut weird_hal::usb::Console,
        id: u32,
        kind: &str,
        value: i64,
    ) {
        self.len = 0;
        let _ = writeln!(self, "{id} {kind} {value}\r");
        let _ = console.write_all(&self.line[..self.len]).await;
    }
    async fn check(
        &mut self,
        console: &mut weird_hal::usb::Console,
        id: u32,
        ok: bool,
        value: i64,
    ) {
        self.failures += u32::from(!ok);
        self.emit(console, id, if ok { "ok" } else { "FAIL" }, value)
            .await;
    }
}

/// Run `f` while counting 500 us timer ticks, which only advance if the
/// executor is free during `f`.
async fn with_ticks<F: core::future::Future>(f: F) -> (F::Output, u32) {
    let ticks = Cell::new(0u32);
    let counter = async {
        loop {
            Timer::after_micros(500).await;
            ticks.set(ticks.get() + 1);
        }
    };
    match select(f, counter).await {
        Either::First(out) => (out, ticks.get()),
        Either::Second(never) => match never {},
    }
}

/// Run `f` while sampling MOSI (PA7); returns (output, high samples, samples).
async fn sampling<F: core::future::Future>(f: F) -> (F::Output, u32, u32) {
    let (highs, total) = (Cell::new(0u32), Cell::new(0u32));
    let sampler = async {
        loop {
            highs.set(highs.get() + u32::from(level(7)));
            total.set(total.get() + 1);
            yield_now().await;
        }
    };
    match select(f, sampler).await {
        Either::First(out) => (out, highs.get(), total.get()),
        Either::Second(never) => match never {},
    }
}

async fn spi_checks(spi: &mut Spi, console: &mut weird_hal::usb::Console, r: &mut Report) {
    // Held in this future, which the executor keeps in SRAM.
    let mut big = [0u8; 4096];
    spi.configure(187_500, 0, false).unwrap();
    pull_miso(true);
    big.fill(0x5a);
    let start = Instant::now();
    let (result, ticks) = with_ticks(SpiBus::transfer_in_place(spi, &mut big)).await;
    let took = start.elapsed().as_millis() as i64;
    let ok = result.is_ok() && big.iter().all(|&b| b == 0xff);
    r.check(console, 400, ok, big[0].into()).await;
    // 4096 bytes at 187.5 kHz take about 175 ms; the executor kept ticking.
    r.check(
        console,
        401,
        (150..=260).contains(&took) && ticks > 100,
        took * 10000 + i64::from(ticks),
    )
    .await;
    pull_miso(false);
    let (result, _) = with_ticks(SpiBus::read(spi, &mut big[..1000])).await;
    r.check(
        console,
        402,
        result.is_ok() && big[..1000].iter().all(|&b| b == 0),
        big[0].into(),
    )
    .await;
    // MOSI follows the DMA'd data while other futures run.
    big[..256].fill(0xff);
    let (result, highs, total) = sampling(SpiBus::write(spi, &big[..256])).await;
    let ff = result.is_ok() && highs > 0 && total > 10;
    big[..256].fill(0x00);
    let (result, highs0, _) = sampling(SpiBus::write(spi, &big[..256])).await;
    r.check(
        console,
        403,
        ff && result.is_ok() && highs0 == 0,
        i64::from(highs) * 100000 + i64::from(highs0),
    )
    .await;
    // Unequal lengths: DMA for the common part, then the rest.
    pull_miso(true);
    let mut short = [0u8; 10];
    let result = SpiBus::transfer(spi, &mut short, &big[..300]).await;
    let mut long = [0u8; 300];
    let result2 = SpiBus::transfer(spi, &mut long, &big[..10]).await;
    r.check(
        console,
        404,
        result.is_ok() && result2.is_ok() && short.iter().chain(long.iter()).all(|&b| b == 0xff),
        0,
    )
    .await;
    // A dropped transfer stops both channels and leaves the bus usable.
    let cancelled = select(SpiBus::write(spi, &big), Timer::after_millis(5)).await;
    let stopped =
        read(DMA1_CH2_CFGR) & 1 == 0 && read(DMA1_CH3_CFGR) & 1 == 0 && read(SPI1_CTLR2) & 3 == 0;
    let mut after = [0u8; 32];
    let result = SpiBus::transfer_in_place(spi, &mut after).await;
    r.check(
        console,
        405,
        matches!(cancelled, Either::Second(()))
            && stopped
            && result.is_ok()
            && after.iter().all(|&b| b == 0xff),
        i64::from(read(DMA1_CH3_CFGR)),
    )
    .await;
    // Blocking calls use DMA too, and work with interrupts masked.
    spi.configure(6_000_000, 0, false).unwrap();
    pull_miso(false);
    big[..512].fill(0x5a);
    let result = critical_section::with(|_| {
        weird_hal::embedded_hal::spi::SpiBus::transfer_in_place(spi, &mut big[..512])
    });
    r.check(
        console,
        406,
        result.is_ok() && big[..512].iter().all(|&b| b == 0),
        big[0].into(),
    )
    .await;
    // Without DMA channels the async bus completes by polling.
    let channels = spi.take_dma();
    let result = SpiBus::transfer_in_place(spi, &mut after).await;
    r.check(
        console,
        407,
        channels.is_some() && result.is_ok() && after.iter().all(|&b| b == 0),
        0,
    )
    .await;
    if let Some((rx, tx)) = channels {
        spi.set_dma(rx, tx);
    }
}

type I2cParts = (
    Peri<'static, peripherals::I2C1>,
    Peri<'static, AnyPin>,
    Peri<'static, AnyPin>,
);

static RECEIVED: Mutex<RefCell<([u8; 8], i32)>> = Mutex::new(RefCell::new(([0; 8], -1)));
static REQUESTS: Mutex<Cell<u32>> = Mutex::new(Cell::new(0));
fn on_receive(_: usize, bytes: &[u8]) {
    critical_section::with(|cs| {
        let mut r = RECEIVED.borrow_ref_mut(cs);
        let n = bytes.len().min(8);
        r.0[..n].copy_from_slice(&bytes[..n]);
        r.1 = bytes.len() as i32;
    });
}
fn on_request(_: usize, reply: &mut [u8]) -> usize {
    critical_section::with(|cs| REQUESTS.borrow(cs).set(REQUESTS.borrow(cs).get() + 1));
    reply[0] = 0xa5;
    1
}

// Bit-banged controller on PA10 (SCL) and PA11 (SDA) driven as push-pull
// GPIO: a test-method stand-in that cannot see ACKs, reply bits or clock
// stretching. It pauses after each ACK clock, where the target stretches, and
// its results are reported as `info`; the wired test decides.
fn line(pad: u32, high: bool) {
    set_out(pad, high);
    block_for(Duration::from_micros(100));
}
fn controller(address: u8, read: bool, bytes: &[u8], reads: usize) {
    set_out(10, true);
    set_out(11, true);
    set_cfg(10, OUTPUT_PP);
    set_cfg(11, OUTPUT_PP);
    block_for(Duration::from_micros(200));
    // STOP clears BUSY latched while the lines floated low, then START.
    line(11, false);
    line(10, true);
    line(11, true);
    line(11, false);
    line(10, false);
    let send = |value: u8| {
        for bit in (0..8).rev() {
            line(11, value >> bit & 1 != 0);
            line(10, true);
            line(10, false);
        }
        line(11, true); // ACK slot: the target's ACK cannot reach the pad
        line(10, true);
        line(10, false);
        block_for(Duration::from_millis(2));
    };
    if address == 0 {
        // A bare START then STOP, addressing nobody.
        line(10, true);
        line(11, true);
        set_cfg(10, AF_PP);
        set_cfg(11, AF_PP);
        return;
    }
    send(address << 1 | u8::from(read));
    for &b in bytes {
        send(b);
    }
    for _ in 0..reads {
        send(0xff); // SDA high: each read byte, and finally a NACK
    }
    line(11, false);
    line(10, true);
    line(11, true);
    set_cfg(10, AF_PP);
    set_cfg(11, AF_PP);
}
fn received() -> (i32, [u8; 8]) {
    critical_section::with(|cs| {
        let mut r = RECEIVED.borrow_ref_mut(cs);
        let out = (r.1, r.0);
        *r = ([0; 8], -1);
        out
    })
}

async fn i2c_checks(
    parts: I2cParts,
    console: &mut weird_hal::usb::Console,
    r: &mut Report,
) -> I2cParts {
    let (i2c, scl, sda) = parts;
    let Ok(mut bus) = I2c::new(i2c, scl, sda, 100_000) else {
        unreachable!("PA10/PA11 is an I2C1 route")
    };
    let start = Instant::now();
    let result = bus.write(0x3c, &[0]).await;
    let took = start.elapsed().as_millis() as i64;
    // No pull-ups: the bus reads low (Bus), or charge lets START out and the
    // address goes unanswered.
    use weird_hal::i2c::Error;
    let code = match result {
        Ok(()) => 0,
        Err(Error::Bus) => 1,
        Err(Error::AddressNack) => 2,
        Err(Error::Timeout) => 3,
        Err(_) => 9,
    };
    r.check(
        console,
        410,
        matches!(code, 1..=3) && took < 100,
        code * 1000 + took,
    )
    .await;
    let (i2c, scl, sda) = bus.free();
    let handler = Handler {
        receive: on_receive,
        request: on_request,
        context: 0,
    };
    let Ok(target) = Target::new(i2c, scl, sda, 0x42, handler) else {
        unreachable!("valid target route and address")
    };
    // Address bits 7:1, ADDMODE clear; bit 14 reads back as 0 on the X035.
    r.check(
        console,
        411,
        read(I2C1_OADDR1) & 0x83ff == 0x42 << 1,
        read(I2C1_OADDR1).into(),
    )
    .await;
    // Bit-banged transactions: info only (expected values in the record).
    let value = |(n, bytes): (i32, [u8; 8])| {
        i64::from(n) << 16 | i64::from(bytes[0]) << 8 | i64::from(bytes[1])
    };
    received();
    controller(0x42, false, &[0x5a, 0xc3], 0);
    Timer::after_millis(2).await;
    r.emit(console, 412, "info", value(received())).await; // 0x25ac3
    controller(0, false, &[], 0);
    Timer::after_millis(2).await;
    r.emit(console, 413, "info", value(received())).await; // -65536
    controller(0x43, false, &[1], 0);
    Timer::after_millis(2).await;
    r.emit(console, 414, "info", value(received())).await; // -65536
    critical_section::with(|cs| REQUESTS.borrow(cs).set(0));
    controller(0x42, true, &[], 2);
    Timer::after_millis(2).await;
    let requests = critical_section::with(|cs| REQUESTS.borrow(cs).get());
    r.emit(console, 415, "info", requests.into()).await; // 1
    controller(0x42, false, &[7], 0);
    Timer::after_millis(2).await;
    r.emit(console, 416, "info", value(received())).await; // 0x10700
    target.free()
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let Ok(spi) = Spi::new(p.SPI1, p.PA5.into(), p.PA7.into(), p.PA6.into()) else {
        unreachable!("PA5/PA7/PA6 is the SPI1 route")
    };
    let mut spi = spi.with_dma(p.DMA1_CH2, p.DMA1_CH3);
    let mut i2c: Option<I2cParts> = Some((p.I2C1, p.PA10.into(), p.PA11.into()));
    let mut report = Report {
        line: [0; 64],
        len: 0,
        failures: 0,
    };
    loop {
        let mut byte = [0];
        if !matches!(console.read(&mut byte).await, Ok(1)) || byte[0] != b't' {
            continue;
        }
        report.failures = 0;
        spi_checks(&mut spi, &mut console, &mut report).await;
        i2c = Some(i2c_checks(i2c.take().unwrap(), &mut console, &mut report).await);
        let _ = console
            .write_all(if report.failures == 0 {
                b"PASSED 0\r\n"
            } else {
                b"FAILED\r\n"
            })
            .await;
    }
}
