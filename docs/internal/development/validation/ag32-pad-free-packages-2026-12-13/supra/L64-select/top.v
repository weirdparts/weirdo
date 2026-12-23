module top;
    wire [31:0] address;
    wire value = address[8] ? (address[5] ^ address[4]) : (address[7] & address[6]);
    (* keep = 1 *) alta_rv32 cpu(.mem_ahb_haddr(address), .mem_ahb_hrdata({31'b0, value}));
endmodule
