// Square wave on one pin. HZ is the output frequency.
module weird_blink #(
  parameter CLOCK_HZ = 10000000,
  parameter HZ = 1
) (
  input wire clk,
  output wire out
);
  localparam HALF = CLOCK_HZ / (2 * HZ);
  reg [23:0] count = 24'd0;
  reg level = 1'b0;
  always @(posedge clk) begin
    if (count == HALF - 1) begin
      count <= 24'd0;
      level <= ~level;
    end else begin
      count <= count + 24'd1;
    end
  end
  assign out = level;
endmodule
