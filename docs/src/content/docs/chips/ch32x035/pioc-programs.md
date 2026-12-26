---
title: "Writing PIOC programs"
---

You can write a PIOC program in two ways, and both compile with your
firmware:

- `#[pioc::program]` compiles a module written in a small subset of Rust.
  Start here.
- `pioc!` assembles WCH's WASM53B assembly. Use it when you want to place
  every instruction yourself, or to reuse WCH's examples.

Both produce the same `Program` value. `Pioc::run` loads either, the
simulator runs either, and one firmware can mix them.

| | `#[pioc::program]` | `pioc!` |
| --- | --- | --- |
| You write | `u8`, `u16`, `bool` and `[u8; N]` variables, `if`, `match`, loops, functions | Instructions, labels and `EQU`s |
| Registers | Allocated for you; `static`s are shared with the host through typed handles | You pick `SFR_DATA_REG` numbers and document them |
| Timing | Exact delays (`delay_us(10)` is 480 clocks); everything else costs what the generated code costs, which you can read in `ASM` | Every clock is yours |
| Escape hatch | `asm!` for a few instructions inline | |
| Tooling | rustfmt formats the module; errors point at your line | Errors point at the line and column of the literal |

The PIOC itself is described in [PIOC](/chips/ch32x035/pioc/), which also
covers the pins, the board `[pioc]` section and the `Pioc` driver.

## Rust with `#[pioc::program]`

### A first program

This program drives a square wave on IO0. The host sets the half period
through a shared variable and can ping the program over the mailbox without
stopping the wave:

```rust
use weird_hal::pioc::program;

#[program]
mod square {
    /// Half period in microseconds; the host may change it at any time.
    pub static mut HALF_US: u16 = 500;
    /// Completed periods, wrapping at 65536.
    pub static mut PERIODS: u16 = 0;

    fn main() -> ! {
        IO0.set_output();
        loop {
            IO0.toggle();
            delay_us(HALF_US);
            if IO0.is_low() {
                PERIODS += 1;
            }
            // Answer a ping with ping + 1.
            if let Some(ping) = host::try_recv() {
                host::send(ping + 1);
            }
            if !host::reply_pending() {
                host::clear_interrupt();
            }
        }
    }
}
```

On the main core:

```rust
let mut pioc = board::pioc!(p).ok().unwrap();
pioc.run(&square::PROGRAM)?;          // reset, copy, verify, start
pioc.set(square::HALF_US, 100);       // 5 kHz from now on
let pong = pioc.transact(41).await;   // 42
let periods = pioc.get(square::PERIODS);
```

The module body never runs on the main core. The macro reads it, compiles it
to PIOC code and replaces it with the module the host uses:

| Item | What it is |
| --- | --- |
| `PROGRAM` | The assembled `Program`, for `Pioc::run`, `Pioc::load` or `Sim::with_program` |
| `ASM` | The generated WASM53B source, as a `&str`. Print it to see what your code became |
| `CLOCK_HZ` | The clock the delays assume |
| Each `static` | A `Shared<T>` handle with the same name, type and visibility, for `Pioc::get`/`set` and `Sim::get`/`set` |
| Each `#[command]` | A function with the same arguments, for `Pioc::call` and `Sim::call` |
| Each `Queue<N>` | A `ToPioc<N>` or `ToHost<N>` handle, for `Pioc::push` or `Pioc::pop` |
| Each `const` | Unchanged, so the host can use the same command codes |

The macro finds the PIOC types through `weird_pioc`, `weird_hal::pioc` or
`weird_hal_wch::pioc`, whichever your crate depends on. Override that with
`#[program(crate = path::to::pioc)]`. `#[program(clock_hz = 24_000_000)]`
changes the clock the delays are computed for. weird-hal runs the CH32X035 at
48 MHz, which is the default.

Since the body is not compiled as normal Rust, statics need no `unsafe`, and
`+` wraps instead of panicking on overflow.

