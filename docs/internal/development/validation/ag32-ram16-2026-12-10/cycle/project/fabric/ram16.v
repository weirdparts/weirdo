module ram16(
 input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 (* ram_style = "block" *) reg [7:0] low [0:511];
 (* ram_style = "block" *) reg [7:0] high [0:511];
 reg [8:0] address=0, previous=0;
 reg [1:0] phase=0;
 reg valid=0;
 reg [15:0] q=0;
 reg [31:0] comparisons=0, errors=0;
 function [15:0] word;
  input [8:0] a;
  begin word={a[7:0]^8'ha5, a[8] ? ~a[7:0] : a[7:0]}; end
 endfunction
 wire [15:0] pattern=word(address);
 always @(posedge clk) begin
  q<={high[address],low[address]};
  if(bus_we && bus_addr==0 && bus_wdata[0]) begin
   address<=0;previous<=0;phase<=1;valid<=0;comparisons<=0;errors<=0;
  end else if(phase==1) begin
   low[address]<=pattern[7:0];high[address]<=pattern[15:8];
   if(address==511) begin phase<=2;address<=0;end
   else address<=address+1'b1;
  end else if(phase==2) begin
   previous<=address;address<=address+1'b1;valid<=1;
   if(valid) begin
    comparisons<=comparisons+1'b1;
    if(q!=word(previous)) errors<=errors+1'b1;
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
