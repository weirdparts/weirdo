module top(
  input wire pad1,
  output wire pad2,
  input wire pad3,
  output wire pad5,
  input wire pad7,
  output wire pad8,
  input wire pad9,
  output wire pad10,
  input wire pad11,
  output wire pad12,
  input wire pad13,
  output wire pad14,
  input wire pad15,
  output wire pad18,
  input wire pad19,
  output wire pad20,
  input wire pad21,
  output wire pad22,
  input wire pad23,
  output wire pad24,
  input wire pad25,
  output wire pad26,
  input wire pad27,
  output wire pad28,
  input wire pad29,
  output wire pad31
);
assign pad2 = pad1 ^ pad3;
assign pad5 = pad3 ^ pad7;
assign pad8 = pad7 ^ pad9;
assign pad10 = pad9 ^ pad11;
assign pad12 = pad11 ^ pad13;
assign pad14 = pad13 ^ pad15;
assign pad18 = pad15 ^ pad19;
assign pad20 = pad19 ^ pad21;
assign pad22 = pad21 ^ pad23;
assign pad24 = pad23 ^ pad25;
assign pad26 = pad25 ^ pad27;
assign pad28 = pad27 ^ pad29;
assign pad31 = pad29 ^ pad1;
endmodule
