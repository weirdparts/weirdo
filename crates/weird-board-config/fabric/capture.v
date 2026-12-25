// Signal capture for the IDE: WIDTH bits, up to the 18 of one memory block,
// resynchronized and recorded into 512 samples, one every `divider` + 1
// clocks. Arming it records continuously. The trigger is the sample where the
// masked bits start to match, or the first one with an empty mask. `post` more
// samples follow it, so the samples before it fill the rest of the buffer.
// Registers: 0 write: bit 0 arm, else stop and keep the samples; read: bits
//            31:16 0xca97, bit 0 armed, bit 1 triggered, bit 2 done
//            1 write: trigger mask; read: KEY, which names the circuit
//            2 write: trigger value; read: WIDTH
//            3 bits 15:0 clocks per sample minus one, bits 24:16 `post`
//            4 write: read address; read: the sample there
//            5 read: bits 8:0 the next sample's address, bits 24:16 the
//            trigger's, bit 31 set once the buffer has wrapped
//            write: bits 4:0 the control that register 7 is about, which goes
//            back to the circuit unless bit 8 is set
//            6 write: the signals to record, one bit each, if the circuit has
//            more of them than fit; read: the controls that have a set value
//            7 write: set the control; read: what it is now
module weird_capture #(parameter WIDTH = 18, parameter KEY = 0) (
  input wire clk,
  input wire bus_we,
  input wire [2:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  output reg [31:0] chosen,
  output reg [4:0] control,
  output reg free, set,
  output reg [31:0] value_to_set,
  input wire [31:0] held, seen,
  input wire [WIDTH-1:0] probes
);
  (* ram_style = "block" *) reg [WIDTH-1:0] mem [0:511];
  reg [WIDTH-1:0] sync1 = 0, sync2 = 0, sample = 0, q = 0, mask = 0, value = 0;
  reg [8:0] waddr = 9'd0, raddr = 9'd0, taddr = 9'd0, left = 9'd0, post = 9'd256;
  reg [15:0] divider = 16'd0, tick = 16'd0;
  reg armed = 1'b0, triggered = 1'b0, done = 1'b0, wrapped = 1'b0;
  reg hit = 1'b0, before = 1'b1, any = 1'b1;
  wire recording = armed && !done;
  initial begin
    chosen = 32'd0;
    control = 5'd0;
    free = 1'b0;
    set = 1'b0;
    value_to_set = 32'd0;
  end
  // One address port: the write address while recording, else the reader's.
  wire [8:0] addr = recording ? waddr : raddr;
  wire store = recording && !bus_we && tick == 16'd0;
  always @(posedge clk) begin
    sync1 <= probes;
    sync2 <= sync1;
    sample <= sync2;
    hit <= ((sync2 ^ value) & mask) == 0;
    any <= mask == 0;
    q <= mem[addr];
    if (store) mem[addr] <= sample;
    free <= bus_we && bus_addr == 3'd5 && !bus_wdata[8];
    set <= bus_we && bus_addr == 3'd7;
    if (bus_we) begin
      case (bus_addr)
        3'd0: begin
          armed <= bus_wdata[0];
          if (bus_wdata[0]) begin
            triggered <= 1'b0;
            done <= 1'b0;
            wrapped <= 1'b0;
            before <= 1'b1;
            waddr <= 9'd0;
            tick <= 16'd0;
          end
        end
        3'd1: mask <= bus_wdata[WIDTH-1:0];
        3'd2: value <= bus_wdata[WIDTH-1:0];
        3'd3: begin
          divider <= bus_wdata[15:0];
          post <= bus_wdata[24:16];
        end
        3'd4: raddr <= bus_wdata[8:0];
        3'd5: control <= bus_wdata[4:0];
        3'd6: chosen <= bus_wdata;
        default: value_to_set <= bus_wdata;
      endcase
    end else if (recording) begin
      if (tick == 16'd0) begin
        tick <= divider;
        before <= hit;
        waddr <= waddr + 9'd1;
        if (waddr == 9'd511) wrapped <= 1'b1;
        if (triggered) begin
          left <= left - 9'd1;
          if (left == 9'd1) done <= 1'b1;
        end else if (any || (hit && !before)) begin
          triggered <= 1'b1;
          taddr <= waddr;
          left <= post;
          if (post == 9'd0) done <= 1'b1;
        end
      end else begin
        tick <= tick - 16'd1;
      end
    end
  end
  assign bus_rdata = bus_addr == 3'd0 ? {16'hca97, 13'd0, done, triggered, armed}
                   : bus_addr == 3'd1 ? KEY
                   : bus_addr == 3'd2 ? WIDTH
                   : bus_addr == 3'd3 ? {7'd0, post, divider}
                   : bus_addr == 3'd4 ? q
                   : bus_addr == 3'd5 ? {wrapped, 6'd0, taddr, 7'd0, waddr}
                   : bus_addr == 3'd6 ? held
                   : seen;
endmodule
