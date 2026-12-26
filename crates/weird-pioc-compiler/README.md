# weird-pioc-compiler

Compiles a small subset of Rust to programs for the PIOC, the 8-bit RISC8B
co-processor inside the WCH CH32X035. It is the engine behind the
`#[pioc::program]` attribute (`weird_hal::pioc::program`, or
`weird_pioc_macros::program`) and behind `weirdo pioc asm file.rs`.

This file is the language reference. The guide with the hardware background,
the host side and testing is
[Writing PIOC programs](https://docs.weirdware.net/chips/ch32x035/pioc-programs/),
and the same reference is on the web as
[PIOC Rust reference](https://docs.weirdware.net/chips/ch32x035/pioc-language/).

```rust
use weird_hal::pioc::program;

#[program]
mod blink {
    /// Half period in microseconds; the host may change it.
    pub static mut HALF_US: u16 = 500;

    fn main() -> ! {
        IO0.set_output();
        loop {
            IO0.toggle();
            delay_us(HALF_US);
        }
    }
}

pioc.run(&blink::PROGRAM)?;
pioc.set(blink::HALF_US, 100);
```

## Contents

- [The program module](#the-program-module)
- [Items](#items)
- [Types](#types)
- [Expressions](#expressions)
- [Statements](#statements)
- [Control flow](#control-flow)
- [Functions](#functions)
- [Built-ins](#built-ins)
- [Memory](#memory)
- [Timing](#timing)
- [Differences from Rust](#differences-from-rust)
- [Limits](#limits)
- [Reading the generated assembly](#reading-the-generated-assembly)
- [Examples](#examples)

## The program module

`#[program]` goes on an inline module. The macro compiles the module's items
to PIOC code and replaces the module with one for the host:

| Item | Host-side meaning |
| --- | --- |
| `PROGRAM` | The assembled `weird_pioc::Program`, for `Pioc::run`, `Pioc::load` and `Sim::with_program` |
| `ASM` | The generated WASM53B source, a `&'static str` |
| `CLOCK_HZ` | The clock, in Hz, that the delays were computed for |
| each `static NAME: T` | `const NAME: Shared<T>`, a handle for `Pioc::get`/`set` and `Sim::get`/`set`, with the static's visibility and doc comments |
| each `static NAME: Queue<N>` | `const NAME: ToPioc<N>` if the program calls `pop`, or `ToHost<N>` if it calls `push` |
| each `#[command] fn` | `const fn name(...) -> Command<R>`, for `Pioc::call` and `Sim::call` |
| each `const` | Copied unchanged |

Attribute arguments:

| Argument | Default | Meaning |
| --- | --- | --- |
| `clock_hz = N` | `48_000_000` | System clock for `delay_us`, `delay_ns`, `delay_ms` and run-time `delay_us`. At least 5 MHz |
| `crate = path` | found from your dependencies | The path to `weird_pioc` or a re-export of it, such as `weird_hal::pioc` |

Without `crate`, the macro looks for `weird-pioc`, then `weird-hal`
(`weird_hal::pioc`), then `weird-hal-wch` among the calling crate's
dependencies.

`weirdo pioc asm file.rs` compiles a file that holds one `#[program]` module,
or just the module's items, and writes a C header, Rust constants, a listing
or a `.BIN`.

## Items

A program module holds `static`, `const` and `fn` items, and exactly one
`fn main()`. `use`, `struct`, nested modules and other items are errors. Because
the program cannot see anything outside its module, define every constant it
needs inside it; the host can use them from there.

### Statics

```rust
pub static mut COUNT: u8 = 0;          // the program may assign it
pub static LIMIT: u16 = 1000;          // the program only reads it
static mut FLAGS: bool = false;
static mut BUF: [u8; 4] = [0; 4];      // or [1, 2, 3, 4]
#[reg(8)]
pub static mut MODE: u8 = 0;           // pinned to SFR_DATA_REG8
```

- A static lives in the shared data registers (see [Memory](#memory)).
  Statics without `#[reg(n)]` take the lowest free registers in declaration
  order.
- Its type is `u8`, `u16`, `bool` or `[u8; N]`.
- The initializer is a constant expression. The program writes every
  static's initial value when it starts, before `main` runs.
- `static mut` may be assigned by the program; a plain `static` may not. The
  host can write either.
- No `unsafe` is needed to use a `static mut`.

### Constants

```rust
pub const CMD_SEND: u8 = 1;
const BIT_CLOCKS: u16 = (CLOCK_HZ / 115_200) as u16;
const MASK: u8 = 1 << 3 | 1;
const TIMER_ON: u8 = sfr::timer::TMR0_ENABLE;
```

- Types: `u8`, `u16`, `u32` or `bool`.
- The value is evaluated when the program compiles and must fit the type.
- Constant expressions may use literals, other constants, `CLOCK_HZ`,
  `u8::MAX`, `u16::MAX`, the register and bit names of `weird_pioc::sfr`
  (`sfr::TIMER_CTRL`, `sfr::timer::TMR0_ENABLE`, `sfr::io::IN0`, ...), the
  arithmetic, bitwise, comparison and logical operators, and `as`.
- Constants are copied to the host module unchanged, and it imports
  `weird_pioc::sfr`, so the same expressions compile there.

### Queues

```rust
pub static TX: Queue<8> = Queue::new();   // from the host
pub static RX: Queue<8> = Queue::new();   // to the host
```

A queue holds 2, 4, 8 or 16 bytes and takes two registers more than that. It goes one way.
The program calls either `push` or `pop` on it, and the host does the other.

| Call | Effect |
| --- | --- |
| `if let Some(x) = TX.pop()`, `while let ...` | Take the next byte if there is one |
| `RX.push(x)` | Put in a byte. Returns `false` if the queue is full, and drops the byte |
| `TX.len()`, `TX.is_empty()`, `TX.is_full()` | How many bytes wait |

### Functions

```rust
fn main() -> ! { ... }                 // or fn main() { ... }
fn scale(x: u16, n: u8) -> u16 { ... }
#[inline]
fn max(a: u8, b: u8) -> u8 { if a > b { a } else { b } }
```

- `main` takes no parameters and returns `()` or `!`. If it returns, the
  PIOC sleeps.
- Parameters are `u8`, `u16` or `bool`, written as plain names; `mut` makes
  them assignable.
- Return types are `u8`, `u16`, `bool`, `()` or `!`.
- `#[inline]` (any form) copies the body into each caller. Inline calls do
  not use the stack.
- Not supported: `const fn`, `async fn`, generics, methods, closures and
  function pointers.

### Commands

```rust
#[command]
fn color(red: u8, green: u8, blue: u8) { ... }
#[command]
fn position() -> u16 { ... }
#[command]
fn serial(number: [u8; 6]) -> bool { ... }
```

The host calls a `#[command]` function, and the program can't call it.

- The program takes commands with `host::poll()` or `host::serve()`. A program with commands
  has to call one of them, and can't use `host::recv`, `try_recv`, `send`, `reply` or
  `wait_read`.
- Parameters are `u8`, `u16`, `bool` or `[u8; N]`, together at most 16 bytes. The function
  returns `u8`, `u16`, `bool` or `()`.
- The arguments and a `u16` result are in the last shared registers. All commands use the
  same ones, because only one runs at a time. A copy in a `static` stays.
- Commands get the numbers 1, 2, 3 and so on in the order of the code. A program on the
  other side that was built before still works after you add one at the end.
- A command can't wait for another command.

## Types

| Type | Storage | Values |
| --- | --- | --- |
| `u8` | One register | 0 to 255 |
| `bool` | One register holding 0 or 1 | `false`, `true` |
| `u16` | Two consecutive registers, low byte first | 0 to 65535 |
| `[u8; N]` | N consecutive registers, N from 1 to 32 | |
| `u32` | Constants only | 0 to 2^32 - 1 |

There are no signed types, no floating point, no references, structs,
enums, tuples or `Option` values (except in
`if let Some(x) = host::try_recv()` and `QUEUE.pop()`).

### Literals and inference

- Integer literals: `42`, `0x2A`, `0b101010`, `0o52`, with `_` separators,
  and the suffixes `u8` and `u16`. Byte and character literals `b'a'` and
  `'a'` (ASCII) are `u8` values.
- An unsuffixed literal takes the type its context needs: the declared type
  of the variable, the other operand, the parameter. With no context it is
  `u8`, or `u16` if it is above 255.
- `let x = expr;` takes the type of `expr`. `let x: u16 = 5;` declares it.
- `u8` and `u16` do not mix; convert with `as` or `from`.

### Conversions

| Expression | Result |
| --- | --- |
| `x as u16`, `u16::from(x)` with `x: u8` or `bool` | Zero-extended |
| `x as u8` with `x: u16` | The low byte |
| `(x >> 8) as u8` with `x: u16` | The high byte, read straight from its register |
| `b as u8`, `u8::from(b)` with `b: bool` | 0 or 1 |
| `x as bool` | An error; write `x != 0` |

## Expressions

### Operators

| Operator | `u8` | `u16` | `bool` |
| --- | --- | --- | --- |
| `a + b`, `a - b` | Wraps modulo 256 | Wraps modulo 65536 | |
| `a.wrapping_add(b)`, `a.wrapping_sub(b)` | Same as `+`, `-` | Same | |
| `a * k`, `a.wrapping_mul(k)` | `k` constant; wraps | `k` a constant power of two | |
| `a / k`, `a % k` | `k` a constant power of two | `k` a constant power of two | |
| `a << k`, `a >> k` | `k` constant; 8 or more gives 0 | `k` constant; 16 or more gives 0 | |
| `a & b`, `a \| b`, `a ^ b` | Bitwise | Bitwise | Logical, no short circuit |
| `!a` | Bitwise not | Bitwise not | Logical not |
| `a && b`, `a \|\| b` | | | Short-circuit |
| `==`, `!=` | | | Yes |
| `<`, `<=`, `>`, `>=`, `==`, `!=` | Unsigned | Unsigned | |
| `-a` | An error: values are unsigned | | |

The PIOC has no multiplier or divider. `a * b` with two variables and
`a / 3` are errors. Overflow never panics.

Comparisons and `&&`/`||` produce `bool` values, which work anywhere a
`bool` does. In conditions the compiler turns them into jumps instead.

### Variables, indexing and paths

- A name refers to the innermost `let` binding, then a parameter, then a
  static, then a constant.
- `arr[i]` reads or writes an array element. A constant index is checked
  against the length when compiling. A variable index is not checked: an
  index past the end reaches the next register.
- `IO0` and `IO1` are the pins, used only as method receivers.
- `sfr::NAME` and `sfr::group::NAME` paths are constants.

### Blocks, `if` and `match` as values

```rust
let level = if count > 10 { 2 } else { 1 };
let code = match command {
    0x10..=0x1f => command - 0x10,
    CMD_SEND => 0x80,
    _ => 0xff,
};
let half = { let t = total >> 1; t + 1 };
```

An `if` used as a value needs an `else`, and a `match` used as a value needs
a `_` or name arm.

### Evaluation order

Operands are evaluated left to right, except that the compiler may evaluate
a simple right operand (a constant or a variable) after a complex left one.
Results differ only when one operand calls a function that changes a
variable the other operand reads; avoid that.

## Statements

### `let`

```rust
let x = 5;                    // u8
let mut total: u16 = 0;
let mut buf = [0u8; 4];       // also [1, 2, 3, 4]; elements are constants
let y: u8;                    // uninitialized: holds whatever the register held
let x = x + 1;                // shadowing
let _ = host::recv();         // evaluated, discarded
```

Patterns other than a name or `_` are not supported, and neither is
`let ... else`. A variable is freed at the end of its block, and its
register may be reused.

### Assignment

```rust
x = 3;
buf[i] = x;
total += x as u16;
flags |= 0x04;                 // BS, 1 clock
flags &= !0x04;                // BC, 1 clock
x <<= 1;
```

All compound operators work: `+= -= *= /= %= &= |= ^= <<= >>=`, with the
same operand rules as the operators. Assigning to an immutable `let`, a
non-`mut` parameter or a plain `static` is an error. Whole arrays cannot be
assigned.

### Expression statements

Calls, method calls, `if`, `match`, loops, blocks and `asm!` are statements.
`unsafe { ... }` blocks are accepted and mean nothing more than a block.

## Control flow

### `if` and `else`

`if cond { ... } else if cond { ... } else { ... }`. `cond` is a `bool`
expression.

`if let Some(c) = host::try_recv() { ... } else { ... }` takes a waiting
host command into `c`, or runs the `else` branch when none is waiting. The
other `if let` form is `if let Some(x) = QUEUE.pop()`.

### Loops

```rust
loop { ... }
while cond { ... }
while let Some(c) = host::try_recv() { ... }
for i in 0..10 { ... }          // i: u8, 0 to 9
for i in 1..=255 { ... }        // inclusive ends work up to the type's maximum
for w in start..end { ... }     // u16 bounds give a u16 counter
for _ in 0..8 { ... }           // constant count: a DECSZ counter
```

- `for` iterates over a range `a..b` or `a..=b` with both ends given. The end
  is evaluated once. The loop variable cannot be assigned.
- `for _ in a..b` with constant ends and at most 256 passes, and
  `for _ in 0..n` with a `u8` variable `n`, compile to a counter: 3 clocks
  per pass, 2 on the last, plus 2 to start (4 for a variable `n`, which
  also skips the loop when `n` is 0). Other `for` loops compare the counter
  on every pass and cost more.
- Iterators, `.rev()`, `.step_by()` and other `IntoIterator` types are not
  supported.
- `break` and `continue` work in all loops, with labels:
  `'outer: for ... { ... break 'outer; }`. `break` with a value is not
  supported, and neither are labeled blocks.

### `match`

```rust
match command {
    0 => stop(),
    1 | 2 => start(command),
    CMD_SEND => send(),             // a constant
    0x10..=0x1f => set(command),    // inclusive range
    0x20..0x30 => {}                // exclusive range
    0x80.. => high(),               // open range
    other => last = other,          // binds the value
}
```

- The scrutinee is a `u8` or `bool` (`true`/`false` patterns). `match` on
  `u16` is not supported.
- Patterns: integer, byte and character literals, constants, ranges
  (`a..=b`, `a..b`, `a..`, `..=b`), `|`, `_`, and a name that binds the
  value.
- Arms are tested in order, 2 clocks per value and 4 to 5 per range.
- Match guards (`x if ...`) and `name @ pattern` are not supported.
- A `match` statement with no matching arm and no `_` arm does nothing.

### `return`

`return value;` or `return;`. In `main`, `return` stops the program: the
PIOC sleeps.

## Functions

A call to a function that is not `#[inline]` evaluates the arguments into
the callee's parameter registers, then `CALL`s it. A `u8` or `bool` result
comes back in `A`; a `u16` result in two registers of the callee's frame,
which the caller copies.

- Calls nest at most six deep, counted from `main`, because the PIOC's
  return stack has six entries. The compiler counts and reports the deepest
  chain. Inline calls do not count.
- Recursion, direct or through other functions, is an error: the PIOC has
  no data stack.
- Functions `main` never reaches are not compiled.
- An `#[inline]` function's body sees only its parameters and the statics.
  `return` inside it returns from it, not from its caller.

## Built-ins

The compiler recognizes these by name. Each table lists what the call does
and, where it matters, its cost in clocks.

### Pins

`IO0` is PC18, or PC7 with the remap, and `IO1` is PC19, as configured by the
board's `[pioc]` section.

| Call | Effect | Clocks |
| --- | --- | --- |
| `IO0.set_output()`, `IO0.set_input()` | Pin direction | 1 |
| `IO0.set_pull_up(true)` | Pull-up on, for a pin that is always an input | 1 |
| `IO0.set_high()`, `IO0.set_low()` | Output level | 1 |
| `IO0.set(value)` | Output level from a `bool`, in a single write (`BP1F`), so the pin changes on the same clock for either value | 1 for a constant; 3 for a `bool` variable or bit test, 4 if inverted |
| `IO0.toggle()` | Invert the output | 2 |
| `IO0.is_high()`, `IO0.is_low()` | Input level, as a `bool` | 2 to 3 as a condition |
| `IO0.wait_high()`, `IO0.wait_low()` | Poll until the input level | 3 per poll |
| `IO0.wait_rise()`, `IO0.wait_fall()` | `WAITB` on IO0's rising or falling edge record. IO0 only. An edge from before the call satisfies it | |

`IO0.set(v)` uses `SFR_INDIR_ADDR` as scratch.

The PIOC has no pull-ups of its own. When the program starts, the main processor waits
10 µs, sees what `set_pull_up` asked for and turns on the pull-up of the pin. So call it at
the start of `main`, and wait 50 µs before you read the pin. A pin that is also an output
can't have one, and the compiler says so. Put a resistor of 4.7k from that pin to 3.3 V.

When IO0 is an input and goes high, the chip changes its output level to high too. To pull
a shared line low, call `IO0.set_low()` right before `IO0.set_output()` each time. IO1
keeps its output level.

### Host mailbox

| Call | Effect |
| --- | --- |
| `host::poll()` | Run a [command](#commands) if one waits. Takes 3 clocks if none does |
| `host::serve()` | Wait for a command and run it |
| `host::recv()` | Wait for a command byte from the host and take it (`u8`) |
| `if let Some(c) = host::try_recv()`, `while let ...` | Take a command if one is waiting |
| `host::command_pending()` | A command is waiting (`bool`) |
| `host::send(v)` | Write the reply byte and raise the PIOC interrupt |
| `host::reply(v)` | `send(v)`, wait until the host reads it, then drop the interrupt |
| `host::reply_pending()` | The host has not read the last reply (`bool`) |
| `host::wait_read()` | Wait until the host reads the reply |
| `host::interrupt()`, `host::clear_interrupt()` | Raise or drop `SB_INT_REQ` |
| `host::exchange()`, `host::set_exchange(v)` | Read or write `SFR_DATA_EXCH` |
| `host::config_bit()` | `SB_MST_CFG_B4`, which the host sets with `Pioc::set_config_bit` (`bool`) |

The driver's async waits wake on `SB_INT_REQ`, and it keeps interrupting
while set. After `host::send`, drop it once the host has read:
`if !host::reply_pending() { host::clear_interrupt(); }`. `host::reply` does
both.

### Delays

| Call | Effect |
| --- | --- |
| `delay_cycles(n)` | Exactly `n` clocks, `n` constant |
| `delay_ns(n)`, `delay_us(n)`, `delay_ms(n)` | Exactly `n` units rounded to whole clocks at `clock_hz`, `n` constant. `delay_us(10)` is 480 clocks at 48 MHz, `delay_ns(300)` is 14 |
| `delay_us(x)`, `x` a `u8` or `u16` variable | `x` microseconds of exactly `clock_hz / 1_000_000` clocks each, plus a fixed overhead of a few clocks |
| `nop()` | 1 clock |
| `sleep()` | `SLEEP`: stop until a level change enabled in `SFR_TIMER_CTRL` |

A single constant delay is at most about 8.4 s at 48 MHz. Constant delays
are nested `DECSZ` loops sized to the clock and need up to three registers
while they run.

### Registers and SRAM

| Call | Effect |
| --- | --- |
| `sfr::read(R)` | Read PIOC register `R` (`u8`) |
| `sfr::write(R, v)` | Write it |
| `sfr::set_bit(R, b)`, `sfr::clear_bit(R, b)` | Set or clear bit `b` |
| `sfr::bit(R, b)` | Test bit `b` (`bool`) |
| `sram::read(addr)` | The 16-bit PIOC SRAM word at word address `addr` (`u16`), read with `RDCODE` |

`R` and `b` are constants, usually `weird_pioc::sfr` names such as
`sfr::TMR0_INIT` and `sfr::timer::TMR0_MODE`. `sram::read` reads data the
host wrote after the program with `Pioc::write_sram` while the PIOC was
stopped; `PROGRAM.len()` is the first free word.

### Inline assembly

```rust
let mut bits: u8 = 0;
asm!(
    "BCTC  BI_PORT_IN0",   // C = IO0's level
    "RCL   {bits}",        // shift it in
);
```

`asm!` takes string literals of WASM53B, one or more lines each. Inside
them, `{name}` becomes the register of variable `name` (the low register of
a `u16`) or the value of constant `name`, `{name.hi}` the high register of a
`u16`, and `{{` a literal brace. `A` and the flags may be changed freely.
Labels in `asm!` are global: do not put a labeled `asm!` in an `#[inline]`
function that is called more than once. The other macros are `mark!` and
`timing!`, see [Prove the timing](#prove-the-timing).

## Memory

The PIOC's only writable memory is its register file. Of it, the 32 shared
data registers `SFR_DATA_REG0` to `SFR_DATA_REG31` hold every variable:

- Statics fill registers from `SFR_DATA_REG0` up, after any pinned with
  `#[reg(n)]`.
- The arguments of commands take the last registers, as many as the largest
  command needs.
- Each function has a frame for its parameters, locals and temporaries,
  allocated from there or from `SFR_DATA_REG31` down. A function's frame lies below the
  frames of all its callers, so a call never overwrites a caller's
  variables. Functions that are never active at the same time share
  registers.
- The compiler fails with "out of data registers" when statics and the
  deepest chain of frames do not fit, and names the function.

The host can read and write every data register at any time. A static changed by
the host is seen by the program on its next read. Locals are not meant for
the host, but nothing stops it from writing them.

The program writes each static's initializer when it starts. Host writes
made before then are overwritten, and host writes while the PIOC is
in reset are ignored by the hardware.

## Timing

Every PIOC instruction takes one clock. Jumps, calls, returns, taken skips
and `RDCODE` take two. The compiler generates the same instructions for the
same source every time, so timing is repeatable, and the cost of a
construct does not depend on the values involved unless it branches.

| Code | Clocks |
| --- | --- |
| `x += 1`, `x -= 1` (`u8`) | 1 |
| `x += y` (`u8`) | 2 |
| `w += 1` (`u16`) | 4 |
| `x = y` (`u8`) | 2 |
| `if flag { ... }` (`bool`) | 2 to enter, 3 to skip |
| `if x == 3 { ... }` | 3 to enter, 4 to skip |
| `if x < 10 { ... }` | 3 to enter, 4 to skip |
| `loop { ... }` | 2 per pass |
| `for _ in 0..8 { ... }`, `for _ in 0..n { ... }` | 2 (4 for a variable `n`), then 3 per pass (2 on the last) |
| A call to a non-inline function | about 2 per simple argument, 2 for `CALL`, 2 for `RET` |

For the exact cost of your own code, look beside the lines in Weirdo.

In long programs, conditional jumps reach only within their 1024-word page.
When a program does not assemble with them, the compiler uses a skip and a
`JMP` for every condition instead, which costs one more clock, taken or
not. Delays keep their exact length.

### Prove the timing

Say which times your protocol allows in `timing!`, beside the functions of the program:

```rust
timing! {
    IO0 high: 250..=550 ns, 650..=950 ns;
    IO0 low: 300..=1000 ns, 280 us..;
}
```

The compiler follows every path through the program and adds up its clocks. It does not
have to run anything, so it also finds the path that a test would miss. The build fails if
one of them breaks a rule, and the message has the time and the lines:

```text
IO0 can stay high for 1.271 us (61 clocks), but it has to be 250 ns to 550 ns
or 650 ns to 950 ns. See lines 9, 10, 12, 13
```

| Rule | What it is about |
| --- | --- |
| `IO0 high`, `IO0 low` | How long the pin stays at a level |
| `IO0 period` | From one rising edge to the next |
| `IO0 falls -> sample` | From an edge, `rises` or `falls`, to a place in the code |
| `sample -> done` | From one place to another. If the program gets to `sample` twice, the last time counts |
| `waits` | How long the program waits for a pin, the host or the timer at most |

A place is a line `mark!(sample);`. It takes no clocks.

Each time has to fit in one of the ranges. Write `13..=15 us`, `1250 +- 600 ns`, `280 us..`
for at least that long or `..=10 us` for at most. The units are `ns`, `us`, `ms` and `clk`.

A wait for a pin can take any time, so only a range without an end allows it. If you know
how long it takes at most, say so. The other rules then count on it:

```rust
timing! {
    IO0 falls -> sample: 13..=15 us;
    waits: ..=10 us;
}
```

The compiler treats every static as unknown, because the host can change it at any time.
It can't put a limit on a delay like `delay_us(HALF_US)`, or on a loop that counts to a
static. Use a constant or a local variable there. It takes a released pin as high, as with
a pull-up. It can't time a pin that the timer or the bit codec drives.

### Make both ways take the same time

An `if` takes longer one way than the other. Put `#[equal_time]` before it, and the compiler
adds clocks to the shorter side, also if there is no `else`:

```rust
#[equal_time]
if one {
    count += 1;
}
```

An `if` inside needs its own `#[equal_time]`. Neither side can wait for something or leave
a loop, because that has no fixed time.

## Differences from Rust

- Arithmetic wraps instead of panicking, and shifts by the type's width or
  more give 0.
- Statics need no `unsafe`, and `unsafe` blocks mean nothing.
- Unsuffixed literals above 255 default to `u16` instead of `i32`.
- A variable array index is not bounds-checked.
- `match` need not be exhaustive unless it produces a value.
- A `let` without an initializer reads as whatever its register held.
- The host can change any static at any time, like memory-mapped I/O.
- The program module is not compiled as ordinary Rust, so rust-analyzer
  does not type-check its body; the PIOC compiler does, with errors at
  your source.

## Limits

| Limit | Value |
| --- | --- |
| Program size | 2048 words, including word 0, which the PIOC never runs |
| Variables | 32 registers for statics and the deepest frame chain |
| Call depth | 6, counted from `main`; inline calls are free |
| Array length | 1 to 32 |
| Queue size | 2, 4, 8 or 16 bytes |
| Arguments of a command | 16 bytes |
| One constant delay | about 404 million clocks (8.4 s at 48 MHz) |
| `clock_hz` | 5 MHz or more |
| Generated symbol names | 20 characters; long names are shortened and numbered |

## Reading the generated assembly

`ASM` names statics after their Rust names, locals and parameters
`function_name`, temporaries `function_t`, and labels after the function
and the construct (`main_loop`, `main_else`, `main_dl` for a delay loop).
Each name has an `EQU` line with its register at the top. Names that clash
with an SFR name or with each other get `_2`, `_3`, ... appended.

`PROGRAM.labels` holds each static and its register address.
`weirdo pioc asm file.rs --format list` prints a disassembly with
addresses.

## Examples

### A command interpreter

This one reads the mailbox itself. [Commands](#commands) are shorter for most programs.

```rust
#[program]
mod lamp {
    pub const CMD_ON: u8 = 1;
    pub const CMD_OFF: u8 = 2;
    pub const CMD_BLINK: u8 = 3;

    /// Blink count for CMD_BLINK.
    pub static mut COUNT: u8 = 3;

    fn main() -> ! {
        IO0.set_output();
        loop {
            let answer = match host::recv() {
                CMD_ON => {
                    IO0.set_high();
                    0
                }
                CMD_OFF => {
                    IO0.set_low();
                    0
                }
                CMD_BLINK => blink(COUNT),
                _ => 0xff,
            };
            host::reply(answer);
        }
    }

    fn blink(n: u8) -> u8 {
        for _ in 0..n {
            IO0.set_high();
            delay_ms(100);
            IO0.set_low();
            delay_ms(100);
        }
        n
    }
}

pioc.run(&lamp::PROGRAM)?;
pioc.set(lamp::COUNT, 5);
let n = pioc.transact(lamp::CMD_BLINK).await; // 5, after a second
```

### A UART transmitter with exact bit timing

Each byte the host sends goes out on IO0 as 8N1 at 115200 baud. Every edge
lands a whole number of bit times after the start bit's, counted in clocks.

```rust
#[program]
mod uart_tx {
    /// Clocks per bit: 48 MHz / 115200 baud, rounded.
    pub const BIT: u16 = 417;

    fn main() -> ! {
        IO0.set_high(); // idle high
        IO0.set_output();
        loop {
            let mut byte = host::recv();
            IO0.set_low(); // start bit
            delay_cycles(BIT - 5);
            for _ in 0..8 {
                IO0.set(byte & 1 != 0); // LSB first; the pin changes on set()'s last clock
                byte >>= 1;
                delay_cycles(BIT - 8);
            }
            delay_cycles(3);
            IO0.set_high(); // stop bit
            delay_cycles(BIT);
            host::reply(0);
        }
    }
}
```

The constants subtract the clocks of the surrounding code. One pass of the
bit loop is `set` (3), the shift (2), the delay and the loop's `DECSZ` and
`JMP` (3), so the delay is `BIT - 8`. The start bit's delay is followed by
the loop counter's setup (2) and the first `set` (3). The last pass's
`DECSZ` skips in 2 clocks instead of 3, which `delay_cycles(3)` makes up
together with the shift. The test `guide_uart_bits_are_clock_exact` in
`weird-pioc-macros` checks every edge in the simulator.

### Reading a table from SRAM

```rust
#[program]
mod table {
    /// First word of the table, written by the host.
    pub static START: u16 = 0;
    pub static LEN: u8 = 0;

    fn main() -> ! {
        loop {
            host::recv();
            let mut sum: u16 = 0;
            let mut addr = START;
            for _ in 0..LEN {
                sum += sram::read(addr);
                addr += 1;
            }
            host::reply(sum as u8);
        }
    }
}

// Host: write the table after the program while the PIOC is stopped.
let start = table::PROGRAM.len();
pioc.load(&table::PROGRAM)?;
pioc.write_sram(start, &[10, 20, 30])?;
pioc.start();
pioc.set(table::START, start as u16);
pioc.set(table::LEN, 3);
let sum = pioc.transact(0).await; // 60
```

### An NEC infrared transmitter

[`weird_pioc_programs::nec::tx`](../weird-pioc-programs/src/nec.rs) is the
NEC transmitter of `weird_pioc_programs::nec::TX_PROGRAM`, rewritten from
assembly. It uses the same registers and commands, so the `NecTx` driver's
protocol applies to either. Timer 0 makes the 38 kHz carrier, and the
program only switches it on and off at the right times.

```rust
#[program]
pub mod tx {
    /// The four frame bytes in send order (`SFR_DATA_REG0..3`), written by
    /// the host before [`CMD_FRAME`].
    #[reg(0)]
    pub static FRAME: [u8; 4] = [0; 4];

    /// Transmit the frame in [`FRAME`].
    pub const CMD_FRAME: u8 = 1;
    /// Transmit a repeat code.
    pub const CMD_REPEAT: u8 = 2;

    /// Timer 0 reload: clock / 8, toggling every 79 counts, 37.97 kHz at 48 MHz.
    const CARRIER_INIT: u8 = (256 - 79) as u8;
    /// Timer mode, clock / 8, output to IO0.
    const CARRIER_ON: u8 = 1 << sfr::timer::TMR0_ENABLE | 1 << sfr::timer::TMR0_OUT_EN | 0b100;
    /// One NEC unit, 562.5 us, in clocks.
    const UNIT: u32 = CLOCK_HZ / 16_000 * 9;

    fn main() -> ! {
        IO0.set_low();
        IO0.set_output();
        sfr::write(sfr::TMR0_INIT, CARRIER_INIT);
        loop {
            let answer = match host::recv() {
                CMD_FRAME => {
                    mark(16); // 9 ms leader
                    space(8); // 4.5 ms
                    for i in 0..4 {
                        let mut byte = FRAME[i];
                        for _ in 0..8 {
                            // LSB first: a 1 is a long space.
                            mark(1);
                            space(if byte & 1 != 0 { 3 } else { 1 });
                            byte >>= 1;
                        }
                    }
                    mark(1);
                    0
                }
                CMD_REPEAT => {
                    mark(16);
                    space(4); // 2.25 ms
                    mark(1);
                    0
                }
                _ => 1,
            };
            host::reply(answer);
        }
    }

    /// Carrier for `units` of 562.5 us.
    fn mark(units: u8) {
        sfr::write(sfr::TMR0_COUNT, CARRIER_INIT);
        sfr::write(sfr::TIMER_CTRL, CARRIER_ON);
        space(units);
        sfr::write(sfr::TIMER_CTRL, 0);
    }

    /// Silence (or the running carrier) for `units` of 562.5 us.
    fn space(units: u8) {
        for _ in 0..units {
            // Each pass of the loop adds 3 clocks.
            delay_cycles(UNIT - 3);
        }
    }
}
```

Points worth copying:

- `FRAME` is a plain `static` pinned with `#[reg(0)]`, because the host
  writes it and the program only reads it, at the registers the assembly
  version used.
- `UNIT` comes from `CLOCK_HZ`, so `#[program(clock_hz = ...)]` retimes
  the whole protocol except the carrier, whose timer settings assume
  48 MHz.
- `space` subtracts the loop's 3 clocks a pass from the delay, so every
  unit is exactly 27,000 clocks. The test
  `nec_rust_transmitter_matches_the_assembly_one` in `weird-pioc-programs`
  measures the carrier gate: each mark and space is a whole number of units
  within 40 clocks of call overhead, the carrier is the same 37.97 kHz, and
  the assembly receiver decodes the frames.
- The assembly version is 74 words and this one 104. Its units are 26,999
  clocks, because its `DELAY_US` routine rounds differently.
