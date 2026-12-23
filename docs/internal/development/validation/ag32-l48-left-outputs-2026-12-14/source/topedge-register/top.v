module top(output wire q);
wire clk; (* keep *) MCU_BUS_CLOCK bus_clock(.CLK(clk)); reg r = 0; always @(posedge clk) r <= ~r; assign q = r;
endmodule
