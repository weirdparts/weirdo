module top(input PIN_21, input PIN_5, output PIN_14, output PIN_7);
wire clk,slow;
(* keep = 1 *) alta_io_gclk clock_buffer(.inclk(PIN_21), .outclk(clk));
(* keep = 1 *) alta_io_gclk second_buffer(.inclk(PIN_5), .outclk(slow));
reg [7:0] a=0,b=0;
always @(posedge clk) a<=a+1'b1;
always @(posedge slow) b<=b+1'b1;
assign PIN_14=b[7]; assign PIN_7=a[7];
endmodule
