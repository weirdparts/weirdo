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
