module probe(input wire clk, output wire result);
    function [17:0] pattern(input [8:0] address);
        reg [17:0] data;
        begin
            data = {address, address ^ 9'h16b};
            data = data ^ (data << 5);
            data = data ^ (data >> 7);
            pattern = data ^ (data << 3) ^ 18'h12567;
        end
    endfunction
    reg [10:0] step = 0;
    reg check = 0, marker = 0;
    reg [3:0] passes = 0;
    wire [8:0] a = step[8:0];
    (* ram_style="ag32_sdp18", BEL="X13Y1_BRAM" *) reg [17:0] words0 [0:511];
    wire [8:0] address0 = a;
    wire [17:0] data0 = pattern(address0) ^ 18'h11265 ^ {18{step[10]}};
    reg [17:0] q0, expected0;
    always @(posedge clk) begin
        if (!step[9]) words0[address0] <= data0;
        q0 <= words0[address0];
        expected0 <= data0 ^ 18'h00000;
    end
    (* ram_style="ag32_sdp18", BEL="X13Y2_BRAM" *) reg [17:0] words1 [0:511];
    wire [8:0] address1 = {a[4:0],a[8:5]};
    wire [17:0] data1 = pattern(address1) ^ 18'h37c5b ^ {18{step[10]}};
    reg [17:0] q1, expected1;
    always @(posedge clk) begin
        if (!step[9]) words1[address1] <= data1;
        q1 <= words1[address1];
        expected1 <= data1 ^ 18'h00000;
    end
    (* ram_style="ag32_sdp18", BEL="X13Y3_BRAM" *) reg [17:0] words2 [0:511];
    wire [8:0] address2 = {a[1:0],a[8:2]};
    wire [17:0] data2 = pattern(address2) ^ 18'h2a379 ^ {18{step[10]}};
    reg [17:0] q2, expected2;
    always @(posedge clk) begin
        if (!step[9]) words2[address2] <= data2;
        q2 <= words2[address2];
        expected2 <= data2 ^ 18'h00000;
    end
    (* ram_style="ag32_sdp18", BEL="X13Y4_BRAM" *) reg [17:0] words3 [0:511];
    wire [8:0] address3 = {a[6:0],a[8:7]};
    wire [17:0] data3 = pattern(address3) ^ 18'h05aca ^ {18{step[10]}};
    reg [17:0] q3, expected3;
    always @(posedge clk) begin
        if (!step[9]) words3[address3] <= data3;
        q3 <= words3[address3];
        expected3 <= data3 ^ 18'h00000;
    end
    always @(posedge clk) begin
        step <= step + 1'b1;
        check <= step[9];
        marker <= step[9:3] == 8;
        if (marker || (check && (q0 == expected0) && (q1 == expected1) && (q2 == expected2) && (q3 == expected3))) passes <= passes + 1'b1;
    end
    assign result = passes[3];
endmodule
module top(input PIN_21, input PIN_5, output PIN_14);
wire clk;
AG32_PIN_CLKBUF0 clock_buffer(.I(PIN_21), .ENA(PIN_5), .CLK(clk));
probe core_probe(.clk(clk), .result(PIN_14));
endmodule
