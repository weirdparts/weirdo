// GPIO2 of the processor as plain pins: outputs `o0` to `o7` follow the
// port's data bits, inputs `i0` to `i7` feed them. USED has bit k for `ok`
// and bit 8 + k for `ik`; only those lanes are built. Inputs are registered
// twice on the system clock.
module weird_port2 #(parameter USED = 16'h0) (
  input wire clk,
  input wire i0, i1, i2, i3, i4, i5, i6, i7,
  output wire o0, o1, o2, o3, o4, o5, o6, o7
);
  reg [1:0] s0 = 2'b11, s1 = 2'b11, s2 = 2'b11, s3 = 2'b11, s4 = 2'b11, s5 = 2'b11, s6 = 2'b11, s7 = 2'b11;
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
    if (USED[0]) MCU_GPIO2_OUT0 lane_o0(.DIN(o0));
    if (USED[1]) MCU_GPIO2_OUT1 lane_o1(.DIN(o1));
    if (USED[2]) MCU_GPIO2_OUT2 lane_o2(.DIN(o2));
    if (USED[3]) MCU_GPIO2_OUT3 lane_o3(.DIN(o3));
    if (USED[4]) MCU_GPIO2_OUT4 lane_o4(.DIN(o4));
    if (USED[5]) MCU_GPIO2_OUT5 lane_o5(.DIN(o5));
    if (USED[6]) MCU_GPIO2_OUT6 lane_o6(.DIN(o6));
    if (USED[7]) MCU_GPIO2_OUT7 lane_o7(.DIN(o7));
    if (USED[8]) MCU_GPIO2_IN0 lane_i0(.DOUT(s0[1]));
    if (USED[9]) MCU_GPIO2_IN1 lane_i1(.DOUT(s1[1]));
    if (USED[10]) MCU_GPIO2_IN2 lane_i2(.DOUT(s2[1]));
    if (USED[11]) MCU_GPIO2_IN3 lane_i3(.DOUT(s3[1]));
    if (USED[12]) MCU_GPIO2_IN4 lane_i4(.DOUT(s4[1]));
    if (USED[13]) MCU_GPIO2_IN5 lane_i5(.DOUT(s5[1]));
    if (USED[14]) MCU_GPIO2_IN6 lane_i6(.DOUT(s6[1]));
    if (USED[15]) MCU_GPIO2_IN7 lane_i7(.DOUT(s7[1]));
  endgenerate
endmodule
