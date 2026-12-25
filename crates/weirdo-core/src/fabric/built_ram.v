
// Diretta's memory block, 512 words of 18 bits. Narrow words sit on the lanes
// that `ag32_brams_map.v` uses.
module WEIRDO_RAM #(
  parameter [9215:0] INIT_VAL = 0,
  parameter [4:0] PORTA_WIDTH = 0,
  parameter [4:0] PORTB_WIDTH = 0,
  parameter [1:0] CLKMODE = 0,
  parameter PORTA_CLKIN_EN = 0, PORTA_CLKOUT_EN = 0, PORTA_RSTIN_EN = 0, PORTA_RSTOUT_EN = 0,
  parameter PORTB_CLKIN_EN = 0, PORTB_CLKOUT_EN = 0, PORTB_RSTIN_EN = 0, PORTB_RSTOUT_EN = 0,
  parameter PORTA_OUTREG = 0, PORTB_OUTREG = 0, PORTA_WRITETHRU = 0, PORTB_WRITETHRU = 0,
  parameter PACKEDMODE = 0, parameter [1:0] DLYTIME = 0, RSEN_DLY = 0
) (
  input wire [12:0] AddressA, input wire [17:0] DataInA, output reg [17:0] DataOutA,
  input wire WeA, input wire ReA, input wire [1:0] ByteEnA,
  input wire [12:0] AddressB, input wire [17:0] DataInB, output reg [17:0] DataOutB,
  input wire WeB, input wire ReB, input wire [1:0] ByteEnB,
  input wire Clk0, input wire Clk1, input wire ClkEn0, input wire ClkEn1,
  input wire AsyncReset0, input wire AsyncReset1, input wire AddressStallA, input wire AddressStallB
);
  reg [17:0] mem [0:511];
  reg [9215:0] start;
  reg [17:0] word;
  integer i, j;
  initial begin
    start = INIT_VAL;
    for (i = 0; i < 512; i = i + 1) begin
      word = start[i*18 +: 18];
      for (j = 0; j < 18; j = j + 1) word[j] = word[j] === 1'b1;
      mem[i] = word;
    end
    DataOutA = 0;
    DataOutB = 0;
  end

  function [17:0] mask(input [4:0] width, input [3:0] low, input [1:0] bytes);
    case (width)
      5'b00000: mask = {{9{bytes[1]}}, {9{bytes[0]}}};
      5'b01000: mask = 18'h1ff << (low[3] ? 9 : 0);
      5'b01100: mask = 18'hf << ((low[3] ? 9 : 0) + {low[2], 2'b00});
      5'b01110: mask = 18'h3 << ((low[3] ? 9 : 0) + {low[2:1], 1'b0});
      default: mask = 18'h1 << ((low[3] ? 9 : 0) + low[2:0]);
    endcase
  endfunction
  function [17:0] lanes(input [4:0] width, input [3:0] low, input [17:0] word);
    reg [8:0] half;
    begin
      half = low[3] ? word[17:9] : word[8:0];
      lanes = 0;
      case (width)
        5'b00000: lanes = word;
        5'b01000: {lanes[7], lanes[16:9]} = half;
        5'b01100: lanes[6:3] = half >> {low[2], 2'b00};
        5'b01110: lanes[2:1] = half >> {low[2:1], 1'b0};
        default: lanes[0] = half >> low[2:0];
      endcase
    end
  endfunction

  wire [17:0] maskA = mask(PORTA_WIDTH, AddressA[3:0], ByteEnA);
  wire [17:0] maskB = mask(PORTB_WIDTH, AddressB[3:0], ByteEnB);
  always @(posedge Clk0) if (ClkEn0) begin
    if (ReA) DataOutA <= lanes(PORTA_WIDTH, AddressA[3:0], mem[AddressA[12:4]]);
    if (WeA) mem[AddressA[12:4]] <= mem[AddressA[12:4]] & ~maskA | DataInA & maskA;
  end
  always @(posedge Clk1) if (ClkEn1) begin
    if (ReB) DataOutB <= lanes(PORTB_WIDTH, AddressB[3:0], mem[AddressB[12:4]]);
    if (WeB) mem[AddressB[12:4]] <= mem[AddressB[12:4]] & ~maskB | DataInB & maskB;
  end
endmodule
