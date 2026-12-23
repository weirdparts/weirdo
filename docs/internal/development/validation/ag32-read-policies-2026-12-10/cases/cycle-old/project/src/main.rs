#![no_std]
#![no_main]
#[allow(dead_code)] mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
use weird_hal as hal;
fn hex(c:&mut hal::chip::uart::Uart0,v:u32){for s in (0..8).rev(){c.write_byte(b"0123456789abcdef"[((v>>(s*4))&15)as usize]);}c.write_byte(b' ');}
#[hal::entry] fn main()->!{
 let b=board::init();let mut c=b.fabric.console;let mut r=b.fabric.ram;c.write(b"policycycle up\r\n");
 loop {
  if c.read_byte()!=Some(b'c'){continue;}
  r.write(0,1);while r.read(0)!=8{}
  c.write(b"policycycle ");for v in [0,r.read(1),r.read(2)]{hex(&mut c,v);}c.write(b"\r\n");
 }
}
#[panic_handler] fn panic(_: &core::panic::PanicInfo<'_>)->!{loop{core::hint::spin_loop();}}
