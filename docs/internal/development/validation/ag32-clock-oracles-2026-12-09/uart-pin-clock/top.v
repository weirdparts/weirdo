module top(input PIN_21,output PIN_14,output PIN_7);
reg [7:0] n=0;
always @(posedge PIN_21) n<=n+1'b1;
assign PIN_14=n[0];
assign PIN_7=n[7];
endmodule
