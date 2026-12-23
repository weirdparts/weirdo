module top(output wire q);
wire a; (* keep *) MCU_DIN mcu_haddr2(.DIN(a)); assign q = ~a;
endmodule
