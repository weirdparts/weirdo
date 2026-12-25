// Find when a signal changes. `rise` and `fall` are high for one clock.
//
//   logic pressed;
//   edge_detect edges (.clk(clk), .in(button), .rise(pressed), .fall());
//
// `in` has to change with `clk`. Pass a pin through `sync` or `debounce` first.
module edge_detect #(
  parameter START = 1'b0  // `in` at power-up
) (
  input  logic clk,
  input  logic in,
  output logic rise,
  output logic fall
);
  logic last = START;
  always_ff @(posedge clk) last <= in;
  assign rise = in && !last;
  assign fall = !in && last;

  always_comb assert (!(rise && fall));
  assert property (@(posedge clk) !in ##1 in |-> rise);
  assert property (@(posedge clk) in ##1 !in |-> fall);
endmodule
