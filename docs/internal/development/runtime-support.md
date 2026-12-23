# Keeping board and runtime support in sync

Apply this checklist when changing a chip, board definition, shared peripheral,
startup, memory layout, C ABI, runtime adapter, project template or Weirdo backend.
Rust without an executor, Rust with Embassy, Arduino and MicroPython share one
hardware implementation. A change is complete only when its effects on each
applicable runtime and the CLI have been accounted for.

## Work through every affected consumer

1. Identify the changed hardware contract and enumerate affected board/part,
   runtime and boot-mode combinations. Include custom board definitions and
   generated projects, not just the catalog example. Record each combination as
   supported, experimental, unsupported with a reason, or not applicable.
2. Implement hardware behavior in the chip HAL or portable driver. Keep wiring,
   memory geometry and recovery configuration in the shared board resolver.
   Reuse these through Rust ownership APIs and the C ABI. Language adapters
   translate runtime conventions, errors and lifetimes; they do not acquire
   independent register-level ownership.
3. Update every affected adapter in the same change. An API or ABI change must
   update its generated header, Rust/C/C++ consumers, templates and checks.
   Preserve handle invalidation, cancellation, GC roots and buffer ownership.
   A shared fix must reach the SDK bundled by Weirdo and its generated projects.
4. Run the relevant checks below. Exercise each claimed hardware path with its
   actual startup, linker, memory attributes and runtime. Shared source code and
   a successful link do not establish equivalent behavior on hardware.
5. Update the support record, public availability and limitations together.
   A runtime with an incomplete adapter stays explicitly experimental or
   unavailable. Do not promote a board-wide capability on the strength of one
   runtime's passing test. Keep the next unverified check visible in the record.

Use maintained upstream embedded Rust traits, ArduinoCore-API and MicroPython
runtime facilities. Keep register drivers, memory training, startup, transport,
dependency resolution and board facts single-sourced. Record a concrete missing
capability before adding a parallel implementation.

Support in sync does not mean every chip can run every runtime. Some catalog
parts are peripheral ICs; some MCUs cannot host a VM or the Rust toolchain.
Record those limits explicitly. For a board intended to support all four
runtimes, an unimplemented adapter is outstanding work, not an implied pass.

## Peripheral API boundaries

Apply these rules when adding or changing a public peripheral API in any runtime:

- Put operations on an explicitly owned peripheral or generation-checked
  foreign handle. Board discovery selects configured devices; it does not draw,
  poll input, sleep or acquire unrelated hardware. Retain ownership of pins,
  controller instances and DMA memory until the hardware is finished with them.
- Keep independent capabilities separate through Cargo features, board
  configuration and startup. Test each capability alone and together. Shared
  buses require an explicit bus-sharing adapter. Use board configuration for
  coordinate relationships; touch input can exist without scanout.
- Follow the host runtime's conventions for system services. MicroPython uses
  `time` and standard input/output; Rust uses embedded HAL traits and Embassy
  time. A configured console is a runtime role. General UART access must select
  a UART owner explicitly instead of redirecting the console behind its owner.
- Update adapters, examples, generated headers and bundled SDK together.
  Verify wrong-kind/stale handles, independent device state, close/reopen and
  VM reset. Preserve unsupported capabilities as explicit errors.

For filesystem changes, run the native MicroPython device/VFS tests as well as
target builds. Keep block offsets relative to the resolved filesystem partition.
Preserve unknown volumes at startup; formatting must be explicit. Hardware
failures return negative errno values through MicroPython's block protocol,
letting LittleFS unwind its own operations before Python handles an exception.
During soft reset, keep hardware claims alive until upstream file finalizers
finish, then revoke handles and remount. Check an unclosed file, stored imports,
boot.py/main.py ordering, raw-reset startup suppression and power-cycle data
retention. Firmware replacement must preserve the filesystem partition.

The [API boundary audit](validation/api-boundaries-2026-10-29.md) records the
current scope, including peripherals that have Rust APIs but no foreign binding.
The [D121 portability record](validation/board-portability-2026-10-31.md) covers
custom-board builds. Validate implemented capabilities and resource limits;
keep hardware qualification separate from board-name matching. Exercise the
synthetic second-board fixture when changing runtime configuration or transport.

## Recovery is part of default firmware

For every persistent boot path, determine whether the hardware ROM independently
honors a download strap or the installed firmware must provide a recovery hook.
Record the verified method, pin polarity, sampling point and reset sequence in
the board's configuration/evidence. A USB bridge identity does not establish an
automatic reset circuit or a hardware BOOT strap.

Where firmware assistance is required, include recovery by default in the
shared startup or first-stage loader used by all runtimes. It must run before
application pinmux, external-memory training, C++ constructors, the executor,
VM, filesystem or user code can prevent entry. Keep it independent of sketch
`setup()`, `boot.py`, application callbacks and a running display or console.
Sample multiplexed button pins before another peripheral claims them. The
released-button path should add only the necessary bounded sampling cost.

