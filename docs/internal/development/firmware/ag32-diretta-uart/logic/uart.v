(* top *) module top(input wire clk, input wire rx, output wire tx);
  reg [1:0] sync = 2'b11;
  always @(posedge clk) sync <= {sync[0], rx};
  MCU_UART0_TXD txd(.DIN(tx));
  MCU_UART0_RXD rxd(.DOUT(sync[1]));
endmodule
