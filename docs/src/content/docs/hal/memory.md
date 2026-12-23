---
title: "AG32 block RAM"
---

Use block RAM to store a table or a buffer of samples inside the FPGA.
This page shows which memory layouts the toolchain recognizes in
[your Verilog module](/hal/verilog/). Start with one read and one write
on the same clock.

For the 10 MHz examples, [remove the USB circuit](/hal/ag32/#usb-serial)
from a new Diretta project. USB needs a system clock of at least 20 MHz.

## Full-word block RAM

A single `reg [15:0] words [0:511]` maps to one physical x18 RAM block.
For 512 x 16 memory at 10 or 20 MHz, use the 8 MHz external oscillator,
SRAM boot and an explicit `BEL = "X13Y4_BRAM"`
attribute on the memory. Set `clock_mhz` under `[env.prototype.fabric]` to
select the fabric rate. Port B stays inactive and both write lanes are enabled.

Reads are synchronous, with one clock of latency. The tested CPU readout uses
no additional output register and issues a separate settling transaction before
reading its data register. Write every word before its first read; startup
contents are outside this qualification. Separate ports, collisions and other
physical widths or clock rates need their own qualification. Dynamic lane masks
use the separate profile below, which remains limited to 10 MHz.

## Read-during-write policies

Use toolchain `2026.12.10-r2` for full-word write-first or no-change behavior.
R1 silently mapped both policies to read-first. Existing projects must update
their explicit `[toolchain] version` with a CLI that recognizes R2.

The packaged R2 read-policy tests used a single 512 x 18 Port-A array at `X13Y4_BRAM`, HSE
8 MHz, 10 MHz fabric clock and SRAM boot. During a write, read-first returns
the old contents at the write address, write-first returns the newly written
word, and no-change retains the previous output. These logical policies keep
the same read clock latency, including consecutive writes. The source engine also supports explicit
initial values for full-word arrays at 10 and 20 MHz, as described below.
For memories with unspecified contents, write each word before reading it.

## Masked block RAM

The Diretta toolchain supports one 512 x 18 memory with two independent
nine-bit write lanes. Use a 10 MHz fabric clock, SRAM boot and an
explicit memory placement at `X13Y4_BRAM`. Register the address, data, mask and
write strobe together before the memory access:

```verilog
(* ram_style="block", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
reg [8:0] address=0;
reg [17:0] data=0, q=0, qout=0;
reg [1:0] mask=0;
reg write_enable=0;
always @(posedge clk) begin
    address <= next_address;
    data <= next_data;
    mask <= next_mask;
    write_enable <= next_write;
    if (write_enable && mask[0]) words[address][8:0] <= data[8:0];
    if (write_enable && mask[1]) words[address][17:9] <= data[17:9];
    q <= words[address];
    qout <= q;
end
```

The `next_*` signals are inputs from your custom core. The write occurs one
clock after they are sampled. Mask 00 preserves the word; 01 and 10 update
one lane; 11 updates both. Allow the staged address and registered readout to
settle before observing `qout`. The qualified CPU probe issues a separate
settling transaction before its read.

With the source engine, the same registered Port-A interface accepts a known
initial value for every word at either 10 or 20 MHz. The first masked write
preserves the initialized nine bits in each disabled lane. To supply initial
contents, add an `initial` loop like the one below to the masked array. Use
the same rising-edge clock for the address, data, mask, strobe and memory.

The packaged R2 masked profile uses 10 MHz and requires a full first write
before a partial update to a word with unspecified contents. R2 rejects a
nonzero initializer for masked RAM. Direct MCU write inputs, alternate
sites and split clocks remain outside the registered profile.

## Initial contents for full-word block RAM

With the source engine selected through `WEIRDO_AG32_FABRIC`, a writable
512-word, 18-bit array at `X13Y4_BRAM` can specify known initial values for
every word. The verified configuration uses full-word writes on Port A and
a 10 or 20 MHz MCU bus clock. This initializer passed first-read checks
on Diretta with read-first, write-first and no-change RAM at both rates.

```verilog
(* ram_style="block", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
integer i;
initial for (i = 0; i < 512; i = i + 1)
    words[i] = 18'h15555 ^ (i * 18'h135);
```

The packaged 2026.12.10-r2 engine refuses this nonzero initializer.

## Independent block RAM read and write addresses

With the source engine selected through `WEIRDO_AG32_FABRIC`, use
`ram_style="ag32_sdp18"` for a 512 × 18 RAM with a synchronous Port-A read
and a full-word Port-B write. Pin the array to `X13Y4_BRAM` and use the same
rising edge for both ports. The MCU bus clock supports 10 or 20 MHz. To run
the RAM on a separate core clock, set `clock_mhz = 10` with `core_mhz = 20`,
or `clock_mhz = 20` with `core_mhz = 10`, under `[env.prototype.fabric]`.
These combinations use the Diretta's 8 MHz crystal.

```verilog
(* ram_style="ag32_sdp18", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
reg [17:0] q;
always @(posedge clk) begin
    if (write_enable) words[write_address] <= write_data;
    q <= words[read_address];
end
```

The board-tested design registers the write address, write data and enable
before they reach the RAM. A read of the address being written returns its
old word on that edge. A later read sees the new word. Write each address
before relying on its contents after SRAM configuration.

For two independent nine-bit Port-B write enables, use
`ram_style="ag32_sdp18_masked"`. Register the Port-A read address and the
Port-B address, data, lane enables and write strobe on the MCU bus clock.

```verilog
(* ram_style="ag32_sdp18_masked", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
reg [17:0] q;
always @(posedge clk) begin
    if (write_enable && lanes[0]) words[write_address][8:0] <= write_data[8:0];
    if (write_enable && lanes[1]) words[write_address][17:9] <= write_data[17:9];
    q <= words[read_address];
end
```

A disabled lane retains its previous nine bits. A read at the write address
returns the old full word on the write edge for all four lane combinations.
For initialized storage, set all 512 words in Verilog. After powered SRAM
configuration, the first partial write preserves the initialized bits in
each disabled lane. If Port A reads the same address on that first write edge,
it returns the full initialized word. A later read returns the merged word.
Place this loop after the array declaration to set the initial contents.

```verilog
integer i;
initial for (i = 0; i < 512; i = i + 1)
    words[i] = 18'h15555 ^ (i * 18'h135);
```

## Two writes on one clock

Use `ag32_2w1r18` for two independently enabled full-word writes and one
synchronous read. Port A reads and writes at the same address. Port B has
a separate address and data input. Use the 10 or 20 MHz MCU bus clock at
`X13Y4_BRAM`.

```verilog
(* ram_style="ag32_2w1r18", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
reg [17:0] q;
always @(posedge clk) begin
    if (write_a) words[address_a] <= data_a;
    if (write_b) words[address_b] <= data_b;
    q <= words[address_a];
end
```

When both writes target different addresses, both words update on that edge.
When their addresses match, the later assignment in the clocked process wins.
In the example B wins. The read returns the old A word, including on a write
edge. The tested design stages the write inputs and writes every address
before reading its contents.
