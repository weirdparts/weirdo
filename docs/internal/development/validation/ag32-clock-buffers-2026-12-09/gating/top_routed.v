`timescale 1 ps/ 1 ps

module top(
	PIN_21,
	PIN_14,
	PIN_7);
input	PIN_21;
output	PIN_14;
output	PIN_7;

//wire	gnd;
//wire	vcc;
wire	AsyncReset_X10001_Y10001_GND;
wire	PIN_14_datab_combout;
wire	PIN_21_i_o;
wire	PIN_21_i_o_X10001_Y10001_SIG_VCC;
wire	PIN_7_datab_combout;
wire	clk;
wire	clk_X10001_Y10001_SIG_VCC;
wire	gated;
reg	[7:0] n;
//reg	n[0];
//reg	n[1];
//reg	n[2];
//reg	n[3];
//reg	n[4];
//reg	n[5];
//reg	n[6];
//reg	n[7];
wire	n_datab_1_combout;
wire	[8:0] n_datab_1_cout;
//wire	n_datab_1_cout[0];
//wire	n_datab_1_cout[1];
//wire	n_datab_1_cout[2];
//wire	n_datab_1_cout[3];
//wire	n_datab_1_cout[4];
//wire	n_datab_1_cout[5];
//wire	n_datab_1_cout[6];
//wire	n_datab_1_cout[7];
//wire	n_datab_1_cout[8];
wire	n_datab_2_combout;
wire	n_datab_3_combout;
wire	n_datab_4_combout;
wire	n_datab_5_combout;
wire	n_datab_6_combout;
reg	phase;
wire	phase_inv;

wire vcc;
wire gnd;
assign vcc = 1'b1;
assign gnd = 1'b0;

alta_rio PIN_14_o(
	.padio(PIN_14),
	.datain(n[0]),
	.oe(vcc),
	.outclk(gnd),
	.outclkena(vcc),
	.inclk(gnd),
	.inclkena(vcc),
	.areset(gnd),
	.sreset(gnd),
	.combout(),
	.regout());
defparam PIN_14_o.coord_x = 18;
defparam PIN_14_o.coord_y = 13;
defparam PIN_14_o.coord_z = 3;
defparam PIN_14_o.IN_ASYNC_MODE = 1'b0;
defparam PIN_14_o.IN_SYNC_MODE = 1'b0;
defparam PIN_14_o.IN_POWERUP = 1'b0;
defparam PIN_14_o.OUT_REG_MODE = 1'b0;
defparam PIN_14_o.OUT_ASYNC_MODE = 1'b0;
defparam PIN_14_o.OUT_SYNC_MODE = 1'b0;
defparam PIN_14_o.OUT_POWERUP = 1'b0;
defparam PIN_14_o.OE_REG_MODE = 1'b0;
defparam PIN_14_o.OE_ASYNC_MODE = 1'b0;
defparam PIN_14_o.OE_SYNC_MODE = 1'b0;
defparam PIN_14_o.OE_POWERUP = 1'b0;
defparam PIN_14_o.CFG_TRI_INPUT = 1'b0;
defparam PIN_14_o.CFG_INPUT_EN = 1'b0;
defparam PIN_14_o.CFG_PULL_UP = 1'b0;
defparam PIN_14_o.CFG_SLR = 1'b0;
defparam PIN_14_o.CFG_OPEN_DRAIN = 1'b0;
defparam PIN_14_o.CFG_PDRCTRL = 4'b0100;
defparam PIN_14_o.CFG_KEEP = 2'b00;
defparam PIN_14_o.CFG_LVDS_OUT_EN = 1'b0;
defparam PIN_14_o.CFG_LVDS_SEL_CUA = 2'b00;
defparam PIN_14_o.CFG_LVDS_IREF = 10'b0110000000;
defparam PIN_14_o.CFG_LVDS_IN_EN = 1'b0;
defparam PIN_14_o.DPCLK_DELAY = 4'b0000;
defparam PIN_14_o.OUT_DELAY = 1'b0;
defparam PIN_14_o.IN_DATA_DELAY = 3'b000;
defparam PIN_14_o.IN_REG_DELAY = 3'b000;

alta_slice PIN_14_q(
	.A(vcc),
	.B(n[0]),
	.C(vcc),
	.D(vcc),
	.Cin(),
	.Qin(n[0]),
	.Clk(clk_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(PIN_14_datab_combout),
	.Cout(n_datab_1_cout[1]),
	.Q(n[0]));
defparam PIN_14_q.coord_x = 19;
defparam PIN_14_q.coord_y = 11;
defparam PIN_14_q.coord_z = 0;
defparam PIN_14_q.mask = 16'h6688;
defparam PIN_14_q.modeMux = 1'b1;
defparam PIN_14_q.FeedbackMux = 1'b0;
defparam PIN_14_q.ShiftMux = 1'b0;
defparam PIN_14_q.BypassEn = 1'b0;
defparam PIN_14_q.CarryEnb = 1'b0;

alta_rio PIN_21_i(
	.padio(PIN_21),
	.datain(gnd),
	.oe(gnd),
	.outclk(gnd),
	.outclkena(vcc),
	.inclk(gnd),
	.inclkena(vcc),
	.areset(gnd),
	.sreset(gnd),
	.combout(PIN_21_i_o),
	.regout());
defparam PIN_21_i.coord_x = 0;
defparam PIN_21_i.coord_y = 1;
defparam PIN_21_i.coord_z = 0;
defparam PIN_21_i.IN_ASYNC_MODE = 1'b0;
defparam PIN_21_i.IN_SYNC_MODE = 1'b0;
defparam PIN_21_i.IN_POWERUP = 1'b0;
defparam PIN_21_i.OUT_REG_MODE = 1'b0;
defparam PIN_21_i.OUT_ASYNC_MODE = 1'b0;
defparam PIN_21_i.OUT_SYNC_MODE = 1'b0;
defparam PIN_21_i.OUT_POWERUP = 1'b0;
defparam PIN_21_i.OE_REG_MODE = 1'b0;
defparam PIN_21_i.OE_ASYNC_MODE = 1'b0;
defparam PIN_21_i.OE_SYNC_MODE = 1'b0;
defparam PIN_21_i.OE_POWERUP = 1'b0;
defparam PIN_21_i.CFG_TRI_INPUT = 1'b0;
defparam PIN_21_i.CFG_INPUT_EN = 1'b1;
defparam PIN_21_i.CFG_PULL_UP = 1'b0;
defparam PIN_21_i.CFG_SLR = 1'b0;
defparam PIN_21_i.CFG_OPEN_DRAIN = 1'b0;
defparam PIN_21_i.CFG_PDRCTRL = 4'b0100;
defparam PIN_21_i.CFG_KEEP = 2'b00;
defparam PIN_21_i.CFG_LVDS_OUT_EN = 1'b0;
defparam PIN_21_i.CFG_LVDS_SEL_CUA = 2'b00;
defparam PIN_21_i.CFG_LVDS_IREF = 10'b0110000000;
defparam PIN_21_i.CFG_LVDS_IN_EN = 1'b0;
defparam PIN_21_i.DPCLK_DELAY = 4'b0000;
defparam PIN_21_i.OUT_DELAY = 1'b0;
defparam PIN_21_i.IN_DATA_DELAY = 3'b000;
defparam PIN_21_i.IN_REG_DELAY = 3'b000;

alta_rio PIN_7_o(
	.padio(PIN_7),
	.datain(n[7]),
	.oe(vcc),
	.outclk(gnd),
	.outclkena(vcc),
	.inclk(gnd),
	.inclkena(vcc),
	.areset(gnd),
	.sreset(gnd),
	.combout(),
	.regout());
defparam PIN_7_o.coord_x = 20;
defparam PIN_7_o.coord_y = 13;
defparam PIN_7_o.coord_z = 1;
defparam PIN_7_o.IN_ASYNC_MODE = 1'b0;
defparam PIN_7_o.IN_SYNC_MODE = 1'b0;
defparam PIN_7_o.IN_POWERUP = 1'b0;
defparam PIN_7_o.OUT_REG_MODE = 1'b0;
defparam PIN_7_o.OUT_ASYNC_MODE = 1'b0;
defparam PIN_7_o.OUT_SYNC_MODE = 1'b0;
defparam PIN_7_o.OUT_POWERUP = 1'b0;
defparam PIN_7_o.OE_REG_MODE = 1'b0;
defparam PIN_7_o.OE_ASYNC_MODE = 1'b0;
defparam PIN_7_o.OE_SYNC_MODE = 1'b0;
defparam PIN_7_o.OE_POWERUP = 1'b0;
defparam PIN_7_o.CFG_TRI_INPUT = 1'b0;
defparam PIN_7_o.CFG_INPUT_EN = 1'b0;
defparam PIN_7_o.CFG_PULL_UP = 1'b0;
defparam PIN_7_o.CFG_SLR = 1'b0;
defparam PIN_7_o.CFG_OPEN_DRAIN = 1'b0;
defparam PIN_7_o.CFG_PDRCTRL = 4'b0100;
defparam PIN_7_o.CFG_KEEP = 2'b00;
defparam PIN_7_o.CFG_LVDS_OUT_EN = 1'b0;
defparam PIN_7_o.CFG_LVDS_SEL_CUA = 2'b00;
defparam PIN_7_o.CFG_LVDS_IREF = 10'b0110000000;
defparam PIN_7_o.CFG_LVDS_IN_EN = 1'b0;
defparam PIN_7_o.DPCLK_DELAY = 4'b0000;
defparam PIN_7_o.OUT_DELAY = 1'b0;
defparam PIN_7_o.IN_DATA_DELAY = 3'b000;
defparam PIN_7_o.IN_REG_DELAY = 3'b000;

alta_slice PIN_7_q(
	.A(vcc),
	.B(n[7]),
	.C(vcc),
	.D(vcc),
	.Cin(n_datab_1_cout[7]),
	.Qin(n[7]),
	.Clk(clk_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(PIN_7_datab_combout),
	.Cout(n_datab_1_cout[8]),
	.Q(n[7]));
defparam PIN_7_q.coord_x = 19;
defparam PIN_7_q.coord_y = 11;
defparam PIN_7_q.coord_z = 7;
defparam PIN_7_q.mask = 16'h69D4;
defparam PIN_7_q.modeMux = 1'b1;
defparam PIN_7_q.FeedbackMux = 1'b0;
defparam PIN_7_q.ShiftMux = 1'b0;
defparam PIN_7_q.BypassEn = 1'b0;
defparam PIN_7_q.CarryEnb = 1'b0;

alta_asyncctrl asyncreset_ctrl_X10001_Y10001_N0(
	.Din(),
	.Dout(AsyncReset_X10001_Y10001_GND));
defparam asyncreset_ctrl_X10001_Y10001_N0.coord_x = 19;
defparam asyncreset_ctrl_X10001_Y10001_N0.coord_y = 11;
defparam asyncreset_ctrl_X10001_Y10001_N0.coord_z = 0;
defparam asyncreset_ctrl_X10001_Y10001_N0.AsyncCtrlMux = 2'b00;

alta_clkenctrl clken_ctrl_X10001_Y10001_N0(
	.ClkIn(clk),
	.ClkEn(),
	.ClkOut(clk_X10001_Y10001_SIG_VCC));
defparam clken_ctrl_X10001_Y10001_N0.coord_x = 19;
defparam clken_ctrl_X10001_Y10001_N0.coord_y = 11;
defparam clken_ctrl_X10001_Y10001_N0.coord_z = 0;
defparam clken_ctrl_X10001_Y10001_N0.ClkMux = 2'b10;
defparam clken_ctrl_X10001_Y10001_N0.ClkEnMux = 2'b01;

alta_clkenctrl clken_ctrl_X10001_Y10001_N1(
	.ClkIn(PIN_21_i_o),
	.ClkEn(),
	.ClkOut(PIN_21_i_o_X10001_Y10001_SIG_VCC));
defparam clken_ctrl_X10001_Y10001_N1.coord_x = 19;
defparam clken_ctrl_X10001_Y10001_N1.coord_y = 11;
defparam clken_ctrl_X10001_Y10001_N1.coord_z = 1;
defparam clken_ctrl_X10001_Y10001_N1.ClkMux = 2'b10;
defparam clken_ctrl_X10001_Y10001_N1.ClkEnMux = 2'b01;

alta_io_gclk clock_buffer(
	.inclk(gated),
	.outclk(clk));
defparam clock_buffer.coord_x = 22;
defparam clock_buffer.coord_y = 4;
defparam clock_buffer.coord_z = 0;

alta_gclkgen gate(
	.clkin(PIN_21_i_o),
	.ena(phase),
	.clkout(gated));
defparam gate.coord_x = 22;
defparam gate.coord_y = 4;
defparam gate.coord_z = 0;
defparam gate.ENA_REG_MODE = 1'h0;

alta_slice n_q_1(
	.A(vcc),
	.B(n[1]),
	.C(vcc),
	.D(vcc),
	.Cin(n_datab_1_cout[1]),
	.Qin(n[1]),
	.Clk(clk_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_1_combout),
	.Cout(n_datab_1_cout[2]),
	.Q(n[1]));
defparam n_q_1.coord_x = 19;
defparam n_q_1.coord_y = 11;
defparam n_q_1.coord_z = 1;
defparam n_q_1.mask = 16'h69D4;
defparam n_q_1.modeMux = 1'b1;
defparam n_q_1.FeedbackMux = 1'b0;
defparam n_q_1.ShiftMux = 1'b0;
defparam n_q_1.BypassEn = 1'b0;
defparam n_q_1.CarryEnb = 1'b0;

alta_slice n_q_2(
	.A(vcc),
	.B(n[2]),
	.C(vcc),
	.D(vcc),
	.Cin(n_datab_1_cout[2]),
	.Qin(n[2]),
	.Clk(clk_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_2_combout),
	.Cout(n_datab_1_cout[3]),
	.Q(n[2]));
defparam n_q_2.coord_x = 19;
defparam n_q_2.coord_y = 11;
defparam n_q_2.coord_z = 2;
defparam n_q_2.mask = 16'h69D4;
defparam n_q_2.modeMux = 1'b1;
defparam n_q_2.FeedbackMux = 1'b0;
defparam n_q_2.ShiftMux = 1'b0;
defparam n_q_2.BypassEn = 1'b0;
defparam n_q_2.CarryEnb = 1'b0;

alta_slice n_q_3(
	.A(vcc),
	.B(n[3]),
	.C(vcc),
	.D(vcc),
	.Cin(n_datab_1_cout[3]),
	.Qin(n[3]),
	.Clk(clk_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_3_combout),
	.Cout(n_datab_1_cout[4]),
	.Q(n[3]));
defparam n_q_3.coord_x = 19;
defparam n_q_3.coord_y = 11;
defparam n_q_3.coord_z = 3;
defparam n_q_3.mask = 16'h69D4;
defparam n_q_3.modeMux = 1'b1;
defparam n_q_3.FeedbackMux = 1'b0;
defparam n_q_3.ShiftMux = 1'b0;
defparam n_q_3.BypassEn = 1'b0;
defparam n_q_3.CarryEnb = 1'b0;

alta_slice n_q_4(
	.A(vcc),
	.B(n[4]),
	.C(vcc),
	.D(vcc),
	.Cin(n_datab_1_cout[4]),
	.Qin(n[4]),
	.Clk(clk_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_4_combout),
	.Cout(n_datab_1_cout[5]),
	.Q(n[4]));
defparam n_q_4.coord_x = 19;
defparam n_q_4.coord_y = 11;
defparam n_q_4.coord_z = 4;
defparam n_q_4.mask = 16'h69D4;
defparam n_q_4.modeMux = 1'b1;
defparam n_q_4.FeedbackMux = 1'b0;
defparam n_q_4.ShiftMux = 1'b0;
defparam n_q_4.BypassEn = 1'b0;
defparam n_q_4.CarryEnb = 1'b0;

alta_slice n_q_5(
	.A(vcc),
	.B(n[5]),
	.C(vcc),
	.D(vcc),
	.Cin(n_datab_1_cout[5]),
	.Qin(n[5]),
	.Clk(clk_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_5_combout),
	.Cout(n_datab_1_cout[6]),
	.Q(n[5]));
defparam n_q_5.coord_x = 19;
defparam n_q_5.coord_y = 11;
defparam n_q_5.coord_z = 5;
defparam n_q_5.mask = 16'h69D4;
defparam n_q_5.modeMux = 1'b1;
defparam n_q_5.FeedbackMux = 1'b0;
defparam n_q_5.ShiftMux = 1'b0;
defparam n_q_5.BypassEn = 1'b0;
defparam n_q_5.CarryEnb = 1'b0;

alta_slice n_q_6(
	.A(vcc),
	.B(n[6]),
	.C(vcc),
	.D(vcc),
	.Cin(n_datab_1_cout[6]),
	.Qin(n[6]),
	.Clk(clk_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_6_combout),
	.Cout(n_datab_1_cout[7]),
	.Q(n[6]));
defparam n_q_6.coord_x = 19;
defparam n_q_6.coord_y = 11;
defparam n_q_6.coord_z = 6;
defparam n_q_6.mask = 16'h69D4;
defparam n_q_6.modeMux = 1'b1;
defparam n_q_6.FeedbackMux = 1'b0;
defparam n_q_6.ShiftMux = 1'b0;
defparam n_q_6.BypassEn = 1'b0;
defparam n_q_6.CarryEnb = 1'b0;

alta_slice phase_q(
	.A(),
	.B(),
	.C(vcc),
	.D(),
	.Cin(),
	.Qin(phase),
	.Clk(PIN_21_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(phase_inv),
	.Cout(),
	.Q(phase));
defparam phase_q.coord_x = 19;
defparam phase_q.coord_y = 11;
defparam phase_q.coord_z = 8;
defparam phase_q.mask = 16'h0F0F;
defparam phase_q.modeMux = 1'b0;
defparam phase_q.FeedbackMux = 1'b1;
defparam phase_q.ShiftMux = 1'b0;
defparam phase_q.BypassEn = 1'b0;
defparam phase_q.CarryEnb = 1'b1;

endmodule
