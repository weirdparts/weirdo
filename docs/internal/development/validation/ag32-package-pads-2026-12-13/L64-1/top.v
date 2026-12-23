module top(
  output wire pad2,
  input wire pad8,
  output wire pad9,
  input wire pad10,
  output wire pad11,
  input wire pad14,
  output wire pad15,
  input wire pad16,
  output wire pad17,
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
  input wire pad30,
  output wire pad31,
  input wire pad33,
  output wire pad34,
  input wire pad35,
  output wire pad36,
  input wire pad37,
  output wire pad38,
  input wire pad39,
  output wire pad40,
  input wire pad41,
  output wire pad42,
  input wire pad43,
  output wire pad44,
  input wire pad45,
  output wire pad46,
  input wire pad47,
  output wire pad49,
  input wire pad50,
  output wire pad51,
  input wire pad52,
  output wire pad53,
  input wire pad54,
  output wire pad55,
  input wire pad56,
  output wire pad57,
  input wire pad58,
  output wire pad59,
  input wire pad61,
  output wire pad62
);
assign pad2 = pad8 ^ pad10;
assign pad9 = pad10 ^ pad14;
assign pad11 = pad14 ^ pad16;
assign pad15 = pad16 ^ pad20;
assign pad17 = pad20 ^ pad22;
assign pad21 = pad22 ^ pad24;
assign pad23 = pad24 ^ pad26;
assign pad25 = pad26 ^ pad28;
assign pad27 = pad28 ^ pad30;
assign pad29 = pad30 ^ pad33;
assign pad31 = pad33 ^ pad35;
assign pad34 = pad35 ^ pad37;
assign pad36 = pad37 ^ pad39;
assign pad38 = pad39 ^ pad41;
assign pad40 = pad41 ^ pad43;
assign pad42 = pad43 ^ pad45;
assign pad44 = pad45 ^ pad47;
assign pad46 = pad47 ^ pad50;
assign pad49 = pad50 ^ pad52;
assign pad51 = pad52 ^ pad54;
assign pad53 = pad54 ^ pad56;
assign pad55 = pad56 ^ pad58;
assign pad57 = pad58 ^ pad61;
assign pad59 = pad61 ^ pad8;
assign pad62 = pad8 ^ pad10;
endmodule
