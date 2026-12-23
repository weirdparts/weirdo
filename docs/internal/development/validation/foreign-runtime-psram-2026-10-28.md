# Arduino and MicroPython PSRAM applications

Date: 2026-10-28. Build and image validation passed. The Arduino Print application
passed on Q343; the minimal MicroPython VM also passed execution and soft reset. The preceding C++/Rust
conformance application passed the [same loader](psram-loader-2026-10-28.md).

## Builds

`scripts/check-foreign-runtimes.sh` passed with LLVM 22.1.8 and the existing
target newlib headers. It retains the SRAM Arduino image and deliberately
unbootable MicroPython measurement image, then builds separate PSRAM images
using `loader/application.x` and the Rust `psram-runtime` archive. Upstream
source pins are unchanged. No new crate or custom VM/allocator was added.

MicroPython now includes its `gc` module. Its port loop honors upstream raw and
friendly REPL mode switches without resetting the VM. Forced exit performs GC
sweep/deinitialization and starts a new VM, keeping the Rust-owned console.
Python-visible peripheral resources and a filesystem are not implemented.

The check runs the loader tests, validates each envelope, verifies no undefined
symbols remain and rejects AMO/LR/SC in the linked executable. The full output
is in `/tmp/weird-hal-foreign-psram-build.log`.

| Application | ELF section total, including stack | Envelope bytes | SHA-256 |
| --- | ---: | ---: | --- |
| ArduinoCore-API Print | 35,282 | 19,052 | `9e8e6e58b37035fccdf527e6c7278dca9b4258489317389be5c3cd790132d6c0` |
| MicroPython compiler/VM/GC/REPL | 184,582 | 102,336 | `04ae3d358e4696e996adeae50aeb0ce4719b3e7073cb9dcf14aafb6be99dbf8b` |

Envelopes include 128 bytes of metadata. Both use a 16 KiB PSRAM stack;
MicroPython also has a 64 KiB GC heap. Each application adopts only free memory
after its stack. Caches and interrupts remain disabled for this milestone.

## Arduino hardware run

After manual BOOT/RESET, Weirdo uploaded and verified the 13,840-byte first stage.
The internal uploader verified the 18,924 initialized application bytes. PSRAM
entry, runtime and memory adoption all reported success. Upstream ArduinoCore-API
`Print` then emitted counters 0 through 15 in order during the 15-second capture.
The command exited zero with no panic or trap. See the
[raw capture](jc4827q343-arduino-psram-2026-10-28.log).

This tests upstream Print's text/integer formatting, virtual dispatch and flush
through the Rust C ABI while running from PSRAM. The application also uses the
Rust time delay between messages. It is not a full Wiring core, HardwareSerial
implementation, Arduino IDE package or library-compatibility test. It has no
heap, sketch preprocessing, display or driven GPIO. No NOR was accessed.

The successful ROM upload also recovered from the previous C++/Rust PSRAM
application by manual BOOT/RESET with the SD card removed. This was not a power
cycle or persistent-image update.

## MicroPython hardware run

The MicroPython image with the digest above reached its REPL after verified
PSRAM transfer, startup and memory adoption. Through the Weirdo terminal,
`acceptance.py` printed `WEIRD_MICROPYTHON_PASS`. An empty Ctrl-D in raw mode
soft-reset the VM; the script then passed again with its globals cleared.
Checks cover arithmetic and containers, GC roots, repeated allocation,
exceptions, memory exhaustion recovery and reset isolation. See the
[startup capture](jc4827q343-micropython-psram-2026-10-28.log) and
[REPL capture](jc4827q343-micropython-repl-2026-10-28.log).

This run predates the ABI v2 display/touch bindings. It does not qualify the
subsequently rebuilt multitouch image. Flash remained unchanged.

These are internal probes. They do not establish a complete Arduino core or
MicroPython port, display/touch integration, persistent boot, filesystem safety,
interrupt/cached execution or performance suitability.
