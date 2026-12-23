# Arduino and MicroPython runtimes

This directory holds experimental C++ and MicroPython adapters. They run on the
Rust HAL through the generated
[`weird-hal-ffi`](../crates/weird-hal-ffi/README.md) C ABI. Pin allocation,
device registers, clocks, memory training and recovery stay in shared Rust
startup code and drivers. Both ports implement subsets. Neither provides every
upstream core or board API.

You do not build anything here by hand. `weirdo init --runtime arduino` or
`--runtime micropython` creates a project, and `weirdo build` compiles these
sources from the SDK bundled with weirdo. See the
[Arduino](../docs/reference/arduino.md) and
[MicroPython](../docs/reference/micropython.md) guides.

| Directory | Contents |
| --- | --- |
| [`arduino/`](arduino/) | Arduino core subset and the `Weird` library |
| [`micropython/`](micropython/) | MicroPython port and the `weird` module |
| [`d121/`](d121/README.md) | Shared Rust startup archive for both runtimes on the D121 |
| `ch32/` | Rust startup archive for Arduino on the CH32X035; USB starts before sketch code |
| [`libc/`](libc/README.md) | Target C headers |

On the CH32X035 only Arduino is available. MicroPython does not fit in flash.
The rest of this page describes the D121 runtimes.

## Examples

- [Arduino multitouch](../examples/arduino/multitouch/README.md)
- [Arduino filesystem](../examples/arduino/filesystem/README.md)
- [MicroPython multitouch](../examples/micropython/multitouch/README.md)
- [MicroPython framebuffer](../examples/micropython/framebuffer/README.md)

Each example is a complete experimental `weird.toml` project. `weirdo build`
compiles its sources with the bundled SDK. `weirdo run` uploads the SRAM loader,
then the PSRAM application. For a custom D121 project, verify the NOR layout
and BOOT recovery path before [installing firmware](../docs/reference/chips/d121/flash-and-recovery.md).

## What each runtime offers

Arduino's core subset includes console `Serial`, upstream Print, Stream and
String, `Wire`, hardware SPI, GPIO, ADC, PWM, GPIO interrupts, timing and
LittleFS File/FS. The `Weird` library adds explicit wrappers for UART, I2C,
software SPI and NOR access limited to one partition. It also has separate
`Display` and `Touch` objects, in `weird/Display.h` and `weird/Touch.h`, whose
calls return a status. Timing helpers use `weird/Time.h` and `weird::time`.

MicroPython exposes machine peripherals and upstream LittleFS2. It discovers
devices through `weird.board` and turns operation statuses into Python values
and exceptions. Timing uses the standard `time` module. Both runtimes manage
library dependencies with the project library manager. See
[Arduino libraries](../docs/reference/arduino/libraries.md) and
[MicroPython libraries](../docs/reference/micropython/libraries.md).

## Device and ownership rules

Both runtimes require the matching generated C header and Rust archive. The ABI
is experimental and currently requires an exact version match.

Touch reports copy at most five contacts. A not-ready report keeps the
application's last state, and a fresh empty report clears it. Drawing clips to
the CPU-owned back buffer. Presentation blocks, bounded by a driver timeout. No
foreign memoryview, retained user pointer or DMA buffer ownership crosses the
boundary. Board owners survive MicroPython soft resets. Foreign handles and
Python device roots do not.

The project features `display` and `touch` select independent startup paths and
dependencies. Leave one out and that capability has no installed devices. GPIO,
console, graphics, touch and timing operations also have separate modules in
the C ABI. The shared handle table only enforces ownership and lifetime rules.
The console is the runtime stream the board selects, not an implicit
general-purpose UART.
Rust applications access individual UART, I2C and SPI owners through the HAL.

The common boot stage runs the required software BOOT recovery, before any C++
constructor or Python code. MicroPython schedules keyboard interrupts through
upstream VM and event hooks after Rust calls have returned, including during
sleeps and console output.

## Status

Both runtimes have passed onboard I2C, ADC conversion and GPIO interrupt tests
on D121BAV. Tests check PWM configuration. Waveform accuracy, ADC accuracy and
SPI electrical operation are still unqualified. MicroPython package deployment,
portable `.mpy` imports, saved files and recovery between file operations are
tested on hardware. See the
[support matrix](../docs/reference/support.md) and
[roadmap](../docs/reference/roadmap.md).
