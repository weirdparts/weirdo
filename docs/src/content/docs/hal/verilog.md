---
title: "Verilog, VHDL and signal capture"
---

## Your own Verilog

Count rising edges on IO26 while the processor does other work.
The FPGA keeps the count. Rust reads it and turns D2 on for odd counts
and off for even counts.

Start with [Diretta in Rust](/hal/diretta/). Keep the `lights` circuit
and add a second core to `weird.toml`.

```toml
[env.prototype.fabric.cores.edges]
source = "fabric/edges.v"
module = "edges"
registers = 2
inputs = { pulse = "IO26" }
```

Create `fabric/edges.v` in the project folder. The first two flip-flops
sample the external signal into the FPGA clock domain. A third remembers
the previous sample so you can detect the change from low to high.

```verilog
module edges (
  input wire clk,
  input wire bus_we,
  input wire [0:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  input wire pulse
);
  reg meta = 0, synced = 0, previous = 0;
  reg [15:0] count = 0;
  reg [31:0] scratch = 0;

  always @(posedge clk) begin
    meta <= pulse;
    synced <= meta;
    previous <= synced;
    if (bus_we && !bus_addr)
      count <= 0;
    else if (synced && !previous)
      count <= count + 1'b1;
    if (bus_we && bus_addr)
      scratch <= bus_wdata;
  end

  assign bus_rdata = bus_addr ? scratch : {16'b0, count};
endmodule
```

