// ADC0 of the chip, converting continuously. Registers:
// 0: bit 0 enable, bit 1 DMA request after each result, bits 8 to 12 the
//    input plus one (0 selects nothing), bits 16 to 23 the clock divider (the
//    converter's clock is clk / 2 / (divider + 1), and a conversion takes 13
//    of its cycles).
// 1: the last result in bits 0 to 11, a count of conversions in bits 16 to
//    23, and the input plus one it came from in bits 24 to 28, or 0 when a
//    register was written during the conversion.
// 2: how many entries of the sequence to step through, 0 to 16; 0 converts
//    only the input in register 0.
// 4 to 7: the sequence, an input plus one in each byte, entry 0 in the low
//    byte of register 4.
// The result is taken when end of conversion rises, a converter clock after
// the converter latched it. A single input is selected as soon as it is
// written; in a sequence the next input is selected on the fourth converter
// clock of a conversion, after the converter has sampled. Any register write
// holds the converter in reset until its next clock edge, as the vendor's
// controller does; switching inputs under a running converter can leave it
// ending conversions every clock. With DMA on, the
// request stays up until the controller clears it, and the converter waits
// near the end of a conversion while one is pending. The request drops when
// the controller's clear rises; the clear falls once the request has.
module weird_adc0 (
  input wire clk,
  input wire bus_we,
  input wire [2:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata
);
  reg enable = 1'b0;
  reg dma = 1'b0;
  reg [4:0] single = 5'd0;
  reg [7:0] divider = 8'd99;
  reg [4:0] length = 5'd0;
  reg [31:0] steps [0:3];
  initial begin
    steps[0] = 32'd0;
    steps[1] = 32'd0;
    steps[2] = 32'd0;
    steps[3] = 32'd0;
  end
  reg [3:0] index = 4'd0;
  reg [4:0] channel = 5'd0;
  reg [4:0] converting = 5'd0;
  reg [7:0] tick = 8'd0;
  reg sclk = 1'b0;
  reg [3:0] phase = 4'd0;
  reg [2:0] eoc_seen = 3'b111;
  reg [11:0] sample = 12'd0;
  reg [11:0] result = 12'd0;
  reg [4:0] source = 5'd0;
  reg [7:0] count = 8'd0;
  reg request = 1'b0;
  // The clear is the controller's, on the system clock: two registers
  // resynchronize it before its rising edge is taken.
  reg [2:0] clear_seen = 3'b000;
  reg written = 1'b1;
  reg restart = 1'b0;
  wire [11:0] db;
  wire eoc;
  wire clear;
  wire done = eoc_seen[2:1] == 2'b01;
  wire [31:0] word = steps[index[3:2]];
  wire [4:0] entry = index[1:0] == 2'd0 ? word[4:0]
                   : index[1:0] == 2'd1 ? word[12:8]
                   : index[1:0] == 2'd2 ? word[20:16]
                   : word[28:24];
  wire hold = request && phase >= 4'd10;
  wire rise = enable && !restart && !hold && !sclk && tick == divider;
  always @(posedge clk) begin
    if (bus_we && bus_addr == 3'd0)
      {divider, single, dma, enable} <= {bus_wdata[23:16], bus_wdata[12:8], bus_wdata[1:0]};
    if (bus_we && bus_addr == 3'd2)
      length <= bus_wdata[4:0] > 5'd16 ? 5'd16 : bus_wdata[4:0];
    if (bus_we && bus_addr[2])
      steps[bus_addr[1:0]] <= bus_wdata;
    if (bus_we)
      restart <= 1'b1;
    else if (tick == divider)
      restart <= 1'b0;
    if (!enable || restart) begin
      if (!enable || bus_we)
        tick <= 8'd0;
      else
        tick <= tick + 8'd1;
      sclk <= 1'b0;
    end else if (!hold) begin
      if (tick == divider) begin
        tick <= 8'd0;
        sclk <= ~sclk;
      end else
        tick <= tick + 8'd1;
    end
    eoc_seen <= {eoc_seen[1:0], eoc};
    sample <= db;
    if (!enable || restart)
      phase <= 4'd0;
    if (!enable) begin
      index <= 4'd0;
      channel <= length == 5'd0 ? single : 5'd0;
    end else begin
      if (done)
        phase <= 4'd0;
      else if (!restart && rise && phase != 4'd15)
        phase <= phase + 4'd1;
      if (rise && phase == 4'd4)
        converting <= channel;
      if (length == 5'd0)
        channel <= bus_we && bus_addr == 3'd0 ? bus_wdata[12:8] : single;
      else if (bus_we) begin
        index <= 4'd0;
        channel <= 5'd0;
      end else if (rise && phase == 4'd4) begin
        channel <= entry;
        index <= {1'b0, index} + 5'd1 >= length ? 4'd0 : index + 4'd1;
      end
    end
    if (done) begin
      result <= sample;
      source <= written ? 5'd0 : length == 5'd0 ? channel : converting;
      count <= count + 8'd1;
    end
    if (bus_we || !enable)
      written <= 1'b1;
    else if (done)
      written <= 1'b0;
    clear_seen <= {clear_seen[1:0], clear};
    if (!dma || clear_seen[2:1] == 2'b01)
      request <= 1'b0;
    else if (done)
      request <= 1'b1;
  end
  wire reset = ~enable | restart;
  MCU_ADC0_ENB lane_enb(.DOUT(reset));
  MCU_ADC0_STOP lane_stop(.DOUT(reset));
  MCU_ADC0_SCLK lane_sclk(.DOUT(sclk));
  MCU_ADC0_INSEL0 lane_insel0(.DOUT(channel[0]));
  MCU_ADC0_INSEL1 lane_insel1(.DOUT(channel[1]));
  MCU_ADC0_INSEL2 lane_insel2(.DOUT(channel[2]));
  MCU_ADC0_INSEL3 lane_insel3(.DOUT(channel[3]));
  MCU_ADC0_INSEL4 lane_insel4(.DOUT(channel[4]));
  MCU_ADC0_DB0 lane_db0(.DIN(db[0]));
  MCU_ADC0_DB1 lane_db1(.DIN(db[1]));
  MCU_ADC0_DB2 lane_db2(.DIN(db[2]));
  MCU_ADC0_DB3 lane_db3(.DIN(db[3]));
  MCU_ADC0_DB4 lane_db4(.DIN(db[4]));
  MCU_ADC0_DB5 lane_db5(.DIN(db[5]));
  MCU_ADC0_DB6 lane_db6(.DIN(db[6]));
  MCU_ADC0_DB7 lane_db7(.DIN(db[7]));
  MCU_ADC0_DB8 lane_db8(.DIN(db[8]));
  MCU_ADC0_DB9 lane_db9(.DIN(db[9]));
  MCU_ADC0_DB10 lane_db10(.DIN(db[10]));
  MCU_ADC0_DB11 lane_db11(.DIN(db[11]));
  MCU_ADC0_EOC lane_eoc(.DIN(eoc));
  MCU_DMA_BREQ0 lane_request(.DOUT(request));
  MCU_DMA_CLR0 lane_clear(.DIN(clear));
  assign bus_rdata = bus_addr == 3'd0 ? {8'd0, divider, 3'd0, single, 6'd0, dma, enable}
                   : bus_addr == 3'd1 ? {3'd0, source, count, 4'd0, result}
                   : bus_addr == 3'd2 ? {27'd0, length}
                   : bus_addr[2] ? steps[bus_addr[1:0]]
                   : 32'd0;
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
// DAC1 of the chip, whose output is pin IO12. Registers: 0 the 10-bit value,
// 1 bit 0 enable, bit 1 output buffer, bit 2 stop. The converter's enables are
// active low, so they are kept inverted. The output is 0 V unless stop is
// driven low, so it is a register too.
module weird_dac1 (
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
  MCU_DAC1_ENB lane_enb(.DOUT(enable_n));
  MCU_DAC1_BUFENB lane_bufenb(.DOUT(buffer_n));
  MCU_DAC1_STOP lane_stop(.DOUT(stop));
  MCU_DAC1_DIN0 lane_din0(.DOUT(value[0]));
  MCU_DAC1_DIN1 lane_din1(.DOUT(value[1]));
  MCU_DAC1_DIN2 lane_din2(.DOUT(value[2]));
  MCU_DAC1_DIN3 lane_din3(.DOUT(value[3]));
  MCU_DAC1_DIN4 lane_din4(.DOUT(value[4]));
  MCU_DAC1_DIN5 lane_din5(.DOUT(value[5]));
  MCU_DAC1_DIN6 lane_din6(.DOUT(value[6]));
  MCU_DAC1_DIN7 lane_din7(.DOUT(value[7]));
  MCU_DAC1_DIN8 lane_din8(.DOUT(value[8]));
  MCU_DAC1_DIN9 lane_din9(.DOUT(value[9]));
  assign bus_rdata = bus_addr == 2'd0 ? {22'd0, value}
                   : bus_addr == 2'd1 ? {29'd0, stop, ~buffer_n, ~enable_n}
                   : 32'd0;
endmodule
// The cores' side of the bus bridge when they run on the slower clock. The
// system-clock side sets `req` unlike `ack` when it takes a request and holds the
// request steady until `ack` matches it. Two registers resynchronize `req`; the
// address then moves next to the cores and the write strobe rises, the cores
// load the write and the read is registered a clock later, and `ack` takes
// `req`'s value. Each side sets its line from the other's, so a stray value
// at power-up costs one empty exchange.
module weird_bus_cdc (
  input wire clk,
  input wire req,
  input wire writing,
  input wire [2:0] core_in,
  input wire [5:0] addr_in,
  input wire [31:0] mux,
  output reg ack = 1'b0,
  output reg write = 1'b0,
  output reg [2:0] core = 3'd0,
  output reg [5:0] addr = 6'd0,
  output reg [31:0] rdata = 32'd0
);
  reg req_s1 = 1'b0, req_s2 = 1'b0, step = 1'b0;
  always @(posedge clk) begin
    req_s1 <= req;
    req_s2 <= req_s1;
    if (step) begin
      step <= 1'b0;
      write <= 1'b0;
      rdata <= mux;
      ack <= req_s2;
    end else if (req_s2 != ack) begin
      step <= 1'b1;
      write <= writing;
      core <= core_in;
      addr <= addr_in;
    end
  end
endmodule
// AG32 External AHB port binding, from AGaMEMnon (rtl/mcu_ahb_port.v).
// Copyright (c) 2026 Brian Benchoff, MIT License. The cell names are part of
// the binding: the open toolchain places several lanes by name.
module agrv2k_mcu_ahb_port (
  output wire        HCLK,
  output wire        HRESETn,
  output wire        HREADY,
  output wire [1:0]  HTRANS,
  output wire [2:0]  HSIZE,
  output wire [2:0]  HBURST,
  output wire        HWRITE,
  output wire [31:0] HADDR,
  output wire [31:0] HWDATA,
  input  wire        HREADYOUT,
  input  wire        HRESP,
  input  wire [31:0] HRDATA
);
  (* keep *) MCU_BUS_CLOCK mcu_bus_clock(.CLK(HCLK));
  (* keep *) MCU_RESETN mcu_resetn(.RESETN(HRESETn));
  (* keep *) MCU_AHB_HREADY mcu_hready(.DIN(HREADY));
  (* keep *) MCU_AHB_HTRANS0 mcu_htrans0(.DIN(HTRANS[0]));
  (* keep *) MCU_DIN mcu_htrans1(.DIN(HTRANS[1]));
  (* keep *) MCU_AHB_HSIZE0 mcu_hsize0(.DIN(HSIZE[0]));
  (* keep *) MCU_AHB_HSIZE1 mcu_hsize1(.DIN(HSIZE[1]));
  (* keep *) MCU_AHB_HSIZE2 mcu_hsize2(.DIN(HSIZE[2]));
  (* keep *) MCU_AHB_HBURST0 mcu_hburst0(.DIN(HBURST[0]));
  (* keep *) MCU_AHB_HBURST1 mcu_hburst1(.DIN(HBURST[1]));
  (* keep *) MCU_AHB_HBURST2 mcu_hburst2(.DIN(HBURST[2]));
  (* keep *) MCU_DIN mcu_hwrite(.DIN(HWRITE));

  (* keep *) MCU_DIN mcu_haddr0(.DIN(HADDR[0]));
  (* keep *) MCU_DIN mcu_haddr1(.DIN(HADDR[1]));
  (* keep *) MCU_DIN mcu_haddr2(.DIN(HADDR[2]));
  (* keep *) MCU_DIN mcu_haddr3(.DIN(HADDR[3]));
  (* keep *) MCU_DIN mcu_haddr4(.DIN(HADDR[4]));
  (* keep *) MCU_DIN mcu_haddr5(.DIN(HADDR[5]));
  (* keep *) MCU_DIN mcu_haddr6(.DIN(HADDR[6]));
  (* keep *) MCU_DIN mcu_haddr7(.DIN(HADDR[7]));
  (* keep *) MCU_DIN mcu_haddr8(.DIN(HADDR[8]));
  (* keep *) MCU_DIN mcu_haddr9(.DIN(HADDR[9]));
  (* keep *) MCU_DIN mcu_haddr10(.DIN(HADDR[10]));
  (* keep *) MCU_DIN mcu_haddr11(.DIN(HADDR[11]));
  (* keep *) MCU_DIN mcu_haddr12(.DIN(HADDR[12]));
  (* keep *) MCU_DIN mcu_haddr13(.DIN(HADDR[13]));
  (* keep *) MCU_DIN mcu_haddr14(.DIN(HADDR[14]));
  (* keep *) MCU_DIN mcu_haddr15(.DIN(HADDR[15]));
  (* keep *) MCU_DIN mcu_haddr16(.DIN(HADDR[16]));
  (* keep *) MCU_DIN mcu_haddr17(.DIN(HADDR[17]));
  (* keep *) MCU_DIN mcu_haddr18(.DIN(HADDR[18]));
  (* keep *) MCU_DIN mcu_haddr19(.DIN(HADDR[19]));
  (* keep *) MCU_DIN mcu_haddr20(.DIN(HADDR[20]));
  (* keep *) MCU_DIN mcu_haddr21(.DIN(HADDR[21]));
  (* keep *) MCU_DIN mcu_haddr22(.DIN(HADDR[22]));
  (* keep *) MCU_DIN mcu_haddr23(.DIN(HADDR[23]));
  (* keep *) MCU_DIN mcu_haddr24(.DIN(HADDR[24]));
  (* keep *) MCU_DIN mcu_haddr25(.DIN(HADDR[25]));
  (* keep *) MCU_DIN mcu_haddr26(.DIN(HADDR[26]));
  (* keep *) MCU_DIN mcu_haddr27(.DIN(HADDR[27]));
  (* keep *) MCU_DIN mcu_haddr28(.DIN(HADDR[28]));
  (* keep *) MCU_DIN mcu_haddr29(.DIN(HADDR[29]));
  (* keep *) MCU_DIN mcu_haddr30(.DIN(HADDR[30]));
  (* keep *) MCU_DIN mcu_haddr31(.DIN(HADDR[31]));

  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata0(.DIN(HWDATA[0]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata1(.DIN(HWDATA[1]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata2(.DIN(HWDATA[2]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata3(.DIN(HWDATA[3]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata4(.DIN(HWDATA[4]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata5(.DIN(HWDATA[5]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata6(.DIN(HWDATA[6]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata7(.DIN(HWDATA[7]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata8(.DIN(HWDATA[8]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata9(.DIN(HWDATA[9]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata10(.DIN(HWDATA[10]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata11(.DIN(HWDATA[11]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata12(.DIN(HWDATA[12]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata13(.DIN(HWDATA[13]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata14(.DIN(HWDATA[14]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata15(.DIN(HWDATA[15]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata16(.DIN(HWDATA[16]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata17(.DIN(HWDATA[17]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata18(.DIN(HWDATA[18]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata19(.DIN(HWDATA[19]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata20(.DIN(HWDATA[20]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata21(.DIN(HWDATA[21]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata22(.DIN(HWDATA[22]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata23(.DIN(HWDATA[23]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata24(.DIN(HWDATA[24]));
  (* keep,
     AGRV2K_MCU_ENDPOINT_INTERFACE="HWDATA",
     AGRV2K_MCU_ENDPOINT_LANE=25,
     AGRV2K_MCU_ENDPOINT_MODE="DIRECT_FABRIC_INPUT",
     AGRV2K_MCU_ENDPOINT_VERSION=1 *)
  (* agrv2k_lane_held *) MCU_DIN mcu_hwdata25(.DIN(HWDATA[25]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata26(.DIN(HWDATA[26]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata27(.DIN(HWDATA[27]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata28(.DIN(HWDATA[28]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata29(.DIN(HWDATA[29]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata30(.DIN(HWDATA[30]));
  (* keep, agrv2k_lane_held *) MCU_DIN mcu_hwdata31(.DIN(HWDATA[31]));

  (* keep *) MCU_AHB_HREADYOUT mcu_hreadyout(.DOUT(HREADYOUT));
  (* keep *) MCU_AHB_HRESP mcu_hresp(.DOUT(HRESP));
  (* keep *) MCU_DOUT mcu_h0(.DOUT(HRDATA[0]));
  (* keep *) MCU_DOUT mcu_h1(.DOUT(HRDATA[1]));
  (* keep *) MCU_DOUT mcu_h2(.DOUT(HRDATA[2]));
  (* keep *) MCU_DOUT mcu_h3(.DOUT(HRDATA[3]));
  (* keep *) MCU_DOUT mcu_h4(.DOUT(HRDATA[4]));
  (* keep *) MCU_DOUT mcu_h5(.DOUT(HRDATA[5]));
  (* keep *) MCU_DOUT mcu_h6(.DOUT(HRDATA[6]));
  (* keep *) MCU_DOUT mcu_h7(.DOUT(HRDATA[7]));
  (* keep *) MCU_DOUT mcu_h8(.DOUT(HRDATA[8]));
  (* keep *) MCU_DOUT mcu_h9(.DOUT(HRDATA[9]));
  (* keep *) MCU_DOUT mcu_h10(.DOUT(HRDATA[10]));
  (* keep *) MCU_DOUT mcu_h11(.DOUT(HRDATA[11]));
  (* keep *) MCU_DOUT mcu_h12(.DOUT(HRDATA[12]));
  (* keep *) MCU_DOUT mcu_h13(.DOUT(HRDATA[13]));
  (* keep *) MCU_DOUT mcu_h14(.DOUT(HRDATA[14]));
  (* keep *) MCU_DOUT mcu_h15(.DOUT(HRDATA[15]));
  (* keep *) MCU_DOUT mcu_h16(.DOUT(HRDATA[16]));
  (* keep *) MCU_DOUT mcu_h17(.DOUT(HRDATA[17]));
  (* keep *) MCU_DOUT mcu_h18(.DOUT(HRDATA[18]));
  (* keep *) MCU_DOUT mcu_h19(.DOUT(HRDATA[19]));
  (* keep *) MCU_DOUT mcu_h20(.DOUT(HRDATA[20]));
  (* keep *) MCU_DOUT mcu_h21(.DOUT(HRDATA[21]));
  (* keep *) MCU_DOUT mcu_h22(.DOUT(HRDATA[22]));
  (* keep *) MCU_DOUT mcu_h23(.DOUT(HRDATA[23]));
  (* keep *) MCU_DOUT mcu_h24(.DOUT(HRDATA[24]));
  (* keep *) MCU_DOUT mcu_h25(.DOUT(HRDATA[25]));
  (* keep *) MCU_DOUT mcu_h26(.DOUT(HRDATA[26]));
  (* keep *) MCU_DOUT mcu_h27(.DOUT(HRDATA[27]));
  (* keep *) MCU_DOUT mcu_h28(.DOUT(HRDATA[28]));
  (* keep *) MCU_DOUT mcu_h29(.DOUT(HRDATA[29]));
  (* keep *) MCU_DOUT mcu_h30(.DOUT(HRDATA[30]));
  (* keep *) MCU_DOUT mcu_h31(.DOUT(HRDATA[31]));
endmodule
(* top *) module top(
  input wire console_rx,
  output wire console_tx
);
  wire clk, hresetn, hready, hwrite, hreadyout, hresp;
  wire [1:0] htrans;
  wire [2:0] hsize, hburst;
  wire [31:0] haddr, hwdata, hrdata;
  // The lanes' processor side is outside the timing analysis, so the lanes
  // the request needs go into registers every clock through one gate each, and
  // the request is decided from the copies. The gates that decide it take only
  // lanes that enter the fabric side by side. HREADYOUT drops in
  // the request's first data clock from those registers, and rises again for
  // the clock the transfer ends. Other bus masters' transfers also show on
  // these lanes: take only the fabric's window, 0x6000_0000.
  reg bus_wait = 1'b0;
  reg bus_done = 1'b0;
  reg q_hi = 1'b0, q_go = 1'b0, q_write = 1'b0;
  reg [2:0] q_core = 3'd0;
  reg [5:0] q_addr = 6'd0;
  // Each lane goes through one LUT into its register, as a lane straight
  // into a register can reach few sites.
  wire [9:0] lane_in = {hwrite, haddr[10:2]};
  wire [9:0] lane_buf;
  genvar lane_bit;
  generate for (lane_bit = 0; lane_bit < 10; lane_bit = lane_bit + 1) begin : bus_lane_buffer
    (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer(.I({3'b000, lane_in[lane_bit]}), .Q(lane_buf[lane_bit]));
  end endgenerate
  always @(posedge clk) begin
    q_hi <= !haddr[31] & haddr[30] & haddr[29];
    // A request right behind one of ours is taken on the record that ours ended.
    q_go <= htrans[1] & (hready | bus_done);
    q_write <= lane_buf[9];
    q_core <= lane_buf[8:6];
    q_addr <= lane_buf[5:0];
  end
  wire bus_start = q_hi & q_go & !bus_wait;
  // HREADYOUT = !(bus_ready_wait | q_hi & q_go)
  wire bus_ready_wait;
  (* keep *) LUT #(.K(4), .INIT(16'h1515)) bus_ready(.I({1'b0, q_go, q_hi, bus_ready_wait}), .Q(hreadyout));
  (* keep *) LUT #(.K(4), .INIT(16'h0000)) bus_okay(.I(4'b0000), .Q(hresp));
  agrv2k_mcu_ahb_port bus_port(
    .HCLK(clk), .HRESETn(hresetn), .HREADY(hready), .HTRANS(htrans),
    .HSIZE(hsize), .HBURST(hburst), .HWRITE(hwrite), .HADDR(haddr),
    .HWDATA(hwdata), .HREADYOUT(hreadyout), .HRESP(hresp), .HRDATA(hrdata));
  // Each write-data lane enters the fabric through a short qualified corridor
  // and can reach few sites, so give it one consumer and fan out from there.
  wire [31:0] wdata;
  genvar bus_bit;
  generate for (bus_bit = 0; bus_bit < 32; bus_bit = bus_bit + 1) begin : bus_wdata_buffer
    (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer(.I({3'b000, hwdata[bus_bit]}), .Q(wdata[bus_bit]));
  end endgenerate
  wire bus_write;
  wire [2:0] bus_core;
  wire [5:0] bus_addr;
  wire [31:0] bus_rdata, bus_mux;
  wire bus_ack;
  reg bus_writing = 1'b0, bus_req = 1'b0, bus_ack_s1 = 1'b0, bus_ack_s2 = 1'b0;
  reg [2:0] bus_core_in = 3'd0;
  reg [5:0] bus_addr_in = 6'd0;
  wire bus_acked = bus_ack_s2 == bus_req;
  // HREADYOUT's copy of bus_wait, kept apart so it can sit by the lane while
  // bus_wait sits by the registers it enables.
  (* keep *) reg bus_wait_l = 1'b0;
  assign bus_ready_wait = bus_wait_l;
  always @(posedge clk) begin
    bus_ack_s1 <= bus_ack;
    bus_ack_s2 <= bus_ack_s1;
    bus_done <= bus_wait & bus_acked;
    bus_wait <= bus_start | bus_wait & !bus_acked;
    bus_wait_l <= q_hi & q_go & !bus_wait_l | bus_wait_l & !bus_acked;
    if (bus_start) begin
      bus_core_in <= q_core;
      bus_addr_in <= q_addr;
      bus_writing <= q_write;
      bus_req <= !bus_ack_s2;
    end
  end
  weird_bus_cdc weird_bus_cdc(.clk(clk), .req(bus_req), .writing(bus_writing), .core_in(bus_core_in),
    .addr_in(bus_addr_in), .mux(bus_mux), .ack(bus_ack), .write(bus_write), .core(bus_core),
    .addr(bus_addr), .rdata(bus_rdata));
  assign hrdata = bus_rdata;
  wire [31:0] rdata_adc;
  wire [31:0] rdata_dac0;
  wire [31:0] rdata_dac1;
  assign bus_mux = bus_core == 3'd0 ? rdata_adc : bus_core == 3'd1 ? rdata_dac0 : bus_core == 3'd2 ? rdata_dac1 : 32'd0;
  wire in_console_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_console_rx(.I({3'b000, console_rx}), .Q(in_console_rx));
  weird_adc0 core_adc(.clk(clk), .bus_we(bus_write & (bus_core == 3'd0)), .bus_addr(bus_addr[2:0]), .bus_wdata(wdata), .bus_rdata(rdata_adc));
  weird_uart0 #(.USED(5)) core_console(.clk(clk), .rx(in_console_rx), .tx(console_tx));
  weird_dac0 core_dac0(.clk(clk), .bus_we(bus_write & (bus_core == 3'd1)), .bus_addr(bus_addr[0:0]), .bus_wdata(wdata), .bus_rdata(rdata_dac0));
  weird_dac1 core_dac1(.clk(clk), .bus_we(bus_write & (bus_core == 3'd2)), .bus_addr(bus_addr[0:0]), .bus_wdata(wdata), .bus_rdata(rdata_dac1));
endmodule
