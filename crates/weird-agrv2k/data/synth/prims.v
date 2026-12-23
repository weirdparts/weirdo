// LUT and DFF are combined to a GENERIC_SLICE

module LUT #(
	parameter K = 4,
	parameter [2**K-1:0] INIT = 0
) (
	input [K-1:0] I,
	output Q
);
	wire [K-1:0] I_pd;

	genvar ii;
	generate
		for (ii = 0; ii < K; ii = ii + 1'b1)
			assign I_pd[ii] = (I[ii] === 1'bz) ? 1'b0 : I[ii];
	endgenerate

	assign Q = INIT[I_pd];
endmodule

module DFF (
	input CLK, D,
	output reg Q
);
	initial Q = 1'b0;
	always @(posedge CLK)
		Q <= D;
endmodule

module GENERIC_SLICE #(
	parameter K = 4,
	parameter [2**K-1:0] INIT = 0,
	parameter FF_USED = 1'b0
) (
	input CLK,
	input [K-1:0] I,
	output F,
	output Q
);
	wire f_wire;
	
	LUT #(.K(K), .INIT(INIT)) lut_i(.I(I), .Q(f_wire));

	DFF dff_i(.CLK(CLK), .D(f_wire), .Q(Q));

	assign F = f_wire;
endmodule

// Guarded physical primitive for the vendor-observed safe-idle high-fanout
// case. Both outputs carry VALUE from one physical slice; F0 is OMUX[3z+0]
// and F2 is the default OMUX[3z+2].
(* blackbox *) module AGRV2K_DUAL_LUT_CONST #(
    parameter VALUE = 1'b0
) (
    output F0,
    output F2
);
endmodule

// The AG32 MCU hard block as a nextpnr placeable cell. Blackbox: yosys must NOT synthesize into
// it; it maps 1:1 onto the `MCU` bel that arch.py adds at UFMTILE(0,5). DIN = a GPIO output bit
// the MCU drives into the fabric; DOUT = a GPIO input bit the fabric drives back to the MCU
// (mirrors the vendor loopback: gpio4_io_out_data[1] / gpio4_io_in[2]).
(* blackbox *)
module MCU (
	output DIN,
	input  DOUT
);
endmodule

// MCU->fabric bus INPUT (e.g. an AHB signal hwdata/hwrite/htrans the MCU drives into the fabric).
(* blackbox *)
module MCU_DIN (
	output DIN
);
endmodule

// fabric->MCU OUTPUT (e.g. GPIO observability / hrdata readback the fabric drives to the MCU).
(* blackbox *)
module MCU_DOUT (
	input DOUT
);
endmodule

