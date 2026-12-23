module probe(input wire clk, input wire slow_pin, output wire result);
    wire slow;
    AG32_PIN_CLKBUF1 slow_buffer(.I(slow_pin),.CLK(slow));
    reg [7:0] fast_count = 0;
    reg [2:0] slow_count = 0;
    always @(posedge clk) fast_count <= fast_count + 1'b1;
    always @(posedge slow) slow_count <= slow_count + 1'b1;
    assign result = fast_count[7] ^ slow_count[2];
endmodule
module top(input PIN_21, input PIN_5, output PIN_14);
wire clk;
AG32_PIN_CLKBUF0 clock_buffer(.I(PIN_21), .CLK(clk));
probe core_probe(.slow_pin(PIN_5),.clk(clk), .result(PIN_14));
endmodule
