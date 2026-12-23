#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU32, Ordering};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use weird_hal::time::{Duration, Ticker, Timer};
use weird_hal_d121_diagnostics::board;

// Independent task progress, available to a debugger.
pub static D121_HEARTBEATS: AtomicU32 = AtomicU32::new(0);

#[embassy_executor::task]
async fn heartbeat() {
    let mut ticker = Ticker::every(Duration::from_secs(1));
    loop {
        ticker.next().await;
        D121_HEARTBEATS.fetch_add(1, Ordering::Relaxed);
    }
}

async fn print(uart: &mut board::Console, text: &[u8]) {
    for &byte in text {
        uart.write_byte(byte).await;
    }
}

use weird_hal_d121_diagnostics::console as diagnostics;

async fn console(mut uart: board::Console) {
    print(&mut uart, b"weird-hal ").await;
    print(&mut uart, board::CHIP.as_bytes()).await;
    print(&mut uart, b" / ").await;
    print(&mut uart, board::MODEL.as_bytes()).await;
    print(
        &mut uart,
        b"\r\nEmbassy timer and interrupt UART, configured console, 8N1\r\n",
    )
    .await;
    loop {
        // Canceling receive on timeout exercises interrupt cleanup too.
        match select(uart.read_byte(), Timer::after_secs(1)).await {
            Either::First(Ok(byte)) => uart.write_byte(byte).await,
            Either::First(Err(_)) => print(&mut uart, b"\r\nRX error\r\n").await,
            Either::Second(()) => {
                print(&mut uart, b"tick\r\n").await;
                diagnostics::report(&mut uart).await;
            }
        }
    }
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: Spawner) {
    let mut p = board::init().unwrap();
    let uart = board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
        .unwrap()
        .unwrap();
    spawner.spawn(heartbeat().unwrap());
    console(uart).await
}
