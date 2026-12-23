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
