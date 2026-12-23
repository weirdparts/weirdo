module top(input PIN_21, output PIN_14, output PIN_7);
wire clk;
(* keep = 1 *) alta_io_gclk clock_buffer(.inclk(PIN_21), .outclk(clk));
reg [7:0] n=0;
always @(posedge clk) n<=n+1'b1;
assign PIN_14=n[0]; assign PIN_7=n[7];
endmodule
