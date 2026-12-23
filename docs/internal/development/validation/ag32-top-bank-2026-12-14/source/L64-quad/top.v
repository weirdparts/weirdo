module top(output wire q0, output wire q1, output wire q2, output wire q3);
wire clk; (* keep *) MCU_BUS_CLOCK clock(.CLK(clk));
reg [3:0] count = 0;
always @(posedge clk) count <= count + 1'b1;
assign q0 = count[0];
assign q1 = count[1];
assign q2 = count[2];
assign q3 = count[3];
endmodule
