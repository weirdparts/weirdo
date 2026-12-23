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
            b'0'..=b'3' => {
                let rotation = u32::from(command - b'0');
                console.write(b"first ");
                for addr in 0..512 {
                    let other = addr ^ 256;
                    ram.write(0, other);
                    ram.write(2, other);
                    ram.write(2, other);
                    let before = ram.read(1);
                    let lanes = (addr + rotation) & 3;
                    let data = !(0x15555 ^ (addr * 0x135)) & 0x3ffff;
                    ram.write(0, addr | 512);
                    ram.write(1, data | (lanes << 18));
                    let snapshot = ram.read(1);
                    ram.write(0, addr);
                    ram.write(2, addr);
                    ram.write(2, addr);
                    for word in [before, snapshot, ram.read(1)] { hex(&mut console, word); }
                }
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
