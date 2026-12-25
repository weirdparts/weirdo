// The chip's parts as plain Verilog, for a simulation of the built circuit.
module LUT #(parameter K = 4, parameter [2**K-1:0] INIT = 0) (input [K-1:0] I, output Q);
	\$lut #(.WIDTH(K), .LUT(INIT)) _TECHMAP_REPLACE_ (.A(I), .Y(Q));
endmodule

module DFF (input CLK, D, output Q);
	\$_DFF_P_ _TECHMAP_REPLACE_ (.C(CLK), .D(D), .Q(Q));
endmodule

module AG32_FA (input A, B, CIN, output SUM, COUT);
	assign SUM = A ^ B ^ CIN;
	assign COUT = A & B | A & CIN | B & CIN;
endmodule
