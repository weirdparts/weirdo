module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 reg [8:0] wa=0, ra=0;
 wire [17:0] q;
 reg [17:0] din=0; reg [1:0] mask=0; reg wen=0; reg [8:0] addr=0;
 (* keep=1 *) reg [17:0] qout=0;
 always @(posedge clk) begin
  if(bus_we && bus_addr==0) wa<=bus_wdata[8:0];
  if(bus_we && bus_addr==2) ra<=bus_wdata[8:0];
  qout<=q;
  din<=bus_wdata[17:0]; mask<=bus_wdata[19:18];
  wen<=bus_we && bus_addr==1; addr<=wa;
 end
 function [9215:0] initial_words;
  input unused;
  integer i;
  begin
   for (i = 0; i < 512; i = i + 1)
    initial_words[18*i +: 18] = 18'h15555 ^ (i * 18'h135);
  end
 endfunction
 (* BEL="X13Y4_BRAM" *) ALTA_BRAM9K #(.INIT_VAL(initial_words(1'b0)), .PORTB_CLKIN_EN(1'b1), .PORTB_CLKOUT_EN(1'b1), .PORTA_WIDTH(5'b00000), .PORTB_WIDTH(5'b00000)) words(
  .AddressA({addr,4'b1111}), .DataInA(din), .DataOutA(q),
  .WeA(wen), .ReA(1'b1), .ByteEnA(mask),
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
