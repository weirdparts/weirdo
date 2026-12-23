module top(output wire p0, output wire p1, output wire p2, output wire p3);
    wire clk;
    (* keep *) MCU_BUS_CLOCK bus_clock(.CLK(clk));
    reg [3:0] count = 0;
    always @(posedge clk) count <= count + 1'b1;
    assign p0 = count[0];
    assign p1 = count[1];
    assign p2 = count[2];
    assign p3 = count[3];
endmodule
