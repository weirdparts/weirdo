# Checked PSRAM loader validation

Date: 2026-10-28. Software checks and the corrected two-stage hardware test passed.
The C++/Rust application entered PSRAM, completed runtime startup, adopted free
memory and passed the C ABI conformance probe. An earlier run exposed an atomic
instruction fault, fixed with short critical sections. No flash writes were
performed. Earlier returning-call probes are recorded separately.

## Implementation checked

- `weird-app-image`, a shared allocation-free validator with no unsafe code.
  Header and payload use upstream `crc` 3.4.0 with `NoTable`.
- Internal `weird-loader-dev` host ELF packaging, validation and UART upload.
  ELF decoding uses `object`; board fingerprints use `weird-board-config`.
- A 13,840-byte AIC first stage that initializes PSRAM in SRAM, checks metadata
  before writes, receives bounded chunks and verifies memory readback before
  a non-returning jump. A memory/compiler fence precedes readback verification.
- Experimental `rt-psram` startup, using the existing startup and trap code.
  It validates chip, board, linker addresses and mapping/cache state. It leaves
  the SRAM-only initialization flag false and adopts only unused PSRAM through
  the consumed controller token.
- A C++/Rust application whose image is larger than the current SRAM payload
  budget. Its startup checks unused-memory adoption before entering the existing
  C ABI conformance program.

No production SRAM bounds were expanded. No persistent layout or public Weirdo
command changed. Named board PSRAM reservations are rejected by this development
tool until application layout generation can honor them.

## Results

Passed locally:

- `sh scripts/check-loader.sh`: shared validation tests, host ELF/transport tests,
  host/target Clippy, first-stage and second-stage linking, packing and validation.
- Header tests reject every single-byte corruption, identity changes, arithmetic
  overflow, invalid entries, overlapping or unaligned stacks and invalid global
  pointers. Copy checks verify failures leave destination memory untouched.
- Host tests use a constructed ELF with real program/section/symbol tables.
  Every truncation is rejected, along with bad ABI flags, load ranges, executable
  entry, identity and stack segments. Partial reads/writes and wrong sequence
  acknowledgements are exercised separately.
- PSRAM startup cannot link with the ordinary SRAM linker because its required
  application contract symbol is absent. Normal Weirdo SRAM upload rejects the
  second-stage ELF before connecting.
- `sh scripts/check.sh`: existing examples, chip configurations, custom-board
  projects, runtime tests, docs and simulator passed with the new startup branch.
  Later first-stage/readback changes passed the targeted loader checks.
- `sh scripts/check-ffi.sh`: normal C/C++ host tests and all six existing firmware
  links passed. SRAM C/C++ footprints remain unchanged.
- `sh scripts/check-dependencies.sh`: all nine workspaces passed advisories,
  bans, licenses and sources, with existing duplicate-version warnings.
- Dependency boundary checks confirm ordinary HAL builds do not pull in the
  application validator or CRC implementation.

Artifacts under `target/loader-proof`:

| Artifact | Size or SHA-256 |
| --- | --- |
| Application ELF section total, including 16 KiB stack | 36,798 bytes |
| Application envelope, including 128-byte header | 20,532 bytes |
| Application envelope SHA-256 | `650efe2985230e41524d3d6071b40311b6c35376160c1431e1849860ee046e6e` |
| SRAM first-stage AIC SHA-256 | `b9faee880f4877db24a69a96856fd9bca582d630eee5ce19512ea4e4985b5a16` |

Local transcripts: `/tmp/weird-hal-loader-check.log`,
`/tmp/weird-hal-loader-full-check.log`, `/tmp/weird-hal-loader-ffi-check.log`,
`/tmp/weird-hal-loader-dependencies.log` and `/tmp/weird-hal-loader-boundaries.log`.

## First hardware attempt

The ROM uploader verified all 13,840 SRAM bytes and started the first stage.
The internal uploader received its ready banner, sent the application header
and payload, and received the final `EXEC` response after all chunk replies.
It reported `Verified and handed off 20404 application bytes`.

The subsequent 20-second capture contained no application bytes. In particular,
neither `PSRAM ADOPT OK` nor `weird-hal C ABI proof OK` appeared. The empty
capture is `jc4827q343-psram-loader-2026-10-28.log`. The host exited successfully
because it checks transfer completion, not application acceptance. This result
does not establish that the application entered or adopted memory successfully.

The private FFI probe now reports entry through its early board hook, runtime
completion before board initialization, and fatal panic/trap details. Its linker
wraps `d121_trap` only for this internal PSRAM test. Disassembly confirms the
startup calls the diagnostic hook and the trap entry calls the wrapper. The
bounded polling console uses the loader's inherited UART0 without changing its
clock or pins; it drains output before normal console initialization.

