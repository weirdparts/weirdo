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
        if c.read_byte() != Some(b'd') { continue; }
        let mut counts = [0u32; 14];
        let mask = 0x3ffff;
        for p in 0..27 {
            for a in 0..512 {
                let b = a ^ (1 << (p % 9));
                let new_b = value(a, p);
                let new_a = (value(b, (p + 11) % 27) ^ (a * 0x135) ^ 0x15555) & mask;
                let old_a = new_a ^ (1 << (p % 18));
                let old_b = new_b ^ (1 << ((p + 7) % 18));
                // Initialize both addresses using B alone, with a distinct old value at each.
                r.write(0, a);
                r.write(1, old_a);
                r.write(0, b);
                r.write(1, old_b);
                r.write(2, a);
                r.write(2, a);
                counts[0] += u32::from(r.read(1) != old_a);
                r.write(2, b);
                r.write(2, b);
                counts[1] += u32::from(r.read(1) != old_b);
                r.write(2, a);
                r.write(2, a);
                r.write(3, new_a);
                r.write(0, b | 512);
                r.write(1, new_b);
                let seen = r.read(3);
                counts[if seen == old_a { 2 } else if seen == new_a { 3 } else { 4 }] += 1;
                counts[5] += u32::from(r.read(1) != new_a);
                r.write(2, b);
                r.write(2, b);
                // Emit separate counts for Port A and Port B storage failures.
                counts[6] += u32::from(r.read(1) != new_b);
                r.write(2, a);
                r.write(3, old_a);
                r.write(0, b | 1536);
                r.write(1, old_b);
                counts[7] += u32::from(r.read(1) != old_a);
                r.write(2, b);
                r.write(2, b);
                counts[8] += u32::from(r.read(1) != new_b);
                r.write(0, b | 1024);
                r.write(1, old_b);
                counts[9] += u32::from(r.read(1) != new_b);

                // Both logical writes now request A's address. Make the old
                // and both incoming words pairwise distinct on every trial.
                let collision_a = new_b ^ mask;
                let collision_old = new_b ^ (1 << (p % 18));
                r.write(0, a);
                r.write(1, collision_old);
                r.write(2, a);
                r.write(2, a);
                r.write(3, collision_a);
                r.write(0, a | 512);
                r.write(1, new_b);
                counts[10] += u32::from(r.read(3) != collision_old);
                let stored = r.read(1);
                counts[if stored == new_b { 11 } else if stored == collision_a { 12 } else { 13 }] += 1;
            }
        }
        c.write(b"dual ");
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
