# Contributing

The project is experimental. Keep changes scoped to a supported
chip or a portable interface. When you describe a change, keep cross-build
coverage separate from physical hardware tests.

## Before sharing test results

Use synthetic device IDs such as `A1B2C3D400000001` consistently in fixtures
and logs. Keep private captures outside the repository. Use relative paths
and omit archive owner metadata. Run `python3 scripts/check-publication.py`
from the repository root to check tracked files, including nested archives.
Review the contents too. The check covers common path and credential patterns
and cannot detect every form of private data.

## Set up

Use the toolchain in `rust-toolchain.toml`, which includes the D121 target
`riscv32imac-unknown-none-elf`. The CH32 checks also need
`riscv32imc-unknown-none-elf`. Run every command from the repository root.

```sh
rustup show
rustup target add riscv32imc-unknown-none-elf
sh scripts/check.sh
```

`weirdo` normally builds bundled firmware from the SDK embedded in its binary.
To build against an editable checkout with an installed CLI, set `WEIRDO_SDK`
to the absolute repository path. `weirdo init` always vendors its bundled SDK.

## Checks

None of these scripts opens a serial port or USB device, or programs hardware.
CI runs all of them.

| Command | What it checks | Needs |
| --- | --- | --- |
| `sh scripts/check.sh` | Formatting, host tests, Clippy, chip feature combinations, firmware linking, custom board builds, rustdoc and desktop examples | The pinned toolchain |
| `sh scripts/check-ch32.sh` | USB controller tests and lints for both CH32X035 parts. Relocated custom and catalog projects for Rust, Embassy and Arduino, plus both CH32 example sets, built with managed tools, including from paths with spaces | `riscv32imc-unknown-none-elf` |
| `sh scripts/check-dependencies.sh` | Audits the application workspaces and the separately licensed WCH helper | `cargo install cargo-deny --version 0.20.2 --locked` |
| `sh scripts/check-ffi.sh` | Host C and C++ tests of the C ABI, then firmware links | `cargo install cbindgen --version 0.29.4 --locked` and an LLVM with a RISC-V backend |
| `sh scripts/check-symbols.sh`, `sh scripts/check-loader.sh` | Linked symbols and the internal loader | The same LLVM |
| `sh scripts/check-multitouch-examples.sh` | Host rendering regressions for the multitouch examples | C++ and Python 3 |
| `sh scripts/check-micropython-devices.sh` | The native MicroPython device module in upstream's Unix VM | A host C compiler; downloads the pinned upstream checkout if absent |
| `sh scripts/check-arduino-filesystem.sh` | Arduino File/FS over simulated NOR, and volume exchange with MicroPython | Run after `check-micropython-devices.sh` |
| `sh scripts/check-foreign-projects.sh` | Relocated Arduino and MicroPython projects built with the bundled SDK and managed tools | Network access; it starts from an empty tool store |
| `sh scripts/check-reproducibility.sh` | Byte-identical images from two builds | As above |
| `sh scripts/check-managed-install.sh` | Weirdo alone is enough on a minimal host | Docker and a release build; see the `docker run` line in `.github/workflows/ci.yml` |

If the FFI check does not find LLVM, set `FFI_LLVM_BIN` to LLVM's `bin`
directory. Apple's system clang has no RISC-V backend.

For a targeted change:

```sh
cargo test --locked -p weirdo
cargo test --locked -p weird-board-config
cargo run --locked -p weirdo -- board check board-definitions/diretta.toml
```

### What the runtime checks cover

The FFI check rejects unqualified persistent PSRAM configurations.

`check-foreign-projects.sh` copies both foreign projects outside the
repository, builds them with the bundled SDK and checks two-stage image
validation. It unsets compiler-path overrides, so it also checks weirdo's
managed tool installation. The development-only probe scripts still accept
explicit tools. Through `check-upstream-libraries.sh`, it builds pinned Adafruit
GFX/CRC32 and micropython-lib defaultdict/operator projects. The Python packages
run in the native VM. Display, touch and filesystem qualification stays a
hardware check. The script also relocates the filesystem example and builds it
in RAM and persistent configurations.

The same script builds a synthetic D121BBV board with a different console and
clock through Rust, Embassy, Arduino and MicroPython. It checks generated
identity and memory limits, RAM and NOR stages, and rejection of another
board's image. This fixture is development-only and never appears in the board
catalog.

`check-reproducibility.sh` builds a Rust preset and each foreign runtime twice,
from different project paths and tool stores, and compares the deployable
image bytes. Both builds share one SDK location and host platform. Images built
from a different SDK location or host may differ.

`check-micropython-devices.sh` runs the native device module against the Rust
host fixture. It checks multiple device instances, GC roots, explicit close,
type errors and handle revocation. It covers GPIO, UART, I2C, hardware and
software SPI, ADC, PWM, deferred interrupts and arbitrary-precision integers.
It also runs the real upstream LittleFS2 over simulated NOR, including
partition bounds, erase rules, remount and stored imports.
`check-arduino-filesystem.sh` then exchanges a volume with the real MicroPython
VFS to verify that both adapters preserve files. Electrical and power-cycle
checks require physical hardware.

