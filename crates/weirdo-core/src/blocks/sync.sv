// Bring one signal from a pin or another clock to `clk`.
//
//   logic button;
//   sync sync_button (.clk(clk), .in(button_pin), .out(button));
//
// The first register can catch the signal while it changes. It gets a whole
// clock to settle before the second one passes it on, so `out` is two clocks
// late. For bits that belong together, use `handshake` or `async_fifo`.
module sync #(
  parameter START = 1'b0  // `out` at power-up
) (
  input  logic clk,
  input  logic in,
  output logic out
);
  logic [1:0] stages = {2{START}};
  always_ff @(posedge clk) stages <= {stages[0], in};
  assign out = stages[1];

  assert property (@(posedge clk) in |=> ##1 out);
  assert property (@(posedge clk) !in |=> ##1 !out);
endmodule
