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
    (* ram_style="ag32_split18", BEL="X13Y2_BRAM" *) reg [17:0] words [0:511];
    reg [9:0] writes=0, reads=0;
    always @(posedge clk) begin
        if (!writes[9]) begin
            words[writes[8:0]] <= pattern(writes[8:0]);
            writes <= writes + 1'b1;
        end
    end
    reg [17:0] q, expected;
    reg check=0, marker=0;
    reg [3:0] passes=0;
    always @(posedge slow) begin
        reads <= reads + 1'b1;
        q <= words[reads[8:0]];
        expected <= pattern(reads[8:0]) ^ 18'h00000;
        check <= !reads[9];
        marker <= reads[9:3] == 80;
        if (marker || (check && q == expected)) passes <= passes + 1'b1;
    end
    assign result=passes[3];
endmodule
module top(input PIN_21, input PIN_5, output PIN_14);
wire clk;
AG32_PIN_CLKBUF0 clock_buffer(.I(PIN_21), .CLK(clk));
probe core_probe(.slow_pin(PIN_5),.clk(clk), .result(PIN_14));
endmodule
