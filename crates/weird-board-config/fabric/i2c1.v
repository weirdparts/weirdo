// I2C1 of the processor on two open-drain pins. Both lines are registered
// twice on the system clock on their way in.
module weird_i2c1 (
  input wire clk,
  input wire scl_in,
  output wire scl_out,
  output wire scl_oe,
  input wire sda_in,
  output wire sda_out,
  output wire sda_oe
);
  reg [1:0] scl_sync = 2'b11;
  reg [1:0] sda_sync = 2'b11;
  always @(posedge clk) begin
    scl_sync <= {scl_sync[0], scl_in};
    sda_sync <= {sda_sync[0], sda_in};
  end
  MCU_I2C1_SCL_OUT lane_scl_out(.DIN(scl_out));
  MCU_I2C1_SCL_OE lane_scl_oe(.DIN(scl_oe));
  MCU_I2C1_SCL_IN lane_scl_in(.DOUT(scl_sync[1]));
  MCU_I2C1_SDA_OUT lane_sda_out(.DIN(sda_out));
  MCU_I2C1_SDA_OE lane_sda_oe(.DIN(sda_oe));
  MCU_I2C1_SDA_IN lane_sda_in(.DOUT(sda_sync[1]));
endmodule
