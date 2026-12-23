module top(input wire c, output wire y);
  reg [7:0] n = 8'd0;
  always @(posedge c) n <= n + 8'd1;
  assign y = n[7];
endmodule
