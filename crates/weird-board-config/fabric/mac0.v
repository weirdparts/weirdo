// MAC0 of the processor on RMII: the PHY's 50 MHz reference clock in (it
// clocks both directions), receive data and carrier sense in, transmit data
// and enable out, and the management clock and data. The receive error input
// is held low. RMII lines pass the fabric without registers: the controller
// samples them on the reference clock.
module weird_mac0 (
  input wire clk,
  input wire ref_clk,
  input wire crs_dv,
  input wire rxd0,
  input wire rxd1,
  output wire txd0,
  output wire txd1,
  output wire tx_en,
  output wire mdc,
  input wire mdio_in,
  output wire mdio_out,
  output wire mdio_oe
);
  wire low;
  (* keep *) LUT #(.K(4), .INIT(16'h0000)) receive_error(.I(4'b0000), .Q(low));
  MCU_MAC0_TX_CLK lane_tx_clk(.DOUT(ref_clk));
  MCU_MAC0_RX_CLK lane_rx_clk(.DOUT(ref_clk));
  MCU_MAC0_CRS lane_crs(.DOUT(crs_dv));
  MCU_MAC0_RXD0 lane_rxd0(.DOUT(rxd0));
  MCU_MAC0_RXD1 lane_rxd1(.DOUT(rxd1));
  MCU_MAC0_RX_ER lane_rx_er(.DOUT(low));
  MCU_MAC0_TXD0 lane_txd0(.DIN(txd0));
  MCU_MAC0_TXD1 lane_txd1(.DIN(txd1));
  MCU_MAC0_TX_EN lane_tx_en(.DIN(tx_en));
  MCU_MAC0_MDC lane_mdc(.DIN(mdc));
  MCU_MAC0_MDIO_OUT lane_mdio_out(.DIN(mdio_out));
  MCU_MAC0_MDIO_OE lane_mdio_oe(.DIN(mdio_oe));
  MCU_MAC0_MDIO_IN lane_mdio_in(.DOUT(mdio_in));
endmodule
