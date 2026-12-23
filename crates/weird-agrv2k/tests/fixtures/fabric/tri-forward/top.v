module probe(input wire clk, input wire clk2, output wire result);
    wire sys;
    MCU_BUS_CLOCK system_clock(.CLK(sys));
    function [17:0] pattern(input [8:0] address);
        reg [17:0] data;
        begin
            data = {address, address ^ 9'h16b};
            data = data ^ (data << 5);
            data = data ^ (data >> 7);
            pattern = data ^ (data << 3) ^ 18'h12567;
        end
    endfunction
    reg [9:0] fill=0, copy=0, reads=0;
    reg [8:0] delayed;
    reg valid=0, check=0, marker=0;
    reg [3:0] passes=0;
    always @(posedge sys) if (!fill[9]) fill <= fill + 1'b1;
    always @(posedge clk2) reads <= reads + 1'b1;
    always @(posedge clk) begin
        if (!copy[9]) copy <= copy + 1'b1;
        delayed <= copy[8:0];
        valid <= !copy[9];
    end
    (* ram_style="ag32_split18", BEL="X13Y1_BRAM" *) reg [17:0] forward0 [0:511];
    (* ram_style="ag32_split18", BEL="X13Y2_BRAM" *) reg [17:0] back0 [0:511];
    reg [17:0] via0, q0, expected0;
    always @(posedge sys)
        if (!fill[9]) forward0[fill[8:0]] <= pattern(fill[8:0]) ^ 18'h11265;
    always @(posedge clk2) begin
        q0 <= back0[reads[8:0]];
        expected0 <= pattern(reads[8:0]) ^ 18'h050ef;
    end
    always @(posedge clk) begin
        via0 <= forward0[copy[8:0]];
        if (valid) back0[delayed[8:0]] <= via0 ^ 18'h1428a;
    end
    (* ram_style="ag32_split18", BEL="X13Y3_BRAM" *) reg [17:0] forward1 [0:511];
    (* ram_style="ag32_split18", BEL="X13Y4_BRAM" *) reg [17:0] back1 [0:511];
    reg [17:0] via1, q1, expected1;
    always @(posedge sys)
        if (!fill[9]) forward1[{fill[4:0],fill[8:5]}] <= pattern({fill[4:0],fill[8:5]}) ^ 18'h37c5b;
    always @(posedge clk2) begin
        q1 <= back1[{reads[4:0],reads[8:5]}];
        expected1 <= pattern({reads[4:0],reads[8:5]}) ^ 18'h18f3c;
    end
    always @(posedge clk) begin
        via1 <= forward1[{copy[4:0],copy[8:5]}];
        if (valid) back1[{delayed[4:0],delayed[8:5]}] <= via1 ^ 18'h2f367;
    end
    always @(posedge clk2) begin
        check <= !reads[9];
        marker <= reads[9:3] == 80;
        if (marker || (check && (q0 == expected0) && (q1 == expected1))) passes <= passes + 1'b1;
    end
    assign result=passes[3];
endmodule
(* top *) module top(
  input wire pin_clock,
  input wire pin_clock2,
  output wire probe_result
);
  wire clk;
  AG32_PIN_CLKBUF0 external_clock_buffer(.I(pin_clock), .CLK(clk));
  wire clk2;
  (* keep *) AG32_PIN_CLKBUF1 second_clock_buffer(.I(pin_clock2), .CLK(clk2));
  probe core_probe(.clk(clk), .clk2(clk2), .result(probe_result));
endmodule
