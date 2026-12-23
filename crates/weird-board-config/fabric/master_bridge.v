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
