// A pulse of one clock, every `CLOCKS` clocks. That is once a second at 20 MHz
// unless you change it.
//
//   logic second;
//   tick tick_second (.clk(clk), .tick(second));
//   always_ff @(posedge clk) if (second) led <= !led;
//
// Use this to do something slowly. A slower clock would need its own wiring on
// the FPGA, and every signal between the two clocks would have to cross.
module tick #(
  parameter CLOCKS = 20000000
) (
  input  logic clk,
  output logic tick
);
  logic [$clog2(CLOCKS)-1:0] count = 0;
  assign tick = count == CLOCKS - 1;
  always_ff @(posedge clk) count <= tick ? 0 : count + 1;

  always_comb assert (count < CLOCKS);
  assert property (@(posedge clk) tick |=> count == 0);
endmodule