Make required recovery configuration a build requirement. Validate the final
image, including custom linker layouts, for the required hook and identity
before allowing persistent programming. An SRAM diagnostic may have different
startup hooks because it does not replace the installed image; do not carry
that exemption into persistent firmware. A multi-stage image must retain a
recovery route even when the second stage is absent or invalid.

For chips whose ROM already guarantees independent button/strap recovery, use
that mechanism and record it as such. Do not invent a software button on boards
without a verified control. A custom board lacking a required recovery definition
is incomplete for persistent support; report the missing configuration instead
of guessing a pin or inheriting a sibling board's wiring.

Weirdo must describe the selected board's required manual sequence whenever
automatic entry is unavailable. Once the device is ready, proceed with the
authorized upload without an extra permission prompt. Detect the loader before
sending an image; a failed handshake is not a successful upload. Prompt again
only when the state requires another physical action. Keep dump/backup explicit
and separate from ordinary flashing.

Qualification must show normal boot with the button released and recovery with
it held on the final artifact. For firmware-assisted recovery, test entry while
the application would otherwise stall before reaching its main loop. Repeat
after runtime, startup, clock, linker or persistent-layout changes. Record warm
reset and power-on tests separately. Code generation and a marker in an image
are regression checks, not physical proof of recovery.

D121 SPI-NOR builds currently require `boot_button` in the resolved board,
generate `d121_board_pre_init`, reject the empty SRAM fallback at link time for
both standard and custom layouts, and check a recovery marker in the image. The Q343
button is software-assisted and shares PA0 with the console. Preserve the early
sampling and final-image checks in every future runtime. Arduino and MicroPython
use a shared persistent NOR first stage with this hook. Their PSRAM second stage
retains a RAM execution contract and cannot replace that first stage: the shared
runner still rejects direct persistent environments at compile time. Track exact
normal/recovery hardware acceptance in the
[foreign boot record](validation/foreign-persistent-2026-10-28.md).
Required recovery is mandatory for generated projects and public examples;
runtime selection must never turn it off.

Software recovery depends on the first stage remaining executable. It does not
protect against an erased boot region or an interrupted first-stage update.
Keep those failure cases in the board's independent recovery procedure and test
them before claiming the device is recoverable after any failed update.
See the [bring-up recovery stage](board-bringup-playbook.md#7-qualify-recovery-before-persistent-boot)
for independent recovery and first-flash preparation.

## Select checks by the changed contract

| Change | Required coverage |
| --- | --- |
| Shared HAL, startup, board configuration or example | `scripts/check.sh`; affected normal/Embassy firmware, custom and relocated projects; physical regressions for changed hardware sequencing |
| C ABI or foreign adapter | `scripts/check-ffi.sh`; generated header agreement, host conformance, C/C++ links and affected runtime execution |
| PSRAM execution, image format or loader | `scripts/check-loader.sh`; negative identity/layout tests, executable instruction audit, actual handoff and memory adoption |
| Arduino/MicroPython startup, memory, console or runtime facilities | `scripts/check-foreign-runtimes.sh`; actual upstream runtime execution, including MicroPython allocation/GC, exceptions and soft reset |
| Foreign project configuration, SDK sources or build/run dispatch | `scripts/check-foreign-projects.sh`; relocated projects for both frameworks, source discovery and refusal of unsupported boot/configuration before hardware access. Its `check-foreign-libraries.sh` fixture also checks native dependency resolution, frozen imports, offline locks, metadata changes and global-library isolation. |
| Persistent boot or recovery | Shared configuration/image refusal checks plus final-image normal boot and loader re-entry; preserve a verified independent recovery route |
| Dependencies or release contents | `scripts/check-dependencies.sh`; all affected workspace locks, bundled SDK contents, notices and reproducible builds |

The scripts' current arguments and tool prerequisites live in
[CONTRIBUTING.md](../../../CONTRIBUTING.md) and the
[runtime probe guide](runtime-probes/README.md). Keep new required checks in
the appropriate script and CI when its dependencies are available. Clearly
identify hardware/manual checks that CI cannot perform.

For D121's qualified uncached PSRAM path, memory AMO faulted even though the
same code worked in SRAM. The HAL/C ABI use short critical sections for their
ownership flags. Audit the final linked image, including upstream dependencies;
do not infer PSRAM safety from the ISA target alone. Additional async wakers,
cached execution and IRQ handlers need their own acceptance. See the
[loader hardware record](validation/psram-loader-2026-10-28.md).

## Completion record

Add an impact table to the relevant design/change or hardware record:

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Exact tested configuration | Status + evidence | Status + evidence | Status + evidence | Status + evidence | Checks + SDK source | Method + normal/recovery evidence |

Use explicit `not affected`, `not applicable`, `unsupported: reason`,
`build-only`, `hardware-passed` or `pending: next check` entries. Link artifact
digests, raw captures and observed results. A Print demo is not an Arduino core;
a REPL is not a complete MicroPython board port. Offer a runtime in public
`weirdo init/build/run/flash` only when its stated capability and recovery
requirements are met. Keep development-only experiments internal until then.
