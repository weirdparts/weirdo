module top(output wire q, output wire r);
    wire address_bit;
    (* keep *) MCU_DIN mcu_haddr2(.DIN(address_bit));
    assign q = address_bit;
    assign r = ~address_bit;
endmodule
