// Talk to an SPI device: 8 bits, mode 0, highest bit first.
//
//   spi_master #(.HALF(10)) spi (
//     .clk(clk), .valid(send), .ready(), .data(byte_out),
//     .done(got), .answer(byte_in),
//     .sck(sck_pin), .mosi(mosi_pin), .miso(miso_pin));
//
// `HALF` is half a clock of `sck`, at least 4: 10 gives 1 MHz at 20 MHz. It takes
// `data` at a clock where `valid` and `ready` are both high. `done` is high for one
// clock when `answer` has what the device sent meanwhile. Drive the device's select
// pin yourself. Keep it low for as long as the bytes belong together.
module spi_master #(
  parameter HALF = 10
) (
  input  logic       clk,
  input  logic       valid,
  output logic       ready,
  input  logic [7:0] data,
  output logic       done = 0,
  output logic [7:0] answer = 0,
  output logic       sck = 0,
  output logic       mosi,
  input  logic       miso
);
  logic [1:0] stages = 0;
  logic [7:0] out = 0;
  // Two for each bit: `sck` rises, then falls.
  logic [4:0] left = 0;
  logic [$clog2(HALF)-1:0] count = 0;
  assign ready = left == 0;
  assign mosi = out[7];

  always_ff @(posedge clk) begin
    stages <= {stages[0], miso};
    done <= 0;
    if (ready) begin
      count <= 0;
      if (valid) begin
        out <= data;
        left <= 16;
      end
    end else if (count != HALF - 1) count <= count + 1;
    else begin
      count <= 0;
      left <= left - 1;
      sck <= !sck;
      if (sck) begin
        // The device changes its bit now, so what is here is from before.
        answer <= {answer[6:0], stages[1]};
        out <= {out[6:0], 1'b0};
        done <= left == 1;
      end
    end
  end

  always_comb assert (left <= 16);
  always_comb assert (count < HALF);
  assert property (@(posedge clk) sck == left[0]);
  assert property (@(posedge clk) done |=> !done);
endmodule
