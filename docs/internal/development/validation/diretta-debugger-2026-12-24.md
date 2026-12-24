# Diretta debugger and signal capture, 2026-12-24

One AG32VF303KCU6 on macOS with the installed USB loader, over its own USB cable and
without a probe. The debugger is `crates/weird-hal-agm/src/debug.rs`. The requests came
from `app/src/debug/debugger.ts` and `crates/weirdo-debug` as WebAssembly, run in Node
on the board's serial port.

## The processor's triggers

Machine mode can use all eight triggers (`tselect` 0 to 7, type 2, `marchid` 1,
`mimpid` 0x20181004). An execute match stops before the instruction, a store match before
the store, both with cause 3. `tinfo` and `icount` are absent, so a step puts a trigger
at the next instruction. A store watch compares the word after stepping over the store.

## Checks

| Runtime | Built by | Runs from | Result |
| --- | --- | --- | --- |
| Rust | CLI | SRAM, optimized | Breakpoints, steps, watch, edit a value, pause |
| Arduino | CLI, `flash --debug` | Flash | The guide's bug, recursion, `println` and `delay` stepped over, crash, watch |
| Arduino | Browser compiler | Flash | The guide's bug |
| Embassy | CLI | SRAM | Steps over `.await` with timers and interrupts running |
| Embassy | Browser compiler | Flash | Steps over `.await` stay in the task |
| MicroPython | | | Unsupported, `--debug` refuses |

- One step with the stack and all variables took 6 to 15 ms, one instruction 0.6 ms.
- A step through a long loop runs about 21,000 instructions a second and can be paused.
- A store to `0x30000000` stopped at its own line with cause 7 and the address.
- Without the IDE, a debug build started by itself after about a minute.
- A capture of a 9-bit signal at 20 MHz had 512 consecutive samples, with the
  trigger at the sample where it belongs, right away, on a value and at every fourth clock.

Programs above 8 KiB ran from SRAM with a patched layout and a small first stage, to keep
the saved program during development.

## Not checked

- Chrome's port picker with a real board, and the desktop app's window. The browser tests use an
  emulated processor, `app/test/processor.mjs`, which gave the same stops and values.
- Breakpoints in interrupt handlers, and regular Rust from the browser on a real board.
- Windows and Linux.
