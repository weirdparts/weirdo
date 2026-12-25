// Let go of a reset at one clock for every register.
//
//   logic rst;
//   reset_sync reset_sync (.clk(clk), .reset(!reset_pin), .rst(rst));
//   always_ff @(posedge clk) if (rst) count <= 0; else count <= count + 1;
//
// `rst` goes high as soon as `reset` does, even without a clock. It goes low
// two clocks after `reset` does. Both are active high.
module reset_sync (
  input  logic clk,
  input  logic reset,
  output logic rst
);
  logic [1:0] done = 0;
  always_ff @(posedge clk or posedge reset)
    if (reset) done <= 0;
    else done <= {done[0], 1'b1};
  assign rst = !done[1];
endmodule
