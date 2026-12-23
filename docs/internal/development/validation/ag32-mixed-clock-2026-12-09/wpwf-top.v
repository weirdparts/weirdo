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
// One PWM output, fast enough for the fabric's fastest clocks. Registers:
//   0 period in clock ticks, 1 high time in clock ticks (read back as written)
//   2 bit 0 enable; the output is low while disabled
//   3 period reload: bits 3:0 and 23:4 are period - 1 split, bit 24 whether
//     bits 23:4 are 0, bit 25 whether they are 1, bit 26 period is 1, bit 27
//     period is not 0 (every register starts at 0, a period of 0)
//   4 bits 19:0: bits 23:4 of period - 1, minus 1
//   5, 6 the same for the high time
// The driver computes 3 to 6. Writing any register starts a new period. A
// write is registered and applied on two clocks in a row (the bus holds it),
// so the registers it sets have two clocks to take it.
//
// Two counters run down, to the end of the period and to the end of the high
// time. Each is a 4-bit part that steps every clock and a 20-bit part that
// steps when the 4-bit part passes zero; the 20-bit part's next value and
// whether it is 1 are kept in registers that have two clocks to settle, and
// for the two clocks after a reload the driver's values stand in. Whether the
// next clock reloads or steps a counter is decided a clock early into
// registers, a copy for each counter, so those enables leave registers
// directly. So only a few gates sit between registers at the clock.
module weird_pwm (
  input wire clk,
  input wire bus_we,
  input wire [2:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  output wire out
);
  reg [23:0] period = 24'd0, high = 24'd0;
  reg enable = 1'b0;
  reg [27:0] p_load = 28'd0, h_load = 28'd0;
  reg [19:0] p_hi_less = 20'd0, h_hi_less = 20'd0;
  reg we = 1'b0, again = 1'b0;
  reg [2:0] addr = 3'd0;
  reg [27:0] wdata = 28'd0;
  wire take = we || again;
  reg restart = 1'b0;
  reg level = 1'b0;
  reg fresh = 1'b0;
  reg [3:0] lo = 4'd0, hl_lo = 4'd0;
  reg [19:0] hi = 20'd0, hl_hi = 20'd0;
  reg [19:0] hi_less = 20'd0, hl_hi_less = 20'd0;
  reg hi_one = 1'b0, hl_hi_one = 1'b0;
  reg hi_zero = 1'b0, hl_hi_zero = 1'b0;
  reg at_high = 1'b0;
  wire high_zero = !h_load[27];
  // wrap: this clock ends the period (or a write restarts it); one copy for
  // each counter and one for the output
  (* keep *) reg wrap = 1'b0;
  (* keep *) reg wrap_h = 1'b0;
  (* keep *) reg wrap_l = 1'b0;
  reg step = 1'b0, step_h = 1'b0, early = 1'b0;
  wire wrap_next = take || !p_load[27] || (wrap ? p_load[26] : hi_zero && lo == 4'd1);
  always @(posedge clk) begin
    we <= bus_we;
    again <= we;
    addr <= bus_addr;
    wdata <= bus_wdata[27:0];
    if (take) case (addr)
      3'd0: period <= wdata[23:0];
      3'd1: high <= wdata[23:0];
      3'd2: enable <= wdata[0];
      3'd3: p_load <= wdata;
      3'd4: p_hi_less <= wdata[19:0];
      3'd5: h_load <= wdata;
      3'd6: h_hi_less <= wdata[19:0];
      default: ;
    endcase
    restart <= take;
    fresh <= wrap;
    wrap <= wrap_next;
    wrap_h <= wrap_next;
    wrap_l <= wrap_next;
    early <= wrap || fresh;
    step <= !wrap_next && (wrap ? p_load[3:0] == 4'd0 : lo == 4'd1);
    step_h <= !wrap_next && (wrap ? h_load[3:0] == 4'd0 : hl_lo == 4'd1);
    hi_less <= hi - 20'd1;
    hi_one <= hi == 20'd1;
    hl_hi_less <= hl_hi - 20'd1;
    hl_hi_one <= hl_hi == 20'd1;
    if (wrap) begin
      {hi, lo} <= p_load[23:0];
      hi_zero <= p_load[24];
    end else begin
      lo <= lo - 4'd1;
      if (step) begin
        hi <= early ? p_hi_less : hi_less;
        hi_zero <= early ? p_load[25] : hi_one;
      end
    end
    if (wrap_h) begin
      {hl_hi, hl_lo} <= h_load[23:0];
      hl_hi_zero <= h_load[24];
    end else begin
      hl_lo <= hl_lo - 4'd1;
      if (step_h) begin
        hl_hi <= early ? h_hi_less : hl_hi_less;
        hl_hi_zero <= early ? h_load[25] : hl_hi_one;
      end
    end
    at_high <= wrap_h ? h_load[26] : hl_hi_zero && hl_lo == 4'd1;
    if (!enable)
      level <= 1'b0;
    else if (wrap_l)
      level <= !high_zero;
    else if (at_high)
      level <= 1'b0;
  end
  assign out = level;
  assign bus_rdata = bus_addr == 3'd0 ? {8'd0, period}
                   : bus_addr == 3'd1 ? {8'd0, high}
                   : bus_addr == 3'd2 ? {31'd0, enable}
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
  output wire tick_out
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
    (* keep, agrv2k_bus_buffer = 1 *) LUT #(.K(4), .INIT(16'haaaa)) buffer(.I({3'b000, hwdata[bus_bit]}), .Q(wdata[bus_bit]));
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
  wire [31:0] rdata_tick;
  assign bus_mux = bus_core == 3'd0 ? rdata_tick : 32'd0;
  wire in_console_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_console_rx(.I({3'b000, console_rx}), .Q(in_console_rx));
  weird_uart0 #(.USED(5)) core_console(.clk(clk), .rx(in_console_rx), .tx(console_tx));
  weird_pwm core_tick(.clk(clk), .bus_we(bus_write & (bus_core == 3'd0)), .bus_addr(bus_addr[2:0]), .bus_wdata(wdata), .bus_rdata(rdata_tick), .out(tick_out));
endmodule
