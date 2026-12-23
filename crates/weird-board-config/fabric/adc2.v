// ADC2 of the chip, converting continuously. Registers:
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
module weird_adc2 (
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
  MCU_ADC2_ENB lane_enb(.DOUT(reset));
  MCU_ADC2_STOP lane_stop(.DOUT(reset));
  MCU_ADC2_SCLK lane_sclk(.DOUT(sclk));
  MCU_ADC2_INSEL0 lane_insel0(.DOUT(channel[0]));
  MCU_ADC2_INSEL1 lane_insel1(.DOUT(channel[1]));
  MCU_ADC2_INSEL2 lane_insel2(.DOUT(channel[2]));
  MCU_ADC2_INSEL3 lane_insel3(.DOUT(channel[3]));
  MCU_ADC2_INSEL4 lane_insel4(.DOUT(channel[4]));
  MCU_ADC2_DB0 lane_db0(.DIN(db[0]));
  MCU_ADC2_DB1 lane_db1(.DIN(db[1]));
  MCU_ADC2_DB2 lane_db2(.DIN(db[2]));
  MCU_ADC2_DB3 lane_db3(.DIN(db[3]));
  MCU_ADC2_DB4 lane_db4(.DIN(db[4]));
  MCU_ADC2_DB5 lane_db5(.DIN(db[5]));
  MCU_ADC2_DB6 lane_db6(.DIN(db[6]));
  MCU_ADC2_DB7 lane_db7(.DIN(db[7]));
  MCU_ADC2_DB8 lane_db8(.DIN(db[8]));
  MCU_ADC2_DB9 lane_db9(.DIN(db[9]));
  MCU_ADC2_DB10 lane_db10(.DIN(db[10]));
  MCU_ADC2_DB11 lane_db11(.DIN(db[11]));
  MCU_ADC2_EOC lane_eoc(.DIN(eoc));
  MCU_DMA_BREQ2 lane_request(.DOUT(request));
  MCU_DMA_CLR2 lane_clear(.DIN(clear));
  assign bus_rdata = bus_addr == 3'd0 ? {8'd0, divider, 3'd0, single, 6'd0, dma, enable}
                   : bus_addr == 3'd1 ? {3'd0, source, count, 4'd0, result}
                   : bus_addr == 3'd2 ? {27'd0, length}
                   : bus_addr[2] ? steps[bus_addr[1:0]]
                   : 32'd0;
endmodule
