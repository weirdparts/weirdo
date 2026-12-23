# Display and touch device objects

## Contract

ABI revision 3 replaces implicit display/touch operations with independently
opened, generation-checked handles. The Rust platform retains each hardware
owner in bounded registries. Closing a claim does not release scanout memory.
The Q343 installs one display and one touch controller; multiple physical
displays on D121 have not been qualified.

MicroPython exposes `board.display(index)` and `board.touch(index)` through
`from weird import board`. The wrappers own claims, retain identity across GC,
and support explicit `deinit()`. Soft reset clears their roots, invalidates
foreign handles and reopens the console. Timing uses upstream `time`.
Arduino's `Display` and `Touch` objects independently acquire and release
handles. The old MicroPython free functions and Arduino free touch function
are removed. See the [public API](../../../reference/micropython.md).

## Software acceptance

The following checks passed on macOS ARM64:

- `scripts/check.sh`: shared Rust, custom boards, examples and graphics checks.
- `scripts/check-ffi.sh`: generated ABI header, Rust tests, C/C++ conformance,
  D121BAV/D121BBV links, invalid-handle and configuration refusal checks.
- `scripts/check-foreign-runtimes.sh`: upstream runtime builds, loader checks
  and linked PSRAM instruction audit.
- `scripts/check-foreign-projects.sh`: relocated Arduino/MicroPython projects,
  RAM/NOR stages and partition/configuration refusal checks.
- `scripts/check-multitouch-examples.sh`: actual example redraws compared with
  independent reference frames, including overlaps and releases.
- `scripts/check-micropython-devices.sh`: actual pinned MicroPython Unix VM
  executing the native device module against the Rust ABI fixture. Two devices
  of each kind exercise independent selection, identity, wrong object types,
  GC roots, repeated deinit/reopen and stale handles after runtime teardown.
- Clippy with warnings denied for the display/touch firmware proof and native
  REPL checker; formatting and `git diff --check`.

The native VM test runs in CI. It does not establish target soft-reset or
peripheral behavior. The hardware REPL checker now exercises device identity,
GC and reopening after its existing interrupt and soft-reset checks.

## Built artifacts

Installed Weirdo built both public projects with its bundled SDK, digest
`c71598be63c8b3efe1f3f2df187cf7b0ce2d5816f8d39271efc70a1566770c4f`.
Both use environment `q343-flash`; startup tracing is disabled.

| Artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| MicroPython `application.wapp` | 126240 | `a7aafba4c719e3529984321b9793be12e3d31c43a62ddde6de89c949b574b87c` |
| MicroPython `d121bav-nor-loader.aic` | 14096 | `4bddf2a08147132fd9f4dbeb39da600269a0a1a0a75b1be95cd6022dd4cec621` |
| Arduino `application.wapp` | 34968 | `d17530f9b6ee3fda8beaf1c6b308ba5364efc3547f3475b770fce17dcdc95478` |
| Arduino `d121bav-nor-loader.aic` | 13840 | `6f05598538bc591d54e828fd933ae15a2fcaf689db9345ee49d293de995cb142` |

Artifacts live under each example's `target/weirdo/q343-flash/`. The loader
lives below its `riscv32imac-unknown-none-elf/release/` subdirectory.

## Runtime impact and hardware status

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV RAM and NOR | Direct HAL API not affected; shared checks passed | Direct HAL API not affected; shared checks passed | Build-only; separate device handles and example updated | Build-only on target; native VM tests passed | Bundled SDK and relocated projects passed | Required early BOOT hook retained; final-artifact hardware check pending |
| D121BBV ABI firmware proofs | Build-only | Not applicable to proof | C/C++ link-only | No board-qualified VM image | Configuration checks passed | Image checks only; no physical BBV board |
| Custom board configurations | Existing resolver checks passed | Existing resolver checks passed | Only supported resolved profiles; hardware pending | Only supported resolved profiles; hardware pending | Relocation/refusal checks passed | Required recovery configuration remains mandatory |

These ABI 3 artifacts have not been flashed or hardware-qualified. At the end
of this software pass, the board still contains the previously qualified ABI 2
MicroPython application, SHA-256
`66e12c9f1c022f683a1a45a75086f026df6848b4d78900c4b520959bf7177712`.
Its [console record](micropython-console-persistent-2026-10-28.md) includes the
remaining first-input-byte limitation and is not evidence for the new images.

Next hardware checks: flash the new MicroPython image, observe multitouch,
exercise cold startup and the updated REPL/GC/soft-reset suite, then verify
BOOT recovery on that exact image. Repeat relevant normal/recovery and touch
checks for Arduino before claiming both adapters hardware-passed.
