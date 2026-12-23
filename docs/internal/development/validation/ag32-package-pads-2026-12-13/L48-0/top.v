module top(
  input wire pad2,
  output wire pad10,
  input wire pad11,
  output wire pad12,
  input wire pad13,
  output wire pad14,
  input wire pad15,
  output wire pad16,
  input wire pad17,
  output wire pad18,
  input wire pad19,
  output wire pad20,
  input wire pad21,
  output wire pad22,
  input wire pad25,
  output wire pad26,
  input wire pad27,
  output wire pad28,
  input wire pad29,
  output wire pad30,
  input wire pad31,
  output wire pad32,
  input wire pad33,
  output wire pad34,
  input wire pad35,
  output wire pad37,
  input wire pad38,
  output wire pad39,
  input wire pad40,
  output wire pad41,
  input wire pad42,
  output wire pad43,
  input wire pad45,
  output wire pad46
);
assign pad10 = pad2 ^ pad11;
assign pad12 = pad11 ^ pad13;
assign pad14 = pad13 ^ pad15;
assign pad16 = pad15 ^ pad17;
assign pad18 = pad17 ^ pad19;
assign pad20 = pad19 ^ pad21;
assign pad22 = pad21 ^ pad25;
assign pad26 = pad25 ^ pad27;
assign pad28 = pad27 ^ pad29;
assign pad30 = pad29 ^ pad31;
assign pad32 = pad31 ^ pad33;
assign pad34 = pad33 ^ pad35;
assign pad37 = pad35 ^ pad38;
assign pad39 = pad38 ^ pad40;
assign pad41 = pad40 ^ pad42;
assign pad43 = pad42 ^ pad45;
assign pad46 = pad45 ^ pad2;
endmodule