The managed-install check runs in a minimal Ubuntu container with only the
built weirdo executable and example sources mounted. It verifies that external
Cargo, Rust, C compilers, Git, Make and Python are absent, then builds Rust,
Arduino and MicroPython and checks offline sync.

For deeper foreign runtime work, the internal
[runtime probes](docs/internal/development/runtime-probes/README.md) build
pinned upstream Arduino and MicroPython sources and the compiled PSRAM handoff
diagnostic. They need LLVM and target newlib headers in addition to the normal
Rust checks. The
[multitouch runtime checks](docs/internal/development/runtime-probes/multitouch.md)
build the actual Arduino and MicroPython examples and audit their linked images.

## Repository layout

| Path | Purpose |
| --- | --- |
| `src/` | Public HAL facade and CPU framebuffer |
| `crates/weird-hal-artinchip/` | D121 registers, runtime and peripheral drivers |
| `crates/weird-hal-wch/` | CH32X035 drivers that upstream `ch32-hal` lacks, and the pin recorder |
| `crates/weird-link/` | Requests from the IDE to the recorders and the debugger in a program |
| `crates/weird-pioc/`, `crates/weird-pioc-macros/`, `crates/weird-pioc-programs/` | CH32X035 PIOC assembler, simulator, `pioc!` macro and ready-made programs |
| `crates/weird-hal-ffi/` | Experimental C ABI over owned Rust HAL resources |
| `crates/weird-hal-macros/` | Runtime entry attribute and signature validation |
| `crates/weird-chip-config/` | Dependency-free chip metadata |
| `crates/weird-board-config/` | Board schema, validation and code generation |
| `crates/weird-app-image/` | Checked PSRAM application image format |
| `crates/weird-gt911/` | Portable GT911 driver |
| `crates/weird-nor/` | Portable NOR storage driver |
| `crates/weird-flash-protocol/` | Host/agent wire protocol |
| `crates/weirdo/` | Build, upload, flash and terminal CLI |
| `crates/weirdo/firmware/d121/` | Unpublished loader payloads bundled with the CLI |
| `crates/weirdo/helpers/wch/` | GPL-2.0-only USB ISP helper process |
| `boards/` and `board-definitions/` | Board packages and catalog definitions |
| `runtimes/` | Arduino and MicroPython adapters and their Rust startup archives |
| `examples/` | Board examples, portable examples and desktop runners |
| `scripts/` | Repository and CI checks |
| `docs/` | The documentation site (Astro and Starlight) |
| `docs/internal/development/` | Design notes, reviews, historical diagnostics and hardware records |
| `docs/internal/development/firmware/` | Unpublished hardware diagnostics, excluded from the SDK |
| `docs/internal/development/ffi/` | Private C/C++ conformance and firmware link probes |

Run `weirdo --env NAME build` from the project that defines the
environment in `weird.toml`. The workspace root has no application board
selection. See [custom boards](docs/src/content/docs/hal/board-files.md)
for configuration and inheritance.

The CLI and board generator share the main workspace. The examples, loader
payloads, the WCH helper, hardware diagnostics, C ABI probes, runtime probes,
internal loader tools, the D121 board package, both runtime archives, the
Embassy host example and the graphics simulator each have their own workspace.
Keep every `Cargo.lock` in version control. Build each chip separately.
`--all-features` fails on purpose, because chip features conflict.

## Changes and hardware evidence

For changes to board support, runtimes, the C ABI, startup or weirdo, follow the
[runtime support checklist](docs/internal/development/runtime-support.md). It
defines cross-runtime acceptance and default recovery requirements.

Use upstream embedded Rust traits for portable APIs. Document unsafe contracts,
resource ownership and cancellation behavior. Chip-specific behavior belongs in
the backend, wiring in board definitions, and executor policy in applications.
See the [design notes](docs/internal/development/design.md).

For a new board or chip, follow the
[bring-up playbook](docs/internal/development/board-bringup-playbook.md). It
covers source evidence, SRAM diagnostics, peripheral acceptance, recovery and
the final hardware record.

Add regression tests for failure cases that matter. Hardware records should
identify the board, chip, image digest, build configuration and observed result.
Store them under `docs/internal/development/validation/`. Keep raw factory dumps
and vendor downloads outside version control, and do not delete the only
recovery copy during cleanup. Public READMEs and docs pages describe current
usage and limits. Test history goes in a status section at the end of a page or
in the internal records.

The [internal index](docs/internal/development/index.md) lists implementation
references and retained diagnostics. Normal build and upload workflows need no
separately installed Python. MicroPython's build generators use the managed
toolchain. The archived Python tools are not part of CI or the supported CLI.

## Dependencies and licensing

Follow the [dependency policy](docs/internal/development/dependencies.md) when
updating crates or preparing a release. It records audit configuration,
exact-version license exceptions and source-notice requirements.

Project source is licensed under [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE). Vendor SDKs, datasheets and factory binaries keep
their original terms. Do not add them to release artifacts as project source.
