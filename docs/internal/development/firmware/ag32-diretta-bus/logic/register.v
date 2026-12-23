(* top *) module top(output wire led);
  wire hclk, hresetn, hready, hwrite;
  wire [1:0] htrans;
  wire [2:0] hsize, hburst;
  wire [31:0] haddr, hwdata;
  wire hreadyout, hresp;
  reg wr = 1'b0;
  reg [7:0] r = 8'h00;
  wire [31:0] hrdata = {24'h414741, r};

  (* keep *) LUT #(.K(4), .INIT(16'hffff)) ready_constant(.I(4'b0000), .Q(hreadyout));
  (* keep *) LUT #(.K(4), .INIT(16'h0000)) okay_constant(.I(4'b0000), .Q(hresp));

  agamemnon_mcu_ahb_port port_i(
    .HCLK(hclk), .HRESETn(hresetn), .HREADY(hready), .HTRANS(htrans),
    .HSIZE(hsize), .HBURST(hburst), .HWRITE(hwrite), .HADDR(haddr),
    .HWDATA(hwdata), .HREADYOUT(hreadyout), .HRESP(hresp), .HRDATA(hrdata));

  always @(posedge hclk) begin
    wr <= hready & htrans[1] & hwrite;
    if (wr) r <= hwdata[7:0];
  end
  assign led = r[0];
endmodule
