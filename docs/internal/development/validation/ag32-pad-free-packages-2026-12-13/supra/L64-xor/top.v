module top;
    wire [31:0] address;
    wire value = address[2] ^ address[3];
    (* keep = 1 *) alta_rv32 cpu(.mem_ahb_haddr(address), .mem_ahb_hrdata({31'b0, value}));
endmodule
