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
// Square wave on one pin. HZ is the output frequency.
module weird_blink #(
  parameter CLOCK_HZ = 10000000,
  parameter HZ = 1
) (
  input wire clk,
  output wire out
);
  localparam HALF = CLOCK_HZ / (2 * HZ);
  reg [23:0] count = 24'd0;
  reg level = 1'b0;
  always @(posedge clk) begin
    if (count == HALF - 1) begin
      count <= 24'd0;
      level <= ~level;
    end else begin
      count <= count + 24'd1;
    end
  end
  assign out = level;
endmodule
// Size test. Registers 0-11: xorshift32 lanes (write seeds, read state).
// Register 16 write: step every lane once. Register 17: CRC-32 of words written
// (read the running value), one bit per clock; register 21 reads 1 while busy.
// Register 18 write: reset the CRC. Register 19 reads the sum of all lanes;
// register 20 the step count.
module mix (
  input wire clk,
  input wire bus_we,
  input wire [4:0] bus_addr,
  input wire [31:0] bus_wdata,
  output reg [31:0] bus_rdata
);
  localparam N = 12;
  wire [31:0] lane [0:N-1];
  wire [31:0] selected_lane [0:N];
  assign selected_lane[0] = 0;
  reg [31:0] crc = 32'hffffffff;
  reg [31:0] steps = 0;
  reg [5:0] left = 0;
  integer k;
  function [31:0] xs;
    input [31:0] x;
    reg [31:0] a, b;
    begin
      a = x ^ (x << 13);
      b = a ^ (a >> 17);
      xs = b ^ (b << 5);
    end
  endfunction
  reg [31:0] sum;
  integer s;
  always @* begin
    sum = 0;
    for (s = 0; s < N; s = s + 1) sum = sum + lane[s];
  end
  genvar g;
  generate for (g = 0; g < N; g = g + 1) begin: lanes
    reg [31:0] state = g + 1;
    assign lane[g] = state;
    assign selected_lane[g+1] = selected_lane[g] | ({32{bus_addr == g}} & state);
    always @(posedge clk) begin
      if (bus_we) begin
        if (bus_addr == 5'd16) state <= xs(state);
        else if (bus_addr == g) state <= bus_wdata;
      end
    end
  end endgenerate
  always @(posedge clk) begin
    if (left != 0) begin
      crc <= crc[0] ? (crc >> 1) ^ 32'hedb88320 : crc >> 1;
      left <= left - 1;
    end
    if (bus_we) begin
      if (bus_addr == 5'd16) begin
        steps <= steps + 1;
      end
      if (bus_addr == 5'd17) begin
        crc <= crc ^ bus_wdata;
        left <= 6'd32;
      end
      if (bus_addr == 5'd18) crc <= 32'hffffffff;
    end
  end
  always @(*) begin
    case (bus_addr)
      5'd17: bus_rdata = crc;
      5'd19: bus_rdata = sum;
      5'd20: bus_rdata = steps;
      5'd21: bus_rdata = {31'd0, left != 0};
      default: bus_rdata = selected_lane[N];
    endcase
  end
endmodule
// AG32 External AHB port binding, from AGaMEMnon (agamemnon/rtl/mcu_ahb_port.v).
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
  output wire console_tx,
  output wire led_out
);
  wire clk, hresetn, hready, hwrite, hreadyout, hresp;
  wire [1:0] htrans;
  wire [2:0] hsize, hburst;
  wire [31:0] haddr, hwdata, hrdata;
  // Other bus masters' transfers (the master port, DMA) also show on these
  // lanes: take only those in the fabric's window, 0x6000_0000.
  wire bus_sel = htrans[1] & !haddr[31] & haddr[30] & haddr[29];
  (* keep *) LUT #(.K(4), .INIT(16'hffff)) bus_ready(.I(4'b0000), .Q(hreadyout));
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
    (* keep, agrv2k_bus_buffer = 1 *) LUT #(.K(4), .INIT(16'haaaa)) buffer(.I({3'b000, hwdata[bus_bit]}), .Q(wdata[bus_bit]));
  end endgenerate
  reg bus_write = 1'b0;
  reg [2:0] bus_core = 3'd0;
  reg [5:0] bus_addr = 6'd0;
  always @(posedge clk) begin
    bus_write <= hready & bus_sel & hwrite;
    if (hready & bus_sel) begin
      bus_core <= haddr[10:8];
      bus_addr <= haddr[7:2];
    end
  end
  wire [31:0] rdata_mix;
  assign hrdata = bus_core == 3'd0 ? rdata_mix : 32'd0;
  wire in_console_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_console_rx(.I({3'b000, console_rx}), .Q(in_console_rx));
  weird_uart0 #(.USED(5)) core_console(.clk(clk), .rx(in_console_rx), .tx(console_tx));
  weird_blink #(.CLOCK_HZ(10000000)) core_led(.clk(clk), .out(led_out));
  mix core_mix(.clk(clk), .bus_we(bus_write & (bus_core == 3'd0)), .bus_addr(bus_addr[4:0]), .bus_wdata(wdata), .bus_rdata(rdata_mix));
endmodule
