// Read a button without its bounces. `out` follows `in` once it has been
// steady for `CLOCKS`, which is 10 ms at 20 MHz unless you change it.
//
//   logic pressed;
//   debounce debounce_button (.clk(clk), .in(!button_pin), .out(pressed));
//
// `in` can come straight from a pin.
module debounce #(
  parameter CLOCKS = 200000
) (
  input  logic clk,
  input  logic in,
  output logic out = 0
);
  logic [1:0] stages = 0;
  logic [$clog2(CLOCKS)-1:0] count = 0;
  wire now = stages[1];
  always_ff @(posedge clk) begin
    stages <= {stages[0], in};
    if (now == out) count <= 0;
    else if (count == CLOCKS - 1) begin
      out <= now;
      count <= 0;
    end else count <= count + 1;
  end

  always_comb assert (count < CLOCKS);
  // It only changes to what the input is, after the whole wait.
  assert property (@(posedge clk) now == out |=> $stable(out));
  assert property (@(posedge clk) count < CLOCKS - 1 |=> $stable(out));
endmodule
