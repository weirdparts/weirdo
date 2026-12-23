# Idiomatic Rust review and implementation

This records the 2026-10-27 review. Dependency versions and workspace counts
below describe that revision. Use [CONTRIBUTING.md](../../../CONTRIBUTING.md)
and the [dependency policy](dependencies.md) for current checks and layout.

The portable interfaces stay with embedded Rust ecosystem traits. Chip-specific
register sequencing, ROM image rules and DMA ownership remain in this project.
The changes below were made after the review was discussed and implementation
was requested. See the [validation record](validation/idiomatic-review-2026-10-27.md)
for builds, limits and the runtime experiment.

| Area | Change |
| --- | --- |
| Board generation | Named format arguments replace chained source substitutions. The reset/interrupt pin swap has a regression test and a real cross-build. |
| Ownership | UART, I²C, QSPI and CPU clocks have recoverable construction. GPIO groups can be reserved atomically. UART, I²C and QSPI have explicit release operations. |
| SPI | QSPI0 implements standard `SpiDevice`, with `embedded-hal-bus` handling chip-select lifetime, delays, flush and error cleanup. |
| NOR | Qualified geometry lives in `weird-chip-config::nor`. Storage remains in `weird-nor`; the agent protocol is a separate dependency-free crate. The CLI no longer imports the NOR driver. |
| RISC-V | Upstream `riscv` 0.16.1 owns single-hart critical sections. The D121-specific startup and CLIC trap code remain after a measured `riscv-rt` experiment. |
| ELF | `object` 0.40 decodes ELF headers and segments. Project code retains the D121 image policy and AIC format. |
| Touch | Initialization moved from the demo into the portable GT911 crate. Product identity, geometry, report validation and I²C failures have typed outcomes. |
| Workspaces | CLI and board configuration joined the main workspace. Five lockfiles remain for actual firmware, board and desktop runtime boundaries. |
| Installed CLI | SDK sources are embedded, cached by content hash, and vendored into generated applications. No runtime dependency on the installation checkout remains. |
| Public API | Validated `PinId`, byte-oriented PSRAM borrows, standard error traits and the explicit `executor` configuration key were added. |

## Recovering resources

`Uart::try_new` and `I2c::try_new` return `(error, instance, first_pin, second_pin)`
on failure. `Qspi::try_new` returns `(error, instance)` and releases its pin
reservations. `Instance::try_configure` returns the CPU clock owner on invalid
input. Board helpers provide `try_console`, `buses::try_i2cN` and
`touch::try_take`; these release failed reservations and return the controller.
`display::try_take` leaves reservations unchanged when a required pad is taken.

The existing constructors and `Option<Result<...>>` board helpers remain for
one-shot startup code, including the size-constrained demo. They may consume
resources on error. Choose the `try_` APIs when the application will retry.

`Uart::free` discards pending bytes and holds the UART in reset. Flush first if
transmitted data must finish. `I2c::free` waits for disable acknowledgement; on
failure it returns the owner, preventing pad reassignment. QSPI release holds
the controller in reset. None of these APIs clones a hardware token.

Display and PSRAM owners deliberately have no release-and-reinitialize API.
Their memory must remain reserved while a bus master can access it. That is a
hardware lifetime constraint, not something a generic allocator can solve.

## Upstream reuse and retained code

The old `riscv-rt` repository is archived because the crate moved into the
maintained [rust-embedded/riscv repository](https://github.com/rust-embedded/riscv).
The isolated 0.18.0 adapter used an early entry shim, an assembly pre-init hook,
custom interrupt setup and explicit linker symbols. It preserved ROM DMA
shutdown, E907 CSR setup and the BOOT recovery hook. Its static allocation reached
`0x30047098`, 152 bytes into the reserved stack. It was not installed or flashed.
This result justifies retaining the compact startup for this SRAM-only image;
it does not imply upstream startup is unsupported on D121 or future chips.

The [GT911 upstream driver](https://github.com/ninjasource/gt911) remains in the
diagnostic. The interactive image uses a 40-byte input buffer and 20-byte packed
contact set with checked contact IDs and coordinates. There is little SRAM
headroom. A future upstream change worth testing is a caller-owned report buffer
and fallible count validation. Compare final linked images and malformed-report
behavior before replacing the fixed reader. No issue or PR has been sent.

The framebuffer keeps its checked stride and ownership API and implements
`embedded-graphics-core::DrawTarget`. Rendering already comes from upstream
embedded-graphics. Another framebuffer container would not remove our scanout
lifetime rules. Likewise, the qualified NOR driver retains SFDP checks,
protection checks, page splitting and readback. A generic flash crate is only a
replacement if it preserves those behaviors for the actual Puya part.

The new QSPI standard interface is fixed-CS0, mode 0, single-lane and blocking.
It supports real simultaneous transfer operations, not a write followed by a
read disguised as full duplex. The existing qualified NOR command path remains
available. The new full-duplex path and release/retry hardware paths require
physical validation; cross-builds and host tests do not establish electrical
behavior.

For future WCH chips, evaluate the existing `ch32-hal` family support before
writing another controller backend. Arduino and MicroPython still need separate
runtime adapters; adding a Cargo feature cannot supply those ports.
