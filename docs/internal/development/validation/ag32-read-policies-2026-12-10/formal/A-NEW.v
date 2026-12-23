module top(input clk,ce,we,input [1:0] address,input [17:0] data,output ok);
reg [17:0] reference[0:3];reg [17:0] expected=0;integer i;
initial for(i=0;i<4;i=i+1) reference[i]=0;
always @(posedge clk) if(ce) begin
 if(we) reference[address]<=data;
 if(we) expected<=data;else expected<=reference[address];
end
wire [17:0] out;
\$__ALTA_BRAM9K_ #(.PORT_A_WIDTH(18),.PORT_B_WIDTH(18),.PORT_A_OPTION_WRITEMODE("NEW"),.PORT_B_OPTION_WRITEMODE("OLD")) dut (
 .PORT_A_CLK(clk),.PORT_A_CLK_EN(ce),.PORT_A_ADDR({7'b0,address,4'b1111}),.PORT_A_WR_DATA(data),.PORT_A_WR_EN(we),.PORT_A_RD_DATA(out),
 .PORT_B_CLK(clk),.PORT_B_CLK_EN(1'b0),.PORT_B_ADDR(13'b0),.PORT_B_WR_DATA(18'b0),.PORT_B_WR_EN(1'b0),.PORT_B_RD_DATA());
assign ok=(out==expected);
endmodule
