// GPTIMER1 of the processor: channel outputs `ch0` to `ch3` and channel
// inputs `in0` to `in3`, any of them. USED has bit k for `chk` and bit 4 + k
// for `ink`; only those lanes are built. Inputs are registered twice on the
// system clock.
module weird_gptimer1 #(parameter USED = 8'h00) (
  input wire clk,
  input wire in0, in1, in2, in3,
  output wire ch0, ch1, ch2, ch3
);
  reg [1:0] s0 = 2'b11, s1 = 2'b11, s2 = 2'b11, s3 = 2'b11;
  always @(posedge clk) begin
    s0 <= {s0[0], in0};
    s1 <= {s1[0], in1};
    s2 <= {s2[0], in2};
    s3 <= {s3[0], in3};
  end
  generate
    if (USED[0]) MCU_GPIO1_OUT4 lane_ch0(.DIN(ch0));
    if (USED[1]) MCU_GPIO1_OUT5 lane_ch1(.DIN(ch1));
    if (USED[2]) MCU_GPIO1_OUT6 lane_ch2(.DIN(ch2));
    if (USED[3]) MCU_GPIO1_OUT7 lane_ch3(.DIN(ch3));
    if (USED[4]) MCU_GPIO1_IN4 lane_in0(.DOUT(s0[1]));
    if (USED[5]) MCU_GPIO1_IN5 lane_in1(.DOUT(s1[1]));
    if (USED[6]) MCU_GPIO1_IN6 lane_in2(.DOUT(s2[1]));
    if (USED[7]) MCU_GPIO1_IN7 lane_in3(.DOUT(s3[1]));
  endgenerate
endmodule
