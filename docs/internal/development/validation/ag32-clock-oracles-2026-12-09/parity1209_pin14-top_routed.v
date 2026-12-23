`timescale 1 ps/ 1 ps

module top(
	c,
	y);
input	c;
output	y;

//wire	gnd;
//wire	vcc;
wire	AsyncReset_X10001_Y10001_GND;
wire	c_i_o;
wire	c_i_o_X10001_Y10001_SIG_VCC;
wire	c_i_o_int;
reg	[7:0] n;
//reg	n[0];
//reg	n[1];
//reg	n[2];
//reg	n[3];
//reg	n[4];
//reg	n[5];
//reg	n[6];
//reg	n[7];
wire	n_datab_0_combout;
wire	n_datab_1_combout;
wire	n_datab_2_combout;
wire	n_datab_3_combout;
wire	n_datab_4_combout;
wire	n_datab_5_combout;
wire	n_datab_6_combout;
wire	y_datab_combout;
wire	[8:0] y_datab_cout;
//wire	y_datab_cout[0];
//wire	y_datab_cout[1];
//wire	y_datab_cout[2];
//wire	y_datab_cout[3];
//wire	y_datab_cout[4];
//wire	y_datab_cout[5];
//wire	y_datab_cout[6];
//wire	y_datab_cout[7];
//wire	y_datab_cout[8];

wire vcc;
wire gnd;
assign vcc = 1'b1;
assign gnd = 1'b0;

alta_asyncctrl asyncreset_ctrl_X10001_Y10001_N0(
	.Din(),
	.Dout(AsyncReset_X10001_Y10001_GND));
defparam asyncreset_ctrl_X10001_Y10001_N0.coord_x = 20;
defparam asyncreset_ctrl_X10001_Y10001_N0.coord_y = 12;
defparam asyncreset_ctrl_X10001_Y10001_N0.coord_z = 0;
defparam asyncreset_ctrl_X10001_Y10001_N0.AsyncCtrlMux = 2'b00;

alta_rio c_i(
	.padio(c),
	.datain(gnd),
	.oe(gnd),
	.outclk(gnd),
	.outclkena(vcc),
	.inclk(gnd),
	.inclkena(vcc),
	.areset(gnd),
	.sreset(gnd),
	.combout(c_i_o_int),
	.regout());
defparam c_i.coord_x = 18;
defparam c_i.coord_y = 13;
defparam c_i.coord_z = 3;
defparam c_i.IN_ASYNC_MODE = 1'b0;
defparam c_i.IN_SYNC_MODE = 1'b0;
defparam c_i.IN_POWERUP = 1'b0;
defparam c_i.OUT_REG_MODE = 1'b0;
defparam c_i.OUT_ASYNC_MODE = 1'b0;
defparam c_i.OUT_SYNC_MODE = 1'b0;
defparam c_i.OUT_POWERUP = 1'b0;
defparam c_i.OE_REG_MODE = 1'b0;
defparam c_i.OE_ASYNC_MODE = 1'b0;
defparam c_i.OE_SYNC_MODE = 1'b0;
defparam c_i.OE_POWERUP = 1'b0;
defparam c_i.CFG_TRI_INPUT = 1'b0;
defparam c_i.CFG_INPUT_EN = 1'b1;
defparam c_i.CFG_PULL_UP = 1'b0;
defparam c_i.CFG_SLR = 1'b0;
defparam c_i.CFG_OPEN_DRAIN = 1'b0;
defparam c_i.CFG_PDRCTRL = 4'b0100;
defparam c_i.CFG_KEEP = 2'b00;
defparam c_i.CFG_LVDS_OUT_EN = 1'b0;
defparam c_i.CFG_LVDS_SEL_CUA = 2'b00;
defparam c_i.CFG_LVDS_IREF = 10'b0110000000;
defparam c_i.CFG_LVDS_IN_EN = 1'b0;
defparam c_i.DPCLK_DELAY = 4'b0000;
defparam c_i.OUT_DELAY = 1'b0;
defparam c_i.IN_DATA_DELAY = 3'b000;
defparam c_i.IN_REG_DELAY = 3'b000;

alta_io_gclk \c_i|o~ALTA_GCLK (
	.inclk(c_i_o_int),
	.outclk(c_i_o));
defparam \c_i|o~ALTA_GCLK .coord_x = 22;
defparam \c_i|o~ALTA_GCLK .coord_y = 4;
defparam \c_i|o~ALTA_GCLK .coord_z = 3;

alta_clkenctrl clken_ctrl_X10001_Y10001_N0(
	.ClkIn(c_i_o),
	.ClkEn(),
	.ClkOut(c_i_o_X10001_Y10001_SIG_VCC));
defparam clken_ctrl_X10001_Y10001_N0.coord_x = 20;
defparam clken_ctrl_X10001_Y10001_N0.coord_y = 12;
defparam clken_ctrl_X10001_Y10001_N0.coord_z = 0;
defparam clken_ctrl_X10001_Y10001_N0.ClkMux = 2'b10;
defparam clken_ctrl_X10001_Y10001_N0.ClkEnMux = 2'b01;

alta_slice n_q_0(
	.A(vcc),
	.B(n[0]),
	.C(vcc),
	.D(vcc),
	.Cin(),
	.Qin(n[0]),
	.Clk(c_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_0_combout),
	.Cout(y_datab_cout[1]),
	.Q(n[0]));
defparam n_q_0.coord_x = 20;
defparam n_q_0.coord_y = 12;
defparam n_q_0.coord_z = 0;
defparam n_q_0.mask = 16'h6688;
defparam n_q_0.modeMux = 1'b1;
defparam n_q_0.FeedbackMux = 1'b0;
defparam n_q_0.ShiftMux = 1'b0;
defparam n_q_0.BypassEn = 1'b0;
defparam n_q_0.CarryEnb = 1'b0;

alta_slice n_q_1(
	.A(vcc),
	.B(n[1]),
	.C(vcc),
	.D(vcc),
	.Cin(y_datab_cout[1]),
	.Qin(n[1]),
	.Clk(c_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_1_combout),
	.Cout(y_datab_cout[2]),
	.Q(n[1]));
defparam n_q_1.coord_x = 20;
defparam n_q_1.coord_y = 12;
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
	.Cin(y_datab_cout[2]),
	.Qin(n[2]),
	.Clk(c_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_2_combout),
	.Cout(y_datab_cout[3]),
	.Q(n[2]));
defparam n_q_2.coord_x = 20;
defparam n_q_2.coord_y = 12;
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
	.Cin(y_datab_cout[3]),
	.Qin(n[3]),
	.Clk(c_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_3_combout),
	.Cout(y_datab_cout[4]),
	.Q(n[3]));
defparam n_q_3.coord_x = 20;
defparam n_q_3.coord_y = 12;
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
	.Cin(y_datab_cout[4]),
	.Qin(n[4]),
	.Clk(c_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_4_combout),
	.Cout(y_datab_cout[5]),
	.Q(n[4]));
defparam n_q_4.coord_x = 20;
defparam n_q_4.coord_y = 12;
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
	.Cin(y_datab_cout[5]),
	.Qin(n[5]),
	.Clk(c_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_5_combout),
	.Cout(y_datab_cout[6]),
	.Q(n[5]));
defparam n_q_5.coord_x = 20;
defparam n_q_5.coord_y = 12;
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
	.Cin(y_datab_cout[6]),
	.Qin(n[6]),
	.Clk(c_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(n_datab_6_combout),
	.Cout(y_datab_cout[7]),
	.Q(n[6]));
defparam n_q_6.coord_x = 20;
defparam n_q_6.coord_y = 12;
defparam n_q_6.coord_z = 6;
defparam n_q_6.mask = 16'h69D4;
defparam n_q_6.modeMux = 1'b1;
defparam n_q_6.FeedbackMux = 1'b0;
defparam n_q_6.ShiftMux = 1'b0;
defparam n_q_6.BypassEn = 1'b0;
defparam n_q_6.CarryEnb = 1'b0;

alta_rio y_o(
	.padio(y),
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
defparam y_o.coord_x = 20;
defparam y_o.coord_y = 13;
defparam y_o.coord_z = 1;
defparam y_o.IN_ASYNC_MODE = 1'b0;
defparam y_o.IN_SYNC_MODE = 1'b0;
defparam y_o.IN_POWERUP = 1'b0;
defparam y_o.OUT_REG_MODE = 1'b0;
defparam y_o.OUT_ASYNC_MODE = 1'b0;
defparam y_o.OUT_SYNC_MODE = 1'b0;
defparam y_o.OUT_POWERUP = 1'b0;
defparam y_o.OE_REG_MODE = 1'b0;
defparam y_o.OE_ASYNC_MODE = 1'b0;
defparam y_o.OE_SYNC_MODE = 1'b0;
defparam y_o.OE_POWERUP = 1'b0;
defparam y_o.CFG_TRI_INPUT = 1'b0;
defparam y_o.CFG_INPUT_EN = 1'b0;
defparam y_o.CFG_PULL_UP = 1'b0;
defparam y_o.CFG_SLR = 1'b0;
defparam y_o.CFG_OPEN_DRAIN = 1'b0;
defparam y_o.CFG_PDRCTRL = 4'b0100;
defparam y_o.CFG_KEEP = 2'b00;
defparam y_o.CFG_LVDS_OUT_EN = 1'b0;
defparam y_o.CFG_LVDS_SEL_CUA = 2'b00;
defparam y_o.CFG_LVDS_IREF = 10'b0110000000;
defparam y_o.CFG_LVDS_IN_EN = 1'b0;
defparam y_o.DPCLK_DELAY = 4'b0000;
defparam y_o.OUT_DELAY = 1'b0;
defparam y_o.IN_DATA_DELAY = 3'b000;
defparam y_o.IN_REG_DELAY = 3'b000;

alta_slice y_q(
	.A(vcc),
	.B(n[7]),
	.C(vcc),
	.D(vcc),
	.Cin(y_datab_cout[7]),
	.Qin(n[7]),
	.Clk(c_i_o_X10001_Y10001_SIG_VCC),
	.AsyncReset(AsyncReset_X10001_Y10001_GND),
	.SyncReset(),
	.ShiftData(),
	.SyncLoad(),
	.LutOut(y_datab_combout),
	.Cout(y_datab_cout[8]),
	.Q(n[7]));
defparam y_q.coord_x = 20;
defparam y_q.coord_y = 12;
defparam y_q.coord_z = 7;
defparam y_q.mask = 16'h69D4;
defparam y_q.modeMux = 1'b1;
defparam y_q.FeedbackMux = 1'b0;
defparam y_q.ShiftMux = 1'b0;
defparam y_q.BypassEn = 1'b0;
defparam y_q.CarryEnb = 1'b0;

endmodule
