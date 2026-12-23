#![no_std]
#![no_main]
#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use weird_hal as hal;

fn value(a: u32, p: u32) -> u32 {
    if p < 9 {
        0u32.wrapping_sub((a >> p) & 1) & 0x3ffff
    } else {
        (1 << (p - 9)) ^ if a & 1 == 0 { 0 } else { 0x3ffff }
    }
}
fn hex(port: &mut hal::chip::uart::Uart0, v: u32) {
    for i in (0..8).rev() {
        port.write_byte(b"0123456789abcdef"[((v >> (4 * i)) & 15) as usize]);
    }
    port.write_byte(b' ');
}
#[hal::entry]
fn main() -> ! {
    let board = board::init();
    let mut c = board.fabric.console;
    let mut r = board.fabric.ram;
    loop {
        let Some(cmd) = c.read_byte() else { continue };
        let mask = match cmd {
            b'l' => 0x1ff,
            b'h' => 0x3fe00,
            b'f' => 0x3ffff,
            b'2' => 3,
            _ => continue,
        };
        let mut counts = [0u32; 9];
        for p in 0..27 {
            for a in 0..512 {
                r.write(0, a);
                r.write(1, value(a, p));
            }
            // Hold B at its last write address while A visits a permutation.
            for n in 0..512 {
                let a = (n * 173 + 13) & 511;
                r.write(2, a);
                r.write(2, a);
                counts[0] += u32::from(r.read(1) != (value(a, p) & mask));
            }
            for a in 0..512 {
                let other = a ^ (1 << (p % 9));
                let first = value(a, p) & mask;
                let old = first ^ mask;
                let new = old ^ (1 << (mask.trailing_zeros() + (p % mask.count_ones())));
                r.write(0, a);
                r.write(1, first);
                r.write(0, other);
                r.write(1, old);
                r.write(2, a);
                r.write(2, a);
                counts[1] += u32::from(r.read(1) != first);
                r.write(1, new);
                counts[2] += u32::from(r.read(3) != first);
                r.write(2, other);
                r.write(2, other);
                counts[3] += u32::from(r.read(1) != new);
                // During this B write, the probe temporarily selects B's
                // address on A, with distinct previous, old and new data.
                r.write(1, old);
                r.write(2, a);
                r.write(2, a);
                r.write(0, other | 512);
                r.write(1, new);
                let seen = r.read(3);
                counts[if seen == first {
                    4
                } else if seen == old {
                    5
                } else if seen == new {
                    6
                } else {
                    7
                }] += 1;
                r.write(2, other);
                r.write(2, other);
                counts[8] += u32::from(r.read(1) != new);
                r.write(0, other);
            }
        }
        c.write(b"portb ");
        hex(&mut c, mask);
        for n in counts {
            hex(&mut c, n);
        }
        c.write(b"\r\n");
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
