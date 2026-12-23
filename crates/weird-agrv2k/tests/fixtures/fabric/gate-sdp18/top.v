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
    (* ram_style="ag32_sdp18", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
    reg [10:0] step=0;
    reg [17:0] q, expected;
    reg check=0, marker=0;
    reg [11:0] passes=0;
    wire [8:0] address=step[8:0];
    wire [17:0] data=pattern(address) ^ {18{step[9]}};
    always @(posedge clk) begin
        step <= step + 1'b1;
        if (!step[9] || step[10]) words[address] <= data;
        q <= words[address];
        expected <= data ^ 18'h3ffff;
        check <= step[9];
        marker <= step[9:3] == 8;
        if (marker || (check && q == expected)) passes <= passes + 1'b1;
    end
    assign result=passes[3];
endmodule
module top(input PIN_21, input PIN_5, output PIN_14);
wire clk;
AG32_PIN_CLKBUF0 clock_buffer(.I(PIN_21), .ENA(PIN_5), .CLK(clk));
probe core_probe(.clk(clk), .result(PIN_14));
endmodule
