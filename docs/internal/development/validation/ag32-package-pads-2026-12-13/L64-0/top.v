module top(
  input wire pad2,
  output wire pad8,
  input wire pad9,
  output wire pad10,
  input wire pad11,
  output wire pad14,
  input wire pad15,
  output wire pad16,
  input wire pad17,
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
  output wire pad30,
  input wire pad31,
  output wire pad33,
  input wire pad34,
  output wire pad35,
  input wire pad36,
  output wire pad37,
  input wire pad38,
  output wire pad39,
  input wire pad40,
  output wire pad41,
  input wire pad42,
  output wire pad43,
  input wire pad44,
  output wire pad45,
  input wire pad46,
  output wire pad47,
  input wire pad49,
  output wire pad50,
  input wire pad51,
  output wire pad52,
  input wire pad53,
  output wire pad54,
  input wire pad55,
  output wire pad56,
  input wire pad57,
  output wire pad58,
  input wire pad59,
  output wire pad61,
  input wire pad62
);
assign pad8 = pad2 ^ pad9;
assign pad10 = pad9 ^ pad11;
assign pad14 = pad11 ^ pad15;
assign pad16 = pad15 ^ pad17;
assign pad20 = pad17 ^ pad21;
assign pad22 = pad21 ^ pad23;
assign pad24 = pad23 ^ pad25;
assign pad26 = pad25 ^ pad27;
assign pad28 = pad27 ^ pad29;
assign pad30 = pad29 ^ pad31;
assign pad33 = pad31 ^ pad34;
assign pad35 = pad34 ^ pad36;
assign pad37 = pad36 ^ pad38;
assign pad39 = pad38 ^ pad40;
assign pad41 = pad40 ^ pad42;
assign pad43 = pad42 ^ pad44;
assign pad45 = pad44 ^ pad46;
assign pad47 = pad46 ^ pad49;
assign pad50 = pad49 ^ pad51;
assign pad52 = pad51 ^ pad53;
assign pad54 = pad53 ^ pad55;
assign pad56 = pad55 ^ pad57;
assign pad58 = pad57 ^ pad59;
assign pad61 = pad59 ^ pad62;
endmodule
