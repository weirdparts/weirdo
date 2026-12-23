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
