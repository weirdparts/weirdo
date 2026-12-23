// SPI0 of the processor with all four data lines, for dual and quad
// transfers: clock and chip select out, and io0 to io3 each driven by the
// controller while it sends and read back while it receives. Inputs are
// registered once on the system clock.
module weird_qspi0 (
  input wire clk,
  output wire sck,
  output wire cs,
  input wire io0_in,
  output wire io0_out,
  output wire io0_oe,
  input wire io1_in,
  output wire io1_out,
  output wire io1_oe,
  input wire io2_in,
  output wire io2_out,
  output wire io2_oe,
  input wire io3_in,
  output wire io3_out,
  output wire io3_oe
);
  reg [3:0] sync = 4'hf;
  always @(posedge clk) sync <= {io3_in, io2_in, io1_in, io0_in};
  MCU_SPI0_SCK lane_sck(.DIN(sck));
  MCU_SPI0_CSN lane_cs(.DIN(cs));
  MCU_SPI0_MOSI lane_io0_out(.DIN(io0_out));
  MCU_SPI0_IO0_OE lane_io0_oe(.DIN(io0_oe));
  MCU_SPI0_IO0_IN lane_io0_in(.DOUT(sync[0]));
  MCU_SPI0_IO1_OUT lane_io1_out(.DIN(io1_out));
  MCU_SPI0_IO1_OE lane_io1_oe(.DIN(io1_oe));
  MCU_SPI0_MISO lane_io1_in(.DOUT(sync[1]));
  MCU_SPI0_IO2_OUT lane_io2_out(.DIN(io2_out));
  MCU_SPI0_IO2_OE lane_io2_oe(.DIN(io2_oe));
  MCU_SPI0_IO2_IN lane_io2_in(.DOUT(sync[2]));
  MCU_SPI0_IO3_OUT lane_io3_out(.DIN(io3_out));
  MCU_SPI0_IO3_OE lane_io3_oe(.DIN(io3_oe));
  MCU_SPI0_IO3_IN lane_io3_in(.DOUT(sync[3]));
endmodule
