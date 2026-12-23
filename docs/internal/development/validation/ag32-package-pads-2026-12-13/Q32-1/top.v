module top(
  output wire pad1,
  input wire pad2,
  output wire pad3,
  input wire pad5,
  output wire pad7,
  input wire pad8,
  output wire pad9,
  input wire pad10,
  output wire pad11,
  input wire pad12,
  output wire pad13,
  input wire pad14,
  output wire pad15,
  input wire pad18,
  output wire pad19,
  input wire pad20,
  output wire pad21,
  input wire pad22,
  output wire pad23,
  input wire pad24,
  output wire pad25,
  input wire pad26,
  output wire pad27,
  input wire pad28,
  output wire pad29,
  input wire pad31
);
assign pad1 = pad2 ^ pad5;
assign pad3 = pad5 ^ pad8;
assign pad7 = pad8 ^ pad10;
assign pad9 = pad10 ^ pad12;
assign pad11 = pad12 ^ pad14;
assign pad13 = pad14 ^ pad18;
assign pad15 = pad18 ^ pad20;
assign pad19 = pad20 ^ pad22;
assign pad21 = pad22 ^ pad24;
assign pad23 = pad24 ^ pad26;
assign pad25 = pad26 ^ pad28;
assign pad27 = pad28 ^ pad31;
assign pad29 = pad31 ^ pad2;
endmodule
