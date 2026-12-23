#![no_std]
#![no_main]
//! Internal UART-to-PSRAM first stage. No NOR access or persistent writes.
use core::fmt::Write;
use weird_app_image::{HEADER_LEN, Header, Policy};
use weird_hal::chip::{self, timer};
use weirdo_d121_payloads::{application, board, halt};

type DownloadUart = chip::uart::Uart<0>;
struct Console(DownloadUart);
impl Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.0.write_blocking(text.as_bytes());
        Ok(())
    }
}
fn read(console: &mut DownloadUart, output: &mut [u8], seconds: u64) -> Result<(), ()> {
    let start = timer::now();
    for byte in output {
        loop {
            if timer::now().wrapping_sub(start) > seconds * u64::from(timer::TICK_HZ) {
                return Err(());
            }
            if let Some(value) = console.try_read().map_err(|_| ())? {
                *byte = value;
                break;
            }
        }
    }
    Ok(())
}

#[weird_hal::entry]
fn main() -> ! {
    let mut p = board::init().unwrap().into_download();
    use chip::gpio::Port;
    let mut log = Console(
        DownloadUart::new(
            p.uart,
            p.pins.take(Port::A, 0).unwrap(),
            p.pins.take(Port::A, 1).unwrap(),
            115200,
        )
        .unwrap(),
    );
    let cache: u32;
    // SAFETY: read-only cache state check before any application storage exists.
    unsafe {
        core::arch::asm!("csrr {0}, 0x7c1", out(reg) cache, options(nostack));
    }
    assert_eq!(cache, 0);
    let mut memory = match board::psram(p.psram, |_| {}) {
        Ok(memory) => memory.into_region(),
        Err(error) => {
            writeln!(log, "RAM FAIL PSRAM {error:?}\r").unwrap();
            halt();
        }
    };
    let mut raw = [0u8; HEADER_LEN];
    loop {
        log.0.write_blocking(b"RAM READY WAPP1\r\n");
        if read(&mut log.0, &mut raw[..1], 1).is_ok() {
            break;
        }
    }
    if read(&mut log.0, &mut raw[1..], 3).is_err() {
        log.0.write_blocking(b"RAM FAIL HEADER TIMEOUT\r\n");
        halt();
    }
    let layout = match Header::decode(
        &raw,
        Policy {
            part: chip::PART,
            board: board::BOARD_FINGERPRINT,
        },
    ) {
        Ok(layout) => layout,
        Err(error) => {
            writeln!(log, "RAM FAIL HEADER {error:?}\r").unwrap();
            halt();
        }
    };
    log.0.write_blocking(b"HEAD");
    let h = layout.header();
    {
        let destination = &mut memory.bytes_mut()[layout.image_range()];
        for (sequence, chunk) in destination[..h.file_size as usize]
            .chunks_mut(1024)
            .enumerate()
        {
            if read(&mut log.0, chunk, 3).is_err() {
                log.0.write_blocking(b"RAM FAIL PAYLOAD TIMEOUT\r\n");
                halt();
            }
            log.0.write_blocking(b"ACK1");
            log.0.write_blocking(&(sequence as u32).to_le_bytes());
        }
    }
    if let Err(error) = application::finish(&mut memory, &raw, layout) {
        writeln!(log, "RAM FAIL PAYLOAD {error:?}\r").unwrap();
        halt();
    }
    log.0.write_blocking(b"EXEC");
    log.0.flush_blocking();
    // SAFETY: sole-hart SRAM startup stopped DMA and interrupts; header/payload
    // passed identity, bounds and readback CRC checks. The caller deliberately
    // supplied trusted firmware, not sandboxed code. All PSRAM borrows ended.
    // This abandons the old stack and every loader owner, never returning.
    unsafe { application::enter(memory, layout) }
}
