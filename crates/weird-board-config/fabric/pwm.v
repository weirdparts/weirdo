// One PWM output, fast enough for the fabric's fastest clocks. Registers:
//   0 period in clock ticks, 1 high time in clock ticks (read back as written)
//   2 bit 0 enable; the output is low while disabled
//   3 period reload: bits 3:0 and 23:4 are period - 1 split, bit 24 whether
//     bits 23:4 are 0, bit 25 whether they are 1, bit 26 period is 1, bit 27
//     period is not 0 (every register starts at 0, a period of 0)
//   4 bits 19:0: bits 23:4 of period - 1, minus 1
//   5, 6 the same for the high time
// The driver computes 3 to 6. Writing any register starts a new period. A
// write is registered and applied on two clocks in a row (the bus holds it),
// so the registers it sets have two clocks to take it.
//
// Two counters run down, to the end of the period and to the end of the high
// time. Each is a 4-bit part that steps every clock and a 20-bit part that
// steps when the 4-bit part passes zero; the 20-bit part's next value and
// whether it is 1 are kept in registers that have two clocks to settle, and
// for the two clocks after a reload the driver's values stand in. Whether the
// next clock reloads or steps a counter is decided a clock early into
// registers, a copy for each counter, so those enables leave registers
// directly. So only a few gates sit between registers at the clock.
module weird_pwm (
  input wire clk,
  input wire bus_we,
  input wire [2:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  output wire out
);
  reg [23:0] period = 24'd0, high = 24'd0;
  reg enable = 1'b0;
  reg [27:0] p_load = 28'd0, h_load = 28'd0;
  reg [19:0] p_hi_less = 20'd0, h_hi_less = 20'd0;
  reg we = 1'b0, again = 1'b0;
  reg [2:0] addr = 3'd0;
  reg [27:0] wdata = 28'd0;
  wire take = we || again;
  reg restart = 1'b0;
  reg level = 1'b0;
  reg fresh = 1'b0;
  reg [3:0] lo = 4'd0, hl_lo = 4'd0;
  reg [19:0] hi = 20'd0, hl_hi = 20'd0;
  reg [19:0] hi_less = 20'd0, hl_hi_less = 20'd0;
  reg hi_one = 1'b0, hl_hi_one = 1'b0;
  reg hi_zero = 1'b0, hl_hi_zero = 1'b0;
  reg at_high = 1'b0;
  wire high_zero = !h_load[27];
  // wrap: this clock ends the period (or a write restarts it); one copy for
  // each counter and one for the output
  (* keep *) reg wrap = 1'b0;
  (* keep *) reg wrap_h = 1'b0;
  (* keep *) reg wrap_l = 1'b0;
  reg step = 1'b0, step_h = 1'b0, early = 1'b0;
  wire wrap_next = take || !p_load[27] || (wrap ? p_load[26] : hi_zero && lo == 4'd1);
  always @(posedge clk) begin
    we <= bus_we;
    again <= we;
    addr <= bus_addr;
    wdata <= bus_wdata[27:0];
    if (take) case (addr)
      3'd0: period <= wdata[23:0];
      3'd1: high <= wdata[23:0];
      3'd2: enable <= wdata[0];
      3'd3: p_load <= wdata;
      3'd4: p_hi_less <= wdata[19:0];
      3'd5: h_load <= wdata;
      3'd6: h_hi_less <= wdata[19:0];
      default: ;
    endcase
    restart <= take;
    fresh <= wrap;
    wrap <= wrap_next;
    wrap_h <= wrap_next;
    wrap_l <= wrap_next;
    early <= wrap || fresh;
    step <= !wrap_next && (wrap ? p_load[3:0] == 4'd0 : lo == 4'd1);
    step_h <= !wrap_next && (wrap ? h_load[3:0] == 4'd0 : hl_lo == 4'd1);
    hi_less <= hi - 20'd1;
    hi_one <= hi == 20'd1;
    hl_hi_less <= hl_hi - 20'd1;
    hl_hi_one <= hl_hi == 20'd1;
    if (wrap) begin
      {hi, lo} <= p_load[23:0];
      hi_zero <= p_load[24];
    end else begin
      lo <= lo - 4'd1;
      if (step) begin
        hi <= early ? p_hi_less : hi_less;
        hi_zero <= early ? p_load[25] : hi_one;
      end
    end
    if (wrap_h) begin
      {hl_hi, hl_lo} <= h_load[23:0];
      hl_hi_zero <= h_load[24];
    end else begin
      hl_lo <= hl_lo - 4'd1;
      if (step_h) begin
        hl_hi <= early ? h_hi_less : hl_hi_less;
        hl_hi_zero <= early ? h_load[25] : hl_hi_one;
      end
    end
    at_high <= wrap_h ? h_load[26] : hl_hi_zero && hl_lo == 4'd1;
    if (!enable)
      level <= 1'b0;
    else if (wrap_l)
      level <= !high_zero;
    else if (at_high)
      level <= 1'b0;
  end
  assign out = level;
  assign bus_rdata = bus_addr == 3'd0 ? {8'd0, period}
                   : bus_addr == 3'd1 ? {8'd0, high}
                   : bus_addr == 3'd2 ? {31'd0, enable}
                   : 32'd0;
endmodule
