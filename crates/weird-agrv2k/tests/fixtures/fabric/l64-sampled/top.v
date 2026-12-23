module top(input wire i2, input wire i8, input wire i9, input wire i10, input wire i11, input wire i14, input wire i15, input wire i16, input wire i17, input wire i20, input wire i21, input wire i22, input wire i23, input wire i24, input wire i25, input wire i26, input wire i27, input wire i28, input wire i29, input wire i30, input wire i31, input wire i33, input wire i34, input wire i35, input wire i36, input wire i37, input wire i38, input wire i39, input wire i40, input wire i41, input wire i42, input wire i43, input wire i44, input wire i45, input wire i46, input wire i47, input wire i49, input wire i50, input wire i51, input wire i52, input wire i53, input wire i54, input wire i55, input wire i56, input wire i57, input wire i58, input wire i59, input wire i61, input wire i62);
wire clk;
(* keep *) MCU_BUS_CLOCK clock(.CLK(clk));
reg [48:0] sample = 0, first = 0;
always @(posedge clk) begin first <= {i62, i61, i59, i58, i57, i56, i55, i54, i53, i52, i51, i50, i49, i47, i46, i45, i44, i43, i42, i41, i40, i39, i38, i37, i36, i35, i34, i33, i31, i30, i29, i28, i27, i26, i25, i24, i23, i22, i21, i20, i17, i16, i15, i14, i11, i10, i9, i8, i2}; sample <= first; end
(* keep *) MCU_DOUT mcu_h0(.DOUT(^sample));
endmodule
