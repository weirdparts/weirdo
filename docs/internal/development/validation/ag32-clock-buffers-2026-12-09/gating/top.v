module top(input PIN_21, output PIN_14, output PIN_7);
(* keep=1 *) reg phase=0;
always @(posedge PIN_21) phase<=~phase;
wire gated,clk;
(* keep=1 *) alta_gclkgen #(.ENA_REG_MODE(1'b0)) gate(.clkin(PIN_21),.ena(phase),.clkout(gated));
(* keep=1 *) alta_io_gclk clock_buffer(.inclk(gated),.outclk(clk));
reg [7:0] n=0;
always @(posedge clk) n<=n+1'b1;
assign PIN_14=n[0]; assign PIN_7=n[7];
endmodule