// The vendor-generated AG32 top aliases bus_clk to the fabric system global
// clock (sys_gck). These two typed names deliberately drive the same source.
(* blackbox *) module MCU_SYS_CLOCK (output CLK); endmodule
(* blackbox *) module MCU_BUS_CLOCK (output CLK); endmodule
(* blackbox *) module MCU_RESETN (output RESETN); endmodule
(* blackbox *) module MCU_STOP (output DIN); endmodule
// One independently recovered GPIO5 boundary unit. These names encode the
// exact hard signal and bit; they do not imply general GPIO-matrix support.
(* blackbox *) module MCU_GPIO5_OUT_DATA1 (output DIN); endmodule
(* blackbox *) module MCU_GPIO5_OUT_EN1 (output DIN); endmodule
(* blackbox *) module MCU_GPIO5_IN2 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO5_OUT_DATA0 (output DIN); endmodule
(* blackbox *) module MCU_GPIO5_OUT_EN0 (output DIN); endmodule
// One independently recovered GPIO4 output-register boundary unit: bit 1, the
// vendor AHB "request" input (firmware drives GPIO4 bit 1 at 0x40018008). Typed
// distinctly so placement cannot substitute the generic MCU0 DIN at X10Y5 that
// carries no GPIO register; it enters the fabric at X11Y5_BufMUX10. This name
// encodes the exact hard signal and bit; it does not imply general GPIO support.
(* blackbox *) module MCU_GPIO4_OUT_DATA1 (output DIN); endmodule
// Exact L48 hard-UART0 transmit boundary. DATA and output-enable remain
// separate so an ordinary tri-state top preserves the vendor macro ABI.
(* blackbox *) module MCU_UART0_TXD_DATA (output DIN); endmodule
(* blackbox *) module MCU_UART0_TXD_OE (output DIN); endmodule
// Q32 hard-UART0 lanes, routed like any other net to whichever pads the
// constraints name.
(* blackbox *) module MCU_UART0_TXD (output DIN); endmodule
(* blackbox, keep *) module MCU_UART0_RXD (input DOUT); endmodule
(* blackbox *) module MCU_SPI0_SCK (output DIN); endmodule
(* blackbox, keep *) module MCU_MAC0_TX_CLK (input DOUT); endmodule
(* blackbox, keep *) module MCU_MAC0_RX_CLK (input DOUT); endmodule
(* blackbox, keep *) module MCU_MAC0_RXD0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_MAC0_RXD1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_MAC0_RX_ER (input DOUT); endmodule
(* blackbox, keep *) module MCU_MAC0_CRS (input DOUT); endmodule
(* blackbox, keep *) module MCU_MAC0_MDIO_IN (input DOUT); endmodule
(* blackbox *) module MCU_MAC0_MDC (output DIN); endmodule
(* blackbox *) module MCU_MAC0_MDIO_OE (output DIN); endmodule
(* blackbox *) module MCU_MAC0_MDIO_OUT (output DIN); endmodule
(* blackbox *) module MCU_MAC0_TXD0 (output DIN); endmodule
(* blackbox *) module MCU_MAC0_TXD1 (output DIN); endmodule
(* blackbox *) module MCU_MAC0_TX_EN (output DIN); endmodule
(* blackbox *) module MCU_SPI0_IO0_OE (output DIN); endmodule
(* blackbox, keep *) module MCU_SPI0_IO0_IN (input DOUT); endmodule
(* blackbox *) module MCU_SPI0_IO1_OUT (output DIN); endmodule
(* blackbox *) module MCU_SPI0_IO1_OE (output DIN); endmodule
(* blackbox *) module MCU_SPI0_IO2_OUT (output DIN); endmodule
(* blackbox *) module MCU_SPI0_IO2_OE (output DIN); endmodule
(* blackbox, keep *) module MCU_SPI0_IO2_IN (input DOUT); endmodule
(* blackbox *) module MCU_SPI0_IO3_OUT (output DIN); endmodule
(* blackbox *) module MCU_SPI0_IO3_OE (output DIN); endmodule
(* blackbox, keep *) module MCU_SPI0_IO3_IN (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR4 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR5 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR6 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR7 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR8 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR9 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR10 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR11 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR12 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR13 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR14 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR15 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR16 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR17 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR18 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR19 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR20 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR21 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR22 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR23 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR24 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR25 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR26 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR27 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR28 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR29 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR30 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HADDR31 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA4 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA5 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA6 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA7 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA8 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA9 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA10 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA11 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA12 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA13 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA14 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA15 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA16 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA17 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA18 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA19 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA20 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA21 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA22 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA23 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA24 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA25 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA26 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA27 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA28 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA29 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA30 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWDATA31 (input DOUT); endmodule

(* blackbox *) module MCU_SPI0_CSN (output DIN); endmodule
(* blackbox *) module MCU_SPI0_MOSI (output DIN); endmodule
(* blackbox, keep *) module MCU_SPI0_MISO (input DOUT); endmodule
(* blackbox *) module MCU_I2C0_SCL_OUT (output DIN); endmodule
(* blackbox *) module MCU_I2C0_SCL_OE (output DIN); endmodule
(* blackbox, keep *) module MCU_I2C0_SCL_IN (input DOUT); endmodule
(* blackbox *) module MCU_I2C0_SDA_OUT (output DIN); endmodule
(* blackbox *) module MCU_I2C0_SDA_OE (output DIN); endmodule
(* blackbox, keep *) module MCU_I2C0_SDA_IN (input DOUT); endmodule
(* blackbox *) module MCU_UART1_TXD (output DIN); endmodule
(* blackbox *) module MCU_UART2_TXD (output DIN); endmodule
(* blackbox *) module MCU_UART3_TXD (output DIN); endmodule
(* blackbox *) module MCU_UART4_TXD (output DIN); endmodule
(* blackbox, keep *) module MCU_UART0_CTS (input DOUT); endmodule
(* blackbox *) module MCU_UART0_RTS (output DIN); endmodule
(* blackbox, keep *) module MCU_UART1_CTS (input DOUT); endmodule
(* blackbox *) module MCU_UART1_RTS (output DIN); endmodule
(* blackbox, keep *) module MCU_UART2_CTS (input DOUT); endmodule
(* blackbox *) module MCU_UART2_RTS (output DIN); endmodule
(* blackbox, keep *) module MCU_UART3_CTS (input DOUT); endmodule
(* blackbox *) module MCU_UART3_RTS (output DIN); endmodule
(* blackbox, keep *) module MCU_UART4_CTS (input DOUT); endmodule
(* blackbox *) module MCU_UART4_RTS (output DIN); endmodule
(* blackbox *) module MCU_CAN0_TX (output DIN); endmodule
(* blackbox *) module MCU_SPI1_SCK (output DIN); endmodule
(* blackbox *) module MCU_SPI1_CSN (output DIN); endmodule
(* blackbox *) module MCU_SPI1_MOSI (output DIN); endmodule
(* blackbox *) module MCU_I2C1_SCL_OUT (output DIN); endmodule
(* blackbox *) module MCU_I2C1_SDA_OUT (output DIN); endmodule
(* blackbox, keep *) module MCU_UART1_RXD (input DOUT); endmodule
(* blackbox, keep *) module MCU_UART2_RXD (input DOUT); endmodule
(* blackbox, keep *) module MCU_UART3_RXD (input DOUT); endmodule
(* blackbox, keep *) module MCU_UART4_RXD (input DOUT); endmodule
(* blackbox, keep *) module MCU_CAN0_RX (input DOUT); endmodule
(* blackbox, keep *) module MCU_SPI1_MISO (input DOUT); endmodule
(* blackbox, keep *) module MCU_I2C1_SCL_IN (input DOUT); endmodule
(* blackbox, keep *) module MCU_I2C1_SDA_IN (input DOUT); endmodule
(* blackbox *) module MCU_GPIO1_OUT0 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO1_IN0 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO1_OUT1 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO1_IN1 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO1_OUT2 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO1_IN2 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO1_OUT3 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO1_IN3 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO1_OUT4 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO1_IN4 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO1_OUT5 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO1_IN5 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO1_OUT6 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO1_IN6 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO1_OUT7 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO1_IN7 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO2_OUT0 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO2_IN0 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO2_OUT1 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO2_IN1 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO2_OUT2 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO2_IN2 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO2_OUT3 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO2_IN3 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO2_OUT4 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO2_IN4 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO2_OUT5 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO2_IN5 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO2_OUT6 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO2_IN6 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO2_OUT7 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO2_IN7 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO3_OUT0 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO3_IN0 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO3_OUT1 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO3_IN1 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO3_OUT2 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO3_IN2 (input DOUT); endmodule
(* blackbox *) module MCU_GPIO3_OUT3 (output DIN); endmodule
(* blackbox, keep *) module MCU_GPIO3_IN3 (input DOUT); endmodule
// Fabric interrupt lines: machine interrupts 16 to 19, level sensitive.
(* blackbox, keep *) module MCU_EXT_INT0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_EXT_INT1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_EXT_INT2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_EXT_INT3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_EXT_INT4 (input DOUT); endmodule
(* blackbox, keep *) module MCU_EXT_INT5 (input DOUT); endmodule
(* blackbox, keep *) module MCU_EXT_INT6 (input DOUT); endmodule
(* blackbox, keep *) module MCU_EXT_INT7 (input DOUT); endmodule
(* blackbox, keep *) module MCU_IRQ0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_IRQ1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_IRQ2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_IRQ3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_ENB (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_BUFENB (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN4 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN5 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN6 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN7 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN8 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_DIN9 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC0_STOP (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC0_ENB (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC0_SCLK (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC0_INSEL0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC0_INSEL1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC0_INSEL2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC0_INSEL3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC0_INSEL4 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC0_STOP (input DOUT); endmodule
(* blackbox *) module MCU_ADC0_DB0 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB1 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB2 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB3 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB4 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB5 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB6 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB7 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB8 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB9 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB10 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_DB11 (output DIN); endmodule
(* blackbox *) module MCU_ADC0_EOC (output DIN); endmodule
(* blackbox, keep *) module MCU_DAC1_ENB (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_BUFENB (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN4 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN5 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN6 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN7 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN8 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_DIN9 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DAC1_STOP (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_ENB1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_ENB2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IMSEL1_0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IMSEL1_1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IMSEL1_2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IMSEL2_0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IMSEL2_1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IMSEL2_2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IPSEL1_0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IPSEL1_1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IPSEL2_0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_IPSEL2_1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_HYST1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_HYST2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_MODE1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_MODE2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_CMP0_STOP (input DOUT); endmodule
(* blackbox *) module MCU_CMP0_OUT1 (output DIN); endmodule
(* blackbox *) module MCU_CMP0_OUT2 (output DIN); endmodule
(* blackbox, keep *) module MCU_ADC1_ENB (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC1_SCLK (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC1_INSEL0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC1_INSEL1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC1_INSEL2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC1_INSEL3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC1_INSEL4 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC1_STOP (input DOUT); endmodule
(* blackbox *) module MCU_ADC1_DB0 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB1 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB2 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB3 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB4 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB5 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB6 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB7 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB8 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB9 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB10 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_DB11 (output DIN); endmodule
(* blackbox *) module MCU_ADC1_EOC (output DIN); endmodule
(* blackbox, keep *) module MCU_ADC2_ENB (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC2_SCLK (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC2_INSEL0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC2_INSEL1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC2_INSEL2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC2_INSEL3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC2_INSEL4 (input DOUT); endmodule
(* blackbox, keep *) module MCU_ADC2_STOP (input DOUT); endmodule
(* blackbox *) module MCU_ADC2_DB0 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB1 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB2 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB3 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB4 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB5 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB6 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB7 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB8 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB9 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB10 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_DB11 (output DIN); endmodule
(* blackbox *) module MCU_ADC2_EOC (output DIN); endmodule

// Exact L48 hard-UART1 transmit boundary; kept distinct from UART0 even when
// both controllers target the same qualified PIN_10 fixture.
(* blackbox *) module MCU_UART1_TXD_DATA (output DIN); endmodule
(* blackbox *) module MCU_UART1_TXD_OE (output DIN); endmodule

// Exact L48 hard-UART2 transmit boundary; the source pair and physical
// composition remain distinct from the separately qualified UART0/UART1 paths.
(* blackbox *) module MCU_UART2_TXD_DATA (output DIN); endmodule
(* blackbox *) module MCU_UART2_TXD_OE (output DIN); endmodule
(* blackbox *) module MCU_SPI0_SCK_DATA (output DIN); endmodule
(* blackbox *) module MCU_SPI0_SCK_OE (output DIN); endmodule
(* blackbox *) module MCU_SPI0_CSN_DATA (output DIN); endmodule
(* blackbox *) module MCU_SPI0_CSN_OE (output DIN); endmodule
(* blackbox *) module MCU_SPI0_MOSI_DATA (output DIN); endmodule
(* blackbox *) module MCU_SPI0_MOSI_OE (output DIN); endmodule
(* blackbox *) module MCU_SPI0_MISO_INPUT (input DOUT); endmodule
(* blackbox *) module MCU_SPI1_SCK_DATA (output DIN); endmodule
(* blackbox *) module MCU_SPI1_SCK_OE (output DIN); endmodule
(* blackbox *) module MCU_SPI1_CSN_DATA (output DIN); endmodule
(* blackbox *) module MCU_SPI1_CSN_OE (output DIN); endmodule
(* blackbox *) module MCU_SPI1_MOSI_DATA (output DIN); endmodule
(* blackbox *) module MCU_SPI1_MOSI_OE (output DIN); endmodule
(* blackbox *) module MCU_SPI1_MISO_INPUT (input DOUT); endmodule
// Exact L48 I2C0 open-drain boundary.  DATA, output-enable, and sampled pad
// value remain separate for both SCL and SDA so clock stretching, arbitration,
// ACK, and repeated-START behavior use the physical bidirectional terminals.
(* blackbox *) module MCU_I2C0_SCL_DATA (output DIN); endmodule
(* blackbox *) module MCU_I2C0_SCL_OE (output DIN); endmodule
(* blackbox *) module MCU_I2C0_SCL_INPUT (input DOUT); endmodule
(* blackbox *) module MCU_I2C0_SDA_DATA (output DIN); endmodule
(* blackbox *) module MCU_I2C0_SDA_OE (output DIN); endmodule
(* blackbox *) module MCU_I2C0_SDA_INPUT (input DOUT); endmodule
// Independent I2C1 hard instance on GPIO3[6:7], using the same exact L48
// bidirectional fixture only when all six typed lanes are present together.
(* blackbox *) module MCU_I2C1_SCL_DATA (output DIN); endmodule
(* blackbox *) module MCU_I2C1_SCL_OE (output DIN); endmodule
(* blackbox *) module MCU_I2C1_SCL_INPUT (input DOUT); endmodule
(* blackbox *) module MCU_I2C1_SDA_DATA (output DIN); endmodule
(* blackbox *) module MCU_I2C1_SDA_OE (output DIN); endmodule
(* blackbox *) module MCU_I2C1_SDA_INPUT (input DOUT); endmodule
// Read-only fabric source for the first recovered ADC hard-block result lane.
// This exposes routing only; it does not configure, start, or qualify the ADC.
(* blackbox *) module AGRV2K_ADC0_DB0 (output DB); endmodule
(* blackbox *) module AGRV2K_ADC0_DB1 (output DB); endmodule
(* blackbox *) module AGRV2K_ADC0_EOC (output EOC); endmodule
(* blackbox *) module MCU_LOCAL_INT0 (input DOUT); endmodule
(* blackbox *) module MCU_LOCAL_INT1 (input DOUT); endmodule
(* blackbox *) module MCU_LOCAL_INT2 (input DOUT); endmodule
(* blackbox *) module MCU_LOCAL_INT3 (input DOUT); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HREADYOUT (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRESP (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA0 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA1 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA2 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA3 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA4 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA5 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA6 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA7 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA8 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA9 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA10 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA11 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA12 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA13 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA14 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA15 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA16 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA17 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA18 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA19 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA20 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA21 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA22 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA23 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA24 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA25 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA26 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA27 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA28 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA29 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA30 (output DIN); endmodule
(* blackbox *) module MCU_SLAVE_AHB_HRDATA31 (output DIN); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HSEL (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HREADY (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HTRANS0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HTRANS1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HSIZE0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HSIZE1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HSIZE2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HBURST0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HBURST1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HBURST2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_SLAVE_AHB_HWRITE (input DOUT); endmodule
(* blackbox *) module MCU_DMA_CLR0 (output DIN); endmodule
(* blackbox *) module MCU_DMA_TC0 (output DIN); endmodule
(* blackbox *) module MCU_DMA_CLR1 (output DIN); endmodule
(* blackbox *) module MCU_DMA_CLR2 (output DIN); endmodule
(* blackbox *) module MCU_DMA_CLR3 (output DIN); endmodule
(* blackbox *) module MCU_DMA_TC1 (output DIN); endmodule
(* blackbox *) module MCU_DMA_TC2 (output DIN); endmodule
(* blackbox *) module MCU_DMA_TC3 (output DIN); endmodule
(* blackbox, keep *) module MCU_DMA_BREQ0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_LBREQ0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_SREQ0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_LSREQ0 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_BREQ1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_BREQ2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_BREQ3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_LBREQ1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_LBREQ2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_LBREQ3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_SREQ1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_SREQ2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_SREQ3 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_LSREQ1 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_LSREQ2 (input DOUT); endmodule
(* blackbox, keep *) module MCU_DMA_LSREQ3 (input DOUT); endmodule

// Typed External AHB control ports. Each cell type has exactly one matching
// physical BEL, so request and response bits cannot be permuted by placement.
(* blackbox *) module MCU_AHB_HREADY   (output DIN); endmodule
(* blackbox *) module MCU_AHB_HTRANS0  (output DIN); endmodule
(* blackbox *) module MCU_AHB_HSIZE0    (output DIN); endmodule
(* blackbox *) module MCU_AHB_HSIZE1    (output DIN); endmodule
(* blackbox *) module MCU_AHB_HSIZE2    (output DIN); endmodule
(* blackbox *) module MCU_AHB_HBURST0   (output DIN); endmodule
(* blackbox *) module MCU_AHB_HBURST1   (output DIN); endmodule
(* blackbox *) module MCU_AHB_HBURST2   (output DIN); endmodule
(* blackbox *) module MCU_AHB_HREADYOUT (input DOUT); endmodule
(* blackbox *) module MCU_AHB_HRESP     (input DOUT); endmodule

module GENERIC_IOB #(
	parameter INPUT_USED = 1'b0,
	parameter OUTPUT_USED = 1'b0,
	parameter ENABLE_USED = 1'b0
) (
	inout PAD,
	input I, EN,
	output O
);
	generate if (OUTPUT_USED && ENABLE_USED)
		assign PAD = EN ? I : 1'bz;
	else if (OUTPUT_USED)
		assign PAD = I;
	endgenerate

	generate if (INPUT_USED)
		assign O = PAD;
	endgenerate
endmodule

// AGRV2K dual-port 9-Kbit block RAM, the map target for inferred memories (memory_libmap ->
// ag32_brams.txt -> ag32_brams_map.v). x18 = 512 words x 18 bits; INIT_VAL word i = INIT_VAL[i*18 +: 18].
// Each port has its own address/data/control/clock pins. bitgen (bram_emit) + the arch bel carry the
// placed primitive. AsyncReset0 is a routed input distinct from the PORTA_RSTIN/RSTOUT configuration
// gates; the vendor-positive same-Port-A write oracle proves the BufMUX19->TileAsyncMUX00 route.
// Unsupported stall modes remain deliberately absent from this open interface.
(* blackbox *)
module ALTA_BRAM9K #(parameter [9215:0] INIT_VAL = 0,
                     parameter [4:0] PORTA_WIDTH = 0, parameter [4:0] PORTB_WIDTH = 0,
                     parameter [1:0] CLKMODE = 0,
                     parameter PORTA_CLKIN_EN = 0, parameter PORTA_CLKOUT_EN = 0,
                     parameter PORTA_RSTIN_EN = 0, parameter PORTA_RSTOUT_EN = 0,
                     parameter PORTB_CLKIN_EN = 0, parameter PORTB_CLKOUT_EN = 0,
                     parameter PORTB_RSTIN_EN = 0, parameter PORTB_RSTOUT_EN = 0,
                     // Experimental mode fields. Declared so an instantiation that sets them
                     // survives synthesis and reaches bitgen, where bram_emit.EXPERIMENTAL_FIELDS
                     // REFUSES them unless AGRV2K_BRAM_EXPERIMENTAL_CONFIG is set. Declaring
                     // them here admits nothing: default 0 is byte-identical, and a non-zero
                     // value still fails closed at bitgen without the flag.
                     parameter PORTA_OUTREG = 0, parameter PORTB_OUTREG = 0,
                     parameter PORTA_WRITETHRU = 0, parameter PORTB_WRITETHRU = 0,
                     // The remaining bram_emit.EXPERIMENTAL_FIELDS (2026-09-25).  Without these
                     // declarations a direct instantiation that sets PACKEDMODE (the vendor's
                     // x36 packing, board-proven on the vendor side as bmd_packed18_c00) died in
                     // yosys with an unknown-parameter error before bitgen could even refuse it.
                     parameter PACKEDMODE = 0, parameter [1:0] DLYTIME = 0,
                     parameter [1:0] RSEN_DLY = 0) (
	input [12:0] AddressA, input [17:0] DataInA, output [17:0] DataOutA,
	input WeA, input ReA, input [1:0] ByteEnA,
	input [12:0] AddressB, input [17:0] DataInB, output [17:0] DataOutB,
	input WeB, input ReB, input [1:0] ByteEnB,
	input Clk0, input Clk1, input ClkEn0, input ClkEn1,
	input AsyncReset0,
	// Vendor-primitive ports the open packer does not model. Accepted so the
	// board-proven BRAM oracles (which tie them to constants) synthesize; the
	// packer ignores them, which is only correct when they are tied inactive.
	input AsyncReset1, input AddressStallA, input AddressStallB);
endmodule

// Experimental bounded Q32 PIN21 -> buffer 0 source, explicitly opt-in.
(* blackbox *) module AG32_PIN_CLKBUF0 (input I, input ENA, output CLK); endmodule

// Second external input, paired with AG32_PIN_CLKBUF0 for ag32_split18.
(* blackbox *) module AG32_PIN_CLKBUF1 (input I, output CLK); endmodule
