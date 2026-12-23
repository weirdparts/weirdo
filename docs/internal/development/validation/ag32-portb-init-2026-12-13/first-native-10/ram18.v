module ram18(input wire clk, input wire bus_we, input wire [1:0] bus_addr,
    input wire [31:0] bus_wdata, output reg [31:0] bus_rdata);
    reg [8:0] write_select=0, write_address=0, read_address=0;
    reg [17:0] write_data=0, readback=0;
    reg [1:0] lanes=0;
    reg write_enable=0;
    reg capture=0, wrote=0;
    wire [17:0] q;
    always @(posedge clk) begin
        if (bus_we && bus_addr == 0) begin
            write_select <= bus_wdata[8:0];
            capture <= bus_wdata[9];
        end
        if (bus_we && bus_addr == 1 && capture) read_address <= write_select;
        if (bus_we && bus_addr == 2) read_address <= bus_wdata[8:0];
        write_address <= write_select;
        write_data <= bus_wdata[17:0];
        lanes <= bus_wdata[19:18];
        write_enable <= bus_we && bus_addr == 1;
        wrote <= write_enable;
        if (!capture || wrote) readback <= q;
    end
 function [9215:0] initial_words;
  input unused;
  integer i;
  begin
   for (i = 0; i < 512; i = i + 1)
    initial_words[18*i +: 18] = 18'h15555 ^ (i * 18'h135);
  end
 endfunction
    (* BEL="X13Y4_BRAM" *) ALTA_BRAM9K #(
        .INIT_VAL(initial_words(1'b0)), .CLKMODE(2'b00), .PORTA_WIDTH(5'b0), .PORTB_WIDTH(5'b0),
        .PORTB_CLKIN_EN(1'b1), .PORTB_CLKOUT_EN(1'b1)) words (
        .AddressA({read_address,4'b1111}), .DataInA(18'b0), .DataOutA(q),
        .WeA(1'b0), .ReA(1'b1), .ByteEnA(2'b11),
        .AddressB({write_address,4'b1111}), .DataInB(write_data), .DataOutB(),
        .WeB(write_enable), .ReB(1'b0), .ByteEnB(lanes),
        .Clk0(clk), .Clk1(clk), .ClkEn0(1'b1), .ClkEn1(1'b1), .AsyncReset0(1'b0));
    always @* case (bus_addr)
        0: bus_rdata = {23'b0,write_select};
        1: bus_rdata = {14'b0,readback};
        2: bus_rdata = {23'b0,read_address};
        default: bus_rdata = 32'hb18b0018;
    endcase
endmodule
