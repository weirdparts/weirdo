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
    reg [9:0] fill=0, copy=0, reads=0;
    reg [8:0] delayed;
    reg valid=0, check=0, marker=0;
    reg [3:0] passes=0;
    always @(posedge slow) begin
        if (!fill[9]) fill <= fill + 1'b1;
        else reads <= reads + 1'b1;
    end
    always @(posedge clk) begin
        if (!copy[9]) copy <= copy + 1'b1;
        delayed <= copy[8:0];
        valid <= !copy[9];
    end
    (* ram_style="ag32_split18", BEL="X13Y1_BRAM" *) reg [17:0] forward0 [0:511];
    (* ram_style="ag32_split18", BEL="X13Y2_BRAM" *) reg [17:0] back0 [0:511];
    reg [17:0] via0, q0, expected0;
    always @(posedge slow) begin
        if (!fill[9]) forward0[fill[8:0]] <= pattern(fill[8:0]) ^ 18'h11265;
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
    always @(posedge slow) begin
        if (!fill[9]) forward1[{fill[4:0],fill[8:5]}] <= pattern({fill[4:0],fill[8:5]}) ^ 18'h37c5b;
        q1 <= back1[{reads[4:0],reads[8:5]}];
        expected1 <= pattern({reads[4:0],reads[8:5]}) ^ 18'h18f3c;
    end
    always @(posedge clk) begin
        via1 <= forward1[{copy[4:0],copy[8:5]}];
        if (valid) back1[{delayed[4:0],delayed[8:5]}] <= via1 ^ 18'h2f367;
    end
    always @(posedge slow) begin
        check <= fill[9] && !reads[9];
        marker <= reads[9:3] == 80;
        if (marker || (check && (q0 == expected0) && (q1 == expected1))) passes <= passes + 1'b1;
    end
    assign result=passes[3];
endmodule
module top(input PIN_21, input PIN_5, output PIN_14);
wire clk;
AG32_PIN_CLKBUF0 clock_buffer(.I(PIN_21), .CLK(clk));
probe core_probe(.slow_pin(PIN_5),.clk(clk), .result(PIN_14));
endmodule
