---
title: "PSRAM"
---

The D121 carries PSRAM inside the chip package. D121BAV has 4 MiB on one
8-bit channel. D121BBV uses two channels for 8 MiB. That path builds but has
not been tested on hardware. The driver in `chip::psram` owns the XSPI
controller and the memory behind it. It supports the APS3208K-compatible OPI
memory profile. If the memory reports any other identity, the driver rejects
it before mapped access.

Rust firmware runs from the 32 KiB SRAM, so large data such as framebuffers
goes in PSRAM. Arduino and MicroPython manage PSRAM themselves. This page is
about Rust.

## Initialize memory

`board::init()` hands you `p.psram`, a unique controller token. Under the
supplied SRAM runtime, initialize it with the board helper:

```rust
let p = board::init().unwrap();
let mut memory = board::psram(p.psram, |_| {}).unwrap();
```

`board::psram` calls `Instance::initialize_from_runtime(max_hz, progress)`
with the board's maximum PSRAM clock. You can also call that method directly.
Both are safe, because they confirm that the HAL startup ran before they touch
memory. HAL startup stops any DMA the ROM left running. The runtime linker
script keeps code, statics, vectors and the stack in SRAM. Without that
startup, both return `Error::Startup` and change nothing.

Initialization checks the inherited clock setup, trains the interface and
clears the full capacity. It uses uncached PSRAM, so the data cache must be
disabled and the memory mapping must be compatible. Unsupported clocks or
memory states return errors. A CPU bus fault is still fatal, and the HAL
records it in `D121_LAST_TRAP`. The second argument is a progress callback for
diagnostics. `|_| {}` ignores it.

On success you get a `Psram` owner with zeroed storage. It reports
`capacity()`, `clock_hz()`, the device `ids()` and the trained `phases()`.

The board definition sets the clock limit with `[psram] max_clock_hz`. The
default is 100 MHz. The qualified profile accepts 50 to 100 MHz.

### Exhaustive memory test

Normal initialization trains the interface and clears memory once. To run the
full six-pattern memory test before you use the memory, call:

```rust
memory.test_and_clear(|_| {}).unwrap();
```

The test overwrites everything and leaves memory zeroed. The
[internal PSRAM diagnostic](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/firmware/d121/README.md#memory-diagnostic)
runs it and reports identification, clock and training results.

### Foreign runtimes

`Instance::initialize` and `Instance::initialize_with_max_clock` are `unsafe`.
They are for code that supplies its own startup instead of the HAL's `rt`
runtime. The caller must guarantee three things:

- Its code, stack, data, interrupt handlers and progress callback all live in
  SRAM.
- The data cache is disabled.
- It has exclusive access to PSRAM, including while the progress callback
  runs.

## Borrow memory as slices

The owner lends its storage as ordinary slices tied to its lifetime:

```rust
let words: &mut [u16] = memory.words_mut();
let (first, second) = words.split_at_mut(1024);
first[0] = 1;
second[0] = 2;
```

`Psram::bytes_mut` lends `&mut [u8]` instead. Neither needs an allocator or a
graphics dependency. Use slice splitting for temporary CPU access.

## Split memory into owned regions

When a driver such as the display needs to keep memory, consume the owner with
`into_region` and split the result:

```rust
let region = memory.into_region();
let Ok((mut table, mut rest)) = region.split_at_bytes(64 * 1024) else {
    panic!("PSRAM is smaller than requested");
};
table.bytes_mut().fill(0xff);
rest.words_mut()[0] = 0x07e0;
```

`Region::split_at_words` splits at a `u16` word offset. `split_at_bytes` splits
at a byte offset. The offset must be even, because the storage stays word
aligned. An invalid split returns the original region in `Err`. Each `Region`
lends its own `bytes_mut` and `words_mut`, and reports `len_bytes` and
`len_words`.

Regions have stable physical addresses and cannot be cloned. The
[display driver](/chips/d121/display/) takes two regions and keeps them for as
long as scanout can read them. A plain slice cannot do that, because a slice
does not establish DMA ownership.

With a configured display, `board::display_memory(memory)` splits the memory. It
returns `(front, back, rest)`: two framebuffers sized for the panel, and the
remaining memory. Two tightly packed 480 x 272 RGB565 frames take 522,240
bytes.

Board definitions can also name fixed regions under `[psram.regions.NAME]`
with `offset` and `size`. Both must be multiples of 64. The generated
`board::memory_regions` then returns one `Region` per name plus `remaining`.
If you declare regions and want `display_memory`, include `frame_front` and
`frame_back`. See [custom boards](/hal/board-files/).

### Ownership rules

- Dropping a `Psram` or a `Region` does not shut down the controller, reset
  its clocks, or free the memory for another initialization. The bytes stay
  reserved until hardware reset.
- `into_region` is one way. After it, you cannot run the full-memory test or
  reconfigure the controller.
- A region is not an allocator. To put data structures in PSRAM, partition it
  yourself.

## Draw into PSRAM

For RGB565 CPU drawing, wrap an initialized word slice in a checked
[`Rgb565Framebuffer`](/rust/graphics/). The words can come from a `Psram`
borrow, a `Region` or the display's back buffer. The framebuffer works the
same on all three.

## Not implemented

The HAL has no cached PSRAM and no cache maintenance APIs. All access is
uncached.

## Status

On a D121BAV, the PSRAM diagnostic passed training, all six patterns over the
full 4 MiB, and readback of two 480 x 272 framebuffers. It ran with uncached
memory at a nominal 96 MHz OPI clock. D121BBV has only build coverage. Nobody
has run temperature or voltage qualification yet.

See the [controller sequencing notes](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/psram.md).
