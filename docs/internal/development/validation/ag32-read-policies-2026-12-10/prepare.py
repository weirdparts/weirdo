from pathlib import Path
import sys
root=Path('/tmp/ag32-ram-policy');p=root/'project';mode=sys.argv[1];assert mode in ['old','new','hold']
(p/'fabric').mkdir(exist_ok=True)
rtl='''module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 (* ram_style="block", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
 reg [8:0] ra=0;
 reg [17:0] q=0;
 (* keep=1 *) reg [17:0] qout=0, snapshot=0;
 reg wrote=0;
 wire writing=bus_we && bus_addr==1;
 wire [8:0] address=writing ? bus_wdata[26:18] : ra;
 always @(posedge clk) begin
  if(bus_we && bus_addr==0) ra<=bus_wdata[8:0];
  if(writing) words[address]<=bus_wdata[17:0];
  POLICY
  qout<=q;
  wrote<=writing;
  if(wrote) snapshot<=q;
 end
 always @* case(bus_addr)
  0:bus_rdata={23'b0,ra};
  1:bus_rdata={14'b0,qout};
  2:bus_rdata=32'h504f4c00 | MODE;
  3:bus_rdata={14'b0,snapshot};
 endcase
endmodule
'''
policies={'old':'q<=words[address];','new':'if(writing) q<=bus_wdata[17:0]; else q<=words[address];','hold':'if(!writing) q<=words[address];'}
(p/'fabric/ram18.v').write_text(rtl.replace('POLICY',policies[mode]).replace('MODE',str(['old','new','hold'].index(mode))))
config=Path('/tmp/ag32-word16/cpu/weird.toml').read_text().replace('route_seconds = 30','route_seconds = 60')
(p/'weird.toml').write_text(config)
fw='''#![no_std]
#![no_main]
#[allow(dead_code)] mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
use weird_hal as hal;
const POLICY:u32=MODE;
fn hex(c:&mut hal::chip::uart::Uart0,v:u32){for s in (0..8).rev(){c.write_byte(b"0123456789abcdef"[((v>>(s*4))&15)as usize]);}c.write_byte(b' ');}
fn pattern(a:u32,p:u32)->u32{if p<9 {0u32.wrapping_sub((a>>p)&1)&262143}else{(1<<(p-9))^if a&1==0{0}else{262143}}}
#[hal::entry] fn main()->!{
 let b=board::init();let mut c=b.fabric.console;let mut r=b.fabric.ram;
 c.write(b"policy18 up\\r\\n");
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
  c.write(b"policy18 ");for v in [POLICY,count,initial_bad,before_bad,snapshot_bad,stored_bad]{hex(&mut c,v);}c.write(b"\\r\\n");
 }
}
#[panic_handler] fn panic(_: &core::panic::PanicInfo<'_>)->!{loop{core::hint::spin_loop();}}
'''
(p/'src/main.rs').write_text(fw.replace('MODE',str(['old','new','hold'].index(mode))))
