module top(
  output wire pad2,
  input wire pad10,
  output wire pad11,
  input wire pad12,
  output wire pad13,
  input wire pad14,
  output wire pad15,
  input wire pad16,
  output wire pad17,
  input wire pad18,
  output wire pad19,
  input wire pad20,
  output wire pad21,
  input wire pad22,
  output wire pad25,
  input wire pad26,
  output wire pad27,
  input wire pad28,
  output wire pad29,
  input wire pad30,
  output wire pad31,
  input wire pad32,
  output wire pad33,
  input wire pad34,
  output wire pad35,
  input wire pad37,
  output wire pad38,
  input wire pad39,
  output wire pad40,
  input wire pad41,
  output wire pad42,
  input wire pad43,
  output wire pad45,
  input wire pad46
);
assign pad2 = pad10 ^ pad12;
assign pad11 = pad12 ^ pad14;
assign pad13 = pad14 ^ pad16;
assign pad15 = pad16 ^ pad18;
assign pad17 = pad18 ^ pad20;
assign pad19 = pad20 ^ pad22;
assign pad21 = pad22 ^ pad26;
assign pad25 = pad26 ^ pad28;
assign pad27 = pad28 ^ pad30;
assign pad29 = pad30 ^ pad32;
assign pad31 = pad32 ^ pad34;
assign pad33 = pad34 ^ pad37;
assign pad35 = pad37 ^ pad39;
assign pad38 = pad39 ^ pad41;
assign pad40 = pad41 ^ pad43;
assign pad42 = pad43 ^ pad46;
assign pad45 = pad46 ^ pad10;
endmodule
