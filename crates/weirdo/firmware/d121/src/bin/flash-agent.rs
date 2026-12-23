#![no_std]
#![no_main]
//! SRAM flash service. Starts read-only; mutations require an explicit range arm.
use core::fmt::Write;
use weird_hal::chip;
struct Log<'a>(&'a mut chip::uart::Uart<0>);
impl core::fmt::Write for Log<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.write_blocking(s.as_bytes());
        Ok(())
    }
}
use weird_flash_protocol as wire;
use weird_nor::{CAPACITY, Nor, SECTOR};
use weirdo_d121_payloads::halt;

#[weird_hal::entry]
fn main() -> ! {
    let mut p = chip::init().unwrap();
    // Let the ROM finish transmitting its final argument ACK before UART reset.
    chip::timer::delay_us(1000);
    let mut uart = chip::uart::Uart::new(
        p.uart0,
        p.pins.take(chip::gpio::Port::A, 0).unwrap(),
        p.pins.take(chip::gpio::Port::A, 1).unwrap(),
        115200,
    )
    .unwrap();
    uart.write_blocking(b"\r\nWEIRDO_FLASH_AGENT_V2\r\n");
    let revision = chip::boot::build_date()[6];
    uart.write_blocking(b"ROM=");
    uart.write_blocking(&[
        b"0123456789abcdef"[usize::from(revision >> 4)],
        b"0123456789abcdef"[usize::from(revision & 15)],
        b'\r',
        b'\n',
    ]);
    let bus = match chip::qspi::Qspi::from_runtime(p.qspi, &mut p.pins) {
        Ok(bus) => bus,
        Err(error) => {
            let _ = writeln!(Log(&mut uart), "QSPI {error:?} FAILED\r");
            halt();
        }
    };
    uart.write_blocking(b"QSPI READY\r\n");
    let mut flash = match Nor::new(bus) {
        Ok(n) => n,
        Err(error) => {
            let _ = writeln!(Log(&mut uart), "NOR {error:?} FAILED\r");
            halt();
        }
    };
    uart.write_blocking(b"READY\r\n");
    let mut request = [0; 16 + wire::MAX_DATA + 4];
    let mut response = [0; 16 + wire::MAX_DATA + 4];
    let mut have = 0;
    let mut need = 16;
    let mut last = chip::timer::now();
    let mut armed = None::<(u32, u32)>;
    let mut last_sequence = None;
    let mut faulted = false;
    let mut pending_baud = None::<u64>;
    loop {
        if pending_baud.is_some_and(|at| chip::timer::now().wrapping_sub(at) > 8_000_000) {
            let _ = uart.set_baud(115200);
            pending_baud = None;
            have = 0;
            need = 16;
            armed = None;
        }
        if have > 0 && chip::timer::now().wrapping_sub(last) > 8_000_000 {
            have = 0;
            need = 16;
        }
        let byte = match uart.try_read() {
            Ok(Some(b)) => b,
            Ok(None) => continue,
            Err(_) => {
                have = 0;
                need = 16;
                continue;
            }
        };
        last = chip::timer::now();
        request[have] = byte;
        have += 1;
        if have <= 4 && request[..have] != wire::REQUEST[..have] {
            have = usize::from(byte == b'W');
            request[0] = b'W';
        }
        if have == 16 {
            let length = u16::from_le_bytes(request[12..14].try_into().unwrap()) as usize;
            match wire::payload_len(request[14], length) {
                Some(payload) if request[15] == 0 => need = 20 + payload,
                _ => {
                    have = 0;
                    need = 16;
                    continue;
                }
            }
        }
        if have != need || have < 20 {
            continue;
        }
        have = 0;
        let length = u16::from_le_bytes(request[12..14].try_into().unwrap()) as usize;
        let payload = need - 20;
        need = 16;
        if wire::crc32(&request[..16 + payload])
            != u32::from_le_bytes(request[16 + payload..20 + payload].try_into().unwrap())
        {
            continue;
        }
        let seq = u32::from_le_bytes(request[4..8].try_into().unwrap());
        let address = u32::from_le_bytes(request[8..12].try_into().unwrap());
        let op = request[14];
        let mut status = 0;
        let mut returned = 0;
        let mut new_baud = None;
        if seq == 0 && op == wire::INFO {
            last_sequence = None;
            armed = None;
        }
        if last_sequence.is_some_and(|s| seq <= s) {
            status = 3;
        } else if faulted {
            status = 4;
        } else {
            last_sequence = Some(seq);
            let mutates = matches!(op, wire::PROGRAM | wire::ERASE);
            let size = if op == wire::ERASE {
                SECTOR
            } else {
                length as u32
            };
            if mutates
                && !armed.is_some_and(|(start, end)| {
                    address >= start && address.checked_add(size).is_some_and(|n| n <= end)
                })
            {
                status = 2;
            } else {
                match op {
                    wire::INFO if address == 0 => {
                        pending_baud = None;
                        response[16..19].copy_from_slice(&flash.id());
                        response[19] = 2;
                        response[20..24].copy_from_slice(&CAPACITY.to_le_bytes());
                        response[24..28].copy_from_slice(&SECTOR.to_le_bytes());
                        returned = 12;
                    }
                    wire::READ => {
                        if flash.read(address, &mut response[16..16 + length]).is_err() {
                            status = 1;
                        } else {
                            returned = length;
                        }
                    }
                    wire::PROGRAM => {
                        if flash.write(address, &request[16..16 + length]).is_err() {
                            status = 1;
                        }
                    }
                    wire::ERASE => {
                        if address
                            .checked_add(SECTOR)
                            .is_none_or(|end| flash.erase(address, end).is_err())
                        {
                            status = 1;
                        }
                    }
                    wire::ARM if address == 0 => {
                        let start = u32::from_le_bytes(request[16..20].try_into().unwrap());
                        let end = u32::from_le_bytes(request[20..24].try_into().unwrap());
                        if start < end
                            && end <= CAPACITY
                            && start.is_multiple_of(SECTOR)
                            && end.is_multiple_of(SECTOR)
                        {
                            armed = Some((start, end));
                        } else {
                            status = 2;
                        }
                    }
                    wire::BAUD if address == 0 => {
                        let baud = u32::from_le_bytes(request[16..20].try_into().unwrap());
                        if [115200, 460800, 921600].contains(&baud) {
                            new_baud = Some(baud);
                        } else {
                            status = 2;
                        }
                    }
                    _ => status = 2,
                }
            }
        }
        if status == 1 {
            faulted = true;
            armed = None;
        }
        response[..16].copy_from_slice(&wire::header(
            wire::RESPONSE,
            seq,
            address,
            returned as u16,
            status,
        ));
        let crc = wire::crc32(&response[..16 + returned]);
        response[16 + returned..20 + returned].copy_from_slice(&crc.to_le_bytes());
        uart.write_blocking(&response[..20 + returned]);
        if let Some(baud) = new_baud {
            chip::timer::delay_us(100_000);
            if uart.set_baud(baud).is_err() {
                halt();
            }
            pending_baud = Some(chip::timer::now());
            armed = None;
        }
    }
}
