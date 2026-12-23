#![no_std]
#![no_main]
#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use weird_hal as hal;

fn hex(console: &mut hal::chip::uart::Uart0, value: u32) {
    for i in (0..8).rev() {
        console.write_byte(b"0123456789abcdef"[((value >> (i * 4)) & 15) as usize]);
    }
    console.write_byte(b' ');
}

fn pattern(address: u32, round: u32) -> u32 {
    if round < 9 {
        0u32.wrapping_sub((address >> round) & 1) & 262143
    } else {
        (1 << (round - 9)) ^ if address & 1 == 0 { 0 } else { 262143 }
    }
}
#[hal::entry]
fn main() -> ! {
    let board = board::init();
    let mut console = board.fabric.console;
    let mut ram = board.fabric.ram;
    loop {
        let Some(command) = console.read_byte() else {
            continue;
        };
        match command {
            b'r' => {
                console.write(b"words ");
                for address in 0..512 {
                    ram.write(0, address);
                    ram.write(2, address);
                    hex(&mut console, ram.read(1));
                }
            }
            b'0'..=b'3' => {
                let rotation = u32::from(command - b'0');
                for address in 0..512 {
                    let mask = (address + rotation) & 3;
                    let data = !(0x15555 ^ (address * 0x135)) & 0x3ffff;
                    ram.write(0, address);
                    ram.write(1, data | (mask << 18));
                }
                console.write(b"masked ");
                hex(&mut console, rotation);
            }
            b'p' => {
                for address in 0..512 {
                    ram.write(0, address);
                    ram.write(1, 0x20000 + address | (3 << 18));
                }
                console.write(b"poisoned ");
            }
            b'm' => {
                let mut bad = 0u32;
                let mut count = 0u32;
                for round in 0..27u32 {
                    for mask in 0..4u32 {
                        for address in 0..512u32 {
                            ram.write(0, address);
                            ram.write(1, pattern(address, round) | (3 << 18));
                        }
                        for address in 0..512u32 {
                            ram.write(0, address);
                            ram.write(1, (pattern(address, round) ^ 262143) | (mask << 18));
                        }
                        for address in 0..512u32 {
                            let toggle = (if mask & 1 != 0 { 511 } else { 0 })
                                | (if mask & 2 != 0 { 511 << 9 } else { 0 });
                            ram.write(0, address);
                            ram.write(2, address);
                            if ram.read(1) != (pattern(address, round) ^ toggle) {
                                bad += 1;
                            }
                            count += 1;
                        }
                    }
                }
                console.write(b"masked18 ");
                hex(&mut console, count);
                hex(&mut console, bad);
            }
            _ => continue,
        }
        console.write(b"\r\n");
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
