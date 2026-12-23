module top(inout wire q56, input wire d, input wire e, output wire r);
assign r = ~q56;
assign q56 = e ? d : 1'bz;
endmodule
