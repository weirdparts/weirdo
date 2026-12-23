// CAN0 of the processor on two pins, for a transceiver's TXD and RXD. The
// receive line is registered twice on the system clock.
module weird_can0 (
  input wire clk,
  input wire rx,
  output wire tx
);
  reg [1:0] sync = 2'b11;
  always @(posedge clk) sync <= {sync[0], rx};
  MCU_CAN0_TX lane_tx(.DIN(tx));
  MCU_CAN0_RX lane_rx(.DOUT(sync[1]));
endmodule
