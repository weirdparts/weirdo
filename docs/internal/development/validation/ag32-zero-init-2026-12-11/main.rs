#![no_std]
#![no_main]
#[allow(dead_code)] mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
use weird_hal as hal;

fn hex(c:&mut hal::chip::uart::Uart0,v:u32){for s in (0..8).rev(){c.write_byte(b"0123456789abcdef"[((v>>(s*4))&15)as usize]);}c.write_byte(b' ');}
#[hal::entry]
fn main() -> ! {
    let board = board::init();
    let mut console = board.fabric.console;
    let mut ram = board.fabric.ram;
    loop {
        match console.read_byte() {
            Some(b'p') => {
                for address in 0..512 { ram.write(1, (address << 18) | (0x20000 + address)); }
                console.write(b"poisoned\r\n");
            }
            Some(b'r') => {
                console.write(b"words ");
                for address in 0..512 {
                    ram.write(0, address);
                    hex(&mut console, ram.read(1));
                }
                console.write(b"\r\n");
            }
            _ => {}
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! { loop { core::hint::spin_loop(); } }
