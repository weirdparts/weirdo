# Internal development reference

These documents support work on the library and tooling. User instructions live
in the [public guides](../../README.md); repository setup and checks live in
[CONTRIBUTING.md](../../../CONTRIBUTING.md).

## Implementation and maintenance

- [Cross-runtime support and default recovery requirements](runtime-support.md)
- [New board bring-up playbook](board-bringup-playbook.md)
- [D121 hardware diagnostics](firmware/d121/README.md)

- [Library architecture](design.md)
- [CLI backend design](cli.md)
- [Browser IDE proposal for app.weirdware.net](browser-ide.md)
- [Desktop IDE plan for macOS, Linux and Windows](desktop-ide.md)
- [Browser IDE and documentation UX review](ux-review.md)
- [Original Arduino/MicroPython integration plan](foreign-runtimes.md), retained as design history
- [Project libraries and reproducible dependencies](project-libraries.md)
- [MicroPython package deployment and recovery validation](validation/micropython-package-deploy-2026-10-31.md)
- [Portable .mpy hardware qualification](validation/micropython-mpy-2026-10-31.md)
- [C ABI conformance and firmware probes](ffi/README.md)
- [Upstream runtime size and PSRAM program probes](runtime-probes/README.md)
- [Arduino compatibility validation](validation/arduino-compatibility-2026-10-31.md)
- [Arduino and MicroPython multitouch examples](runtime-probes/multitouch.md)
- [Checked PSRAM application loader](loader/README.md)
- [Graphics checks](graphics-tests.md)
- [D121 startup, interrupts and register sources](d121.md)
- [Runtime entry and safe example initialization](runtime-entry.md)
- [PSRAM controller sequencing and training](psram.md)
- [Factory flash inspection](factory-inspection.md)
- [Vendor documentation search](vendor-sources.md)
- [Dependency and release policy](dependencies.md)
- [Idiomatic Rust review, 2026-10-27](idiomatic-review.md)
- [Repository cleanup, 2026-10-27](repo-cleanup.md)

## Historical evidence

The `validation/` directory preserves dated hardware records and serial captures.
They describe the image and tools used at the time, not necessarily the current
source tree. Historical command lines, absolute workstation paths and temporary
log locations are evidence, not current setup instructions.

Useful starting points:

- [Current supported APIs and hardware limits](../../reference/support.md)
- [Runtime peripheral parity and deployment reliability](validation/runtime-parity-2026-10-31.md)

- [Initial UART and timer bring-up](validation/jc4827q343-2026-10-26.md)
- [PSRAM](validation/jc4827q343-psram-2026-10-27.md)
- [PSRAM instruction execution](validation/jc4827q343-psram-exec-2026-10-28.md)
- [C ABI and C++ startup](validation/ffi-2026-10-28.md)
- [Arduino and MicroPython build measurements](validation/foreign-runtime-builds-2026-10-28.md)
- [Checked PSRAM loader validation](validation/psram-loader-2026-10-28.md)
- [Arduino and MicroPython PSRAM applications](validation/foreign-runtime-psram-2026-10-28.md)
- [MicroPython persistent boot, REPL and recovery](validation/micropython-console-persistent-2026-10-28.md)
- [Display/touch objects and ABI 3 software acceptance](validation/device-objects-2026-10-29.md)
- [API boundaries across runtimes and independent capabilities](validation/api-boundaries-2026-10-29.md)
- [Custom D121 runtime portability and second-board fixture](validation/board-portability-2026-10-31.md)
- [Runtime expansion, file workflows and reliability investigation](validation/runtime-expansion-2026-10-31.md)
- [D121BAV RTC evidence and external/software clock options](validation/d121-rtc-2026-11-01.md)
- [D121 watchdog clock correction](validation/watchdog-clock-2026-11-01.md)
- [Panel configuration](validation/jc4827q343-panel-profile-2026-10-27.md)
- [Touch wiring](validation/jc4827q343-touch-profile-2026-10-27.md)
- [Persistent flash and recovery](validation/jc4827q343-flash-2026-10-27.md)
- [Startup timing](validation/jc4827q343-fast-boot-2026-10-27.md)
- [Multitouch](validation/jc4827q343-multitouch-2026-10-27.md)
- [Post-review software checks](validation/idiomatic-review-2026-10-27.md)
- [CH32X035 SDK support on the G8U6 example board](validation/ch32x035-sdk-support-2026-11-05.md)
- [ch32-pico and CH32X035C8T6 build coverage](validation/ch32-pico-2026-11-11.md)

`tools/` contains the original Python loader, packer, serial smoke tests and
factory readers with their unit tests. They are retained together because the
hardware-specific readers and echo assertions use the old transport modules.
They are archival diagnostics, not a second supported upload toolchain. Use
`weirdo` for current builds, uploads, dumps and monitoring. Do not use an archived
packer to bypass current board identity or image checks.

Vendor downloads and factory backups remain in the ignored
`reference-downloads/` directory at the repository root. They are not bundled
into the CLI SDK.
