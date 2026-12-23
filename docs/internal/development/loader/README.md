# Checked PSRAM application loader

The workspace also contains `weird-usb-echo-check`, an opt-in host probe for the
CH32 echo application. Run `cargo run --manifest-path
docs/internal/development/loader/Cargo.toml --bin weird-usb-echo-check -- PORT`
from the repository root. It sends binary data across USB packet boundaries and
reopens the CDC port three times. Use it only with the echo probe firmware, not
with an arbitrary device's command interpreter. It does not request ROM entry
or program flash.

Internal development tooling for the shared PSRAM image and transport.
The implementation lives in `crates/weirdo/src/psram`; foreign projects use it
through `weirdo run`. This tool keeps explicit packing and attachment commands
for diagnostics. Neither path programs flash.

Build and check from the repository root:

```sh
sh scripts/check-loader.sh
```

Requires Rust's configured RV32 target and a RISC-V-capable LLVM installation.
Set `FFI_LLVM_BIN` if LLVM is not detected. No newlib headers or host Python are
needed for this C++/Rust test. The script builds:

- `d121bav-ram-loader.aic`, an SRAM first stage shipped with Weirdo and selected by the diagnostic project.
- `target/loader-proof/application.elf`, the C++ conformance program linked with
  the Rust HAL/C ABI and experimental PSRAM startup.
- `target/loader-proof/application.wapp`, the checked application envelope.
- `target/loader-proof/board.toml`, its resolved loader policy.
- `docs/internal/development/loader/target/debug/weird-loader-dev`, the internal
  host packer, validator and UART uploader.

The checks exercise corruption, truncation, ABI/entry errors, identity, memory
bounds, stack layout, partial transport I/O and acknowledgement order. They also
confirm normal Weirdo SRAM upload rejects this second-stage ELF. No serial port
is opened by the check script.
The linked application is disassembled to reject memory atomic instructions.
The Q343's uncached PSRAM mapping faults on AMO; its HAL and C ABI ownership
guards use short critical sections instead. Cache-enabled atomics and PSRAM
atomics from other libraries have not been qualified.

## Hardware procedure

Remove recovery SD, then enter ROM download mode with BOOT/RESET. From the
diagnostic workspace, upload only the first stage:

```sh
cd docs/internal/development/firmware/d121
../../../../../target/debug/weirdo --env ram-loader --port /dev/cu.usbserial-110 run \
  target/weirdo/ram-loader/riscv32imac-unknown-none-elf/release/d121bav-ram-loader.aic \
  --initiate --no-monitor
```

Then, from the repository root, attach the internal uploader:

```sh
docs/internal/development/loader/target/debug/weird-loader-dev \
  --config target/loader-proof/board.toml upload target/loader-proof/application.wapp \
  --port /dev/cu.usbserial-110 --seconds 20 \
  --log /tmp/q343-psram-startup.log
```

Select the actual port. Logs and packed output files refuse overwrites. Expected
application output is `PSRAM ADOPT OK`, followed by repeating
`weird-hal C ABI proof OK`. Do not count the uploader's `EXEC` response as proof
of application startup; it only confirms verification and the attempted jump.
The private probe also prints `PSRAM ENTRY OK` and `PSRAM RUNTIME OK` as startup
progress markers. Its fatal panic handler and linker-wrapped trap handler print
diagnostics over inherited UART0. The experimental Q343 foreign runtime uses
these hooks too; ordinary SRAM firmware keeps its existing handlers.

The first stage trains PSRAM once and retains exclusive storage ownership. It
checks the header before writing the destination, receives initialized bytes in
1,024-byte chunks, and verifies their CRC by reading the destination. It zeros
BSS and stack, writes the handoff record, fences, and jumps without returning.
Malformed metadata or transfer failure halts in SRAM. Retry requires BOOT/RESET;
there is no automatic retry or reset during a partially received image.

The internal uploader reuses Weirdo for ROM transport. Its own UART protocol is
limited to attaching to the first stage, uploading and receiving output. It
never accesses NOR. The first stage announces `RAM READY WAPP1`, accepts the
128-byte header, and responds `HEAD`. Each payload chunk receives `ACK1` plus
a little-endian zero-based sequence. `EXEC` follows successful final readback.
`RAM FAIL ...` describes a refusal. Payload CRC is end-to-end; acknowledgements
do not replace it. Firmware is trusted code, not a sandboxed input format.

