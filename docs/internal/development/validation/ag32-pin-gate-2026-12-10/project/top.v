module counter(input wire clk, output wire lo, output wire hi);
reg [7:0] n = 0;
always @(posedge clk) n <= n + 1'b1;
assign lo = n[0];
assign hi = n[7];
endmodule
(* top *) module top(
  input wire pin_clock,
  input wire pin_clock_enable,
  output wire counter_hi,
  output wire counter_lo
);
  wire clk;
  AG32_PIN_CLKBUF0 external_clock_buffer(.I(pin_clock), .ENA(pin_clock_enable), .CLK(clk));
  counter core_counter(.clk(clk), .hi(counter_hi), .lo(counter_lo));
endmodule
