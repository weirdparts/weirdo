module top(input PIN_21, input PIN_5, output PIN_14, output PIN_7);
wire clk;
AG32_PIN_CLKBUF0 clock_buffer(.I(PIN_21), .ENA(PIN_5), .CLK(clk));
reg [7:0] n=0;
always @(posedge clk) n<=n+1'b1;
assign PIN_14=n[0]; assign PIN_7=n[7];
endmodule
