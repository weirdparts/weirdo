module top(input PIN_21, output PIN_14);
wire clk;
AG32_PIN_CLKBUF0 clock_buffer(.I(PIN_21), .CLK(clk));
reg [16:0] q = 0;
always @(posedge clk) q <= {q[15:0], ~q[16]};
assign PIN_14 = q[16];
endmodule
