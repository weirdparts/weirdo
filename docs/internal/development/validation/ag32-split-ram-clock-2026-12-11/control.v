module top(input wire PIN_21, input wire PIN_5, output wire PIN_14);
    function [17:0] pattern(input [8:0] address);
        reg [17:0] data;
        begin
            data = {address, address ^ 9'h16b};
            data = data ^ (data << 5);
            data = data ^ (data >> 7);
            pattern = data ^ (data << 3) ^ 18'h12567;
        end
    endfunction
    (* ram_style="block" *) reg [17:0] words [0:511];
    reg [8:0] write_addr=0;
    reg [9:0] reads=0, errors=0;
    reg [17:0] q, expected;
    reg result=0;
    always @(posedge PIN_21) begin
        words[write_addr] <= pattern(write_addr);
        write_addr <= write_addr + 1'b1;
    end
    always @(posedge PIN_5) begin
        q <= words[reads[8:0]];
        expected <= pattern(reads[8:0]) ^
                    (reads[4] ? (reads[0] ? 18'h20000 : 18'h10000) : (18'h1 << reads[3:0]));
        if (reads < 513) begin
            if (reads != 0 && q != expected) errors <= errors + 1'b1;
            reads <= reads + 1'b1;
        end else if (errors != 0) begin
            errors <= errors - 1'b1;
            result <= ~result;
        end
    end
    assign PIN_14 = reads < 513 ? reads[0] : result;
endmodule
