  wire clk, hresetn, hready, hwrite, hreadyout, hresp;
  wire [1:0] htrans;
  wire [2:0] hsize, hburst;
  wire [31:0] haddr, hwdata, hrdata;
  // Other bus masters' transfers (the master port, DMA) also show on these
  // lanes: take only those in the fabric's window, 0x6000_0000.
  wire bus_sel = htrans[1] & !haddr[31] & haddr[30] & haddr[29];
  (* keep *) LUT #(.K(4), .INIT(16'hffff)) bus_ready(.I(4'b0000), .Q(hreadyout));
