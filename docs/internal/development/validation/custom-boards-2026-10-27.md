# Custom board configuration validation, 2026-10-27

Host: macOS with Rust 1.95.0. This validation did not open a serial port or run
new firmware on the attached board.

`scripts/check.sh` passed after migrating the Q343 firmware and fixed board
crate to the shared manifest/generator. All eight firmware examples packed
within their SRAM limits. The generated interactive AIC is 15,888 bytes.
The graphics simulator still matches the upstream renderer pixel for pixel.

The CLI now has 17 passing unit tests. The shared configuration crate has nine
passing tests covering board validation, environment selection, memory limits,
generated wiring/linker settings, and configuration identity. Clippy with warnings
denied and formatting checks pass. The final integration rerun also passed.

`scripts/check-custom-boards.sh` creates a standalone project in a temporary path
containing a space and performs these checks:

- Builds a custom BAV application with I2C1 PC4/PC5, named GPIO PE13, an 8 KiB
  stack, and a 256-byte heap reserve.
- Packs its AIC under the matching configuration.
- Changes PE13 to PE14 and tries to run the prior image with a deliberately
  nonexistent port. It fails on the configuration mismatch before port access.
- Rebuilds successfully after the wiring change.
- Rejects a named GPIO that conflicts with UART0 PA0.
- Cross-builds the same application for BBV in another environment with separate
  artifacts, then rejects that image under the BAV environment.
- Enlarges the heap reserve to 8,000 bytes. Its size passes configuration bounds,
  but linking the actual application rejects the resulting heap/stack overlap.
- Composes inherited board files and environments, applies overrides, and rejects
  cycles, unknown fields, missing removals, and overlapping PSRAM regions.
- Cross-builds UART2, a 396 MHz CPU plan, and named PSRAM reservations.
- Exports and rebuilds a custom linker script, tracks nested includes, and rejects
  a script that moves the stack outside the supported boot layout.
- Builds the bundled interactive demo from an external project with a 320×240
  display, 336-word stride, RGB888 output, I2C0 PA8/PA9, and GT911 address 0x14.
- Builds RGB565-low color bars with the same configurable geometry.

The Q343 catalog manifest preserves its prior wiring/timing. Embedded identity
metadata and generated helpers change the firmware artifact, so previous image
hashes and hardware runs are not claimed as tests of these new images. BBV and
custom physical wiring remain hardware-untested.

The complete suite passed in `/tmp/weirdo-final-checks.log`. A subsequent CLI test
adds complete backup/reuse/restore validation against a simulated 16 MiB device;
all 17 CLI tests and Clippy passed. Physical pin permutations and BBV remain
untested.

The later recovery correction passed `scripts/check.sh` in
`/tmp/weirdo-recovery-checks.log`. Its new configuration test rejects persistent
images without a BOOT-button definition or recovery marker. The persistent and
ROM-recovery images also cross-build, and the recovery binary passes Clippy.
See the [flash record](jc4827q343-flash-2026-10-27.md) for the hardware blocker.