## Image and memory contract

All header integers are little-endian. Reserved bytes must be zero.

| Offset | Bytes | Meaning |
| ---: | ---: | --- |
| 0 | 8 | `WEIRDAPP` |
| 8 | 4 | Version 1 |
| 12 | 4 | Header length, 128 |
| 16 | 4 | Exact part, 1 for BAV or 2 for BBV |
| 20 | 4 | Installed PSRAM capacity |
| 24 | 32 | Existing resolved board fingerprint |
| 56 | 4 | Image load address |
| 60 | 4 | Initialized byte count |
| 64 | 4 | Image memory extent, including BSS/heap |
| 68 | 4 | Entry address within initialized executable bytes |
| 72 | 4 | Stack bottom |
| 76 | 4 | Stack top and initial `sp` |
| 80 | 4 | Initial `gp` |
| 84 | 4 | Initialized payload CRC32/ISO-HDLC |
| 88 | 4 | CRC32/ISO-HDLC of bytes 0 through 87 |
| 92 | 36 | Reserved zeros |

The payload follows immediately, with no trailing bytes. The first 64 KiB at
`0x40000000` stays reserved; the handoff record occupies its first 128 bytes.
The load address is at least `0x40010000` and aligned to 64 bytes. Entry is aligned
to two bytes. Image memory ends before the separate stack, which is aligned to
16 bytes and sized between 4 KiB and 1 MiB. Global pointer lies between image
start and stack bottom. All storage must fit the exact part's PSRAM capacity.

The host uses `object` to read ELF and the existing board identity checker. It
requires matching physical/virtual load addresses, non-overlapping segments,
an executable entry and a separate RW, zero-file-size stack segment. Dynamic
loading, TLS and floating-point ABIs are rejected. `runtimes/d121/application.x` supplies the
required symbols and a linker marker that prevents accidental linking of
`rt-psram` with the normal SRAM linker. Weirdo derives capacity from the selected
BAV/BBV chip while retaining the fixed second-stage layout. Custom application
linker scripts are unsupported.
The host rejects configurations with named PSRAM regions until those reservations
are integrated with the application layout; it does not silently ignore them.

## Startup and ownership

`rt-psram` selects the existing E907 startup with a handoff argument preserved
across BSS initialization. It installs its own vectors and validates the copied
record against compiled board identity, chip, linker addresses and memory/cache
state. It never sets the SRAM-only initialization flag.

`Instance::initialize_from_runtime` therefore cannot retrain PSRAM in this
application. `Instance::adopt_from_runtime` consumes the controller token and
returns only storage after the application's stack. Code, BSS, heap, stack,
handoff record and earlier gaps are never exposed through that owner. The first
stage already initialized the returned storage. The old first-stage stack and
owners are abandoned by the non-returning jump. There are no resident callbacks
into first-stage code and no second active peripheral owner.

This path currently requires caches off. The test application uses no executor
and leaves interrupts disabled. The first-party runtimes subsequently qualified
PSRAM GPIO interrupt execution on Q343. Embassy execution from PSRAM, cached
execution and BBV hardware remain unqualified. Runtime startup failure halts;
the generic handoff does not yet report failures back to the host.

## Remaining work

The corrected C++/Rust handoff and free-memory adoption passed on Q343; see the
[hardware record](../validation/psram-loader-2026-10-28.md). The foreign runtime
projects use the same RAM loader and a separate NOR first stage for persistent
`weirdo flash`. Explicit application/filesystem partitions, early BOOT recovery,
warm/cold startup and file preservation have Q343 coverage. See
[current support](../../../reference/support.md) and the
[persistent loader record](../validation/foreign-persistent-2026-10-28.md).
Named PSRAM reservations, custom application-region layouts, cache support,
BBV hardware and power loss during flash program/erase remain unqualified or
unimplemented. Recovery between completed filesystem operations does not
establish safe interruption during a flash pulse.
CRC checks detect corruption, not malicious
firmware or a compromised host.
