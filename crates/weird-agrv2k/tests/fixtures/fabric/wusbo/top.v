// UART0 of the processor on `tx` and `rx`, with optional flow control on
// `cts` (input) and `rts` (output), both active low. USED has bit 1 for
// `rts` and bit 3 for `cts`; only those lanes are built. Inputs are
// registered twice on the system clock; the processor does not see fabric
// inputs in an image with no clocked logic.
module weird_uart0 #(parameter USED = 4'b0101) (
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
  MCU_UART0_TXD txd(.DIN(tx));
  MCU_UART0_RXD rxd(.DOUT(sync[1]));
  generate
    if (USED[1]) MCU_UART0_RTS lane_rts(.DIN(rts));
    if (USED[3]) MCU_UART0_CTS lane_cts(.DOUT(cts_sync[1]));
  endgenerate
endmodule
// The processor's USB device controller. Its pins are the chip's own; the
// fabric only supplies the 60 MHz clock, which the build adds to the image.
// The register keeps the fabric PLL running in a design with no other core.
module weird_usb0(input wire clk);
  (* keep *) reg alive = 1'b0;
  always @(posedge clk) alive <= ~alive;
endmodule
(* top *) module top(
  input wire clk,
  input wire console_rx,
  output wire console_tx
);
  wire in_console_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_console_rx(.I({3'b000, console_rx}), .Q(in_console_rx));
  weird_uart0 #(.USED(5)) core_console(.clk(clk), .rx(in_console_rx), .tx(console_tx));
  weird_usb0 core_usb(.clk(clk));
endmodule
