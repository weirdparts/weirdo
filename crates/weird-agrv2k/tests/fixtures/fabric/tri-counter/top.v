module probe(input wire clk, input wire clk2, output wire result);
    wire sys;
    MCU_BUS_CLOCK system_clock(.CLK(sys));
    reg [19:0] t = 0;
    always @(posedge sys) t <= t + 1'b1;
    reg [1:0] a = 0; reg b = 0;
    always @(posedge clk) a <= a + 1'b1;
    always @(posedge clk2) b <= ~b;
    assign result = a[1] ^ b ^ t[19];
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
