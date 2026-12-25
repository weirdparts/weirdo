// Bring a pulse to another clock. It is one clock long on both sides.
//
//   pulse_sync start_sync (
//     .in_clk(sck), .in(start), .out_clk(clk), .out(start_here));
//
// Leave three clocks of `out_clk` between two pulses. Closer ones can be lost.
module pulse_sync (
  input  logic in_clk,
  input  logic in,
  input  logic out_clk,
  output logic out
);
  // Each pulse flips a signal, which is safe to read at any time.
  logic flip = 0;
  always_ff @(posedge in_clk) if (in) flip <= !flip;

  logic [2:0] stages = 0;
  always_ff @(posedge out_clk) stages <= {stages[1:0], flip};
  assign out = stages[2] ^ stages[1];
endmodule
