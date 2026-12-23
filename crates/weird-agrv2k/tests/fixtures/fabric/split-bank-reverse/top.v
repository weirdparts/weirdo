module probe(input wire clk, input wire slow_pin, output wire result);
    wire slow;
    AG32_PIN_CLKBUF1 slow_buffer(.I(slow_pin),.CLK(slow));
    function [17:0] pattern(input [8:0] address);
        reg [17:0] data;
        begin
            data = {address, address ^ 9'h16b};
            data = data ^ (data << 5);
            data = data ^ (data >> 7);
            pattern = data ^ (data << 3) ^ 18'h12567;
        end
    endfunction
    reg [9:0] writes=0, reads=0;
    reg check=0, marker=0;
    reg [3:0] passes=0;
    always @(posedge clk) if (!writes[9]) writes <= writes + 1'b1;
    (* ram_style="ag32_split18", BEL="X13Y1_BRAM" *) reg [17:0] words0 [0:511];
    wire [8:0] wa0 = writes[8:0], ra0 = reads[8:0];
    reg [17:0] q0, expected0;
    always @(posedge clk) if (!writes[9]) words0[wa0] <= pattern(wa0) ^ 18'h11265;
    always @(posedge slow) begin
        q0 <= words0[ra0];
        expected0 <= pattern(ra0) ^ 18'h11265;
    end
    (* ram_style="ag32_split18", BEL="X13Y2_BRAM" *) reg [17:0] words1 [0:511];
    wire [8:0] wa1 = {writes[4:0],writes[8:5]}, ra1 = {reads[4:0],reads[8:5]};
    reg [17:0] q1, expected1;
    always @(posedge clk) if (!writes[9]) words1[wa1] <= pattern(wa1) ^ 18'h37c5b;
    always @(posedge slow) begin
        q1 <= words1[ra1];
        expected1 <= pattern(ra1) ^ 18'h37c5b;
    end
    (* ram_style="ag32_split18", BEL="X13Y3_BRAM" *) reg [17:0] words2 [0:511];
    wire [8:0] wa2 = {writes[1:0],writes[8:2]}, ra2 = {reads[1:0],reads[8:2]};
    reg [17:0] q2, expected2;
    always @(posedge clk) if (!writes[9]) words2[wa2] <= pattern(wa2) ^ 18'h2a379;
    always @(posedge slow) begin
        q2 <= words2[ra2];
        expected2 <= pattern(ra2) ^ 18'h2a379;
    end
    (* ram_style="ag32_split18", BEL="X13Y4_BRAM" *) reg [17:0] words3 [0:511];
    wire [8:0] wa3 = {writes[6:0],writes[8:7]}, ra3 = {reads[6:0],reads[8:7]};
    reg [17:0] q3, expected3;
    always @(posedge clk) if (!writes[9]) words3[wa3] <= pattern(wa3) ^ 18'h05aca;
    always @(posedge slow) begin
        q3 <= words3[ra3];
        expected3 <= pattern(ra3) ^ 18'h05aca;
    end
    always @(posedge slow) begin
        reads <= reads + 1'b1;
        check <= !reads[9];
        marker <= reads[9:3] == 80;
        if (marker || (check && (q0 == expected0) && (q1 == expected1) && (q2 == expected2) && (q3 == expected3))) passes <= passes + 1'b1;
    end
    assign result=passes[3];
endmodule
module top(input PIN_21, input PIN_5, output PIN_14);
wire clk;
AG32_PIN_CLKBUF0 clock_buffer(.I(PIN_21), .CLK(clk));
probe core_probe(.slow_pin(PIN_5),.clk(clk), .result(PIN_14));
endmodule
