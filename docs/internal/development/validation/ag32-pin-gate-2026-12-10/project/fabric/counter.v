module counter(input wire clk, output wire lo, output wire hi);
reg [7:0] n = 0;
always @(posedge clk) n <= n + 1'b1;
assign lo = n[0];
assign hi = n[7];
endmodule
