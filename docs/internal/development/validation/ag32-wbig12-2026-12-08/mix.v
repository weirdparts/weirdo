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
