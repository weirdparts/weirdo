module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 reg [17:0] data_a=0; always @(posedge clk) if(bus_we && bus_addr==3) data_a<=bus_wdata[17:0];
 reg [8:0] wa=0, ra=0; reg collide=0, disable_b=0, wrote=0; reg [17:0] snapshot=0;
 wire [17:0] q;
 reg [17:0] din=0; reg [1:0] mask=0; reg wen=0; reg [8:0] addr=0;
 (* keep=1 *) reg [17:0] qout=0;
 always @(posedge clk) begin
  if(bus_we && bus_addr==0) begin wa<=bus_wdata[8:0]; collide<=bus_wdata[9]; disable_b<=bus_wdata[10]; end
  wrote<=wen;
  if(wrote) snapshot<=q & 18'h3ffff;
  if(bus_we && bus_addr==2) ra<=bus_wdata[8:0];
  qout<=q & 18'h3ffff;
  din<=bus_wdata[17:0]; mask<=bus_wdata[19:18];
  wen<=bus_we && bus_addr==1; addr<=wa;
 end
 (* ram_style="ag32_2w1r18", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
 reg [17:0] qr;
 always @(posedge clk) begin
   if(wen && collide) words[ra] <= data_a;
   if(wen && !disable_b) words[addr] <= din;
   qr <= words[ra];
 end
 assign q=qr;
 always @* case(bus_addr)
  0:bus_rdata={23'b0,wa};
  1:bus_rdata={14'b0,qout};
  2:bus_rdata={23'b0,ra};
  default:bus_rdata={14'b0,snapshot};
 endcase
endmodule
