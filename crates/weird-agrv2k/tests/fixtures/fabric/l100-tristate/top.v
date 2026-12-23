module top(output wire q1, input wire e);
assign q1 = e ? 1'b0 : 1'bz;
endmodule
