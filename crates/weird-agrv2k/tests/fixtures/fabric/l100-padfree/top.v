module accumulator(input wire clk, output wire high);
    reg [3:0] count = 0;
    always @(posedge clk) count <= count + 1'b1;
    assign high = count[3];
endmodule

module top;
    wire clk, bus_count, core_count;
    (* keep *) MCU_BUS_CLOCK bus_clock(.CLK(clk));
    accumulator count_bus(.clk(clk), .high(bus_count));
    accumulator count_core(.clk(clk), .high(core_count));
    (* keep *) MCU_DOUT mcu_h0(.DOUT(bus_count));
    (* keep *) MCU_DOUT mcu_h1(.DOUT(core_count));
endmodule
