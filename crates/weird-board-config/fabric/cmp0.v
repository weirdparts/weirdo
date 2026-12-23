// One unit of the chip's comparator CMP0, unit 1 or, with UNIT = 2, unit 2.
// Register 0: bit 0 enable, bit 1 hysteresis, bit 2 mode, bits 4 and 5 the
// positive input, bits 8 to 10 the negative input. Register 1 bit 0 is the
// output, high when the positive input is the higher and the unit is on. The
// other unit is left unrouted.
module weird_cmp0 #(parameter UNIT = 1) (
  input wire clk,
  input wire bus_we,
  input wire [1:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata
);
  reg enable = 1'b0;
  reg hysteresis = 1'b0;
  reg mode = 1'b0;
  reg [1:0] plus = 2'd0;
  reg [2:0] minus = 3'd0;
  always @(posedge clk) if (bus_we && bus_addr == 2'd0) begin
    {mode, hysteresis, enable} <= bus_wdata[2:0];
    plus <= bus_wdata[5:4];
    minus <= bus_wdata[10:8];
  end
  wire off = ~enable;
  wire result;
  MCU_CMP0_STOP lane_stop(.DOUT(off));
  generate
    if (UNIT == 2) begin : unit2
      MCU_CMP0_ENB2 lane_enb(.DOUT(off));
      MCU_CMP0_HYST2 lane_hyst(.DOUT(hysteresis));
      MCU_CMP0_MODE2 lane_mode(.DOUT(mode));
      MCU_CMP0_IMSEL2_0 lane_imsel_0(.DOUT(minus[0]));
      MCU_CMP0_IMSEL2_1 lane_imsel_1(.DOUT(minus[1]));
      MCU_CMP0_IMSEL2_2 lane_imsel_2(.DOUT(minus[2]));
      MCU_CMP0_IPSEL2_0 lane_ipsel_0(.DOUT(plus[0]));
      MCU_CMP0_IPSEL2_1 lane_ipsel_1(.DOUT(plus[1]));
      MCU_CMP0_OUT2 lane_out(.DIN(result));
    end else begin : unit1
      MCU_CMP0_ENB1 lane_enb(.DOUT(off));
      MCU_CMP0_HYST1 lane_hyst(.DOUT(hysteresis));
      MCU_CMP0_MODE1 lane_mode(.DOUT(mode));
      MCU_CMP0_IMSEL1_0 lane_imsel_0(.DOUT(minus[0]));
      MCU_CMP0_IMSEL1_1 lane_imsel_1(.DOUT(minus[1]));
      MCU_CMP0_IMSEL1_2 lane_imsel_2(.DOUT(minus[2]));
      MCU_CMP0_IPSEL1_0 lane_ipsel_0(.DOUT(plus[0]));
      MCU_CMP0_IPSEL1_1 lane_ipsel_1(.DOUT(plus[1]));
      MCU_CMP0_OUT1 lane_out(.DIN(result));
    end
  endgenerate
  reg seen = 1'b0, out = 1'b0;
  always @(posedge clk) begin
    seen <= result & enable;
    out <= seen;
  end
  assign bus_rdata = bus_addr == 2'd0 ? {21'd0, minus, 2'd0, plus, 1'b0, mode, hysteresis, enable}
                   : bus_addr == 2'd1 ? {31'd0, out} : 32'd0;
endmodule
