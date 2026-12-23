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
