# Required BOOT recovery checks

D121 persistent builds require the board's BOOT definition and generate its
early `d121_board_pre_init` hook. Weirdo checks the board identity and recovery
marker before programming an application image. A new linker assertion also
rejects resolving the hook to `d121_default_pre_init`, the empty SRAM fallback.
The assertion applies to generated and custom linker layouts.

`scripts/check-ffi.sh` passed on 2026-10-28. It links normal C and C++ persistent
images and then deliberately redirects recovery to the empty stub. Both
negative links fail with the expected recovery diagnostic. The same script
checks that `psram-runtime` and `display-touch` reject persistent environments.
These checks run in the existing FFI CI job without upstream runtime sources.
Board configuration unit tests cover both linker-layout choices, missing BOOT
configuration and image marker rejection.

| Consumer | Enforcement | Qualification |
| --- | --- | --- |
| Rust / Embassy D121 persistent applications | Shared board generation and linker assertion; Weirdo identity/marker checks | Existing board evidence; no new hardware run in this change |
| C / C++ SRAM bootstrap with persistent layout | Same generated hook; positive and negative links tested | Build-only for the foreign persistent application |
| Arduino / MicroPython PSRAM runner | Persistent configuration fails compilation | RAM experiments only; persistent first stage still required |
| Future chip / custom board | Mandatory recovery assessment in runtime maintenance and bring-up instructions | Requires its own pin/ROM verification and normal/recovery hardware tests |

No flash was written for these checks. Link checks cannot prove a button's
electrical behavior or protect an erased first stage. Follow the
[runtime recovery requirements](../runtime-support.md#recovery-is-part-of-default-firmware)
before qualifying another persistent path.
