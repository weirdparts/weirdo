#![no_std]
#![no_main]
#[allow(dead_code)] mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
use weird_hal as hal;
const POLICY:u32=1;
fn hex(c:&mut hal::chip::uart::Uart0,v:u32){for s in (0..8).rev(){c.write_byte(b"0123456789abcdef"[((v>>(s*4))&15)as usize]);}c.write_byte(b' ');}
fn pattern(a:u32,p:u32)->u32{if p<9 {0u32.wrapping_sub((a>>p)&1)&262143}else{(1<<(p-9))^if a&1==0{0}else{262143}}}
#[hal::entry] fn main()->!{
 let b=board::init();let mut c=b.fabric.console;let mut r=b.fabric.ram;
 c.write(b"policy18 up\r\n");
 loop {
  if c.read_byte()!=Some(b'm'){continue;}
  let(mut count,mut initial_bad,mut before_bad,mut snapshot_bad,mut stored_bad)=(0u32,0u32,0u32,0u32,0u32);
  for p in 0..27u32 {
   for a in 0..512u32 {r.write(1,(a<<18)|pattern(a,p));}
   for a in 0..512u32 {r.write(0,a);if r.read(1)!=pattern(a,p){initial_bad+=1;}count+=1;}
   for a in 0..512u32 {
    let other=a^(1<<if p<9{p}else{0});let old_a=pattern(a,p);let old_b=old_a^262143;
    let new_b=old_b^(1<<((p+3)%18));
    r.write(1,(a<<18)|old_a);r.write(1,(other<<18)|old_b);r.write(0,a);
    if r.read(1)!=old_a{before_bad+=1;}count+=1;
    r.write(1,(other<<18)|new_b);
    let expected=if POLICY==0{old_b}else if POLICY==1{new_b}else{old_a};
    if r.read(3)!=expected{snapshot_bad+=1;}count+=1;
    r.write(0,other);if r.read(1)!=new_b{stored_bad+=1;}count+=1;
   }
  }
  c.write(b"policy18 ");for v in [POLICY,count,initial_bad,before_bad,snapshot_bad,stored_bad]{hex(&mut c,v);}c.write(b"\r\n");
 }
}
#[panic_handler] fn panic(_: &core::panic::PanicInfo<'_>)->!{loop{core::hint::spin_loop();}}
