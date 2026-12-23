#![no_std]
#![no_main]
#[allow(dead_code)] mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
use weird_hal as hal;
use hal::chip::fabric::SCOPE_SAMPLES;
fn hex(c:&mut hal::chip::uart::Uart0,v:u32){for s in (0..8).rev(){c.write_byte(b"0123456789abcdef"[((v>>(s*4))&15)as usize]);}c.write_byte(b' ');}
#[hal::entry] fn main()->!{
 let b=board::init();let mut c=b.fabric.console;let mut dim=b.fabric.dim;let mut la=b.fabric.la;let mut samples=[0u8;SCOPE_SAMPLES];
 c.write(b"scopecheck up\r\n");
 loop {
  let clocks=match c.read_byte(){Some(b'1')=>1,Some(b'3')=>3,_=>continue};
  dim.set_ticks(10,0);la.arm(1,1,300,clocks);
  for _ in 0..5000{unsafe{core::arch::asm!("nop",options(nomem,nostack));}}
  dim.set_ticks(10,3);while !la.done(){}
  let(count,trigger)=la.read(&mut samples);
  c.write(b"scopecheck ");for v in [clocks,count as u32,trigger.map_or(9999,|t|t as u32)]{hex(&mut c,v);}
  for &value in &samples[..count]{c.write_byte(b"0123456789abcdef"[(value>>4)as usize]);c.write_byte(b"0123456789abcdef"[(value&15)as usize]);}
  c.write(b"\r\n");
 }
}
#[panic_handler] fn panic(_: &core::panic::PanicInfo<'_>)->!{loop{core::hint::spin_loop();}}
