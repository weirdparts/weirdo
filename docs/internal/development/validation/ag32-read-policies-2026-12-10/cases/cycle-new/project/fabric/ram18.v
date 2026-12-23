module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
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
 wire [17:0] collision=1==0 ? old_b : 1==1 ? new_b : old_a;
 wire [17:0] next_collision=1==0 ? new_b : 1==1 ? next_b : old_a;
 wire checking=phase==4 || phase==5 || phase==6 || phase==7;
 wire [17:0] expected=((phase==4) ? old_a : (phase==5) ? collision : (phase==6) ? next_collision : next_b) ^ 0;
 always @(posedge clk) begin
  if(writing) words[address]<=data;
  if(writing) q<=data; else q<=words[address];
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
  3:bus_rdata=32'h43590000 | (1<<8) | 0;
 endcase
endmodule
