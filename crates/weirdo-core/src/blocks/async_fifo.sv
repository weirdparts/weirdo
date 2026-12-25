// A queue of words from one clock to another.
//
//   async_fifo #(.WIDTH(8), .DEPTH(16)) queue (
//     .in_clk(sck), .in_valid(got), .in_ready(), .in_data(byte_in),
//     .out_clk(clk), .out_valid(waiting), .out_ready(take), .out_data(byte_out));
//
// A word goes in at a clock of `in_clk` where `in_valid` and `in_ready` are both
// high, and out in the same way. `out_data` is the next word whenever `out_valid`
// is high. Each bit takes a register. `DEPTH` has to be a power of two, from 4.
module async_fifo #(
  parameter WIDTH = 8,
  parameter DEPTH = 8
) (
  input  logic             in_clk,
  input  logic             in_valid,
  output logic             in_ready,
  input  logic [WIDTH-1:0] in_data,
  input  logic             out_clk,
  output logic             out_valid,
  input  logic             out_ready,
  output logic [WIDTH-1:0] out_data
);
  localparam BITS = $clog2(DEPTH);
  logic [WIDTH-1:0] memory[DEPTH];

  // Each side counts its words, and sees the count of the other side in Gray
  // code. Only one bit of that changes at a time, so it is the old count or the
  // new one but never something else.
  logic [BITS:0] in_count = 0, in_gray = 0, in_gray_1 = 0, in_gray_2 = 0;
  logic [BITS:0] out_count = 0, out_gray = 0, out_gray_1 = 0, out_gray_2 = 0;

  // Full when the counts are the whole depth apart.
  assign in_ready = in_gray != {~out_gray_2[BITS:BITS-1], out_gray_2[BITS-2:0]};
  wire [BITS:0] in_next = in_count + (in_valid && in_ready);
  always_ff @(posedge in_clk) begin
    {out_gray_2, out_gray_1} <= {out_gray_1, out_gray};
    if (in_valid && in_ready) memory[in_count[BITS-1:0]] <= in_data;
    in_count <= in_next;
    in_gray <= in_next ^ (in_next >> 1);
  end

  assign out_valid = out_gray != in_gray_2;
  assign out_data = memory[out_count[BITS-1:0]];
  wire [BITS:0] out_next = out_count + (out_valid && out_ready);
  always_ff @(posedge out_clk) begin
    {in_gray_2, in_gray_1} <= {in_gray_1, in_gray};
    out_count <= out_next;
    out_gray <= out_next ^ (out_next >> 1);
  end

`ifdef FORMAL
  function automatic logic [BITS:0] binary(input logic [BITS:0] gray);
    for (int i = 0; i <= BITS; i++) binary[i] = ^(gray >> i);
  endfunction
  // What each side knows is late, but never wrong. These are in order, counted
  // from the oldest.
  wire [BITS:0] oldest = binary(out_gray_2);
  wire [BITS:0] out_1 = binary(out_gray_1) - oldest;
  wire [BITS:0] out_0 = out_count - oldest;
  wire [BITS:0] in_2 = binary(in_gray_2) - oldest;
  wire [BITS:0] in_1 = binary(in_gray_1) - oldest;
  wire [BITS:0] in_0 = in_count - oldest;
  always_comb begin
    assert (binary(in_gray) == in_count);
    assert (binary(out_gray) == out_count);
    assert (out_1 <= out_0);
    assert (out_0 <= in_2);
    assert (in_2 <= in_1);
    assert (in_1 <= in_0);
    assert (in_0 <= DEPTH);
  end
`endif
endmodule
