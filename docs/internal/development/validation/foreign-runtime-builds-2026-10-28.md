# Foreign runtime size and handoff builds

Date: 2026-10-28. The Arduino printing and MicroPython probes have build/link
validation only. The separate compiled PSRAM program diagnostic passed on Q343,
as recorded below. No flash write was performed.

## Reproduction

Run [check-foreign-runtimes.sh](../../../../scripts/check-foreign-runtimes.sh)
with the prerequisites in the [probe README](../runtime-probes/README.md).
The upstream revisions are pinned there and checked by the script. Local tools:

- Rust 1.95.0, bundled LLD/LLVM 22.1.2.
- Homebrew Clang/LLVM 22.1.8, RV32IMAC, ILP32, little-endian.
- newlib 4.6.0.20260123 target headers only, obtained from
  `nixpkgs#pkgsCross.riscv32-embedded.newlib`. That package's compiled libraries
  use a different float ABI and were deliberately not linked.
- MicroPython's upstream Python build generators and GNU Make. No custom
  interpreter compiler, NLR implementation or GC register saver was added.

The script records tool versions in `target/runtime-probes/toolchain.txt` and
keeps the source objects, map files, attributes and measurements there.

## Measured sections

| Probe | Text | Initialized data | BSS/reserved storage | Sum |
| --- | ---: | ---: | ---: | ---: |
| ArduinoCore-API `Print` over Rust | 9,470 | 172 | 16 | 9,658 |
| Minimal MicroPython over Rust | 91,494 | 172 | 82,416 | 174,082 |
| Separately linked PSRAM C program | 306 | 4 | 4 | 314 |

These are `llvm-size` section totals, not upload lengths. Debug metadata and
alignment gaps are excluded. Arduino's 4 KiB SRAM stack and AIC framing are
additional. MicroPython's BSS/reserved total includes a 64 KiB GC heap, 496 bytes
of other BSS, and a separate 16 KiB stack section. Its image-bearing text/data
total is 91,666 bytes. These are minimal configurations, not full runtime ports.

The Arduino probe only retains the APIs its application uses, so its Rust side
is smaller than the C ABI conformance image, which retains all exported calls.
It does not include a complete Arduino core, standard C++ library or heap.

MicroPython's compiler, GC, RV32 NLR and register/stack collection helpers are
retained and checked in the symbol table. No filesystem, `machine`, display,
native emitter, floats or long integers are enabled. VM execution, exceptions,
GC pressure and reset behavior still require hardware tests.

The first MicroPython build incorrectly disabled builtin constant string
folding, inflating generated error text lookup code. The final build uses normal
C builtin optimization, matching upstream's assumptions. Only the libc
implementation disables builtins. Reported sizes above are from the corrected
build with `-Os`, including upstream's VM/GC optimization override.

## Image checks

Both runtime ELFs have matching soft-float ABI, 16-byte stack alignment and no
unresolved symbols. The Arduino image passes normal Weirdo validation with the
real SRAM linker before failing to open a deliberately non-device directory.

The MicroPython ELF uses a measurement-only linker at `0x50000000`. Weirdo
rejects it with the expected entry/layout error before any connection attempt.
No production SRAM limit was loosened. It is not a PSRAM executable image.

The separate C program links at `0x40010000`, with a 312-byte initialized binary
and four bytes of BSS. The Rust SRAM diagnostic embeds it, reserves 64 KiB for
code/data and 32 KiB for the foreign stack, and packs to a 9,744-byte AIC.
Clippy with warnings denied passes. Disassembly confirms stack/global-pointer
save/restore, the C stack allocation and the Rust callback's stack use.

SHA-256 at validation:

| Artifact | SHA-256 |
| --- | --- |
| Arduino `Print` ELF | `f26cde5549e249a318503de98949d1b83403220415c881091f5a35376955332f` |
| MicroPython measurement ELF | `573c42495de53d78ce7a27cb1d45170101746a656fbb44835fafeb17b56f45ad` |
| PSRAM C binary | `9971fc357a2ac7921c37cbc7a7e38efe4f92cecadceff56ae3adb8193ef284e7` |
| PSRAM program SRAM diagnostic AIC | `f6d12b6174889b608c2803a411659e4546f1f09a7eccb264758136f65ba02b0e` |

Local check transcript: `/tmp/weird-hal-runtime-probes.log`. Rebuilt ELF hashes
may differ with compiler versions or absolute debug paths; the source pins,
commands and section checks define the reproducible procedure.

## Q343 compiled PSRAM program execution

The native Rust CLI uploaded and verified all 9,744 bytes of the diagnostic AIC
listed above through `/dev/cu.usbserial-110`. The board reported:

```text
PSRAM APP START mhcr=00000000 mstatus=00000000
PSRAM APP CALL image=312 stack=32768
PSRAM APP PASS calls=32 callbacks=32 data/bss/rodata/stack/guards=ok
```

The [20-second serial capture](jc4827q343-psram-app-2026-10-28.log) also records
continuing `PSRAM APP SRAM alive` output after the test. The upload/monitor
command completed successfully. Flash was unchanged.

The C program executed from its separately linked PSRAM image, maintained its
globals across calls, checked read-only data and used its own PSRAM stack. All
32 calls into Rust also checked stack placement and updated an SRAM counter.
The assembly bridges restored the stack and global pointer on return. Stack
guards remained intact. Caches and machine interrupts were disabled throughout.

This qualifies the fixed returning-call test on this board. It does not qualify
the Arduino or MicroPython builds, a non-returning application handoff, cached
execution, interrupts, persistent loading or power-cycle behavior.

## Loader implications

The minimal MicroPython image alone exceeds the supported SRAM image window.
Its measured memory footprint fits within D121BAV's 4 MiB PSRAM. That establishes
capacity feasibility only. The 64 KiB image region used by the small handoff
probe is deliberately not presented as a MicroPython layout.

Reuse board-config's existing named PSRAM regions for eventual reservations.
A future application needs explicit code/data/BSS, heap, stack and display
regions. At 480 x 272, two packed RGB565 buffers use 522,240 bytes before any
extra alignment or graphics work storage. The measured VM plus these two buffers
uses roughly 680 KiB. A production configuration needs headroom for enabled
modules, larger Python heaps, loaded assets and the loader's own storage.

Next implement a checked image descriptor and SRAM first-stage loading with a
non-returning handoff. The first stage must finish PSRAM training before copying
application bytes. The application runtime must adopt that state without
retraining or clearing live code. Code/stack reservations must never become
mutable user memory owners. Keep exactly one peripheral, clock and trap owner;
the returning callback probe does not solve that transfer.

Use the existing host ELF reader and board fingerprint rather than another ELF
parser or pin catalog. Host and first stage must share bounds, overlap, entry,
identity and integrity checks. Invalid images must leave a usable recovery path.
Persistent support additionally needs declared NOR partitions and power-loss
behavior. Those changes remain pending; this build does not enable foreign
runtimes in `weirdo init` or add an upload format.
