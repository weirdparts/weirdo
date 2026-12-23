#![no_std]
#![no_main]
//! SRAM-only physical display demo: presentation, UART, and timer tasks.

use core::{
    future::{Future, poll_fn},
    pin::pin,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    task::Poll,
};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use weird_hal::{
    chip,
    embedded_graphics_core::{
        draw_target::DrawTarget,
        geometry::{Point, Size},
        pixelcolor::{Rgb565, RgbColor},
        primitives::Rectangle,
    },
    embedded_hal::digital::OutputPin,
    embedded_io::Write,
    framebuffer::{Rgb565Framebuffer, Rgb565Layout},
    time::{Delay, Duration, Ticker, Timer},
};
use weird_hal_d121_diagnostics::{board, halt};

const WIDTH: u16 = board::display::TIMING.width;
const HEIGHT: u16 = board::display::TIMING.height;
const STRIDE: u16 = board::display::TIMING.stride_words;

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: Spawner) {
    let (uart, display, backlight) = setup();
    spawner.spawn(heartbeat().unwrap());
    spawner.spawn(console(uart).unwrap());
    panel(display, backlight).await
}

static HEARTBEATS: AtomicU32 = AtomicU32::new(0);
static FRAMES: AtomicU32 = AtomicU32::new(0);
static CANCELLED: AtomicU32 = AtomicU32::new(0);
// 0 = testing; 1 = acceptance passed and animation running; 2 = failed.
static STATUS: AtomicU32 = AtomicU32::new(0);
// 1 layout, 2 buffer ownership, 3 submission, 4 wait, 5 early completion,
// 6 CRC, 7 heartbeat stalled during presentation.
static FAILURE: AtomicU32 = AtomicU32::new(0);

async fn print(uart: &mut board::Console, text: &[u8]) {
    for &byte in text {
        uart.write_byte(byte).await;
    }
}

async fn hex(uart: &mut board::Console, value: u32) {
    for shift in (0..8).rev() {
        uart.write_byte(b"0123456789abcdef"[((value >> (shift * 4)) & 15) as usize])
            .await;
    }
}

#[embassy_executor::task]
async fn heartbeat() {
    let mut ticker = Ticker::every(Duration::from_millis(10));
    loop {
        ticker.next().await;
        HEARTBEATS.fetch_add(1, Relaxed);
    }
}

#[embassy_executor::task]
async fn console(mut uart: board::Console) {
    print(&mut uart, b"EMBASSY PANEL READY; UART echo at 115200\r\n").await;
    let mut report = Ticker::every(Duration::from_secs(1));
    loop {
        // Each report cancels the pending UART read, exercising its rearm path.
        match select(uart.read_byte(), report.next()).await {
            Either::First(Ok(byte)) => uart.write_byte(byte).await,
            Either::First(Err(_)) => print(&mut uart, b"RX ERROR\r\n").await,
            Either::Second(()) => {
                print(
                    &mut uart,
                    match STATUS.load(Relaxed) {
                        0 => b"PANEL TEST ",
                        1 => b"PANEL PASS ",
                        _ => b"PANEL FAIL ",
                    },
                )
                .await;
                print(&mut uart, b"frames=").await;
                hex(&mut uart, FRAMES.load(Relaxed)).await;
                print(&mut uart, b" heartbeat=").await;
                hex(&mut uart, HEARTBEATS.load(Relaxed)).await;
                print(&mut uart, b" cancelled=").await;
                hex(&mut uart, CANCELLED.load(Relaxed)).await;
                print(&mut uart, b" error=").await;
                hex(&mut uart, FAILURE.load(Relaxed)).await;
                print(&mut uart, b"\r\n").await;
            }
        }
    }
}

/// Poll the real wait future once, drop it while pending, then resume it. The
/// future borrows Scanout; its cancellation must not free either DMA buffer.
async fn present(display: &mut chip::display::Scanout) -> Result<(), u32> {
    display.queue_present().map_err(|_| 3u32)?;
    if display.back_buffer_mut().is_some() {
        return Err(2);
    }
    let pending = {
        let mut delay = Delay;
        let mut wait = pin!(display.wait_present(&mut delay));
        poll_fn(|cx| Poll::Ready(wait.as_mut().poll(cx))).await
    };
    match pending {
        Poll::Pending => {
            CANCELLED.fetch_add(1, Relaxed);
            if display.back_buffer_mut().is_some() {
                return Err(2);
            }
            display.wait_present(&mut Delay).await.map_err(|_| 4u32)?;
        }
        // A freshly queued flip needs separate latch and vertical blank polls.
        Poll::Ready(_) => return Err(5),
    }
    if display.back_buffer_mut().is_none() {
        return Err(2);
    }
    FRAMES.fetch_add(1, Relaxed);
    Ok(())
}

