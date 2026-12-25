// A queue of words on one clock.
//
//   fifo #(.WIDTH(8), .DEPTH(16)) queue (
//     .clk(clk),
//     .in_valid(got), .in_ready(), .in_data(byte_in),
//     .out_valid(waiting), .out_ready(take), .out_data(byte_out),
//     .level());
//
// A word goes in or out at a clock where its `valid` and `ready` are both high.
// `out_data` is the next word whenever `out_valid` is high. Each bit takes a
// register, so 16 bytes take 128 of them. `DEPTH` has to be a power of two.
module fifo #(
  parameter WIDTH = 8,
  parameter DEPTH = 8
) (
  input  logic                   clk,
  input  logic                   in_valid,
  output logic                   in_ready,
  input  logic [WIDTH-1:0]       in_data,
  output logic                   out_valid,
  input  logic                   out_ready,
  output logic [WIDTH-1:0]       out_data,
  output logic [$clog2(DEPTH):0] level
);
  localparam BITS = $clog2(DEPTH);
  logic [WIDTH-1:0] memory[DEPTH];
  // One more bit than an address needs tells full from empty.
  logic [BITS:0] first = 0, next = 0;
  assign level = next - first;
  assign in_ready = level != DEPTH;
  assign out_valid = level != 0;
  assign out_data = memory[first[BITS-1:0]];

  always_ff @(posedge clk) begin
    if (in_valid && in_ready) begin
      memory[next[BITS-1:0]] <= in_data;
      next <= next + 1;
    end
    if (out_valid && out_ready) first <= first + 1;
  end

  always_comb assert (level <= DEPTH);
  // The next word waits until it is taken.
  assert property (@(posedge clk) out_valid && !out_ready |=> out_valid && $stable(out_data));
endmodule
