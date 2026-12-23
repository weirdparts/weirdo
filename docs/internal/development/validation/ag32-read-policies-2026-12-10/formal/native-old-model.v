module ALTA_BRAM9K #(parameter INIT_VAL=0,PORTA_WIDTH=0,PORTB_WIDTH=0,CLKMODE=0,PORTB_CLKIN_EN=1,PORTB_CLKOUT_EN=1)
(input [12:0] AddressA,AddressB,input [17:0] DataInA,DataInB,output reg [17:0] DataOutA,DataOutB,
 input WeA,WeB,ReA,ReB,input [1:0] ByteEnA,ByteEnB,input Clk0,Clk1,ClkEn0,ClkEn1);
reg [17:0] mem[0:3];integer i;initial begin DataOutA=0;DataOutB=0;for(i=0;i<4;i=i+1) mem[i]=0;end
always @(posedge Clk0) if(ClkEn0) begin DataOutA<=mem[AddressA[5:4]];if(WeA) mem[AddressA[5:4]]<=DataInA;end
always @(posedge Clk1) if(ClkEn1) begin DataOutB<=mem[AddressB[5:4]];if(WeB) mem[AddressB[5:4]]<=DataInB;end
endmodule
