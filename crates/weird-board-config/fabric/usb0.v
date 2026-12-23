// The processor's USB device controller. Its pins are the chip's own; the
// fabric only supplies the 60 MHz clock, which the build adds to the image.
// The register keeps the fabric PLL running in a design with no other core.
module weird_usb0(input wire clk);
  (* keep *) reg alive = 1'b0;
  always @(posedge clk) alive <= ~alive;
endmodule