`sh scripts/check-loader.sh` passed with these diagnostics. The rebuilt envelope
is 21,328 bytes, with 21,200 initialized application bytes and SHA-256
`8ef4bb80b9c27fa93550fa615752d19b12525d27c9512bf82f7f3ed9c240df16`.
The SRAM first stage was unchanged for that diagnostic retry.
`sh scripts/check-ffi.sh` also passed after adding these hooks, including the
normal C/C++ host tests and all six SRAM/persistent/BBV links. Normal SRAM
footprints remain unchanged. `git diff --check` passed.

The next upload attempt did not receive a ROM handshake. Weirdo exited before
uploading any SRAM bytes. The serial device remained present and had no other
open process; a five-second receive-only capture at 115200 baud was silent.
That attempt did not run the diagnostic application. The following run used
another manual BOOT/RESET. No persistent memory was modified.

## Diagnostic run and atomic instruction fix

The retry uploaded and verified the 13,840-byte first stage, then the 21,200-byte
application payload. The application reported:

```text
PSRAM ENTRY OK
PSRAM RUNTIME OK
PSRAM TRAP cause=30000007 pc=4001155e value=400152d8
```

The raw capture is
[`jc4827q343-psram-loader-diagnostic-2026-10-28.log`](jc4827q343-psram-loader-diagnostic-2026-10-28.log).
The matching ELF disassembly places `amoor.w.aqrl a2, a3, (a2)` at `0x4001155e`.
Its destination `0x400152d8` is the HAL's `Peripherals::take::TAKEN` singleton
flag. The low exception code is store/AMO access fault. This establishes entry
and runtime validation in PSRAM, but not successful peripheral initialization
or free-memory adoption.

The HAL singleton and the C ABI's nonblocking borrow guard now use
`critical_section::Mutex<Cell<bool>>`. The existing upstream single-hart provider
protects flag changes; interrupts are restored before peripheral work or delays.
The host-test provider is target-gated so it cannot enable `std` in firmware.
Atomic load/store-only runtime flags remain unchanged. Their startup path ran
successfully before the observed AMO fault.

The linked PSRAM executable now has no AMO or LR/SC instructions, checked by
`scripts/check-loader.sh`. This covers the linked probe only; other runtime
dependencies, async wakers, caches and interrupt execution still need acceptance.
No attempt was made to change memory attributes or emulate the trapped AMO.

The loader checks, full repository checks, C/C++ FFI checks and dependency audit
passed. The FFI checks include reentry rejection and all six firmware links.
The initial FFI check caught host `std` leaking into an intentionally invalid
firmware feature combination; target-gating the host provider restored the
expected explicit `host-test` rejection, and the complete check then passed.

Local transcripts are `/tmp/weird-hal-loader-cs-check.log`,
`/tmp/weird-hal-psram-cs-full-check.log`,
`/tmp/weird-hal-psram-cs-ffi-check.log` and
`/tmp/weird-hal-psram-cs-dependency-check.log`.

Corrected artifacts used for the passing hardware run:

| Artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| SRAM first-stage AIC | 13,840 | `92d8cdbcf9ca34cdfa6c1910d77e64e746e6eeee2efadb67bd4e9e9c7beadcf9` |
| Application envelope | 21,904 | `fb3aac9c06ae10d5d59e36babb0950fe8926d983a794ea140b781cfe219ba3e8` |

The envelope contains 21,776 initialized application bytes. The ELF section
total is 38,152 bytes including its 16 KiB stack.

## Corrected hardware run

After manual BOOT/RESET, Weirdo verified all 13,840 SRAM bytes and executed the
first stage. The internal uploader verified and handed off all 21,776 initialized
application bytes. The application reported:

```text
PSRAM ENTRY OK
PSRAM RUNTIME OK
PSRAM ADOPT OK
weird-hal C ABI proof OK
```

The 20-second capture contains 21 `weird-hal C ABI proof OK` messages, with no
panic, trap or failed-probe messages. The uploader and capture completed with
exit status zero. See the
[raw capture](jc4827q343-psram-loader-cs-2026-10-28.log).

This run establishes the non-returning handoff, runtime/header validation,
free-memory adoption, PSRAM data/BSS startup, C++ constructor execution and
Rust-backed console/time operations. The conformance probe also checked console
pin ownership rejection, invalid pins, wrong-kind/stale handles and reopening
the console. It did not drive a test GPIO or initialize the display.

The first-stage owner was abandoned and the application received only the free
PSRAM tail. This is a single observed run with caches and interrupts disabled,
not full runtime or memory stress qualification. Factory NOR was not accessed.
The application remains running until reset; no persistent image was installed.

## Hardware acceptance still required

Follow the [loader procedure](../loader/README.md). Expect `PSRAM ADOPT OK`, then
repeated `weird-hal C ABI proof OK`. The uploader's verification response alone
does not establish application startup. Check normal BOOT recovery afterward.
Corrupt-image refusal on hardware, interrupts, caches, repeated boot and power
cycles still need separate acceptance. Arduino/MicroPython execution and
persistent image/filesystem partitioning remain pending.
