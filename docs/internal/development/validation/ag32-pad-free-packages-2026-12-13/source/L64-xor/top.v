module top;
    wire a2;
    (* keep *) MCU_DIN mcu_haddr2(.DIN(a2));
    wire a3;
    (* keep *) MCU_DIN mcu_haddr3(.DIN(a3));
    wire value = a2 ^ a3;
    (* keep *) MCU_DOUT mcu_h0(.DOUT(value));
endmodule
