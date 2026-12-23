module top(output wire q,output wire r);
wire clk; (* keep *) MCU_BUS_CLOCK clock(.CLK(clk)); reg [1:0] count = 0; always @(posedge clk) count <= count + 1;
assign q = count[0];
assign r = count[1];
endmodule
