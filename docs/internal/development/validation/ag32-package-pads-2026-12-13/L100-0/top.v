module top(
  input wire pad1,
  output wire pad2,
  input wire pad3,
  output wire pad4,
  input wire pad5,
  output wire pad7,
  input wire pad15,
  output wire pad16,
  input wire pad17,
  output wire pad18,
  input wire pad23,
  output wire pad24,
  input wire pad25,
  output wire pad26,
  input wire pad29,
  output wire pad30,
  input wire pad31,
  output wire pad32,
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
  output wire pad48,
  input wire pad51,
  output wire pad52,
  input wire pad53,
  output wire pad54,
  input wire pad55,
  output wire pad56,
  input wire pad57,
  output wire pad58,
  input wire pad59,
  output wire pad60,
  input wire pad61,
  output wire pad62,
  input wire pad63,
  output wire pad64,
  input wire pad65,
  output wire pad66,
  input wire pad67,
  output wire pad68,
  input wire pad69,
  output wire pad70,
  input wire pad71,
  output wire pad72,
  input wire pad76,
  output wire pad77,
  input wire pad78,
  output wire pad79,
  input wire pad80,
  output wire pad81,
  input wire pad82,
  output wire pad83,
  input wire pad84,
  output wire pad85,
  input wire pad86,
  output wire pad87,
  input wire pad88,
  output wire pad89,
  input wire pad90,
  output wire pad91,
  input wire pad92,
  output wire pad93,
  input wire pad95,
  output wire pad96,
  input wire pad97,
  output wire pad98
);
assign pad2 = pad1 ^ pad3;
assign pad4 = pad3 ^ pad5;
assign pad7 = pad5 ^ pad15;
assign pad16 = pad15 ^ pad17;
assign pad18 = pad17 ^ pad23;
assign pad24 = pad23 ^ pad25;
assign pad26 = pad25 ^ pad29;
assign pad30 = pad29 ^ pad31;
assign pad32 = pad31 ^ pad33;
assign pad34 = pad33 ^ pad35;
assign pad36 = pad35 ^ pad37;
assign pad38 = pad37 ^ pad39;
assign pad40 = pad39 ^ pad41;
assign pad42 = pad41 ^ pad43;
assign pad44 = pad43 ^ pad45;
assign pad46 = pad45 ^ pad47;
assign pad48 = pad47 ^ pad51;
assign pad52 = pad51 ^ pad53;
assign pad54 = pad53 ^ pad55;
assign pad56 = pad55 ^ pad57;
assign pad58 = pad57 ^ pad59;
assign pad60 = pad59 ^ pad61;
assign pad62 = pad61 ^ pad63;
assign pad64 = pad63 ^ pad65;
assign pad66 = pad65 ^ pad67;
assign pad68 = pad67 ^ pad69;
assign pad70 = pad69 ^ pad71;
assign pad72 = pad71 ^ pad76;
assign pad77 = pad76 ^ pad78;
assign pad79 = pad78 ^ pad80;
assign pad81 = pad80 ^ pad82;
assign pad83 = pad82 ^ pad84;
assign pad85 = pad84 ^ pad86;
assign pad87 = pad86 ^ pad88;
assign pad89 = pad88 ^ pad90;
assign pad91 = pad90 ^ pad92;
assign pad93 = pad92 ^ pad95;
assign pad96 = pad95 ^ pad97;
assign pad98 = pad97 ^ pad1;
endmodule
