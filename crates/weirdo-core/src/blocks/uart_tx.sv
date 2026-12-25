// Send bytes over a UART: 8 bits, no parity, one stop bit.
//
//   uart_tx #(.CLOCKS(20000000 / 115200)) sender (
//     .clk(clk), .valid(send), .ready(), .data(byte_out), .tx(tx_pin));
//
// `CLOCKS` is the length of a bit. It takes `data` at a clock where `valid` and
// `ready` are both high.
module uart_tx #(
  parameter CLOCKS = 173
) (
  input  logic       clk,
  input  logic       valid,
  output logic       ready,
  input  logic [7:0] data,
  output logic       tx
);
  // The start bit, the byte and the stop bit, lowest first.
  logic [9:0] frame = '1;
  logic [3:0] left = 0;
  logic [$clog2(CLOCKS)-1:0] count = 0;
  assign ready = left == 0;
  assign tx = frame[0];

  always_ff @(posedge clk)
    if (ready) begin
      if (valid) begin
        frame <= {1'b1, data, 1'b0};
        left <= 10;
      end
    end else if (count == CLOCKS - 1) begin
      count <= 0;
      frame <= {1'b1, frame[9:1]};
      left <= left - 1;
    end else count <= count + 1;

  always_comb assert (left <= 10);
  always_comb assert (count < CLOCKS);
  // The line rests high.
  assert property (@(posedge clk) ready |-> frame == '1 && count == 0);
  assert property (@(posedge clk) frame >> left == 10'h3ff >> left);
endmodule
