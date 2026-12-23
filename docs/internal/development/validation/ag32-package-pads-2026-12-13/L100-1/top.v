module top(
  output wire pad1,
  input wire pad2,
  output wire pad3,
  input wire pad4,
  output wire pad5,
  input wire pad7,
  output wire pad15,
  input wire pad16,
  output wire pad17,
  input wire pad18,
  output wire pad23,
  input wire pad24,
  output wire pad25,
  input wire pad26,
  output wire pad29,
  input wire pad30,
  output wire pad31,
  input wire pad32,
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
  input wire pad48,
  output wire pad51,
  input wire pad52,
  output wire pad53,
  input wire pad54,
  output wire pad55,
  input wire pad56,
  output wire pad57,
  input wire pad58,
  output wire pad59,
  input wire pad60,
  output wire pad61,
  input wire pad62,
  output wire pad63,
  input wire pad64,
  output wire pad65,
  input wire pad66,
  output wire pad67,
  input wire pad68,
  output wire pad69,
  input wire pad70,
  output wire pad71,
  input wire pad72,
  output wire pad76,
  input wire pad77,
  output wire pad78,
  input wire pad79,
  output wire pad80,
  input wire pad81,
  output wire pad82,
  input wire pad83,
  output wire pad84,
  input wire pad85,
  output wire pad86,
  input wire pad87,
  output wire pad88,
  input wire pad89,
  output wire pad90,
  input wire pad91,
  output wire pad92,
  input wire pad93,
  output wire pad95,
  input wire pad96,
  output wire pad97,
  input wire pad98
);
assign pad1 = pad2 ^ pad4;
assign pad3 = pad4 ^ pad7;
assign pad5 = pad7 ^ pad16;
assign pad15 = pad16 ^ pad18;
assign pad17 = pad18 ^ pad24;
assign pad23 = pad24 ^ pad26;
assign pad25 = pad26 ^ pad30;
assign pad29 = pad30 ^ pad32;
assign pad31 = pad32 ^ pad34;
assign pad33 = pad34 ^ pad36;
assign pad35 = pad36 ^ pad38;
assign pad37 = pad38 ^ pad40;
assign pad39 = pad40 ^ pad42;
assign pad41 = pad42 ^ pad44;
assign pad43 = pad44 ^ pad46;
assign pad45 = pad46 ^ pad48;
assign pad47 = pad48 ^ pad52;
assign pad51 = pad52 ^ pad54;
assign pad53 = pad54 ^ pad56;
assign pad55 = pad56 ^ pad58;
assign pad57 = pad58 ^ pad60;
assign pad59 = pad60 ^ pad62;
assign pad61 = pad62 ^ pad64;
assign pad63 = pad64 ^ pad66;
assign pad65 = pad66 ^ pad68;
assign pad67 = pad68 ^ pad70;
assign pad69 = pad70 ^ pad72;
assign pad71 = pad72 ^ pad77;
assign pad76 = pad77 ^ pad79;
assign pad78 = pad79 ^ pad81;
assign pad80 = pad81 ^ pad83;
assign pad82 = pad83 ^ pad85;
assign pad84 = pad85 ^ pad87;
assign pad86 = pad87 ^ pad89;
assign pad88 = pad89 ^ pad91;
assign pad90 = pad91 ^ pad93;
assign pad92 = pad93 ^ pad96;
assign pad95 = pad96 ^ pad98;
assign pad97 = pad98 ^ pad2;
endmodule
