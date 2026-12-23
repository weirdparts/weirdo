// DAC0 of the chip, whose output is pin IO11. Registers: 0 the 10-bit value,
// 1 bit 0 enable, bit 1 output buffer, bit 2 stop. The converter's enables are
// active low, so they are kept inverted. The output is 0 V unless stop is
// driven low, so it is a register too.
module weird_dac0 (
  input wire clk,
  input wire bus_we,
  input wire [1:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata
);
  reg [9:0] value = 10'd0;
  reg enable_n = 1'b1;
  reg buffer_n = 1'b1;
  reg stop = 1'b0;
  always @(posedge clk) if (bus_we) case (bus_addr)
    2'd0: value <= bus_wdata[9:0];
    2'd1: {stop, buffer_n, enable_n} <= {bus_wdata[2], ~bus_wdata[1:0]};
    default: ;
  endcase
  MCU_DAC0_ENB lane_enb(.DOUT(enable_n));
  MCU_DAC0_BUFENB lane_bufenb(.DOUT(buffer_n));
  MCU_DAC0_STOP lane_stop(.DOUT(stop));
  MCU_DAC0_DIN0 lane_din0(.DOUT(value[0]));
  MCU_DAC0_DIN1 lane_din1(.DOUT(value[1]));
  MCU_DAC0_DIN2 lane_din2(.DOUT(value[2]));
  MCU_DAC0_DIN3 lane_din3(.DOUT(value[3]));
  MCU_DAC0_DIN4 lane_din4(.DOUT(value[4]));
  MCU_DAC0_DIN5 lane_din5(.DOUT(value[5]));
  MCU_DAC0_DIN6 lane_din6(.DOUT(value[6]));
  MCU_DAC0_DIN7 lane_din7(.DOUT(value[7]));
  MCU_DAC0_DIN8 lane_din8(.DOUT(value[8]));
  MCU_DAC0_DIN9 lane_din9(.DOUT(value[9]));
  assign bus_rdata = bus_addr == 2'd0 ? {22'd0, value}
                   : bus_addr == 2'd1 ? {29'd0, stop, ~buffer_n, ~enable_n}
                   : 32'd0;
endmodule
