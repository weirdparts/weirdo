module top(input PIN_14, input PIN_18, output PIN_7);
wire gated, g;
(* keep = 1 *) alta_gclkgen #(.ENA_REG_MODE(1'b0)) gate(.clkin(PIN_14),.ena(PIN_18),.clkout(gated));
(* keep = 1 *) alta_io_gclk clock_buffer(.inclk(gated),.outclk(g));
reg [7:0] n=0;
always @(posedge g) n<=n+1'b1;
assign PIN_7=n[7];
endmodule
