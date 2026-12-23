#![no_std]
#![no_main]
//! SRAM-only factory NOR reader. No erase, program, status write, or arbitrary SPI command.

mod flash_read;

use core::fmt::Write;
use weird_hal::chip;
use weird_hal_d121_diagnostics::{board, halt};

struct Console(board::Console);
impl core::fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.write_blocking(s.as_bytes());
        Ok(())
    }
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

#[weird_hal::entry]
fn main() -> ! {
    let mut p = board::init().unwrap();
    let mut console = Console(
        board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
            .unwrap()
            .unwrap(),
    );
    writeln!(console, "\r\nweird-hal read-only factory flash inspector\r").unwrap();
    // SAFETY: this entire binary and stack run in SRAM after ROM entry. Startup
    // stopped ROM DMA; no other QSPI/XIP user exists. Pins match factory readback.
    let mut flash = match unsafe { flash_read::Flash::new(&mut p.pins) } {
        Ok(flash) => flash,
        Err(error) => {
            writeln!(console, "FLASH INIT FAIL {error:?}\r").unwrap();
            // CMU is always readable; other registers only if their clock is on.
            let clock = unsafe { core::ptr::read_volatile(0x1802_0460 as *const u32) };
            if clock & 0x3100 == 0x3100 {
                writeln!(console, "REGS {:08x?}\r", flash_read::Flash::registers()).unwrap();
            }
            halt();
        }
    };
    writeln!(
        console,
        "WEIRD_FLASH_READ_V1 ID={:02x}{:02x}{:02x} CAP=01000000\r",
        flash.id[0], flash.id[1], flash.id[2]
    )
    .unwrap();
    let mut request = [0u8; 16];
    let mut response = [0u8; 12 + 1024 + 4];
    let mut have = 0;
    let mut last = chip::timer::now();
    let mut faulted = false;
    loop {
        if have != 0 && chip::timer::now().wrapping_sub(last) > 8_000_000 {
            have = 0;
        }
        let byte = match console.0.try_read() {
            Ok(Some(b)) => b,
            Ok(None) => continue,
            Err(_) => {
                have = 0;
                continue;
            }
        };
        last = chip::timer::now();
        request[have] = byte;
        have += 1;
        if have <= 4 && request[..have] != b"WRD1"[..have] {
            have = usize::from(byte == b'W');
            request[0] = b'W';
        }
        if have != request.len() {
            continue;
        }
        have = 0;
        if crc32(&request[..12]) != u32::from_le_bytes(request[12..16].try_into().unwrap()) {
            continue;
        }
        let address = u32::from_le_bytes(request[4..8].try_into().unwrap());
        let length = usize::from(u16::from_le_bytes(request[8..10].try_into().unwrap()));
        let operation = request[10];
        response[..12].copy_from_slice(&request[..12]);
        response[..4].copy_from_slice(b"WRF1");
        response[10] = 0; // status
        let mut returned = 0;
        if request[11] != 0 || length == 0 || length > 1024 {
            response[10] = 1;
        } else if operation == 1 && address == 0 && length == 3 {
            response[12..15].copy_from_slice(&flash.id);
            returned = 3;
        } else if operation != 0
            || address
                .checked_add(length as u32)
                .is_none_or(|end| end > flash_read::CAPACITY)
        {
            response[10] = 1;
        } else if faulted {
            response[10] = 2;
        } else if flash.read(address, &mut response[12..12 + length]).is_err() {
            faulted = true;
            response[10] = 2;
        } else {
            returned = length;
        }
        response[8..10].copy_from_slice(&(returned as u16).to_le_bytes());
        response[11] = 0;
        let crc = crc32(&response[..12 + returned]);
        response[12 + returned..16 + returned].copy_from_slice(&crc.to_le_bytes());
        console.0.write_blocking(&response[..16 + returned]);
    }
}
