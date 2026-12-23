module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 reg [8:0] wa=0, ra=0;
 wire [17:0] q;
 (* keep=1 *) reg [17:0] qout=0;
 always @(posedge clk) begin
  if(bus_we && bus_addr==0) wa<=bus_wdata[8:0];
  if(bus_we && bus_addr==2) ra<=bus_wdata[8:0];
  qout<=q;
 end
 (* BEL="X13Y4_BRAM" *) ALTA_BRAM9K #(.PORTA_WIDTH(5'b00000), .PORTB_WIDTH(5'b00000)) words(
  .AddressA({wa,4'b1111}), .DataInA(bus_wdata[17:0]), .DataOutA(q),
  .WeA(bus_we && bus_addr==1), .ReA(1'b1), .ByteEnA(bus_wdata[19:18]),
  .AddressB(13'b0), .DataInB(18'b0), .DataOutB(),
  .WeB(1'b0), .ReB(1'b0), .ByteEnB(2'b11),
  .Clk0(clk), .Clk1(1'b0), .ClkEn0(1'b1), .ClkEn1(1'b0), .AsyncReset0(1'b0));
 always @* case(bus_addr)
  0:bus_rdata={23'b0,wa};
  1:bus_rdata={14'b0,qout};
  2:bus_rdata={23'b0,ra};
  default:bus_rdata=32'hb18b0018;
 endcase
endmodule
