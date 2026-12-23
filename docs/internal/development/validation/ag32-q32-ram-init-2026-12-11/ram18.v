module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 (* ram_style="block", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
 integer i;
 initial for (i=0; i<512; i=i+1) words[i]=18'h15555 ^ (i * 18'h135);
 reg [8:0] ra=0;
 reg [17:0] q=0;
 (* keep=1 *) reg [17:0] qout=0, snapshot=0;
 reg wrote=0;
 wire writing=bus_we && bus_addr==1;
 wire [8:0] address=writing ? bus_wdata[26:18] : ra;
 always @(posedge clk) begin
  if(bus_we && bus_addr==0) ra<=bus_wdata[8:0];
  if(writing) words[address]<=bus_wdata[17:0];
  if(writing) q<=bus_wdata[17:0]; else q<=words[address];
  qout<=q;
  wrote<=writing;
  if(wrote) snapshot<=q;
 end
 always @* case(bus_addr)
  0:bus_rdata={23'b0,ra};
  1:bus_rdata={14'b0,qout};
  2:bus_rdata=32'h504f4c00 | 1;
  3:bus_rdata={14'b0,snapshot};
 endcase
endmodule
