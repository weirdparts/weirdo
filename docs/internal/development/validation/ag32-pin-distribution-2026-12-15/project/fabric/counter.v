module counter(input wire clk, output wire lo);
    reg [131:0] q = 0;
    always @(posedge clk) q <= {q[130:0], ~q[131]};
    assign lo = q[131];
endmodule
