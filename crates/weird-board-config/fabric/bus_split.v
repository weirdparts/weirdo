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
