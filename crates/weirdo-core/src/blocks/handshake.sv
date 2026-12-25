// Bring a word to another clock, with all of its bits together.
//
//   handshake #(.WIDTH(12)) level_sync (
//     .in_clk(sck), .in_valid(done), .in_ready(), .in_data(level),
//     .out_clk(clk), .out_valid(level_new), .out_data(level_here));
//
// It takes `in_data` when `in_valid` and `in_ready` are both high. `out_valid`
// is high for one clock when the word arrives, and `out_data` keeps it. A word
// takes a few clocks of both sides. To send one in every clock, use `async_fifo`.
module handshake #(
  parameter WIDTH = 8
) (
  input  logic             in_clk,
  input  logic             in_valid,
  output logic             in_ready,
  input  logic [WIDTH-1:0] in_data,
  input  logic             out_clk,
  output logic             out_valid = 0,
  output logic [WIDTH-1:0] out_data = 0
);
  // `request` flips when `held` has a new word, and `answer` follows when it
  // was read. `held` stays the same in between.
  logic [WIDTH-1:0] held = 0;
  logic request = 0, answer = 0;
  logic [1:0] requests = 0, answers = 0;
  assign in_ready = answers[1] == request;

  always_ff @(posedge in_clk) begin
    answers <= {answers[0], answer};
    if (in_valid && in_ready) begin
      held <= in_data;
      request <= !request;
    end
  end

  always_ff @(posedge out_clk) begin
    requests <= {requests[0], request};
    out_valid <= requests[1] != answer;
    if (requests[1] != answer) begin
      out_data <= held;
      answer <= requests[1];
    end
  end
endmodule