### How a program uses the PIOC

The PIOC has no RAM besides its registers. Its only writable memory is the
32 shared data registers, `SFR_DATA_REG0` to `SFR_DATA_REG31`, which the host
can also read and write. The compiler places everything there:

- `static`s take registers from `SFR_DATA_REG0` up, in declaration order.
  `#[reg(5)]` pins one to a register, for a layout the host or a C program
  depends on.
- Each function's parameters, locals and temporaries form a frame at the top
  of the register file. A function's frame sits below the frames of every
  function that calls it, so a call never overwrites its caller's locals.
  Functions that never call each other share registers.
- Locals of a block are freed when the block ends.

If statics and the deepest chain of frames need more than 32 registers, the
build fails and names the function. Use fewer locals, `u8` instead of `u16`,
or shorter-lived variables.

The PIOC's return stack holds six entries and has no room for data, so:

- Calls may nest at most six deep, counted from `main`. The compiler checks
  this and prints the deepest chain. `#[inline]` functions are copied into
  their callers and do not count.
- Recursion is a compile error.

Values are computed in the PIOC's single working register `A`. Programs
start at `main`, which first runs the static initializers. If `main` returns,
the PIOC sleeps.

### The language in brief

The [PIOC Rust reference](/chips/ch32x035/pioc-language/) covers every
item, type, operator, statement and built-in. In brief:

- **Items.** `static` and `static mut` variables (`u8`, `u16`, `bool`,
  `[u8; N]`), `const` items, functions and `fn main()`. Nothing from outside
  the module.
- **Values.** `u8` and `u16` arithmetic wraps. Multiply only by constants,
  divide only by constant powers of two, shift by constants. Comparisons are
  unsigned.
- **Control flow.** `if`/`else`, `match` on `u8` and `bool`, `loop`,
  `while`, `for` over ranges, labelled `break` and `continue`, and
  functions, with no recursion and at most six nested calls.
- **Pins.** `IO0` and `IO1` have `set_output`, `set_high`, `set_low`,
  `set(bool)`, `toggle`, `is_high`, `wait_high`, `wait_rise` and a few more.
  `set(bool)` is a single write, so the pin changes on the same clock for
  either value.
- **Host.** `#[command]` functions with `host::poll()` or `host::serve()`, queues, and the
  mailbox itself: `host::recv`, `host::reply`, `if let Some(c) = host::try_recv()` and more.
- **Time.** `delay_cycles`, `delay_ns`, `delay_us` and `delay_ms`, exact to
  the clock for constants. `delay_us` also takes a variable.
- **Hardware access.** `sfr::read`, `sfr::write`, `sfr::set_bit` and
  `sfr::bit` for any PIOC register, `sram::read` for data in the PIOC SRAM,
  and `asm!` for inline WASM53B with `{variable}` substitution.

The reference ends with longer examples: a command interpreter, a UART
transmitter whose every edge lands on an exact clock, a table read from SRAM,
and the NEC infrared transmitter rewritten from the ready-made assembly
program. Each one runs as a simulator test in the repository.

### Timing

Every PIOC instruction takes one clock, and jumps, calls, returns and taken
skips take two. The generated code is deterministic: the same source always
gives the same instructions. A few costs:

| Code | Clocks |
| --- | --- |
| `x += 1` on a `u8` | 1 |
| `w += 1` on a `u16` | 4 |
| `if x == 3 { ... }` | 3 to enter, 4 to skip |
| `if flag { ... }` on a `bool` | 2 to enter, 3 to skip |
| `for _ in 0..8 { ... }` | 2 to start, 3 per pass (2 on the last) |
| `loop { ... }` | 2 per pass, for the jump back |
| A call to a non-inline function | About 2 per simple argument, 2 for `CALL`, 2 for `RET` |

Weirdo shows the clocks of your own code beside each line. For a protocol, state the
times that it allows and the build checks them on every path:

