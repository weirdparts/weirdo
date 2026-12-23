# D121 board portability

No second physical board has been selected. The development fixture
[`d121bbv-uart2.toml`](../runtime-probes/boards/d121bbv-uart2.toml) is synthetic
and is not in the board catalog. Its pin assignments are test inputs, not
instructions for connecting hardware.

## Implemented changes

Foreign builds validate the resolved board and implemented capabilities instead
of requiring the Q343 fingerprint. They retain explicit experimental selection,
no-executor operation, image identity checks, implemented pin routes and NOR
profiles, mandatory persistent recovery, and refusal of named PSRAM reservations
or arbitrary application linkers. Selected display/touch capabilities require
their board definitions.

The chip feature now follows the board's D121BAV/D121BBV selection. Weirdo derives
the PSRAM linker length from that part and emits a board header with the selected
MicroPython board/chip names. After packing, it checks that any selected double
framebuffer fits above the application's validated image, heap and stack.
Second-stage stack and VM heap remain fixed at 16 KiB and 64 KiB respectively;
project `memory` settings still describe the SRAM first stage.

The RAM loader owns UART0 PA0/PA1 at 115200 regardless of the application console.
Generated board code transfers that controller and its pin allocator without
aliasing the application console token. The host remains at the transport baud
through `EXEC`, then switches to the configured baud for a UART0 application
console. A console on another UART requires `--no-monitor` and a separate
`monitor --port` connection. The NOR loader uses the configured application
console, as it has no host upload stream.

The second-stage diagnostics no longer write to inherited UART0 before board
setup. They remain disabled until the application console is configured, then
use that UART's registers. The early PSRAM diagnostic pre-init hook was removed;
the separate persistent first stage retains required BOOT recovery. Fatal output
before console initialization is unavailable rather than sent to another device.

## Test scope

The new fixture differs from Q343 in part/capacity, console instance and baud,
CPU clock, PSRAM clock limit, peripheral presence and declared recovery pin:

- D121BBV, 8 MiB PSRAM.
- UART2 PA4/PA5 at 57600; download remains UART0 at 115200.
- CPU 240 MHz; PSRAM maximum 80 MHz.
- No display or touch; declared PE0 active-low recovery and P25Q128 NOR.

`scripts/check-foreign-projects.sh` builds both public Q343 projects, then both
foreign runtimes using the local fixture. It builds RAM/NOR loaders, checks
generated names and the 8 MiB linker limit, rejects a Q343 image for the fixture,
and stops before serial I/O using a directory as the requested port. It also
scaffolds and builds Rust and Embassy projects from the fixture. No catalog
entry or special case for its ID is used by production code.

Unit tests cover absent display/touch definitions, unsupported reservations,
framebuffer space remaining after the application, generated console/transport
ownership and persistent partition identity.

## Acceptance status

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV | Regression checks passed | Regression checks passed | RAM/NOR build checks passed | RAM/NOR build checks passed | Existing examples plus generated metadata passed | First-stage hook retained; new exact-image hardware checks pending |
| Synthetic D121BBV UART2 fixture | Scaffold/build passed | Scaffold/build passed | RAM/NOR build-only passed | RAM/NOR build-only passed | Local board accepted by capabilities; no catalog entry | Declared pin/partitions checked by build; no hardware acceptance |
| Future physical second board | Pending selection | Pending selection | Pending selection | Pending selection | Start with its own local definition | Verify its actual recovery circuit and early entry before qualification |

Nothing in this change has been flashed. Existing Q343 hardware records apply
to their recorded images. The next physical-board work is schematic/marking
verification, SRAM console, memory tests, any peripheral tests, then normal
persistent boot and recovery for each intended runtime.

Passed on macOS ARM64: `scripts/check.sh`, `scripts/check-ffi.sh`,
`scripts/check-foreign-runtimes.sh`, the expanded
`scripts/check-foreign-projects.sh`, `scripts/check-micropython-devices.sh`,
targeted board/foreign policy unit tests, formatting and `git diff --check`.
The runtime checks include the linked PSRAM instruction audit, including the
diagnostic readiness flag's atomic loads/stores; no AMO/LR/SC instructions were
found. The managed `mpy-cross` build still emits its pre-existing stdin
preprocessing `stdint.h` diagnostic; compilation, linking and freezing complete.
That toolchain diagnostic is separate from board portability and remains a
follow-up. The native VM acceptance test passed.

The internal loader executable filenames retain their historical `d121bav-`
prefix. Their selected Cargo chip feature and validated image identity determine
the actual variant; the BBV builds passed board-generator feature checks and
BBV image validation.

## Installed CLI and final Q343 artifacts

Installed Weirdo was refreshed and both public persistent examples rebuilt from
its bundled SDK, digest
`66d43c7389eb1d920081c936e29e00c784ae362e127b0761635bee3418c995c0`.
Both commands completed successfully. These artifacts are built, not flashed.

| `q343-flash` artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| MicroPython `application.wapp` | 126232 | `6b70704438aa566565d1b9e073aff2c92e9921db208aa76d022e39e3301ea89e` |
| MicroPython `d121bav-nor-loader.aic` | 14096 | `58a7c38afc89daf6d616883ca9b912b4c47d294aa58dd3179fb812dff96d0c23` |
| Arduino `application.wapp` | 35008 | `2b500bdc1f4e79efe934d78f20e39eb9d770529d2896f35830ecb65b4e82438c` |
| Arduino `d121bav-nor-loader.aic` | 13840 | `f9aff8804a41c50c6b5df366aef696552d07c8ff3f96b23e7ec0af581eddc25a` |

The CLI now describes unavailable foreign `init` templates accurately. They are
not a claim that the experimental project builder is unavailable. Its six init
unit tests passed after the wording update.
