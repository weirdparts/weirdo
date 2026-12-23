# C ABI development probe

This private workspace builds a final Rust static archive and links small C/C++
applications to it. It is a runtime integration test, not an Arduino core,
MicroPython port or published example. The reusable boundary lives in
[weird-hal-ffi](../../../../crates/weird-hal-ffi/README.md).
Its manifest compiles the shared source in `runtimes/d121/src/lib.rs`; startup
and board ownership are not duplicated in the probe.

Run from the repository root:

```sh
cargo install cbindgen --version 0.29.4 --locked
sh scripts/check-ffi.sh
```

The script writes artifacts under `target/ffi-proof/`. C11 and C++17 host tests
link against the same exported functions with an explicit eight-byte loopback
UART fixture. The fixture consumes byte `0xff` as a receive error to test partial
progress/error reporting. GPIO ownership, generation exhaustion, wrong-kind and
stale handles, null/empty buffers, table capacity, release/reopen and reentry
rejection are checked without hardware.

Firmware links use matching RV32IMAC, little-endian, ILP32 objects with 16-byte
stack alignment. Cross-language LTO, exceptions, RTTI and thread-safe local
statics are disabled. C++ compilation uses compiler-provided freestanding C
headers rather than the host's C++ standard library. The checked combinations
are Q343 SRAM, Q343 persistent boot and BBV cross-build-only, each in C and C++.

The platform archive uses the existing HAL entry, trap handler, critical-section
implementation, board initialization and early BOOT hook. It installs FFI owners,
runs `.preinit_array`/`.init_array` once, then calls `weird_foreign_main`. There is
no second vendor startup or executor. The shared linker retains constructor
arrays and includes them in the SRAM image and bounds checks. Existing Rust
examples have empty constructor arrays. Custom foreign linker scripts must
supply the corresponding array symbols as well as the usual runtime symbols.

The probe's C++ constructor records whether initialized data and zeroed BSS were
visible before foreign entry. Target linking verifies the constructor pointer
is retained. The Q343 SRAM C++ probe has also passed on the board; see the
[validation record](../validation/ffi-2026-10-28.md) for the exact image and scope.
There is no exit, global destructor runner, C++ standard library, heap, libc I/O
or MicroPython VM in this probe. The archive's panic handler stops execution.
The internal `psram-runtime` build additionally reports startup progress and
fatal failures over the Q343 loader's inherited UART0. The loader check script
wraps its trap handler for diagnostics without changing ordinary SRAM builds.

Image validation uses Weirdo's normal `run` path with an existing directory as
the requested port. The directory cannot be opened as a serial device. Reaching
the connection message establishes that ELF parsing, SRAM bounds, image packing,
board identity and persistent recovery-marker checks accepted the linked image.
The script does not access a board or write flash.

## Hardware qualification

Use the Q343 SRAM ELF in `target/ffi-proof/q343/probe-cpp.elf` for the first upload.
The probe expects the catalog Q343 console on UART0 PA0/PA1. It tests GPIO conflict
rejection without driving an arbitrary PCB pad. Successful entry emits
`weird-hal C ABI proof OK` once per second. Its status, data sentinel and
constructor count remain available as ELF symbols for inspection.

The first Q343 SRAM run passed entry, constructor, timing and console checks.
Complete the remaining electrical and boot checks before treating the runtime
boundary as fully qualified:

1. UART upload and foreign entry, including data/BSS and C++ constructor checks.
2. Monotonic time, console polling/flush and error behavior on the physical UART.
3. GPIO operation on a deliberately selected, wired test pin. Host GPIO tests and
   target conflict checks do not establish electrical behavior.
4. Warm reset, power cycle and repeated BOOT recovery, including a deliberately
   installed persistent image only after the SRAM probe succeeds.

Keep the known-good touch image until an explicit hardware test is underway.
The internal C++/Rust PSRAM application also passed startup, memory adoption and
conformance checks through the [checked loader](../loader/README.md). Arduino
and MicroPython have separate runtime qualification records linked from the
[support matrix](../../../reference/support.md); this probe does not replace those checks.
