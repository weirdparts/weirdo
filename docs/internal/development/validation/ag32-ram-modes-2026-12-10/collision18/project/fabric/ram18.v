module ram18(
 input wire clk, input wire bus_we, input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
 (* ram_style = "block" *) reg [17:0] words [0:511];
 reg [8:0] wa=0, ra=0;
 reg [17:0] q=0;
 (* keep=1 *) reg [17:0] qout=0;
 reg wrote=0;
 reg [17:0] snapshot=0;
 always @(posedge clk) begin
  if(bus_we && bus_addr==0) wa<=bus_wdata[8:0];
  if(bus_we && bus_addr==2) ra<=bus_wdata[8:0];
  if(bus_we && bus_addr==1) words[wa]<=bus_wdata[17:0];
  q<=words[wa];
  qout<=q;
  wrote<=bus_we && bus_addr==1;
  if(wrote) snapshot<=q;
 end
 always @* case(bus_addr)
  0:bus_rdata={23'b0,wa};
  1:bus_rdata={14'b0,qout};
  2:bus_rdata={23'b0,ra};
  default:bus_rdata={14'b0,snapshot};
 endcase
endmodule
