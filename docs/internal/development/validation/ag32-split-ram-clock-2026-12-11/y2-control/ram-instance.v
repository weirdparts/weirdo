alta_bram9k \words.0.0|inst|ram_inst (
	.DataInA({\words.0.0|inst|DataInA [17], \words.0.0|inst|DataInA [16], \words.0.0|inst|DataInA [15], \words.0.0|inst|DataInA [14], \words.0.0|inst|DataInA [13], \words.0.0|inst|DataInA [12], \words.0.0|inst|DataInA [11], \words.0.0|inst|DataInA [10], \words.0.0|inst|DataInA [9], \words.0.0|inst|DataInA [8], \words.0.0|inst|DataInA [7], \words.0.0|inst|DataInA [6], \words.0.0|inst|DataInA [5], \words.0.0|inst|DataInA [4], \words.0.0|inst|DataInA [3], \words.0.0|inst|DataInA [2], \words.0.0|inst|DataInA [1], \words.0.0|inst|DataInA [0]}),
	.DataInB({\gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int , \gnd~I_int }),
	.AddressA({write_addr[8], write_addr[7], write_addr[6], write_addr[5], write_addr[4], write_addr[3], write_addr[2], write_addr[1], write_addr[0], vcc, vcc, vcc, vcc}),
	.AddressB({reads[8], reads[7], reads[6], reads[5], reads[4], reads[3], reads[2], reads[1], reads[0], vcc, vcc, vcc, vcc}),
	.ByteEnA({vcc, vcc}),
	.ByteEnB({gnd, gnd}),
	.DataOutA({\words.0.0|inst|DataOutA [17], \words.0.0|inst|DataOutA [16], \words.0.0|inst|DataOutA [15], \words.0.0|inst|DataOutA [14], \words.0.0|inst|DataOutA [13], \words.0.0|inst|DataOutA [12], \words.0.0|inst|DataOutA [11], \words.0.0|inst|DataOutA [10], \words.0.0|inst|DataOutA [9], \words.0.0|inst|DataOutA [8], \words.0.0|inst|DataOutA [7], \words.0.0|inst|DataOutA [6], \words.0.0|inst|DataOutA [5], \words.0.0|inst|DataOutA [4], \words.0.0|inst|DataOutA [3], \words.0.0|inst|DataOutA [2], \words.0.0|inst|DataOutA [1], \words.0.0|inst|DataOutA [0]}),
	.DataOutB({q[17], q[16], q[15], q[14], q[13], q[12], q[11], q[10], q[9], q[8], q[7], q[6], q[5], q[4], q[3], q[2], q[1], q[0]}),
	.Clk0(PIN_21_i_o),
	.ClkEn0(vcc),
	.AsyncReset0(gnd),
	.Clk1(PIN_5_i_o),
	.ClkEn1(vcc),
	.AsyncReset1(gnd),
	.WeA(vcc),
	.ReA(gnd),
	.WeB(gnd),
	.ReB(vcc),
	.AddressStallA(gnd),
	.AddressStallB(gnd));
defparam \words.0.0|inst|ram_inst .coord_x = 13;
defparam \words.0.0|inst|ram_inst .coord_y = 2;
defparam \words.0.0|inst|ram_inst .coord_z = 0;
defparam \words.0.0|inst|ram_inst .CLKMODE = 2'b00;
defparam \words.0.0|inst|ram_inst .PACKEDMODE = 1'b0;
defparam \words.0.0|inst|ram_inst .PORTA_CLKIN_EN = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTA_CLKOUT_EN = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTB_CLKIN_EN = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTB_CLKOUT_EN = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTA_RSTIN_EN = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTA_RSTOUT_EN = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTB_RSTIN_EN = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTB_RSTOUT_EN = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTA_WIDTH = 5'b00000;
defparam \words.0.0|inst|ram_inst .PORTB_WIDTH = 5'b00000;
defparam \words.0.0|inst|ram_inst .PORTA_WRITETHRU = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTB_WRITETHRU = 1'b1;
defparam \words.0.0|inst|ram_inst .PORTA_OUTREG = 1'b0;
defparam \words.0.0|inst|ram_inst .PORTB_OUTREG = 1'b0;
defparam \words.0.0|inst|ram_inst .RSEN_DLY = 2'b00;
defparam \words.0.0|inst|ram_inst .DLYTIME = 2'b00;
