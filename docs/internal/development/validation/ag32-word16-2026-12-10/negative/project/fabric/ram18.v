module ram18(
 input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 (* ram_style = "block", BEL = "X13Y4_BRAM" *) reg [15:0] words [0:511];
 reg [8:0] address=0, previous=0;
 reg [1:0] phase=0;
 reg valid=0;
 reg [15:0] q=0;
 reg [31:0] comparisons=0, errors=0;
 function [15:0] word;
  input [8:0] a;
  begin word={a[6:0],a[8:0]} ^ 16'ha55a; end
 endfunction
 wire [15:0] pattern=word(address);
 always @(posedge clk) begin
  q<=words[address];
  if(bus_we && bus_addr==0 && bus_wdata[0]) begin
   address<=0;previous<=0;phase<=1;valid<=0;comparisons<=0;errors<=0;
  end else if(phase==1) begin
   words[address]<=pattern;
   if(address==511) begin phase<=2;address<=0;end
   else address<=address+1'b1;
  end else if(phase==2) begin
   previous<=address;address<=address+1'b1;valid<=1;
   if(valid) begin
    comparisons<=comparisons+1'b1;
    if(q!=(word(previous)^16'h1)) errors<=errors+1'b1;
    if(comparisons==9999999) phase<=3;
   end
  end
 end
 always @* case(bus_addr)
  0:bus_rdata={30'b0,phase};
  1:bus_rdata=comparisons;
  2:bus_rdata=errors;
  default:bus_rdata={16'b0,q};
 endcase
endmodule