If you prefer VHDL, [use this file instead](#vhdl).

Register 0 holds the 16-bit count. It wraps to zero after 65,535.
Writing any value clears it. Register 1 stores whatever you write,
so you can check the connection even without an input signal.

### Try it in a simulation

A **testbench** is a second Verilog file that pretends to be the outside
world. It drives your module's inputs and checks its outputs, with no board.

Open `fabric/edges.v` in the [browser IDE](https://app.weirdware.net/) or the
desktop app and select **Simulate**. The first time, Weirdo writes
`fabric/edges_tb.v` for you, with a 20 MHz clock and tasks that write and
check registers. Replace its `initial` block with this one.

```verilog
  initial begin
    #2;
    repeat (3) begin
      #200 pulse = 1;
      #200 pulse = 0;
    end
    #200;
    check(0, 3);
    write(1, 42);
    check(1, 42);
    write(0, 0);
    check(0, 0);
    $display("Counted three pulses");
    $finish;
  end
```

Select **Simulate** again. **Output** shows `Counted three pulses`, and a new
tab shows every signal over time. `meta`, `synced` and `previous` each follow
`pulse` one clock later. `count` goes up when `synced` is high and `previous`
isn't yet. Change `3` to `4` and simulate again to see a check fail at its
line.

In a terminal, `weirdo sim edges` runs the same testbench. `weirdo sim` runs
every testbench in the project and exits with an error if one fails, so you can
use it in CI. It needs no board, and no other tools unless your testbench is in Python. Add `--waves` to save each
signal to a VCD file in `target/weirdo/sim`, or `--coverage` to list the branches and
signals that [no testbench tries](/ide/build/#see-what-the-testbench-misses). Add
`--built` to run the testbench on
[the circuit that the FPGA tools make](/ide/build/#check-the-built-circuit) too.

You can write the same test in Python. Open `fabric/edges.v`, select **FPGA: New Python
Testbench** in the command palette and replace the last function with this one.

```python
@cocotb.test()
async def counts_pulses(dut):
    await start(dut)
    for _ in range(3):
        dut.pulse.value = 1
        await ClockCycles(dut.clk, 4)
        dut.pulse.value = 0
        await ClockCycles(dut.clk, 4)
    assert await read(dut, 0) == 3
    await write(dut, 1, 42)
    assert await read(dut, 1) == 42
```

[More about simulation](/ide/build/#simulate-a-circuit) and
[testbenches in Python](/ide/build/#write-the-testbench-in-python).

### Read the count in Rust

In `src/main.rs` remove the countdown import and replace everything
inside `main` with this code. Keep the entry attribute and panic handler.

```rust
weird_hal::chip::fabric::registers! {
    struct Edges: 2 {
        0 => count / clear,
        1 => scratch / set_scratch,
    }
}
let board = board::init();
let mut edges = Edges::from(board.fabric.edges);
let mut lights = board.fabric.lights;
lights.write(0);
lights.set_outputs(1);
edges.set_scratch(42);
assert!(edges.scratch() == 42);
edges.clear(0);
loop {
    lights.set(0, edges.count() & 1 != 0);
}
```

Run `weirdo build`. To try it on a board, use a clean digital signal
on [IO26](/reference/pinouts/#diretta) that starts low. Run the program
as in the [timer project](/hal/diretta/#build-and-try-it). Each slow
rising edge should toggle D2. A floating input or a bouncing switch can
produce extra counts. Pulses shorter than a clock period can be missed.

### How the registers work

The generated handle is `fabric::Registers<N>` with `read(index)` and
`write(index, value)`. The macro gives those operations names. For
example, `edges.clear(0)` writes zero to register 0.

Every module gets `clk`, the [fabric clock](/hal/timing/). It defaults to
20 MHz with USB and 10 MHz without it. `inputs` and `outputs` name its
pin ports. `inouts = { sda = "IO5" }` makes a bidirectional pin: the module gets
`sda_in`, `sda_out` and `sda_oe`, and the pad is driven with `sda_out` while
`sda_oe` is high. Drive a constant 0 and switch `sda_oe` for open drain.
`interrupt = true` adds an `irq` output, a level that interrupts while high. With `registers = N` (up to 64) it also gets the four `bus_` ports:
`bus_addr` is the register index, as wide as N needs and at least one bit;
`bus_we` is high for one clock with `bus_wdata` valid; `bus_rdata` must follow
`bus_addr` combinationally. Up to eight cores can have registers. Each gets
`0x100` bytes from `0x60000000`, in name order; the generated `board.rs` states
each address.

Give registers and outputs a reset value in an `initial` block or declaration; the
image loads with them. Do not rely on a reset input.

### SystemVerilog

Give a file the `.sv` ending to use SystemVerilog, such as `logic`,
`always_ff`, `always_comb`, `enum` and `struct`. A `.v` file is plain Verilog.
One project can have both, and a module in one kind of file can use a module
in the other.

`import` works for whole packages and single names.

### VHDL

Give a file the `.vhd` or `.vhdl` ending to use VHDL-2008. Everything on this page works
for it too, from testbenches to captures. This is the edge counter from the top of the
page. Save it as `fabric/edges.vhd` and set `source = "fabric/edges.vhd"` in `weird.toml`.

```vhdl
library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;

entity edges is
  port (
    clk       : in  std_logic;
    bus_we    : in  std_logic;
    bus_addr  : in  std_logic_vector(0 downto 0);
    bus_wdata : in  std_logic_vector(31 downto 0);
    bus_rdata : out std_logic_vector(31 downto 0);
    pulse     : in  std_logic
  );
end entity;

architecture rtl of edges is
  signal meta, synced, previous : std_logic := '0';
  signal count   : unsigned(15 downto 0) := (others => '0');
  signal scratch : std_logic_vector(31 downto 0) := (others => '0');
begin
  process (clk)
  begin
    if rising_edge(clk) then
      meta <= pulse;
      synced <= meta;
      previous <= synced;
      if bus_we = '1' and bus_addr = "0" then
        count <= (others => '0');
      elsif synced = '1' and previous = '0' then
        count <= count + 1;
      end if;
      if bus_we = '1' and bus_addr = "1" then
        scratch <= bus_wdata;
      end if;
    end if;
  end process;

  bus_rdata <= scratch when bus_addr = "1" else x"0000" & std_logic_vector(count);
end architecture;
```

A testbench in VHDL has a name that ends in `_tb.vhd`. **Simulate** writes the first
one for you, with procedures that write and check registers. `report` prints a line in
**Output**. An `assert` with `severity error` or `failure` makes the simulation fail.
End it with `std.env.finish`, or with a `wait;` in every process.

- `module` in `weird.toml` names the entity, and `params` sets its generics.
- An `assert` inside `if rising_edge(clk)`, or outside a process, can be
  [proved](#prove-your-assertions). A build leaves it out.
- The simulator stops with the line if a value leaves its range, such as a 10 in a
  `natural range 0 to 9`.
- VHDL and Verilog can use each other. In VHDL, write `entity work.fifo` for the Verilog
  module `fifo`. In Verilog, use the entity's name and ports with the capitals that the
  VHDL has, and set generics by name to numbers, such as `#(.WIDTH(8))`.
- To capture a field of a record, write `walker.place_x` for the field `x` of the signal
  `place`.

Weirdo reads the packages `std_logic_1164`, `numeric_std`, `math_real`, `textio` and
`std.env`, and the older `std_logic_unsigned` and `std_logic_arith`. It doesn't support
`fixed_pkg`, `float_pkg`, protected types, access types and generics that are types or
functions, and names the line that uses one. `weirdo fmt` formats only Verilog.

### Use more than one file

Split a circuit into as many files as you like. `source` names the file with the
core's module. Weirdo finds the others in `fabric/`, `src/` and their folders by
the modules, packages and interfaces that they define.

```
fabric/
  uart/
    uart.sv         module uart, uses fifo and uart_types
    uart_types.sv   package uart_types
    uart_tb.sv      testbench
  fifo.sv           module fifo
  fifo_tb.py        testbench in Python
  config.vh         `define DEPTH 16
  sine.hex          values for $readmemh
```

- `` `include "config.vh" `` looks beside the file, then in `fabric/`, then in
  the project folder.
- `$readmemh("fabric/sine.hex", table)` and `$readmemb` take a path from the
  project folder. The values become part of the circuit. Use the ending `.hex` or `.mem`.
- Weirdo compiles only the files that a core uses. Give each module its own name.

### Start from a ready-made block

Weirdo has blocks for the parts that most circuits need. `weirdo block sync` puts
one in `fabric/sync.sv` and prints how to use it. In the app, type the block's name
in a module, or open the command palette and choose **FPGA: Add a Block…**. The file
is yours to change.

| Block | What it does |
| --- | --- |
| `sync` | Brings one signal from a pin or another clock to your clock |
| `pulse_sync` | Brings a pulse to another clock |
| `reset_sync` | Lets go of a reset at one clock for every register |
| `handshake` | Brings a word to another clock, with all of its bits together |
| `async_fifo` | A queue of words from one clock to another |
| `fifo` | A queue of words on one clock |
| `edge_detect` | Finds when a signal changes |
| `debounce` | Reads a button without its bounces |
| `tick` | Makes a pulse at a steady rate |
| `uart_tx`, `uart_rx` | Send and receive bytes over a UART |
| `spi_master` | Talks to an SPI device |

Each file has [assertions](#check-your-work-with-assertions) that Weirdo can prove.

### Signals that cross clocks

A pin can change at any time. So can a signal that another clock sets. A register
that reads it at the wrong moment can take a while to settle, and two registers
that read it can disagree. This only happens once in a while on the board, and
never in a simulation.

Every build looks for these signals and names the line:

```console
$ weirdo build
fabric/presses.v:8:9: warning: `button` comes from a pin and can change at any time. 4 register bits read it and may not agree. Pass it through a `sync` block first.
```

In the app, the warning is also in **Problems** and in the **Circuit** tab. Put the
cursor on it and press <kbd>Ctrl</kbd>+<kbd>.</kbd> or <kbd>⌘</kbd>+<kbd>.</kbd>,
then choose **Add a sync block**. This adds the block and changes your registers
to read what comes out:

```verilog
  wire button_synced;
  sync sync_button (.clk(clk), .in(button), .out(button_synced));
  always @(posedge clk)
    if (button_synced) count <= count + 1;
```

Several bits that belong together can't each go through a `sync`, because they
could arrive at different clocks. Use `handshake` or `async_fifo`. Weirdo stays
quiet about a counter in Gray code, and about data that holds still until a signal
that crossed says it is ready.

If you know that a crossing is safe, put `(* async_reg = "true" *)` before the
register that reads it.

### Check your work with assertions

An assertion says what must always be true. Put it in a `.sv` file, next to the
code it is about.

```systemverilog
  // The count never passes the limit.
  always_comb assert (count <= LIMIT);

  // Every request gets an answer two clocks later.
  assert property (@(posedge clk) disable iff (rst) request |-> ##2 answer);
```

The simulator checks them on every run and names the line of one that fails. A
build leaves them out, so they take no space on the FPGA. Weirdo knows `|->`,
`|=>`, delays such as `##2`, `disable iff`, named properties and default clocks.
It warns about a property that uses anything else, such as `[*3]` or `until`, and
doesn't check it.

### Prove your assertions

A simulation checks the inputs that your testbench tries. A proof checks all of
them. Weirdo looks for inputs that break an assertion, starting from the registers'
start values, and shows you the shortest way to do it.

Select **Prove** in the app, or run `weirdo prove`. This first-in, first-out
buffer has a bug. It forgets to check that it isn't empty:

```systemverilog
module fifo (
  input  logic       clk, push, pop,
  input  logic [7:0] din,
  output logic [7:0] dout,
  output logic       empty, full
);
  logic [7:0] mem [0:3];
  logic [2:0] wr = 0, rd = 0;
  wire  [2:0] used = wr - rd;

  assign empty = used == 0;
  assign full  = used == 4;
  assign dout  = mem[rd[1:0]];

  always_ff @(posedge clk) begin
    if (push && !full) begin
      mem[wr[1:0]] <= din;
      wr <= wr + 1;
    end
    if (pop) rd <= rd + 1;
  end

  always_ff @(posedge clk) assert (used <= 4);
  always_ff @(posedge clk) cover (full);
endmodule
```

```console
$ weirdo prove fifo
fabric/fifo.sv:23: error: this assertion fails at clock 2 in fifo
Wrote target/weirdo/prove/fifo-23.vcd
fabric/fifo.sv:24: reached at clock 5 in fifo
Wrote target/weirdo/prove/fifo-24.vcd
Error: not everything could be proved
```

The file has the signals that lead to the failure. The app opens them at the
clock that matters. Here `pop` is high while the buffer is empty. Change the line
to `if (pop && !empty)`, prove again, and it says `proved`.

| Result | Meaning |
| --- | --- |
| proved | No inputs can ever break it |
| holds for 20 clocks, but is not proved | Nothing breaks it in the first 20 clocks. It could still fail later |
| fails at clock 2 | These inputs break it |
| reached at clock 5 | A `cover` statement can happen, and this is how |
| not reached within 20 clocks | Nothing makes the `cover` statement happen that soon |
| gave up after 60 seconds | The circuit is too hard. Wide multipliers often are |

An assertion that holds but isn't proved often needs help. Add assertions about
the registers it depends on, such as `assert (state < 5)`. Weirdo uses each one
to prove the others. `weirdo prove --clocks 40` looks further from the start.

Use `assume` for what the rest of the circuit promises about your inputs:

```systemverilog
  always_comb assume (!(push && full));
```

When you prove a module that contains this one, Weirdo checks that it keeps the
promise. Put code that only a proof needs inside `` `ifdef FORMAL ``. A build and a
simulation skip it. There you can use `$past`, `$rose`, `$fell` and `$stable`,
and assertions work in `.v` files too.

A proof covers one module and the modules in it, and doesn't need a testbench.
It treats every register without a start value as unknown. If a module has more
than one clock, their edges can come in any order.

### Mastering the processor's bus

`master = true` gives one core an AHB-lite master port into the processor's
memory map, the way the DMA controller reaches SRAM and peripherals:

```toml
[env.prototype.fabric.cores.copier]
source = "fabric/copier.v"
module = "copier"
registers = 4
master = true
```

The module gets outputs `m_haddr[31:0]`, `m_htrans[1:0]`, `m_hwrite`,
`m_hsize[2:0]`, `m_hburst[2:0]` and `m_hwdata[31:0]`, and inputs `m_hrdata[31:0]`,
`m_hready` and `m_hresp`. A transfer starts when `m_htrans` is `2'b10` (non-sequential)
on a clock where `m_hready` is high; its data phase ends on the next such clock.
Addresses are the processor's: SRAM from `0x20000000`, peripherals from `0x40000000`.

## Building

Both `weirdo build` and the [browser IDE](https://app.weirdware.net/) build your
circuit from the same files. A mistake shows the file and line, such as
`fabric/edges.v:12: error: syntax error`. The IDE also shows mistakes
[as you type](/ide/#fix-a-mistake).

### On your computer

`weirdo build` writes the top-level design, has the fabric toolchain place and
route it, and keeps the image under `target/weirdo/<env>/fabric-<hash>/`, with the
generated `top.v`, `board.pcf` and the build logs. It is rebuilt only when the
design or the toolchain changes. Small designs take a few seconds; dense designs
can take minutes.

The fabric toolchain, `ag32-fabric`, is released by date and pinned by the
project's `[toolchain] version`; 2026.12.07 is the first release that has it.
To build with another one, such as the source on `main`, set
`WEIRDO_AG32_FABRIC` to its directory: an unpacked `ag32-fabric` release, or
`crates/weird-agrv2k` of a weirdo checkout, which weirdo then compiles and runs
with the Yosys of the pinned release.

Pin `[toolchain] version = "2026.12.25"` for the current PWM core, pin clocks,
registered clock enable, timing and pin settings, `scope` and placement fixes.
The packaged engine includes these changes, corrected full-word read-during-write
policies, registered masked RAM and Yosys. Older releases get signed operands of
different widths wrong in adders, subtractors and comparisons.

The toolchain archives are release assets of the weirdo repository. While that
repository is private, weirdo downloads them with the token in `GH_TOKEN` or
`GITHUB_TOKEN`, or with the GitHub CLI's login (`gh auth login`).

### In the browser

Open a Diretta project. Press F1 and choose
**FPGA: New Verilog Circuit** or **FPGA: New VHDL Circuit** to add a file in `fabric/` and its section in
`weird.toml`, or create both yourself. **Build** compiles the circuit, then the
firmware. The first circuit downloads about 45 MB of FPGA tools, which then work
offline. The browser keeps your last 20 circuits, so a firmware edit doesn't
build the circuit again.

Every [library core](/hal/ag32/#fabric-cores), [clock](/hal/timing/#clock) and pin setting
works in the browser as it does on the desktop.

### In Arduino and MicroPython

Rust gets a handle for each core. A sketch or Python program reads a core through its
address. The build prints it, such as `registers at 0x60000000`. In Arduino, use a pointer.

```cpp
auto edges = reinterpret_cast<volatile uint32_t *>(0x60000000);
```

In Python, use `mem32`. This prints the number of pulses twice a second.

```python
import time
from machine import mem32

while True:
    print(mem32[0x60000000])
    time.sleep_ms(500)
```

Only use addresses that the build prints. Reading one where there is no core stops the
program until you press **RESET**. If you add or rename cores, check the
addresses again.

The library's own cores have [ready-made drivers](/hal/ag32/#in-arduino-and-micropython) in both
languages, such as `Serial1` for `uart1`.

MicroPython keeps your circuit, compressed, in the same 36 KiB as your Python files and some of
the drivers. If they don't fit, make one of them smaller. A plain project leaves about 16 KiB. One
with a UART, I2C, SPI, PWM and CAN leaves about 4 KiB.

### Pins, space and speed

`weirdo circuit` prints what your circuit uses and its slowest path, with the
lines they come from. The [Circuit tab](/ide/build/#see-your-circuit) in the IDE
shows the same, draws a schematic, and shows [where the circuit sits on the
FPGA](/ide/build/#see-where-it-sits-on-the-fpga).

```
Pins
  IO1            output   blinker.out              fabric/blinker.sv:3
  IO26           input    edges.pulse              fabric/edges.v:7

Space
  LUTs           160 of 2112 (8%)
  Registers      81 of 2112 (4%)
  Memory blocks  0 of 1 (0%)

Speed
  clk            up to 122.7 MHz, runs at 20 MHz
  processor bus  up to 107.7 MHz, runs at 20 MHz

Slowest path: 8.2 ns (3.4 ns logic, 4.8 ns routing)
  8.2 ns         5 LUTs   edges.synced             fabric/edges.v:9
  to register             edges.count[14]          fabric/edges.v:10

Least time to spare
  41.8 ns                 edges.count              fabric/edges.v:10
  45.9 ns                 blinker.count            fabric/blinker.sv:6
```

The time to spare is what is left of the clock when a signal's next value
arrives. Below zero, the signal is too slow for its clock.

If a clock can't go as fast as it runs, shorten the slowest path. Put a register
in the middle of it, or do less work in one clock. If your circuit waits before it
uses the result, [give the path more clocks](/hal/timing/#give-a-slow-path-more-time).
`weirdo circuit --json` also prints every part and connection, with their places on the FPGA.

A clock can't drive a pin directly. `assign out = clk;` stops the browser's
build with an error. Toggle a register and put that on the pin.

## Capture signals on the board

`[fabric.capture]` records signals from inside your modules while the circuit
runs. The IDE reads them over USB and
[shows them as waves](/ide/build/#capture-signals-on-the-board).

```toml
[env.prototype.fabric.capture]
signals = ["edges.count[7:0]", "edges.synced", "blinker.out"]
```

Name the core and then its signal. For a signal further inside, put the names of
the module instances in between, such as `edges.filter.state[1:0]`. A signal with
more than one bit needs its range. For a library core you can record its pins,
such as `lights.p0`.

- A capture holds 512 samples of up to 18 bits.
- You can list up to 32 signals, and choose in the IDE which ones to record. If
  they have more than 18 bits together, each signal takes up to 18 LUTs and a few
  registers.
- It uses the one memory block that works at USB clock speeds. If your circuit
  or a `scope` core uses a memory block too, the build stops.
- The circuit needs a `usb0` core. `external_clock` doesn't work with it.
- Signals pass through a few registers first, so they all show up a few clocks
  late, by the same amount.
- The modules need a port list in parentheses, and connections by name.
- Your program keeps its serial port. The USB driver answers the IDE.

[**Compare**](/ide/build/#compare-the-board-with-a-simulation) checks a capture
against your code. It needs one clock per sample, and modules whose registers
all change on the rising edge of `clk`.

### Set signals on the board

`controls` lists signals that
[you can set from the IDE](/ide/build/#change-signals-while-the-circuit-runs)
while the circuit runs. It works with or without `signals`.

```toml
[env.prototype.fabric.capture]
controls = ["dimmer.limit[7:0]", "dimmer.enable", "dimmer.fade.level[7:0]"]
```

- You can list up to 32 controls of up to 32 bits each.
- A register takes your value at every clock, after everything else in its `always`
  block. If the block has an asynchronous reset, the reset still wins.
- A wire takes it instead of its expression, and an input of a module instead of
  what is connected to it. An input from a pin works too, for library cores as well.
- You can't set `clk`, another signal that registers use as a clock, or the
  `bus_` signals. For a signal that comes out of a module instance, name the signal
  inside that instance.
- Without a set value, the circuit does what your code says. Controls take
  about 5 LUTs and 2 registers for each bit, and can make the slowest path longer.
- Simulations, proofs and the schematic leave the controls out.

### Older Rust projects

A Rust project keeps its own copy of the SDK. If you made yours with Weirdo 0.1.3
or earlier, create a new project and copy its `vendor/weird-hal` over yours.

## Logic analyzer

Use the [three-core example](/hal/ag32/#fabric-cores) for this section.
It defines `dim` and `console` and leaves IO26 free.

A `scope` core records up to eight signals into 512 samples of block RAM around a
trigger, like AGM Supra's on-chip analyzer. Each probe is a free board pin or
another core's pin, written `core.pin`:

```toml
[env.prototype.fabric.cores.la]
core = "scope"
pins = { p0 = "dim.out", p1 = "console.tx", p2 = "IO26" }
```

```rust
let mut la = board.fabric.la;
la.arm(0b001, 0b001, 300, 1); // trigger on p0 high, 300 samples after, every clock
while !la.done() {}
let mut samples = [0u8; weird_hal::chip::fabric::SCOPE_SAMPLES];
let (count, trigger) = la.read(&mut samples); // oldest first; bit n is p<n>
```

Probes pass through two registers, so a sample shows a signal two clocks late. On
the board, a `pwm` core with a 10-tick period and 3 high recorded as runs of
exactly 3 and 7 samples.
