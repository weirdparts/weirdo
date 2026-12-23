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
 (* ram_style="block", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
 integer i;
 initial for (i = 0; i < 512; i = i + 1)
   words[i] = 18'h15555 ^ (i * 18'h135);
 reg [17:0] read_q=0;
 assign q=read_q;
 always @(posedge clk) begin
  if(wen && mask[0]) words[addr][8:0]<=din[8:0];
  if(wen && mask[1]) words[addr][17:9]<=din[17:9];
  read_q<=words[addr];
 end
 always @* case(bus_addr)
  0:bus_rdata={23'b0,wa};
  1:bus_rdata={14'b0,qout};
  2:bus_rdata={23'b0,ra};
  default:bus_rdata=32'hb18b0018;
 endcase
endmodule
