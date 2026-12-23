// SPI1 of the processor, as a master: clock, data out, chip select and data
// in. The data input is registered once on the system clock.
module weird_spi1 (
  input wire clk,
  input wire miso,
  output wire sck,
  output wire mosi,
  output wire cs
);
  reg sync = 1'b1;
  always @(posedge clk) sync <= miso;
  MCU_SPI1_SCK lane_sck(.DIN(sck));
  MCU_SPI1_MOSI lane_mosi(.DIN(mosi));
  MCU_SPI1_CSN lane_cs(.DIN(cs));
  MCU_SPI1_MISO lane_miso(.DOUT(sync));
endmodule
