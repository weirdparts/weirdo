// The cores' side of the bus-master port when the master core runs on the
// slower clock. It takes the core's address at the end of an address phase
// and its write data a clock later, toggles `req`, and holds the request on
// the port until `ack` follows; then it answers the core.
module weird_master_cdc (
  input wire clk,
  input wire [31:0] c_haddr,
  input wire [1:0] c_htrans,
  input wire c_hwrite,
  input wire [2:0] c_hsize,
  input wire [31:0] c_hwdata,
  output reg [31:0] c_hrdata = 32'd0,
  output reg c_hready = 1'b1,
  output reg c_hresp = 1'b0,
  output reg req = 1'b0,
  input wire ack,
  output reg [31:0] haddr = 32'd0,
  output reg hwrite = 1'b0,
  output reg [2:0] hsize = 3'd0,
  output reg [31:0] hwdata = 32'd0,
  input wire [31:0] rdata,
  input wire err
);
  reg ack_s1 = 1'b0, ack_s2 = 1'b0, take = 1'b0, wait_ack = 1'b0, error_cycle = 1'b0;
  always @(posedge clk) begin
    ack_s1 <= ack;
    ack_s2 <= ack_s1;
    if (c_hready & c_htrans[1]) begin
      haddr <= c_haddr;
      hwrite <= c_hwrite;
      hsize <= c_hsize;
      take <= 1'b1;
      c_hready <= 1'b0;
      c_hresp <= 1'b0;
    end else if (take) begin
      hwdata <= c_hwdata;
      take <= 1'b0;
      wait_ack <= 1'b1;
      req <= !ack_s2;
    end else if (wait_ack & (ack_s2 == req)) begin
      c_hrdata <= rdata;
      if (err & !error_cycle) begin
        c_hresp <= 1'b1;
        error_cycle <= 1'b1;
      end else begin
        c_hready <= 1'b1;
        wait_ack <= 1'b0;
        error_cycle <= 1'b0;
      end
    end else if (c_hready) begin
      c_hresp <= 1'b0;
    end
  end
endmodule
