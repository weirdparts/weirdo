module top;
    wire clk;
    reg [3:0] count = 0;
    (* keep *) MCU_BUS_CLOCK bus_clock(.CLK(clk));
    always @(posedge clk) count <= count + 1'b1;
    (* keep *) MCU_DOUT mcu_h0(.DOUT(count[3]));
wire pad;
(* keep *) GENERIC_IOB io(.I(count[3]), .PAD(pad));
endmodule
