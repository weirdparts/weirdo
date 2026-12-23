#![no_std]
#![no_main]

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use weird_hal as hal;

fn hex(console: &mut hal::chip::uart::Uart0, v: u32) {
    for shift in (0..8).rev() {
        console.write_byte(b"0123456789abcdef"[(v >> (shift * 4)) as usize & 15]);
    }
    console.write_byte(b' ');
}

fn xs(mut x: u32) -> u32 {
    x ^= x << 13;
    x ^= x >> 17;
    x ^ x << 5
}

fn crcw(mut c: u32, d: u32) -> u32 {
    c ^= d;
    for _ in 0..32 {
        c = if c & 1 != 0 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 };
    }
    c
}

#[hal::entry]
fn main() -> ! {
    let board = board::init();
    let mut console = board.fabric.console;
    let mut mix = board.fabric.mix;
    console.write(b"big up\r\n");
    let mut seed = 0x1234_5678u32;
    let mut round = 0u32;
    loop {
        if console.read_byte() != Some(b'r') {
            continue;
        }
        let mut lanes = [0u32; 12];
        for (i, lane) in lanes.iter_mut().enumerate() {
            seed = xs(seed);
            *lane = seed;
            mix.write(i, seed);
        }
        let before = mix.read(20);
        let mut bad = 0u32;
        for _ in 0..1000 {
            mix.write(16, 0);
            for lane in lanes.iter_mut() {
                *lane = xs(*lane);
            }
        }
        for (i, lane) in lanes.iter().enumerate() {
            if mix.read(i) != *lane {
                bad += 1;
            }
        }
        let sum = lanes.iter().fold(0u32, |a, &x| a.wrapping_add(x));
        if mix.read(19) != sum {
            bad += 1;
        }
        let steps = mix.read(20).wrapping_sub(before);
        mix.write(18, 0);
        let mut crc = 0xffff_ffffu32;
        for i in 0..256u32 {
            let w = xs(seed ^ i);
            mix.write(17, w);
            while mix.read(21) != 0 {}
            crc = crcw(crc, w);
        }
        if mix.read(17) != crc {
            bad += 1;
        }
        round += 1;
        console.write(b"round ");
        hex(&mut console, round);
        hex(&mut console, steps);
        hex(&mut console, mix.read(17));
        hex(&mut console, crc);
        hex(&mut console, bad);
        console.write(b"\r\n");
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
