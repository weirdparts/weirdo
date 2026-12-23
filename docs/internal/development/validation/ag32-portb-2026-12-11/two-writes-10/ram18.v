module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 reg [17:0] data_a=0; always @(posedge clk) if(bus_we && bus_addr==3) data_a<=bus_wdata[17:0];
 reg [8:0] wa=0, ra=0; reg collide=0, wrote=0; reg [17:0] snapshot=0;
 wire [17:0] q;
 reg [17:0] din=0; reg [1:0] mask=0; reg wen=0; reg [8:0] addr=0;
 (* keep=1 *) reg [17:0] qout=0;
 always @(posedge clk) begin
  if(bus_we && bus_addr==0) begin wa<=bus_wdata[8:0]; collide<=bus_wdata[9]; end
  wrote<=wen;
  if(wrote) snapshot<=q & 18'h3ffff;
  if(bus_we && bus_addr==2) ra<=bus_wdata[8:0];
  qout<=q & 18'h3ffff;
  din<=bus_wdata[17:0]; mask<=bus_wdata[19:18];
  wen<=bus_we && bus_addr==1; addr<=wa;
 end
 (* BEL="X13Y4_BRAM" *) ALTA_BRAM9K #(.CLKMODE(2'b00), .PORTB_CLKIN_EN(1'b1), .PORTB_CLKOUT_EN(1'b1), .PORTA_WIDTH(5'b00000), .PORTB_WIDTH(5'b00000)) words(
  .AddressA({(ra),4'b1111}), .DataInA(data_a & 18'h3ffff), .DataOutA(q),
  .WeA(wen && collide), .ReA(1'b1), .ByteEnA(2'b11),
  .AddressB({addr,4'b1111}), .DataInB(din & 18'h3ffff), .DataOutB(),
  .WeB(wen), .ReB(1'b0), .ByteEnB(2'b11),
  .Clk0(clk), .Clk1(clk), .ClkEn0(1'b1), .ClkEn1(1'b1), .AsyncReset0(1'b0));
 always @* case(bus_addr)
  0:bus_rdata={23'b0,wa};
  1:bus_rdata={14'b0,qout};
  2:bus_rdata={23'b0,ra};
  default:bus_rdata={14'b0,snapshot};
 endcase
endmodule