```rust
timing! {
    IO0 high: 250..=550 ns, 650..=950 ns;
    IO0 low: 300..=1000 ns, 280 us..;
}
```

[Prove the timing](/chips/ch32x035/pioc-language/#prove-the-timing) has all the rules. It
also shows how to make both ways of an `if` take the same time.

Programs longer than 1024 words cannot use conditional jumps everywhere,
because those stay within a 1024-word page. The compiler then uses a skip
and a `JMP` for every condition, which costs one more clock whether or not
the branch is taken. Delays keep their exact length. Few programs get that
long.

### Sharing variables with the host

`Pioc::get` and `Pioc::set` read and write a static by its handle. The
simulator's `Sim::get` and `Sim::set` do the same.

```rust
pioc.set(square::HALF_US, 250);
let n: u16 = pioc.get(square::PERIODS);
```

Two things to know:

- The program writes the initial value of its statics when it starts. `run`
  waits for that, so a `set` right after it is kept. After `load` and
  `start`, wait 10 microseconds before you call `set`. The hardware ignores
  writes while the PIOC is in reset.
- A `u16` or an array is read and written one register at a time, so the
  host can see half of an update the PIOC is making. Use a
  [command](#commands) to hand over values that must stay consistent.

### Errors

Mistakes are compile errors at the code that caused them:

```text
error: the PIOC has no multiplier: multiply by a constant
  --> src/main.rs:31:28
   |
31 |             let area = w * h;
   |                            ^

error: calls nest 7 deep (main -> a -> b -> c -> d -> e -> f -> g); the PIOC stack holds 6. Mark helpers #[inline]

error: out of data registers: statics use 30 and the locals of `scan` and its callers need 5; the PIOC has 32. Use fewer locals, smaller types, or pin statics low with #[reg(n)]
```

## Assembly with `pioc!`

`pioc!` assembles WASM53B source when your firmware compiles. This program
toggles IO0 as fast as it can and answers each host command with the
command plus one:

```rust
use weird_hal::pioc::{Program, pioc};

const SQUARE: Program<'static> = pioc!(
    r#"
            BS    SFR_PORT_DIR, SB_PORT_DIR0    ; IO0 is an output
    LOOP:   BTSS  SFR_SYS_CFG, SB_DATA_SW_MR    ; answer read by the host?
            BC    SFR_SYS_CFG, SB_INT_REQ       ; then drop the request
            MOVL  1 << SB_PORT_OUT0
            XOR   SFR_PORT_IO, F                ; toggle IO0
            BTSS  SFR_SYS_CFG, SB_DATA_MW_SR    ; a host command?
            JMP   LOOP
            MOV   SFR_CTRL_WR, A                ; take it (clears the flag)
            ADDL  1
            MOVA  SFR_CTRL_RD                   ; answer command + 1
            BS    SFR_SYS_CFG, SB_INT_REQ       ; and wake the host
            JMP   LOOP
    "#
);

let mut pioc = board::pioc!(p).ok().unwrap();
pioc.run(&SQUARE)?;                  // reset, copy, verify, start
let reply = pioc.transact(41).await; // 42, woken by the PIOC interrupt
```

Assembly errors become compile errors with the line, column and a caret:

```text
error: PIOC assembly, line 3, column 3: unknown instruction `MOVLW`; did you mean `MOVL`?
```

The macro also accepts one string literal per line, which puts each error on
its exact line. `pioc!(file = "src/proto.asm")` reads the source from a file,
and that file may `INCLUDE` other files. `Program::label("LOOP")` returns a
label's address and works in `const` context.

The ready-made programs in
[`crates/weird-pioc-programs/asm`](https://github.com/weirdparts/weirdo/tree/main/crates/weird-pioc-programs/asm)
are longer examples.

### Assembly syntax

The assembler follows WCH's WASM53B syntax from the RISC8B manual:

- Mnemonics and symbols are case-insensitive, and symbols have at most 20
  characters.
- `NAME EQU expr` defines a constant. `LABEL:` defines a label. In the first
  column, a label also works without the colon.
- The directives are `ORG`, `DW`, `DB` (the same as `RETL`), `INCLUDE` and
  `END`.
- Comments start with `;`.
- Write numbers as `0x5A`, `H'5A'`, `0b101`, `B'101'`, `0d43`, `D'43'`,
  `43` or `'a'`.
- Expressions evaluate right to left: `2 * 7-4` is 6. Parentheses also work.
- All aliases work (`GOTO`, `INCF`, `BTFSS`, ...).

A comment that starts with `timing:` is a rule that the assembler checks on every path
through the program. It has one rule of
[`timing!`](/chips/ch32x035/pioc-language/#prove-the-timing), and the places in it are labels:

```asm
; timing: IO0 high: 250..=550 ns, 650..=950 ns
; timing: IO0 falls -> SAMPLE: 13..=15 us
; timing: clock: 48 MHz
```

The assembler can't see which registers the host changes. It counts on those that your program
sets, and takes the others as unknown.

The assembler predefines every SFR, bit and `WAITB` name from WCH's
`PIOC_INC.ASM`, so `INCLUDE PIOC_INC.ASM` needs no file. WCH's example
programs assemble unchanged.

The assembler checks more than WASM53B does:

- Code starts at address 1, because the PIOC never executes word 0, and a
  nonzero word 0 is an error.
- Conditional jumps (1 Ki-word page) and `CMPZ` targets (256-word page) must
  stay in their page.
- `JMP` and `CALL` targets must lie inside the 2048 words.
- `MOVIP` and `MOVIA` take 8-bit addresses.
- The assembler refuses `WRCODE` and `EXEC`, because that encoding is `BCTC`
  on the PIOC.

## Commands and queues

Your main program needs a way to tell the PIOC what to do and to get data back. In Rust,
you don't have to agree on bytes and registers for that. Write a function, and the main
program calls it.

### Commands

Put `#[command]` before each function that the main program may call:

```rust
#[program]
mod lamp {
    static mut RED: u8 = 0;
    static mut GREEN: u8 = 0;
    static mut BLUE: u8 = 0;
    static mut SHOWN: u16 = 0;

    /// Shine in this color.
    #[command]
    fn color(red: u8, green: u8, blue: u8) {
        RED = red;
        GREEN = green;
        BLUE = blue;
    }

    /// How often the lamp has shown a color.
    #[command]
    fn shown() -> u16 {
        SHOWN
    }

    fn main() {
        loop {
            // send the color, then
            SHOWN += 1;
            host::poll();
        }
    }
}
```

`host::poll()` runs a command if one waits. Call it at a point in your loop where the pins
can spare the time. `host::serve()` waits for a command, for a program with nothing else to do.

The macro makes a function with the same name and arguments for the other side:

```rust
pioc.run(&lamp::PROGRAM)?;
pioc.call(lamp::color(255, 80, 0)).await;
let shown: u16 = pioc.call(lamp::shown()).await;
```

In an Arduino sketch:

```cpp
pioc.call(lamp::color(255, 80, 0));
uint16_t shown = pioc.call(lamp::shown());
```

`call` returns after the function is done. All arguments arrive together, and a `u16` result
is never half old and half new. `blocking_call(command, clocks)` does the same without
async, and restarts the program if it takes too long.

A program with commands can't also use `host::recv` or `host::reply`. They share the mailbox.
[Commands](/chips/ch32x035/pioc-language/#commands) has the types that you can use.

### Queues

A command makes the main program wait. For a stream of bytes, use a queue. One side puts
bytes in and the other takes them out, each at its own time:

```rust
#[program]
mod port {
    pub static TX: Queue<8> = Queue::new();
    pub static RX: Queue<8> = Queue::new();

    fn main() {
        loop {
            if let Some(byte) = TX.pop() {
                // send it, then answer
                RX.push(byte);
            }
        }
    }
}
```

| | Rust | Arduino |
| --- | --- | --- |
| Put in one byte, if there is room | `pioc.try_push(port::TX, byte)` | `pioc.push(port::TX, byte)` |
| Put in many, and wait for room | `pioc.push(port::TX, b"Hello").await` | `pioc.push(port::TX, bytes, length)` |
| Take one out, if there is one | `pioc.try_pop(port::RX)` | `pioc.pop(port::RX, byte)` |
| Wait for one | `pioc.pop(port::RX).await` | |
| How many | | `pioc.available(port::RX)`, `pioc.availableForWrite(port::TX)` |

A queue takes its size and two more of the 32 registers. If `RX` is full, `RX.push(byte)`
returns `false` and drops the byte. Count those, as the ready-made `uart.rs` does, to see
whether the main program is fast enough.

## The mailbox

You need this for assembly, or for a protocol of your own.

The mailbox is one byte each way. The host writes a command to `SFR_CTRL_WR`,
which sets `SB_DATA_MW_SR`. The program reads the command, which clears the
flag. The program writes its answer to `SFR_CTRL_RD`, which sets
`SB_DATA_SW_MR`, and raises `SB_INT_REQ` to interrupt the host. In Rust without
`#[command]`, the typical loop is

```rust
loop {
    let command = host::recv();
    // work
    host::reply(answer);
}
```

and in assembly

```text
IDLE:   WAITB WB_DATA_MW_SR_1           ; host wrote SFR_CTRL_WR
        MOV   SFR_CTRL_WR, A            ; read it (clears SB_DATA_MW_SR)
        ...                             ; work
        MOVA  SFR_CTRL_RD               ; answer (sets SB_DATA_SW_MR)
        BS    SFR_SYS_CFG, SB_INT_REQ   ; interrupt the host
        WAITB WB_DATA_SW_MR_0           ; until the host reads it
        BC    SFR_SYS_CFG, SB_INT_REQ
        JMP   IDLE
```

The driver's side of the protocol:

- `try_receive` reads `SFR_CTRL_RD`, which clears `SB_DATA_SW_MR`. The host
  never writes `SFR_CTRL_RD`.
- As in WCH's examples, the program raises `SB_INT_REQ` with each answer and
  drops it once it sees the host's read (`SB_DATA_SW_MR` back at 0).
- Async waits finish only on `SB_INT_REQ`, and the interrupt keeps re-firing
  while it stays set.
- The transact calls first discard answers nobody collected, because a
  program waiting for the host to read one cannot take the next command.
- The PIOC raises no interrupt when it reads a command, so `send` polls
  cooperatively.

For more than a byte, use the shared registers: Rust statics or a queue, or in assembly
`SFR_DATA_REG0` to `31` through `Pioc::write_data` and `read_data`. For bulk
data such as a frame buffer, stop the PIOC and write it into the SRAM after
the program with `Pioc::write_sram`.

## Change it while it runs

With `live = true` in `weird.toml`, Weirdo replaces the program on the board as you type,
while the main program keeps running. It also shows the shared variables and lets you set
them. [Change a PIOC program while it runs](/ide/build/#change-a-pioc-program-while-it-runs)
has the steps.

## Watch it run on your computer

Open a file with a PIOC program in Weirdo and select **Simulate**. You don't need a
board. The simulator runs the program clock by clock, and the waves show its pins, its
shared variables, the mailbox and the line of code that ran. This works for
`#[program]` modules, for `pioc!` and for `.asm` files.

Comments that start with `sim:` say what the host does meanwhile:

```rust
#[program]
mod square {
    // sim: set HALF_US 10
    // sim: send 41
    // sim: expect 42
    // sim: wait 200us
    pub static mut HALF_US: u16 = 500;
    // ...
}
```

In assembly, start them with `; sim:`. Weirdo does the steps in order, from 5 µs after
the program starts. A step that fails shows up in **Problems**, so the steps also test
your program.

| Step | What it does |
| --- | --- |
| `set HALF_US 10` | Writes a shared variable. List each byte for an array. In assembly, use a name from `COUNT EQU SFR_DATA_REG0`, or `R0` to `R31` |
| `send 41` | Sends a command, after the program took the one before |
| `expect 42` | Waits for the reply and compares it. `expect` alone takes any reply |
| `expect HALF_US 10` | Compares a shared variable |
| `call color(255, 80, 0)` | Calls a command and waits until it returns. `call shown = 3` also compares the result |
| `push TX 0x41 "Hello"` | Puts bytes or a text in a queue, as soon as there is room |
| `expect RX 6 "OK"` | Waits for bytes or a text from a queue and compares them |
| `wait 1.5ms` | Waits. Times are in `ns`, `us`, `ms`, `s` or `clocks` |
| `IO0 low 5us high` | Drives a pin from outside. Use `low`, `high`, `up` for a pull-up or `open`, each with a time if you like |
| `load 0x00 0xff` | Puts bytes in the SRAM after the program, before it starts. A color such as `#ff8000` is three bytes, green first. `data.low` and `data.high` are the two halves of their address, for `set` |

The simulation lasts at least 1 ms and at most 1 s.

Press <kbd>F10</kbd> and <kbd>F9</kbd> to go forward and back. In the code, Weirdo marks
the line that runs and shows the value of each variable and pin. It simulates again as
you type, until you turn off **Live**. **Decode** reads
[a protocol](/ide/build/#read-protocols) from the pins, so you can check it before you
connect anything.

The signals in `host` are the sketch's side. `waiting` is 1 while the program hasn't read the
last command, and `set` is the line of the last step that set a variable.

When the program runs on your board, you can
[compare it with the simulation](/ide/build/#compare-a-pioc-program-with-its-simulation).

### Connect a device

One `sim:` line connects a device to a pin. It answers your program, and the waves show
what the two say to each other.

| Step | What it does |
| --- | --- |
| `IO0 leds 8` | Connects addressable LEDs. Add `ws2812b`, `ws2812b-v5` or `sk6812` to check the timing of that chip |
| `expect IO0 #ff0000 #00ff00` | Waits for the next colors and compares them |
| `IO0 ds18b20 21.5` | Connects a DS18B20 thermometer that measures 21.5 °C |
| `IO0 nec 4 0x45` | Presses a button on a NEC remote control. `IO0 nec repeat` holds it |
| `IO0 uart 9600` | Reads what your program sends at 9600 baud |
| `expect IO0 "OK\r\n"` | Waits for a text and compares it |
| `IO0 uart 9600 "Hello"` | Sends a text to your program |
| `turn 20 100us` | Turns a rotary encoder on both pins by 20 steps, one every 100 µs. `turn -20 100us` turns it back |
| `IO0 dht22 21.5 40` | Connects a DHT22 that measures 21.5 °C and 40 % humidity |
| `IO1 hx711 -1234` | Connects the data pin of an HX711 with this reading. Its clock is on the other pin |
| `IO0 dshot600` | Connects a motor controller. DShot 150, 300, 600 and 1200 work |
| `expect IO0 1046` | Waits for the next throttle that the motor controller gets, and compares it |

This sends two colors with the [ready-made](/chips/ch32x035/pioc/#ready-made-drivers) WS2812 program:

```asm
; sim: IO0 leds 2
; sim: load #ff0000 #0a141e
; sim: set R0 6
; sim: set R2 56
; sim: set R5 5
; sim: set R3 data.high
; sim: set R4 data.low
; sim: send 1
; sim: expect IO0 #ff0000 #0a141e
```

The devices check your pulses against their datasheets. A pulse that is too
short or too long is a problem on the line of the device, with its length and the limit:

```text
ws2812.asm:1: error: on IO0 at 19.02 µs, a 1 is high for 1.25 us, the LEDs need 650 ns to 950 ns
```

Without a chip name, `leds` takes any pulse that common LEDs can tell apart.

In the terminal, `weirdo pioc sim src/main.rs` runs the same steps, tells how long the
pulses are and fails if a step does. Add `--waves` for the VCD file, and `--program square`
if the file has more than one program.

## Test with Cargo

The simulator is also a library, for tests that need more than a list of steps. With a
`#[program]` module:

```rust
use weird_pioc::{sfr, sim::Sim};

let mut sim = Sim::with_program(square::PROGRAM.code);
sim.host_write(sfr::SYS_CFG, 0b0101);   // clock on, IO0 to the PIOC
sim.run(100)?;                           // let the statics initialize
sim.set(square::HALF_US, 10);
sim.host_write(sfr::CTRL_WR, 41);
sim.run_until(50_000, Sim::irq)?;
assert_eq!(sim.host_read(sfr::CTRL_RD), 42);
// High for 10 us (480 clocks) plus the rest of the loop.
sim.run_until(50_000, |s| !s.level(0))?;
sim.run_until(50_000, |s| s.level(0))?;
let high = sim.run_until(50_000, |s| !s.level(0))?.unwrap();
assert_eq!(high, 480 + 22);
```

`level(pin)` is the pad level, and `set_external()` drives a pin from
outside. Assembly programs work the same way with `PROGRAM.code` from
`pioc!`. Put `weird-pioc` in `[dev-dependencies]` and write ordinary
`cargo test` tests. `sim.call(lamp::color(255, 80, 0), 50_000)` calls a command and
returns `None` if it takes more clocks than that. `weird_pioc::devices` has the devices that
`sim:` steps connect. Call `clock` on a device before each `sim.clock()`.

The simulator models:

- instruction timing
- every SFR
- indirect addressing, including the `SFR_INDIR_ADDR2` auto-increment
- the stack
- `WAITB` with IO0 edge records
- timer 0: timer and PWM modes, IO0 output, the `WAITB` timeout reset
- the PWM bit codec
- sleep and wake-up
- pins with pull-ups and external drivers
- the output bit of IO0, which the chip sets when the input goes high
- the host handshake

A stack overflow or an undefined word stops the simulator with a `Fault`.

The manuals leave a few points open. The simulator settles them this way:

- Reading `SFR_PRG_COUNT` returns the next address.
- The codec period is `SFR_BIT_CYCLE` clocks. The manual says one more, but
  hardware measured 55.99 clocks for 56, as WCH's example comment says.
- A host write to `SFR_CTRL_RD` clears `SB_INT_REQ`, per the manual. In a
  bench test it left `SB_DATA_SW_MR` and `SB_DATA_MW_SR` alone. The driver
  never does this write.
- Manchester mode is unverified.

:::note
**How the compiler is tested**

The compiler's tests run its output in the simulator. They compare about
3,000 byte and `u16` operations with Rust's results and time delays of 0 to
a million clocks to the clock. They also check that every delay plan adds
up to the requested length, up to the 8 s limit.
:::

## C and Arduino

An Arduino sketch includes `square.rs` or `proto.asm` directly, as `square.pioc.h` or
`proto.pioc.h`. See [In an Arduino sketch](/chips/ch32x035/pioc/#in-an-arduino-sketch).

For other build systems, `weirdo pioc asm` turns either kind of source into a header:

```sh
weirdo pioc asm proto.asm -o proto.h
weirdo pioc asm square.rs -o square.h
```

That writes `static const uint16_t PROTO[]` and `PROTO_<LABEL>` defines. A
`.rs` file holds a `#[pioc::program]` module or just its items, and each
static becomes `SQUARE_<NAME>_REG`, its data register index for
`writeData`/`readData`. `--format` also takes `rust`, `list` and `bin`. See
[C and Arduino](/chips/ch32x035/pioc/#c-and-arduino) for loading it.
