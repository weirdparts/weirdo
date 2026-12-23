#![no_std]
#![no_main]
#[allow(dead_code)]
mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
use weird_hal as hal;
fn hex(c: &mut hal::chip::uart::Uart0, v: u32) {
    for s in (0..8).rev() { c.write_byte(b"0123456789abcdef"[((v >> (s*4)) & 15) as usize]); }
    c.write_byte(b' ');
}
fn pattern(address: u32, round: u32) -> u32 {
    if round < 9 { 0u32.wrapping_sub((address >> round) & 1) & 262143 }
    else { (1 << (round - 9)) ^ if address & 1 == 0 {0} else {262143} }
}
#[hal::entry]
fn main() -> ! {
    let b = board::init();
    let mut c = b.fabric.console;
    let mut r = b.fabric.ram;
    c.write(b"masked18 up\r\n");
    loop {
        if c.read_byte() != Some(b'm') { continue; }
        let mut bad = 0u32;
        let mut count = 0u32;
        for round in 0..27u32 {
            for mask in 0..4u32 {
                for address in 0..512u32 {
                    r.write(0, address);
                    r.write(1, pattern(address, round) | (3 << 18));
                }
                for address in 0..512u32 {
                    r.write(0, address);
                    r.write(1, (pattern(address, round) ^ 262143) | (mask << 18));
                }
                for address in 0..512u32 {
                    let toggle = (if mask & 1 != 0 {511} else {0}) | (if mask & 2 != 0 {511 << 9} else {0});
                    r.write(0, address); r.write(2, address);
                    if r.read(1) != (pattern(address, round) ^ toggle) { bad += 1; }
                    count += 1;
                }
            }
        }
        c.write(b"masked18 "); hex(&mut c, count); hex(&mut c, bad); c.write(b"\r\n");
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! { loop { core::hint::spin_loop(); } }
