(* top *) module top(input wire clk, output wire led, output wire mirror);
    reg [23:0] counter = 24'd0;
    always @(posedge clk)
        counter <= counter + 24'd1;
    assign led = counter[22];
    assign mirror = counter[22];
endmodule
