module ram18(input wire clk,input wire bus_we,input wire [1:0] bus_addr,
 input wire [31:0] bus_wdata,output reg [31:0] bus_rdata);
 (* ram_style="block", BEL="X13Y4_BRAM" *) reg [17:0] words[0:511];
 reg [10:0] seq=0;
 reg active=0,warm=0,v1=0,v2=0;
 reg [8:0] address=0;
 reg [17:0] data=0,q=0,old_expected=0,expected_q=0;
 reg [1:0] mask=0;
 reg [31:0] count=0,bad=0;
 wire [17:0] a={seq[10:2],~seq[10:2]} ^ 18'h2a155;
 wire [17:0] b=a ^ 18'h3ffff;
 wire [17:0] c={a[8:0],a[17:9]} ^ 18'h15555;
 wire start=bus_we && bus_addr==3;
 always @(posedge clk) begin
  if(mask[0]) words[address][8:0]<=data[8:0];
  if(mask[1]) words[address][17:9]<=data[17:9];
  q<=words[address];
  expected_q<=old_expected ^ 18'h1;
  v2<=v1;
  if(start) begin
   active<=1;seq<=0;warm<=0;v1<=0;v2<=0;count<=0;bad<=0;mask<=0;
  end else if(active) begin
   address<=seq[10:2];
   seq<=seq+1;
   if(seq==2047) warm<=1;
   v1<=warm;
   case(seq[1:0])
    0:begin mask<=3;data<=a;old_expected<={c[17:9],b[8:0]};end
    1:begin mask<=0;data<=b;old_expected<=a;end
    2:begin mask<=1;data<=b;old_expected<=a;end
    3:begin mask<=2;data<=c;old_expected<={a[17:9],b[8:0]};end
   endcase
   if(v2) begin
    count<=count+1;
    if(q!=expected_q) bad<=bad+1;
    if(count==9999999) begin active<=0;mask<=0;end
   end
  end else begin mask<=0;v1<=0;end
 end
 always @* case(bus_addr)
  0:bus_rdata=count;
  1:bus_rdata=bad;
  2:bus_rdata={31'b0,active};
  default:bus_rdata=32'hb18b0018;
 endcase
endmodule
