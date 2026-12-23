//! Internal flash data-partition check, reported over USB once a second.
//!
//! Page 0 keeps a boot counter, so resets and reflashes show persistence.
//! The remaining pages get an address-derived pattern, read back, erased and
//! checked blank on every boot.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use panic_halt as _;
use weird_hal::{
    chip::gpio::{Level, Output},
    embedded_io_async::Write,
    flash::{NorFlash, PAGE, ReadNorFlash, Storage},
    time::{Duration, Ticker},
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const MAGIC: [u8; 4] = *b"WSTR";
const PAGE_BYTES: usize = PAGE as usize;

fn boot_count(storage: &mut Storage) -> Result<u32, weird_hal::flash::Error> {
    let mut page = [0xff; PAGE_BYTES];
    storage.read(0, &mut page[..8])?;
    let boots = if page[..4] == MAGIC {
        u32::from_le_bytes([page[4], page[5], page[6], page[7]]) + 1
    } else {
        1
    };
    page[..4].copy_from_slice(&MAGIC);
    page[4..8].copy_from_slice(&boots.to_le_bytes());
    storage.write(0, &page)?;
    Ok(boots)
}

fn pattern_test(storage: &mut Storage) -> Result<u32, weird_hal::flash::Error> {
    let end = storage.capacity() as u32;
    let mut page = [0; PAGE_BYTES];
    let mut readback = [0; PAGE_BYTES];
    for offset in (PAGE..end).step_by(PAGE_BYTES) {
        for (i, byte) in page.iter_mut().enumerate() {
            *byte = (offset as usize + i * 7) as u8 ^ 0xa5;
        }
        storage.write(offset, &page)?;
        storage.read(offset, &mut readback)?;
        if readback != page {
            return Err(weird_hal::flash::Error::Verify);
        }
    }
    storage.erase(PAGE, end)?;
    for offset in (PAGE..end).step_by(PAGE_BYTES) {
        storage.read(offset, &mut readback)?;
        if readback.iter().any(|&b| b != 0xff) {
            return Err(weird_hal::flash::Error::Verify);
        }
    }
    Ok((end - PAGE) / PAGE)
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let _motor1 = Output::new(board::pin!(p, motor1), Level::Low, Default::default());
    let _motor2 = Output::new(board::pin!(p, motor2), Level::Low, Default::default());
    let _motor3 = Output::new(board::pin!(p, motor3), Level::Low, Default::default());
    let _motor4 = Output::new(board::pin!(p, motor4), Level::Low, Default::default());
    // USB starts first so ROM entry stays available if storage misbehaves.
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut storage = board::storage(p.FLASH);
    let boots = boot_count(&mut storage);
    let pattern = pattern_test(&mut storage);
    let mut ticker = Ticker::every(Duration::from_secs(1));
    loop {
        ticker.next().await;
        let mut line = Line::new();
        let _ = write!(
            line,
            "storage {:#x}+{:#x}: boots={boots:?} pattern_pages={pattern:?}\r\n",
            board::STORAGE_PARTITION.0,
            board::STORAGE_PARTITION.1,
        );
        if console.connected() {
            let _ = console.write_all(line.as_bytes()).await;
        }
    }
}