async fn animate(display: &mut chip::display::Scanout) -> Result<(), u32> {
    let layout = Rgb565Layout::new(WIDTH.into(), HEIGHT.into(), STRIDE.into()).map_err(|_| 1u32)?;
    let mut crcs = [Some(display.frame_crc()), None];
    for frame in 0..12 {
        let index = if frame % 2 == 0 { 1 } else { 0 };
        let beats = HEARTBEATS.load(Relaxed);
        {
            let mut surface =
                Rgb565Framebuffer::new(layout, display.back_buffer_mut().ok_or(2u32)?)
                    .map_err(|_| 1u32)?;
            surface
                .clear(if index == 1 {
                    Rgb565::BLUE
                } else {
                    Rgb565::RED
                })
                .unwrap();
        }
        present(display).await?;
        let crc = display.frame_crc();
        if crcs[index].is_some_and(|expected| expected != crc) || crcs[1 - index] == Some(crc) {
            return Err(6);
        }
        crcs[index] = Some(crc);
        // Only the async presentation wait yields between these observations.
        if HEARTBEATS.load(Relaxed) == beats {
            return Err(7);
        }
        Timer::after_millis(250).await;
    }
    STATUS.store(1, Relaxed);
    let mut step = 0u32;
    loop {
        {
            let mut surface =
                Rgb565Framebuffer::new(layout, display.back_buffer_mut().ok_or(2u32)?)
                    .map_err(|_| 1u32)?;
            surface.clear(Rgb565::BLUE).unwrap();
            let size = 80u32.min(WIDTH.into()).min(HEIGHT.into());
            let span = u32::from(WIDTH) - size;
            let x = step % (span * 2).max(1);
            let x = if x <= span { x } else { span * 2 - x };
            surface
                .fill_solid(
                    &Rectangle::new(
                        Point::new(x as i32, ((u32::from(HEIGHT) - size) / 2) as i32),
                        Size::new(size, size),
                    ),
                    Rgb565::YELLOW,
                )
                .unwrap();
        }
        present(display).await?;
        step = step.wrapping_add(8);
        Timer::after_millis(16).await;
    }
}

async fn panel(mut display: chip::display::Scanout, mut backlight: board::display::Backlight) {
    Timer::after_millis(60).await;
    backlight.set_high().unwrap();
    if let Err(code) = animate(&mut display).await {
        FAILURE.store(code, Relaxed);
        STATUS.store(2, Relaxed);
        backlight.set_low().unwrap();
    }
    // Retain scanout ownership even after failure. Console and heartbeat remain
    // available for diagnosis; no frame memory or peripheral is reclaimed.
    loop {
        Timer::after_secs(1).await;
    }
}

fn setup() -> (
    board::Console,
    chip::display::Scanout,
    board::display::Backlight,
) {
    let mut p = board::init().unwrap();
    let mut uart = board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
        .unwrap()
        .unwrap();
    uart.write_all(b"\r\nweird-hal Embassy panel; initializing PSRAM\r\n")
        .unwrap();
    let pins = board::display::take(&mut p.pins).unwrap();
    let memory = match board::psram(p.psram, |_| {}) {
        Ok(memory) => memory,
        Err(_) => {
            uart.write_all(b"PSRAM FAIL\r\n").unwrap();
            halt();
        }
    };
    let (mut front, mut back, _app_memory) = board::display_memory(memory);
    front.words_mut().fill(0xf800);
    back.words_mut().fill(0x001f);
    let display = match chip::display::Scanout::new(
        p.display,
        [front, back],
        board::display::TIMING,
        pins.rgb,
        board::display::CLOCK_PHASE,
    ) {
        Ok(display) => display,
        Err(_) => {
            uart.write_all(b"SCANOUT INIT FAIL\r\n").unwrap();
            halt();
        }
    };
    (uart, display, pins.backlight)
}
