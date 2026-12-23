// GPIO3 of the processor as plain pins: outputs `o0` to `o3` follow the
// port's data bits, inputs `i0` to `i3` feed them. USED has bit k for `ok`
// and bit 4 + k for `ik`; only those lanes are built. Inputs are registered
// twice on the system clock.
module weird_port3 #(parameter USED = 8'h0) (
  input wire clk,
  input wire i0, i1, i2, i3,
  output wire o0, o1, o2, o3
);
  reg [1:0] s0 = 2'b11, s1 = 2'b11, s2 = 2'b11, s3 = 2'b11;
  always @(posedge clk) begin
    s0 <= {s0[0], i0};
    s1 <= {s1[0], i1};
    s2 <= {s2[0], i2};
    s3 <= {s3[0], i3};
  end
  generate
    if (USED[0]) MCU_GPIO3_OUT0 lane_o0(.DIN(o0));
    if (USED[1]) MCU_GPIO3_OUT1 lane_o1(.DIN(o1));
    if (USED[2]) MCU_GPIO3_OUT2 lane_o2(.DIN(o2));
    if (USED[3]) MCU_GPIO3_OUT3 lane_o3(.DIN(o3));
    if (USED[4]) MCU_GPIO3_IN0 lane_i0(.DOUT(s0[1]));
    if (USED[5]) MCU_GPIO3_IN1 lane_i1(.DOUT(s1[1]));
    if (USED[6]) MCU_GPIO3_IN2 lane_i2(.DOUT(s2[1]));
    if (USED[7]) MCU_GPIO3_IN3 lane_i3(.DOUT(s3[1]));
  endgenerate
endmodule
