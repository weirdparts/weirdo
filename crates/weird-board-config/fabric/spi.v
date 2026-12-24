// SPI controller that sends and receives a byte at once, highest bit first, in
// any mode. Registers:
//   0 write: send a byte; read: the byte received with it
//   1 write: bits 11:0 clocks in half an SCK period minus 1, bit 16 CPOL,
//     bit 17 CPHA; read: bit 0 while busy
module weird_spi (
  input wire clk,
  input wire bus_we,
  input wire [0:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  output wire sck,
  output wire mosi,
  input wire miso
);
  reg [7:0] shift = 8'd0;
  reg [11:0] half = 12'd0, count = 12'd0;
  reg [4:0] edges = 5'd0;
  reg polarity = 1'b0, phase = 1'b0, level = 1'b0, hold = 1'b0, sample = 1'b0;
  wire busy = edges != 5'd0;
  wire tick = count == 12'd0;
  always @(posedge clk) begin
    if (busy) begin
      count <= tick ? half : count - 12'd1;
      if (tick) begin
        level <= !level;
        edges <= edges - 5'd1;
        if (!edges[0]) begin
          sample <= miso;
          hold <= shift[7];
        end else
          shift <= {shift[6:0], phase ? miso : sample};
      end
    end else if (bus_we) begin
      if (bus_addr) begin
        half <= bus_wdata[11:0];
        polarity <= bus_wdata[16];
        phase <= bus_wdata[17];
      end else begin
        shift <= bus_wdata[7:0];
        count <= half;
        edges <= 5'd16;
      end
    end
  end
  assign sck = level ^ polarity;
  assign mosi = phase ? hold : shift[7];
  assign bus_rdata = bus_addr ? {31'd0, busy} : {24'd0, shift};
endmodule
