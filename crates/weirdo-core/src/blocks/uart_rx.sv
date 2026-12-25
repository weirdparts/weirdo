// Receive bytes from a UART: 8 bits, no parity, one stop bit.
//
//   uart_rx #(.CLOCKS(20000000 / 115200)) receiver (
//     .clk(clk), .rx(rx_pin), .valid(got), .data(byte_in));
//
// `CLOCKS` is the length of a bit, at least 8. `valid` is high for one clock with
// each byte. `rx` can come straight from a pin. A byte without a stop bit is lost.
module uart_rx #(
  parameter CLOCKS = 173
) (
  input  logic       clk,
  input  logic       rx,
  output logic       valid = 0,
  output logic [7:0] data = 0
);
  logic [1:0] stages = '1;
  wire line = stages[1];
  // The start bit, the byte and the stop bit.
  logic [3:0] left = 0;
  logic [$clog2(CLOCKS)-1:0] count = 0;

  always_ff @(posedge clk) begin
    stages <= {stages[0], rx};
    valid <= 0;
    if (left == 0) begin
      // Read each bit in its middle.
      count <= CLOCKS / 2;
      if (!line) left <= 10;
    end else if (count != 0) count <= count - 1;
    else begin
      count <= CLOCKS - 1;
      left <= left - 1;
      // Too short for a start bit.
      if (left == 10 && line) left <= 0;
      if (left < 10 && left > 1) data <= {line, data[7:1]};
      if (left == 1) valid <= line;
    end
  end

  always_comb assert (left <= 10);
  always_comb assert (count < CLOCKS);
  assert property (@(posedge clk) valid |=> !valid);
endmodule
