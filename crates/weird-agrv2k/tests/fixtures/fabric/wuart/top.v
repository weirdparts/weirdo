// UART1 of the processor on `tx` and `rx`, with optional flow control on
// `cts` (input) and `rts` (output), both active low. USED has bit 1 for
// `rts` and bit 3 for `cts`; only those lanes are built. Inputs are
// registered twice on the system clock; the processor does not see fabric
// inputs in an image with no clocked logic.
module weird_uart1 #(parameter USED = 4'b0101) (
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
  MCU_UART1_TXD txd(.DIN(tx));
  MCU_UART1_RXD rxd(.DOUT(sync[1]));
  generate
    if (USED[1]) MCU_UART1_RTS lane_rts(.DIN(rts));
    if (USED[3]) MCU_UART1_CTS lane_cts(.DOUT(cts_sync[1]));
  endgenerate
endmodule
// UART2 of the processor on `tx` and `rx`, with optional flow control on
// `cts` (input) and `rts` (output), both active low. USED has bit 1 for
// `rts` and bit 3 for `cts`; only those lanes are built. Inputs are
// registered twice on the system clock; the processor does not see fabric
// inputs in an image with no clocked logic.
module weird_uart2 #(parameter USED = 4'b0101) (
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
  MCU_UART2_TXD txd(.DIN(tx));
  MCU_UART2_RXD rxd(.DOUT(sync[1]));
  generate
    if (USED[1]) MCU_UART2_RTS lane_rts(.DIN(rts));
    if (USED[3]) MCU_UART2_CTS lane_cts(.DOUT(cts_sync[1]));
  endgenerate
endmodule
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
// UART4 of the processor on `tx` and `rx`, with optional flow control on
// `cts` (input) and `rts` (output), both active low. USED has bit 1 for
// `rts` and bit 3 for `cts`; only those lanes are built. Inputs are
// registered twice on the system clock; the processor does not see fabric
// inputs in an image with no clocked logic.
module weird_uart4 #(parameter USED = 4'b0101) (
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
  MCU_UART4_TXD txd(.DIN(tx));
  MCU_UART4_RXD rxd(.DOUT(sync[1]));
  generate
    if (USED[1]) MCU_UART4_RTS lane_rts(.DIN(rts));
    if (USED[3]) MCU_UART4_CTS lane_cts(.DOUT(cts_sync[1]));
  endgenerate
endmodule
(* top *) module top(
  input wire clk,
  input wire a_rx,
  output wire a_tx,
  input wire b_rx,
  output wire b_tx,
  input wire c_rx,
  output wire c_tx,
  input wire console_rx,
  output wire console_tx,
  input wire d_rx,
  output wire d_tx
);
  wire in_a_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_a_rx(.I({3'b000, a_rx}), .Q(in_a_rx));
  wire in_b_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_b_rx(.I({3'b000, b_rx}), .Q(in_b_rx));
  wire in_c_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_c_rx(.I({3'b000, c_rx}), .Q(in_c_rx));
  wire in_console_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_console_rx(.I({3'b000, console_rx}), .Q(in_console_rx));
  wire in_d_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_d_rx(.I({3'b000, d_rx}), .Q(in_d_rx));
  weird_uart1 #(.USED(5)) core_a(.clk(clk), .rx(in_a_rx), .tx(a_tx));
  weird_uart2 #(.USED(5)) core_b(.clk(clk), .rx(in_b_rx), .tx(b_tx));
  weird_uart3 #(.USED(5)) core_c(.clk(clk), .rx(in_c_rx), .tx(c_tx));
  weird_uart0 #(.USED(5)) core_console(.clk(clk), .rx(in_console_rx), .tx(console_tx));
  weird_uart4 #(.USED(5)) core_d(.clk(clk), .rx(in_d_rx), .tx(d_tx));
endmodule
