module top(output wire q0, output wire q1);
wire clk; (* keep *) MCU_BUS_CLOCK clock(.CLK(clk));
reg [1:0] count = 0;
always @(posedge clk) count <= count + 1'b1;
assign q0 = count[0];
assign q1 = count[1];
endmodule
