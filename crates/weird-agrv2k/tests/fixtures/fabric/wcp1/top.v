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
// Copies words through the processor's AHB slave port: registers 0 source,
// 1 destination, 2 word count (writing it starts), 3 status: bit 31 busy,
// bit 30 a bus error, bits 0-13 words done.
module copier (
  input wire clk,
  input wire bus_we,
  input wire [1:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  output wire [31:0] m_haddr,
  output wire [1:0] m_htrans,
  output wire m_hwrite,
  output wire [2:0] m_hsize,
  output wire [2:0] m_hburst,
  output wire [31:0] m_hwdata,
  input wire [31:0] m_hrdata,
  input wire m_hready,
  input wire m_hresp
);
  localparam IDLE = 3'd0, READ = 3'd1, READ_DATA = 3'd2, WRITE = 3'd3, WRITE_DATA = 3'd4;
  reg [2:0] state = IDLE;
  reg [31:0] source = 0, destination = 0, count = 0, word = 0, from = 0, to = 0;
  reg [13:0] done = 0;
  reg error = 1'b0;
  always @(posedge clk) begin
    if (bus_we && bus_addr == 2'd0) source <= bus_wdata;
    if (bus_we && bus_addr == 2'd1) destination <= bus_wdata;
    if (bus_we && bus_addr == 2'd2) begin
      count <= bus_wdata;
      from <= source;
      to <= destination;
      done <= 0;
      error <= 1'b0;
      state <= bus_wdata == 32'd0 ? IDLE : READ;
    end else if (m_hready) begin
      if (m_hresp) error <= 1'b1;
      case (state)
        READ: state <= READ_DATA;
        READ_DATA: begin word <= m_hrdata; state <= WRITE; end
        WRITE: state <= WRITE_DATA;
        WRITE_DATA: begin
          done <= done + 1'b1;
          from <= from + 32'd4;
          to <= to + 32'd4;
          state <= done + 1'b1 == count[13:0] ? IDLE : READ;
        end
        default: state <= IDLE;
      endcase
    end
  end
  assign m_htrans = state == READ || state == WRITE ? 2'b10 : 2'b00;
  assign m_haddr = state == WRITE ? to : from;
  assign m_hwrite = state == WRITE;
  assign m_hsize = 3'd2;
  assign m_hburst = 3'd0;
  assign m_hwdata = word;
  assign bus_rdata = bus_addr == 2'd3 ? {state != IDLE, error, 16'd0, done} : 32'd0;
endmodule
// The cores' side of the bus-master port when the master core runs on the
// slower clock. It takes the core's address at the end of an address phase
// and its write data a clock later, toggles `req`, and holds the request on
// the port until `ack` follows; then it answers the core.
module weird_master_cdc (
  input wire clk,
  input wire [31:0] c_haddr,
  input wire [1:0] c_htrans,
  input wire c_hwrite,
  input wire [2:0] c_hsize,
  input wire [31:0] c_hwdata,
  output reg [31:0] c_hrdata = 32'd0,
  output reg c_hready = 1'b1,
  output reg c_hresp = 1'b0,
  output reg req = 1'b0,
  input wire ack,
  output reg [31:0] haddr = 32'd0,
  output reg hwrite = 1'b0,
  output reg [2:0] hsize = 3'd0,
  output reg [31:0] hwdata = 32'd0,
  input wire [31:0] rdata,
  input wire err
);
  reg ack_s1 = 1'b0, ack_s2 = 1'b0, take = 1'b0, wait_ack = 1'b0, error_cycle = 1'b0;
  always @(posedge clk) begin
    ack_s1 <= ack;
    ack_s2 <= ack_s1;
    if (c_hready & c_htrans[1]) begin
      haddr <= c_haddr;
      hwrite <= c_hwrite;
      hsize <= c_hsize;
      take <= 1'b1;
      c_hready <= 1'b0;
      c_hresp <= 1'b0;
    end else if (take) begin
      hwdata <= c_hwdata;
      take <= 1'b0;
      wait_ack <= 1'b1;
      req <= !ack_s2;
    end else if (wait_ack & (ack_s2 == req)) begin
      c_hrdata <= rdata;
      if (err & !error_cycle) begin
        c_hresp <= 1'b1;
        error_cycle <= 1'b1;
      end else begin
        c_hready <= 1'b1;
        wait_ack <= 1'b0;
        error_cycle <= 1'b0;
      end
    end else if (c_hready) begin
      c_hresp <= 1'b0;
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
  reg bus_write = 1'b0;
  reg [2:0] bus_core = 3'd0;
  reg [5:0] bus_addr = 6'd0;
  reg bus_writing = 1'b0;
  reg bus_step = 1'b0;
  assign bus_ready_wait = bus_wait;
  reg [31:0] bus_rdata = 32'd0;
  wire [31:0] bus_mux;
  always @(posedge clk) begin
    bus_done <= 1'b0;
    bus_step <= 1'b0;
    bus_write <= bus_step & bus_writing;
    if (bus_step) bus_rdata <= bus_mux;
    if (bus_start) begin
      bus_core <= q_core;
      bus_addr <= q_addr;
      bus_writing <= q_write;
      bus_wait <= 1'b1;
      bus_step <= 1'b1;
    end else if (bus_wait & !bus_step) begin
      bus_wait <= 1'b0;
      bus_done <= 1'b1;
    end
  end
  assign hrdata = bus_rdata;
  wire [31:0] rdata_copy;
  assign bus_mux = bus_core == 3'd0 ? rdata_copy : 32'd0;
  wire in_console_rx;
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_console_rx(.I({3'b000, console_rx}), .Q(in_console_rx));
  // The processor's AHB slave port, mastered by one core. Select stays on;
  // HREADY follows the port's own HREADYOUT, as on an AHB-lite bus with one slave.
  wire [31:0] m_haddr, m_hwdata, m_hrdata;
  wire [1:0] m_htrans;
  wire [2:0] m_hsize, m_hburst;
  wire m_hwrite, m_hready, m_hresp, master_select, master_ready;
  (* keep *) LUT #(.K(4), .INIT(16'hffff)) master_select_one(.I(4'b0000), .Q(master_select));
  MCU_SLAVE_AHB_HSEL master_hsel(.DOUT(master_select));
  MCU_SLAVE_AHB_HREADYOUT master_hreadyout(.DIN(m_hready));
  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) master_ready_buffer(.I({3'b000, m_hready}), .Q(master_ready));
  MCU_SLAVE_AHB_HREADY master_hready(.DOUT(master_ready));
  MCU_SLAVE_AHB_HRESP master_hresp(.DIN(m_hresp));
  MCU_SLAVE_AHB_HWRITE master_hwrite(.DOUT(m_hwrite));
  MCU_SLAVE_AHB_HTRANS0 master_htrans0(.DOUT(m_htrans[0]));
  MCU_SLAVE_AHB_HTRANS1 master_htrans1(.DOUT(m_htrans[1]));
  MCU_SLAVE_AHB_HSIZE0 master_hsize0(.DOUT(m_hsize[0]));
  MCU_SLAVE_AHB_HSIZE1 master_hsize1(.DOUT(m_hsize[1]));
  MCU_SLAVE_AHB_HSIZE2 master_hsize2(.DOUT(m_hsize[2]));
  MCU_SLAVE_AHB_HBURST0 master_hburst0(.DOUT(m_hburst[0]));
  MCU_SLAVE_AHB_HBURST1 master_hburst1(.DOUT(m_hburst[1]));
  MCU_SLAVE_AHB_HBURST2 master_hburst2(.DOUT(m_hburst[2]));
  MCU_SLAVE_AHB_HADDR0 master_haddr0(.DOUT(m_haddr[0]));
  MCU_SLAVE_AHB_HADDR1 master_haddr1(.DOUT(m_haddr[1]));
  MCU_SLAVE_AHB_HADDR2 master_haddr2(.DOUT(m_haddr[2]));
  MCU_SLAVE_AHB_HADDR3 master_haddr3(.DOUT(m_haddr[3]));
  MCU_SLAVE_AHB_HADDR4 master_haddr4(.DOUT(m_haddr[4]));
  MCU_SLAVE_AHB_HADDR5 master_haddr5(.DOUT(m_haddr[5]));
  MCU_SLAVE_AHB_HADDR6 master_haddr6(.DOUT(m_haddr[6]));
  MCU_SLAVE_AHB_HADDR7 master_haddr7(.DOUT(m_haddr[7]));
  MCU_SLAVE_AHB_HADDR8 master_haddr8(.DOUT(m_haddr[8]));
  MCU_SLAVE_AHB_HADDR9 master_haddr9(.DOUT(m_haddr[9]));
  MCU_SLAVE_AHB_HADDR10 master_haddr10(.DOUT(m_haddr[10]));
  MCU_SLAVE_AHB_HADDR11 master_haddr11(.DOUT(m_haddr[11]));
  MCU_SLAVE_AHB_HADDR12 master_haddr12(.DOUT(m_haddr[12]));
  MCU_SLAVE_AHB_HADDR13 master_haddr13(.DOUT(m_haddr[13]));
  MCU_SLAVE_AHB_HADDR14 master_haddr14(.DOUT(m_haddr[14]));
  MCU_SLAVE_AHB_HADDR15 master_haddr15(.DOUT(m_haddr[15]));
  MCU_SLAVE_AHB_HADDR16 master_haddr16(.DOUT(m_haddr[16]));
  MCU_SLAVE_AHB_HADDR17 master_haddr17(.DOUT(m_haddr[17]));
  MCU_SLAVE_AHB_HADDR18 master_haddr18(.DOUT(m_haddr[18]));
  MCU_SLAVE_AHB_HADDR19 master_haddr19(.DOUT(m_haddr[19]));
  MCU_SLAVE_AHB_HADDR20 master_haddr20(.DOUT(m_haddr[20]));
  MCU_SLAVE_AHB_HADDR21 master_haddr21(.DOUT(m_haddr[21]));
  MCU_SLAVE_AHB_HADDR22 master_haddr22(.DOUT(m_haddr[22]));
  MCU_SLAVE_AHB_HADDR23 master_haddr23(.DOUT(m_haddr[23]));
  MCU_SLAVE_AHB_HADDR24 master_haddr24(.DOUT(m_haddr[24]));
  MCU_SLAVE_AHB_HADDR25 master_haddr25(.DOUT(m_haddr[25]));
  MCU_SLAVE_AHB_HADDR26 master_haddr26(.DOUT(m_haddr[26]));
  MCU_SLAVE_AHB_HADDR27 master_haddr27(.DOUT(m_haddr[27]));
  MCU_SLAVE_AHB_HADDR28 master_haddr28(.DOUT(m_haddr[28]));
  MCU_SLAVE_AHB_HADDR29 master_haddr29(.DOUT(m_haddr[29]));
  MCU_SLAVE_AHB_HADDR30 master_haddr30(.DOUT(m_haddr[30]));
  MCU_SLAVE_AHB_HADDR31 master_haddr31(.DOUT(m_haddr[31]));
  MCU_SLAVE_AHB_HWDATA0 master_hwdata0(.DOUT(m_hwdata[0]));
  MCU_SLAVE_AHB_HWDATA1 master_hwdata1(.DOUT(m_hwdata[1]));
  MCU_SLAVE_AHB_HWDATA2 master_hwdata2(.DOUT(m_hwdata[2]));
  MCU_SLAVE_AHB_HWDATA3 master_hwdata3(.DOUT(m_hwdata[3]));
  MCU_SLAVE_AHB_HWDATA4 master_hwdata4(.DOUT(m_hwdata[4]));
  MCU_SLAVE_AHB_HWDATA5 master_hwdata5(.DOUT(m_hwdata[5]));
  MCU_SLAVE_AHB_HWDATA6 master_hwdata6(.DOUT(m_hwdata[6]));
  MCU_SLAVE_AHB_HWDATA7 master_hwdata7(.DOUT(m_hwdata[7]));
  MCU_SLAVE_AHB_HWDATA8 master_hwdata8(.DOUT(m_hwdata[8]));
  MCU_SLAVE_AHB_HWDATA9 master_hwdata9(.DOUT(m_hwdata[9]));
  MCU_SLAVE_AHB_HWDATA10 master_hwdata10(.DOUT(m_hwdata[10]));
  MCU_SLAVE_AHB_HWDATA11 master_hwdata11(.DOUT(m_hwdata[11]));
  MCU_SLAVE_AHB_HWDATA12 master_hwdata12(.DOUT(m_hwdata[12]));
  MCU_SLAVE_AHB_HWDATA13 master_hwdata13(.DOUT(m_hwdata[13]));
  MCU_SLAVE_AHB_HWDATA14 master_hwdata14(.DOUT(m_hwdata[14]));
  MCU_SLAVE_AHB_HWDATA15 master_hwdata15(.DOUT(m_hwdata[15]));
  MCU_SLAVE_AHB_HWDATA16 master_hwdata16(.DOUT(m_hwdata[16]));
  MCU_SLAVE_AHB_HWDATA17 master_hwdata17(.DOUT(m_hwdata[17]));
  MCU_SLAVE_AHB_HWDATA18 master_hwdata18(.DOUT(m_hwdata[18]));
  MCU_SLAVE_AHB_HWDATA19 master_hwdata19(.DOUT(m_hwdata[19]));
  MCU_SLAVE_AHB_HWDATA20 master_hwdata20(.DOUT(m_hwdata[20]));
  MCU_SLAVE_AHB_HWDATA21 master_hwdata21(.DOUT(m_hwdata[21]));
  MCU_SLAVE_AHB_HWDATA22 master_hwdata22(.DOUT(m_hwdata[22]));
  MCU_SLAVE_AHB_HWDATA23 master_hwdata23(.DOUT(m_hwdata[23]));
  MCU_SLAVE_AHB_HWDATA24 master_hwdata24(.DOUT(m_hwdata[24]));
  MCU_SLAVE_AHB_HWDATA25 master_hwdata25(.DOUT(m_hwdata[25]));
  MCU_SLAVE_AHB_HWDATA26 master_hwdata26(.DOUT(m_hwdata[26]));
  MCU_SLAVE_AHB_HWDATA27 master_hwdata27(.DOUT(m_hwdata[27]));
  MCU_SLAVE_AHB_HWDATA28 master_hwdata28(.DOUT(m_hwdata[28]));
  MCU_SLAVE_AHB_HWDATA29 master_hwdata29(.DOUT(m_hwdata[29]));
  MCU_SLAVE_AHB_HWDATA30 master_hwdata30(.DOUT(m_hwdata[30]));
  MCU_SLAVE_AHB_HWDATA31 master_hwdata31(.DOUT(m_hwdata[31]));
  MCU_SLAVE_AHB_HRDATA0 master_hrdata0(.DIN(m_hrdata[0]));
  MCU_SLAVE_AHB_HRDATA1 master_hrdata1(.DIN(m_hrdata[1]));
  MCU_SLAVE_AHB_HRDATA2 master_hrdata2(.DIN(m_hrdata[2]));
  MCU_SLAVE_AHB_HRDATA3 master_hrdata3(.DIN(m_hrdata[3]));
  MCU_SLAVE_AHB_HRDATA4 master_hrdata4(.DIN(m_hrdata[4]));
  MCU_SLAVE_AHB_HRDATA5 master_hrdata5(.DIN(m_hrdata[5]));
  MCU_SLAVE_AHB_HRDATA6 master_hrdata6(.DIN(m_hrdata[6]));
  MCU_SLAVE_AHB_HRDATA7 master_hrdata7(.DIN(m_hrdata[7]));
  MCU_SLAVE_AHB_HRDATA8 master_hrdata8(.DIN(m_hrdata[8]));
  MCU_SLAVE_AHB_HRDATA9 master_hrdata9(.DIN(m_hrdata[9]));
  MCU_SLAVE_AHB_HRDATA10 master_hrdata10(.DIN(m_hrdata[10]));
  MCU_SLAVE_AHB_HRDATA11 master_hrdata11(.DIN(m_hrdata[11]));
  MCU_SLAVE_AHB_HRDATA12 master_hrdata12(.DIN(m_hrdata[12]));
  MCU_SLAVE_AHB_HRDATA13 master_hrdata13(.DIN(m_hrdata[13]));
  MCU_SLAVE_AHB_HRDATA14 master_hrdata14(.DIN(m_hrdata[14]));
  MCU_SLAVE_AHB_HRDATA15 master_hrdata15(.DIN(m_hrdata[15]));
  MCU_SLAVE_AHB_HRDATA16 master_hrdata16(.DIN(m_hrdata[16]));
  MCU_SLAVE_AHB_HRDATA17 master_hrdata17(.DIN(m_hrdata[17]));
  MCU_SLAVE_AHB_HRDATA18 master_hrdata18(.DIN(m_hrdata[18]));
  MCU_SLAVE_AHB_HRDATA19 master_hrdata19(.DIN(m_hrdata[19]));
  MCU_SLAVE_AHB_HRDATA20 master_hrdata20(.DIN(m_hrdata[20]));
  MCU_SLAVE_AHB_HRDATA21 master_hrdata21(.DIN(m_hrdata[21]));
  MCU_SLAVE_AHB_HRDATA22 master_hrdata22(.DIN(m_hrdata[22]));
  MCU_SLAVE_AHB_HRDATA23 master_hrdata23(.DIN(m_hrdata[23]));
  MCU_SLAVE_AHB_HRDATA24 master_hrdata24(.DIN(m_hrdata[24]));
  MCU_SLAVE_AHB_HRDATA25 master_hrdata25(.DIN(m_hrdata[25]));
  MCU_SLAVE_AHB_HRDATA26 master_hrdata26(.DIN(m_hrdata[26]));
  MCU_SLAVE_AHB_HRDATA27 master_hrdata27(.DIN(m_hrdata[27]));
  MCU_SLAVE_AHB_HRDATA28 master_hrdata28(.DIN(m_hrdata[28]));
  MCU_SLAVE_AHB_HRDATA29 master_hrdata29(.DIN(m_hrdata[29]));
  MCU_SLAVE_AHB_HRDATA30 master_hrdata30(.DIN(m_hrdata[30]));
  MCU_SLAVE_AHB_HRDATA31 master_hrdata31(.DIN(m_hrdata[31]));
  // The system-clock side of the bus-master port: on a new request it copies
  // the request the master core's side holds steady, runs one single transfer
  // on the processor's port, keeps the answer, and answers on `master_ack`.
  // The port's lanes go into registers every clock before any logic reads
  // them: their processor side is outside the timing analysis. The address
  // phase lasts one clock (the port is ready whenever it is idle), and the
  // first data clock is skipped, as its registered ready is the address
  // phase's.
  wire [31:0] mc_haddr, mc_hwdata, mc_hrdata, mq_haddr, mq_hwdata;
  wire [1:0] mc_htrans;
  wire [2:0] mc_hsize, mc_hburst, mq_hsize;
  wire mc_hwrite, mc_hready, mc_hresp, mq_hwrite, master_req;
  reg master_ack = 1'b0, mbr_req_s1 = 1'b0, mbr_req_s2 = 1'b0, mbr_idle = 1'b1, mbr_addr = 1'b0;
  reg mbr_err = 1'b0, mbr_hwrite = 1'b0, mbr_first = 1'b0, mbr_wait = 1'b0;
  reg mq_ready = 1'b0, mq_resp = 1'b0;
  reg [31:0] mq_rdata = 32'd0;
  reg [2:0] mbr_hsize = 3'd0;
  reg [31:0] mbr_haddr = 32'd0, mbr_hwdata = 32'd0, mbr_rdata = 32'd0;
  // Each lane goes through one LUT into its register, as a lane straight into
  // a register can reach few sites.
  wire [33:0] mbr_lane_in = {m_hready, m_hresp, m_hrdata};
  wire [33:0] mbr_lane;
  genvar mbr_bit;
  generate for (mbr_bit = 0; mbr_bit < 34; mbr_bit = mbr_bit + 1) begin : master_lane_buffer
    (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer(.I({3'b000, mbr_lane_in[mbr_bit]}), .Q(mbr_lane[mbr_bit]));
  end endgenerate
  wire mbr_start = mbr_idle & (mbr_req_s2 != master_ack) & mq_ready;
  wire mbr_done = mbr_wait & mq_ready;
  assign m_htrans = {mbr_addr, 1'b0};
  assign m_haddr = mbr_haddr;
  assign m_hwrite = mbr_hwrite;
  assign m_hsize = mbr_hsize;
  assign m_hburst = 3'd0;
  assign m_hwdata = mbr_hwdata;
  always @(posedge clk) begin
    mbr_req_s1 <= master_req;
    mbr_req_s2 <= mbr_req_s1;
    mq_ready <= mbr_lane[33];
    mq_resp <= mbr_lane[32];
    mq_rdata <= mbr_lane[31:0];
    // One-hot states, each step one gate: idle, address phase, the skipped
    // first data clock, then data clocks until the port is ready.
    mbr_idle <= mbr_idle & !mbr_start | mbr_done;
    mbr_addr <= mbr_start;
    mbr_first <= mbr_addr;
    mbr_wait <= mbr_first | mbr_wait & !mq_ready;
    // The registers load every clock their state lasts: the last load is the
    // one that counts, and the lane-fed ready drives no wide enable.
    if (mbr_idle) begin
      mbr_haddr <= mq_haddr;
      mbr_hwrite <= mq_hwrite;
      mbr_hsize <= mq_hsize;
      mbr_hwdata <= mq_hwdata;
    end
    if (mbr_wait) begin
      mbr_rdata <= mq_rdata;
      mbr_err <= mq_resp;
    end
    if (mbr_done)
      master_ack <= mbr_req_s2;
  end
  weird_master_cdc weird_master_cdc(
    .clk(clk), .c_haddr(mc_haddr), .c_htrans(mc_htrans), .c_hwrite(mc_hwrite),
    .c_hsize(mc_hsize), .c_hwdata(mc_hwdata), .c_hrdata(mc_hrdata), .c_hready(mc_hready),
    .c_hresp(mc_hresp), .req(master_req), .ack(master_ack), .haddr(mq_haddr),
    .hwrite(mq_hwrite), .hsize(mq_hsize), .hwdata(mq_hwdata), .rdata(mbr_rdata),
    .err(mbr_err));
  weird_uart0 #(.USED(5)) core_console(.clk(clk), .rx(in_console_rx), .tx(console_tx));
  copier core_copy(.clk(clk), .m_haddr(mc_haddr), .m_htrans(mc_htrans), .m_hwrite(mc_hwrite), .m_hsize(mc_hsize), .m_hburst(mc_hburst), .m_hwdata(mc_hwdata), .m_hrdata(mc_hrdata), .m_hready(mc_hready), .m_hresp(mc_hresp), .bus_we(bus_write & (bus_core == 3'd0)), .bus_addr(bus_addr[1:0]), .bus_wdata(wdata), .bus_rdata(rdata_copy));
endmodule
