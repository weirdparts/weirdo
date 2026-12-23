from pathlib import Path
import sys
root=Path('/tmp/ag32-ram-policy');project=root/'project';mode=sys.argv[1];negative=int(sys.argv[2]) if len(sys.argv)>2 else 0;assert mode in ['old','new','hold'] and negative in [0,1];number=['old','new','hold'].index(mode)
rtl='''module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 (* ram_style="block", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
 reg [17:0] q=0;
 reg [8:0] a=0;
 reg [4:0] pattern_index=0;
 reg [3:0] phase=0;
 reg [31:0] comparisons=0,errors=0;
 function [17:0] pattern;
  input [8:0] address;input [4:0] index;
  begin if(index<9) pattern=(address[index] ? 18'h3ffff : 18'b0);
  else pattern=(18'b1<<(index-9)) ^ (address[0] ? 18'h3ffff : 18'b0);end
 endfunction
 wire [8:0] b=a ^ (9'b1<<(pattern_index<9 ? pattern_index : 0));
 wire [17:0] old_a=pattern(a,pattern_index), old_b=~old_a;
 wire [4:0] position=(pattern_index+3)%18;
 wire [17:0] new_b=old_b ^ (18'b1<<position);
 wire [17:0] next_b=new_b ^ (18'b1<<((position+1)%18));
 wire writing=phase==1 || phase==2 || phase==4 || phase==5;
 wire [8:0] address=(phase==1 || phase==3) ? a : b;
 wire [17:0] data=(phase==1) ? old_a : (phase==2) ? old_b : (phase==4) ? new_b : next_b;
 wire [17:0] collision=MODE==0 ? old_b : MODE==1 ? new_b : old_a;
 wire [17:0] next_collision=MODE==0 ? new_b : MODE==1 ? next_b : old_a;
 wire checking=phase==4 || phase==5 || phase==6 || phase==7;
 wire [17:0] expected=((phase==4) ? old_a : (phase==5) ? collision : (phase==6) ? next_collision : next_b) ^ NEGATIVE;
 always @(posedge clk) begin
  if(writing) words[address]<=data;
  POLICY
  if(bus_we && bus_addr==0 && bus_wdata[0]) begin
   a<=0;pattern_index<=0;phase<=1;comparisons<=0;errors<=0;
  end else begin
   case(phase)
    1:phase<=2;2:phase<=3;3:phase<=4;4:phase<=5;5:phase<=6;6:phase<=7;
    7:begin phase<=1;a<=a+1'b1;if(a==511) begin if(pattern_index==26) pattern_index<=0;else pattern_index<=pattern_index+1'b1;end end
   endcase
   if(checking) begin
    comparisons<=comparisons+1'b1;
    if(q!=expected) errors<=errors+1'b1;
    if(comparisons==9999999) phase<=8;
   end
  end
 end
 always @* case(bus_addr)
  0:bus_rdata={28'b0,phase};
  1:bus_rdata=comparisons;
  2:bus_rdata=errors;
  3:bus_rdata=32'h43590000 | (MODE<<8) | NEGATIVE;
 endcase
endmodule
'''
policy={'old':'q<=words[address];','new':'if(writing) q<=data; else q<=words[address];','hold':'if(!writing) q<=words[address];'}
(project/'fabric/ram18.v').write_text(rtl.replace('POLICY',policy[mode]).replace('MODE',str(number)).replace('NEGATIVE',str(negative)))
(project/'weird.toml').write_text(Path('/tmp/ag32-word16/cpu/weird.toml').read_text().replace('route_seconds = 30','route_seconds = 60'))
fw='''#![no_std]
#![no_main]
#[allow(dead_code)] mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
use weird_hal as hal;
fn hex(c:&mut hal::chip::uart::Uart0,v:u32){for s in (0..8).rev(){c.write_byte(b"0123456789abcdef"[((v>>(s*4))&15)as usize]);}c.write_byte(b' ');}
#[hal::entry] fn main()->!{
 let b=board::init();let mut c=b.fabric.console;let mut r=b.fabric.ram;c.write(b"policycycle up\\r\\n");
 loop {
  if c.read_byte()!=Some(b'c'){continue;}
  r.write(0,1);while r.read(0)!=8{}
  c.write(b"policycycle ");for v in [MODE,r.read(1),r.read(2)]{hex(&mut c,v);}c.write(b"\\r\\n");
 }
}
#[panic_handler] fn panic(_: &core::panic::PanicInfo<'_>)->!{loop{core::hint::spin_loop();}}
'''
(project/'src/main.rs').write_text(fw.replace('MODE',str(number)))
