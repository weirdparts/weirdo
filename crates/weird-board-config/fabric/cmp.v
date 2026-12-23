// Both units of the chip's comparator CMP0. Register 0 sets unit 1 and
// register 2 unit 2, each as the one-unit core's register 0: bit 0 enable,
// bit 1 hysteresis, bit 2 mode, bits 4 and 5 the positive input, bits 8 to 10
// the negative input. Register 1 bit 0 is unit 1's output and bit 1 unit 2's.
// The settings reach the comparator through a 17-stage shift chain, so only
// two signals cross into the tile beside it.
module weird_cmp (
  input wire clk,
  input wire bus_we,
  input wire [1:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata
);
  reg [7:0] set1 = 8'd0;
  reg [7:0] set2 = 8'd0;
  always @(posedge clk) begin
    if (bus_we && bus_addr == 2'd0)
      set1 <= {bus_wdata[10:8], bus_wdata[5:4], bus_wdata[2:0]};
    if (bus_we && bus_addr == 2'd2)
      set2 <= {bus_wdata[10:8], bus_wdata[5:4], bus_wdata[2:0]};
  end
  // Lane order, last stage first: stop, then per unit enb_n, hyst, mode,
  // ipsel[1:0], imsel[2:0].
  wire [16:0] want = {~(set1[0] | set2[0]),
                      ~set1[0], set1[1], set1[2], set1[4:3], set1[7:5],
                      ~set2[0], set2[1], set2[2], set2[4:3], set2[7:5]};
  reg [16:0] image = 17'h1ffff;
  reg [4:0] left = 5'd0;
  reg shift = 1'b0;
  reg serial = 1'b1;
  always @(posedge clk) begin
    if (left == 5'd0) begin
      shift <= 1'b0;
      if (want != image) begin
        image <= want;
        left <= 5'd17;
      end
    end else begin
      shift <= 1'b1;
      serial <= image[left - 5'd1];
      left <= left - 5'd1;
    end
  end
  (* keep *) reg [16:0] lanes = 17'h1ffff;
  always @(posedge clk) if (shift) lanes <= {lanes[15:0], serial};
  MCU_CMP0_STOP lane_stop(.DOUT(lanes[16]));
  MCU_CMP0_ENB1 lane_enb1(.DOUT(lanes[15]));
  MCU_CMP0_HYST1 lane_hyst1(.DOUT(lanes[14]));
  MCU_CMP0_MODE1 lane_mode1(.DOUT(lanes[13]));
  MCU_CMP0_IPSEL1_1 lane_ipsel1_1(.DOUT(lanes[12]));
  MCU_CMP0_IPSEL1_0 lane_ipsel1_0(.DOUT(lanes[11]));
  MCU_CMP0_IMSEL1_2 lane_imsel1_2(.DOUT(lanes[10]));
  MCU_CMP0_IMSEL1_1 lane_imsel1_1(.DOUT(lanes[9]));
  MCU_CMP0_IMSEL1_0 lane_imsel1_0(.DOUT(lanes[8]));
  MCU_CMP0_ENB2 lane_enb2(.DOUT(lanes[7]));
  MCU_CMP0_HYST2 lane_hyst2(.DOUT(lanes[6]));
  MCU_CMP0_MODE2 lane_mode2(.DOUT(lanes[5]));
  MCU_CMP0_IPSEL2_1 lane_ipsel2_1(.DOUT(lanes[4]));
  MCU_CMP0_IPSEL2_0 lane_ipsel2_0(.DOUT(lanes[3]));
  MCU_CMP0_IMSEL2_2 lane_imsel2_2(.DOUT(lanes[2]));
  MCU_CMP0_IMSEL2_1 lane_imsel2_1(.DOUT(lanes[1]));
  MCU_CMP0_IMSEL2_0 lane_imsel2_0(.DOUT(lanes[0]));
  wire result1, result2;
  MCU_CMP0_OUT1 lane_out1(.DIN(result1));
  MCU_CMP0_OUT2 lane_out2(.DIN(result2));
  reg [1:0] seen = 2'b00, out = 2'b00;
  always @(posedge clk) begin
    seen <= {result2 & set2[0], result1 & set1[0]};
    out <= seen;
  end
  assign bus_rdata = bus_addr == 2'd0 ? {21'd0, set1[7:5], 2'd0, set1[4:3], 1'b0, set1[2:0]}
                   : bus_addr == 2'd1 ? {30'd0, out}
                   : bus_addr == 2'd2 ? {21'd0, set2[7:5], 2'd0, set2[4:3], 1'b0, set2[2:0]}
                   : 32'd0;
endmodule
