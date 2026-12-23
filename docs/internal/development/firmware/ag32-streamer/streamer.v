// Streams words from memory to one fixed address through the processor's AHB
// slave port. Registers: 0 source address, 1 destination address, 2 word count
// (writing it starts), 3 words done, bit 31 set while busy, bit 30 on a bus
// error. Configure source and destination while idle, then write word count.
module streamer (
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
  reg [31:0] source = 0, destination = 0, count = 0, word = 0;
  reg [13:0] done = 0;
  reg [31:0] address = 0, next_address = 0;
  reg carry8 = 0, carry16 = 0, carry24 = 0;
  reg error = 1'b0;
  always @(posedge clk) begin
    carry8 <= &address[7:2];
    carry16 <= &address[15:2];
    carry24 <= &address[23:2];
    next_address[7:0] <= address[7:0] + 8'd4;
    next_address[15:8] <= address[15:8] + carry8;
    next_address[23:16] <= address[23:16] + carry16;
    next_address[31:24] <= address[31:24] + carry24;
    if (bus_we && bus_addr == 2'd0) source <= bus_wdata;
    if (bus_we && bus_addr == 2'd1) destination <= bus_wdata;
    if (bus_we && bus_addr == 2'd2) begin
      count <= bus_wdata;
      address <= source;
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
          address <= next_address;
          state <= done + 1'b1 == count[13:0] ? IDLE : READ;
        end
        default: state <= IDLE;
      endcase
    end
  end
  assign m_htrans = state == READ || state == WRITE ? 2'b10 : 2'b00;
  assign m_haddr = state == WRITE ? destination : address;
  assign m_hwrite = state == WRITE;
  assign m_hsize = 3'd2;
  assign m_hburst = 3'd0;
  assign m_hwdata = word;
  assign bus_rdata = bus_addr == 2'd3 ? {state != IDLE, error, 16'd0, done} : 32'd0;
endmodule
