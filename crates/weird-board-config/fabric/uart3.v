// UART3 of the processor on `tx` and `rx`, with optional flow control on
// `cts` (input) and `rts` (output), both active low. USED has bit 1 for
// `rts` and bit 3 for `cts`; only those lanes are built. Inputs are
// registered twice on the system clock; the processor does not see fabric
// inputs in an image with no clocked logic.
module weird_uart3 #(parameter USED = 4'b0101) (
  input wire clk,
  input wire rx,
  input wire cts,
  output wire tx,
  output wire rts
);
  reg [1:0] sync = 2'b11, cts_sync = 2'b11;
  always @(posedge clk) begin
    sync <= {sync[0], rx};
    cts_sync <= {cts_sync[0], cts};
  end
  MCU_UART3_TXD txd(.DIN(tx));
  MCU_UART3_RXD rxd(.DOUT(sync[1]));
  generate
    if (USED[1]) MCU_UART3_RTS lane_rts(.DIN(rts));
    if (USED[3]) MCU_UART3_CTS lane_cts(.DOUT(cts_sync[1]));
  endgenerate
endmodule
