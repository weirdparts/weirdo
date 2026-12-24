# CLI backend design

Keep these responsibilities separate as the supported hardware grows:

| Layer | Responsibility |
| --- | --- |
| CLI and project config | Command parsing, board selection, build invocation, errors |
| Board profile | Exact chip, transport hints, wiring-dependent reset method, build preset |
| Connection | Serial today; USB and debug probes when required |
| Loader backend | ROM handshake, memory/flash layout, image format, verification, execution |
| Monitor | Serial input/output, raw log capture, ELF source decoding and clean terminal exit |
| Debugger backend | Probe connection, halt, breakpoints, memory/register access, GDB or DAP integration. Diretta debugs over its own USB port instead, see [the checks](validation/diretta-debugger-2026-12-24.md) |

The current `Loader` interface exposes connection, information, and SRAM run.
The D121 NOR flash agent has a separate protocol implementation. Add other flash
and debugger backends when they can honor their contracts. A chip without SRAM
execution may support persistent flash instead.
Do not force either operation into the other or claim support from a shared
CPU architecture alone. The same board can eventually use a ROM loader for
programming and a separate probe for debugging.

For future families, reuse existing Rust protocol/debug implementations where
they support the actual chip. [espflash](https://github.com/esp-rs/espflash)
provides a Rust library and CLI for Espressif devices.
[probe-rs](https://probe.rs/docs/overview/about-probe-rs/) provides probe-based
programming, debugging, and RTT/defmt logging for supported targets. These are
candidates for future backends, not dependencies or confirmed D121 support.
Keep reset sequences in profiles and image rules
in backends. Board selection should not become a Cargo feature: one installed
host binary should handle all compiled-in backends. Embedded HAL chip features
remain separate and continue selecting exactly one firmware target.

Some entries in the parts catalog are external peripherals or fixed-function
ICs. They are controlled by host firmware, not flashed by this CLI. For tiny
MCUs and proprietary architectures, toolchain and programming support must be
established before adding a firmware target.
