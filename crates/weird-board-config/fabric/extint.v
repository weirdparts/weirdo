// The processor's external interrupt lines EXT_INT0 to EXT_INT7 from inputs
// `i0` to `i7`: each line follows its pin, registered twice on the system
// clock. They are PLIC sources 37 to 44 and the wake-up lines of stop mode.
// USED has bit k for `ik`; only those lanes are built.
module weird_extint #(parameter USED = 8'h0) (
  input wire clk,
  input wire i0, i1, i2, i3, i4, i5, i6, i7
);
  reg [1:0] s0 = 2'b00, s1 = 2'b00, s2 = 2'b00, s3 = 2'b00, s4 = 2'b00, s5 = 2'b00, s6 = 2'b00, s7 = 2'b00;
  always @(posedge clk) begin
    s0 <= {s0[0], i0};
    s1 <= {s1[0], i1};
    s2 <= {s2[0], i2};
    s3 <= {s3[0], i3};
    s4 <= {s4[0], i4};
    s5 <= {s5[0], i5};
    s6 <= {s6[0], i6};
    s7 <= {s7[0], i7};
  end
  generate
    if (USED[0]) MCU_EXT_INT0 lane_i0(.DOUT(s0[1]));
    if (USED[1]) MCU_EXT_INT1 lane_i1(.DOUT(s1[1]));
    if (USED[2]) MCU_EXT_INT2 lane_i2(.DOUT(s2[1]));
    if (USED[3]) MCU_EXT_INT3 lane_i3(.DOUT(s3[1]));
    if (USED[4]) MCU_EXT_INT4 lane_i4(.DOUT(s4[1]));
    if (USED[5]) MCU_EXT_INT5 lane_i5(.DOUT(s5[1]));
    if (USED[6]) MCU_EXT_INT6 lane_i6(.DOUT(s6[1]));
    if (USED[7]) MCU_EXT_INT7 lane_i7(.DOUT(s7[1]));
  endgenerate
endmodule
