module ram16(
 input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 (* ram_style = "block" *) reg [7:0] low [0:511];
 (* ram_style = "block" *) reg [7:0] high [0:511];
 reg [8:0] wa=0, ra=0;
 reg [15:0] q=0;
 always @(posedge clk) begin
  if(bus_we && bus_addr==0) wa<=bus_wdata[8:0];
  if(bus_we && bus_addr==2) ra<=bus_wdata[8:0];
  if(bus_we && bus_addr==1) begin low[wa]<=bus_wdata[7:0]; high[wa]<=bus_wdata[15:8]; end
  q<={high[wa],low[wa]};
 end
 always @* case(bus_addr)
  0:bus_rdata={23'b0,wa};
  1:bus_rdata={16'b0,q};
  2:bus_rdata={23'b0,ra};
  default:bus_rdata=32'hb16b0016;
 endcase
endmodule
