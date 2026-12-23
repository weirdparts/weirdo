module top;
    wire a4;
    (* keep *) MCU_DIN mcu_haddr4(.DIN(a4));
    wire a5;
    (* keep *) MCU_DIN mcu_haddr5(.DIN(a5));
    wire a6;
    (* keep *) MCU_DIN mcu_haddr6(.DIN(a6));
    wire a7;
    (* keep *) MCU_DIN mcu_haddr7(.DIN(a7));
    wire a8;
    (* keep *) MCU_DIN mcu_haddr8(.DIN(a8));
    wire value = a8 ? (a5 ^ a4) : (a7 & a6);
    (* keep *) MCU_DOUT mcu_h0(.DOUT(value));
endmodule
