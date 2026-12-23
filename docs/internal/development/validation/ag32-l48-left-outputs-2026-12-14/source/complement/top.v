module top(output wire value, output wire inverse);
    wire address_bit;
    (* keep *) MCU_DIN mcu_haddr2(.DIN(address_bit));
    assign value = address_bit;
    assign inverse = ~address_bit;
endmodule
