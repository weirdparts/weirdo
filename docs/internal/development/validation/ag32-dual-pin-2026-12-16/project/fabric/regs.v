module probe(input wire clk, input wire clk2, output wire result);
    reg [7:0] fast_count = 0;
    reg [2:0] slow_count = 0;
    always @(posedge clk) fast_count <= fast_count + 1'b1;
    always @(posedge clk2) slow_count <= slow_count + 1'b1;
    assign result = fast_count[7] ^ slow_count[2];
endmodule
