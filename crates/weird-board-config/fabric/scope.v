// Logic analyzer: eight probes p0 to p7, resynchronized, recorded into 512
// samples of block RAM, one sample every `divider` + 1 clocks. Arming it
// records continuously; once a sample matches the trigger, `post` more
// samples are recorded and recording stops, so the samples before the
// trigger fill the rest of the buffer.
// Registers: 0 write: bit 0 arm (else stop), bits 15:8 trigger mask, bits
//            23:16 trigger value; read: bit 0 armed, bit 1 triggered, bit 2 done
//            1 clocks per sample minus one (16 bits)
//            2 write: read address; read: the sample there
//            3 write: samples to record after the trigger, 1 to 511; read:
//            bits 8:0 the next sample's address, bits 24:16 the trigger's,
//            bit 31 set once the buffer has wrapped
module weird_scope (
  input wire clk,
  input wire bus_we,
  input wire [1:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  input wire p0, p1, p2, p3, p4, p5, p6, p7
);
  (* ram_style = "block" *) reg [7:0] mem [0:511];
  reg [7:0] sync1 = 8'd0, sync2 = 8'd0;
  reg [8:0] waddr = 9'd0, raddr = 9'd0, taddr = 9'd0, left = 9'd0, post = 9'd256;
  reg [7:0] q = 8'd0, mask = 8'd0, value = 8'd0;
  reg [15:0] divider = 16'd0, tick = 16'd0;
  reg armed = 1'b0, triggered = 1'b0, done = 1'b0, wrapped = 1'b0;
  wire hit = ((sync2 ^ value) & mask) == 8'd0;
  wire recording = armed && !done;
  // One address port: the write address while recording, else the reader's.
  wire [8:0] addr = recording ? waddr : raddr;
  always @(posedge clk) begin
    sync1 <= {p7, p6, p5, p4, p3, p2, p1, p0};
    sync2 <= sync1;
    q <= mem[addr];
    if (bus_we) begin
      case (bus_addr)
        2'd0: begin
          armed <= bus_wdata[0];
          mask <= bus_wdata[15:8];
          value <= bus_wdata[23:16];
          triggered <= 1'b0;
          done <= 1'b0;
          wrapped <= 1'b0;
          waddr <= 9'd0;
          tick <= 16'd0;
        end
        2'd1: divider <= bus_wdata[15:0];
        2'd2: raddr <= bus_wdata[8:0];
        default: post <= bus_wdata[8:0];
      endcase
    end else if (recording) begin
      if (tick == 16'd0) begin
        tick <= divider;
        mem[addr] <= sync2;
        waddr <= waddr + 9'd1;
        if (waddr == 9'd511) wrapped <= 1'b1;
        if (triggered) begin
          left <= left - 9'd1;
          if (left == 9'd1) done <= 1'b1;
        end else if (hit) begin
          triggered <= 1'b1;
          taddr <= waddr;
          left <= post;
          if (post <= 9'd1) done <= 1'b1;
        end
      end else begin
        tick <= tick - 16'd1;
      end
    end
  end
  assign bus_rdata = bus_addr == 2'd0 ? {29'd0, done, triggered, armed}
                   : bus_addr == 2'd1 ? {16'd0, divider}
                   : bus_addr == 2'd2 ? {24'd0, q}
                   : {wrapped, 6'd0, taddr, 7'd0, waddr};
endmodule
