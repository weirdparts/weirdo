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
            b'c' => {
                let mut checks = 0u32;
                let mut bad_previous = 0u32;
                let mut bad_snapshot = 0u32;
                let mut bad_stored = 0u32;
                for round in 0..27 {
                    for lanes in 0..4 {
                        for address in 0..512 {
                            let other = address ^ (1 << (round % 9));
                            let old = pattern(address, round);
                            let previous = old ^ 0x2aaaa;
                            let new = old ^ 0x3ffff;
                            let toggle = [0, 511, 0x3fe00, 0x3ffff][lanes as usize];
                            ram.write(0, address);
                            ram.write(1, old | (3 << 18));
                            ram.write(0, other);
                            ram.write(1, previous | (3 << 18));
                            ram.write(2, other);
                            ram.write(2, other);
                            bad_previous += u32::from(ram.read(1) != previous);
                            ram.write(0, address | 512);
                            ram.write(1, new | (lanes << 18));
                            bad_snapshot += u32::from(ram.read(1) != old);
                            ram.write(0, address);
                            ram.write(2, address);
                            ram.write(2, address);
                            bad_stored += u32::from(ram.read(1) != (old ^ toggle));
                            checks += 1;
                        }
                    }
                }
                console.write(b"collisions ");
                for n in [checks, bad_previous, bad_snapshot, bad_stored] {
                    hex(&mut console, n);
                }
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
