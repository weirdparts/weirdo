module probe(input wire clk, input wire clk2, output wire result);
    reg a = 0, b = 0;
    always @(posedge clk) a <= ~a;
    always @(posedge clk2) b <= ~b;
    assign result = a ^ b;
endmodule
(* top *) module top(
  input wire pin_clock,
  input wire pin_clock2,
  output wire probe_result
);
  wire clk;
  AG32_PIN_CLKBUF0 external_clock_buffer(.I(pin_clock), .CLK(clk));
  wire clk2;
  (* keep *) AG32_PIN_CLKBUF1 second_clock_buffer(.I(pin_clock2), .CLK(clk2));
  probe core_probe(.clk(clk), .clk2(clk2), .result(probe_result));
endmodule
