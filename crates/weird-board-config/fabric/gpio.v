// Up to eight pins, each an input or an output. Registers: 0 output levels,
// 1 direction (1 drives the pin), 2 pin levels (read only), 3 pins whose
// change raises the interrupt, 4 pins that changed (write 1 to clear).
module weird_gpio (
  input wire clk,
  input wire bus_we,
  input wire [2:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  input wire p0_in,
  output wire p0_out,
  output wire p0_oe,
  input wire p1_in,
  output wire p1_out,
  output wire p1_oe,
  input wire p2_in,
  output wire p2_out,
  output wire p2_oe,
  input wire p3_in,
  output wire p3_out,
  output wire p3_oe,
  input wire p4_in,
  output wire p4_out,
  output wire p4_oe,
  input wire p5_in,
  output wire p5_out,
  output wire p5_oe,
  input wire p6_in,
  output wire p6_out,
  output wire p6_oe,
  input wire p7_in,
  output wire p7_out,
  output wire p7_oe,
  output wire irq
);
  wire [7:0] pad = {p7_in, p6_in, p5_in, p4_in, p3_in, p2_in, p1_in, p0_in};
  reg [7:0] level = 8'd0;
  reg [7:0] drive = 8'd0;
  reg [7:0] watch = 8'd0;
  reg [7:0] changed = 8'd0;
  reg [7:0] sync0 = 8'd0;
  reg [7:0] sync1 = 8'd0;
  reg [7:0] seen = 8'd0;
  wire clear = bus_we & (bus_addr == 3'd4);
  always @(posedge clk) begin
    sync0 <= pad;
    sync1 <= sync0;
    seen <= sync1;
    changed <= (changed & ~(clear ? bus_wdata[7:0] : 8'd0)) | ((sync1 ^ seen) & watch);
    if (bus_we) case (bus_addr)
      3'd0: level <= bus_wdata[7:0];
      3'd1: drive <= bus_wdata[7:0];
      3'd3: watch <= bus_wdata[7:0];
      default: ;
    endcase
  end
  assign {p7_out, p6_out, p5_out, p4_out, p3_out, p2_out, p1_out, p0_out} = level;
  assign {p7_oe, p6_oe, p5_oe, p4_oe, p3_oe, p2_oe, p1_oe, p0_oe} = drive;
  assign irq = |changed;
  assign bus_rdata = bus_addr == 3'd0 ? {24'd0, level}
                   : bus_addr == 3'd1 ? {24'd0, drive}
                   : bus_addr == 3'd2 ? {24'd0, sync1}
                   : bus_addr == 3'd3 ? {24'd0, watch}
                   : bus_addr == 3'd4 ? {24'd0, changed}
                   : 32'd0;
endmodule
