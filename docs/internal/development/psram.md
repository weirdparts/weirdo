# D121 PSRAM bring-up

The experimental `chip::psram` driver owns the XSPI controller and in-package
memory. The D121BAV path uses one 8-bit channel for 4 MiB. D121BBV selects two
channels for 8 MiB and is compile-checked only. The first implementation accepts
the APS3208K-compatible OPI profile from the pinned ArtInChip SDK. Other memory
IDs fail before mapped memory access; capacity alone does not identify a protocol.

## Entry and memory contract

`Peripherals::psram` is a unique controller token. Its unsafe `initialize` method
consumes it and, on success, returns a `Psram` owner with initialized, zeroed
storage. The unsafe entry contract requires all executing code, stack, data,
callbacks, and interrupt handlers to be outside PSRAM, with no other references
or bus masters using that memory. The supplied diagnostic satisfies this by
linking entirely into SRAM and using startup that stops inherited ROM DMA.

Initialization checks that E907 data cache is disabled and that SYSMAP boundaries
match `0x40000000..0x60000000`. It changes the PSRAM region's attributes to the
vendor's uncached setting, `0x4`, and checks the writeback. A volatile load alone
would not bypass an enabled cache. This initial implementation does not enable
cached PSRAM or expose cache-maintenance APIs.

The driver preserves an active integer PLL_FRA0 and chooses an XSPI divider for
a 50..100 MHz OPI clock. If the PLL is disabled, it starts a 384 MHz integer PLL
only when QSPI0/1 and SDMC0/1 clocks are gated off. CPU/UART clocks are independent
and unchanged. Fractional or spread-spectrum PLL states are rejected. As in the
vendor HAL, PLL startup uses a 200 microsecond settling delay. The attached BAV's
working ROM PLL reports bit 17 as zero, so the documented LOCK bit is not used
as a readiness indication on this silicon.

The PSRAM supply is enabled at nominal 1.8 V. XSPI register transfers are polled,
with error checks and timeouts; memory transactions also enable the controller's
hardware timeout. A CPU bus fault is still fatal to the current runtime and is
recorded in `D121_LAST_TRAP`, not converted into a recoverable Rust error.

CPU/AHB register transfers execute their command table directly through START.
The driver activates the AXI mapped-memory profiles only after installing both
read and write tables. Activating them during register transfers caused
`LUT_INSTRUCTION_ERROR` on the JC4827Q343; the corrected sequence passed normal
flash boot with the touch/display demo on 2026-10-27.

The driver selects the middle of the longest contiguous passing DLL phase
interval and requires at least three passing phases. Each phase tests 64 KiB
using address-derived data and its complement. Normal initialization then zeros
the full capacity before lending it to safe Rust code. It does not run exhaustive
capacity tests on every boot.

The PSRAM diagnostic explicitly calls `Psram::test_and_clear` after initialization.
That performs six full-capacity passes: addresses, inverted addresses, alternating
bits, zero, and all ones, followed by clearing storage again. These are functional
bring-up tests, not temperature/voltage qualification. Applications can request
this diagnostic before splitting the memory into regions.

`Psram::words_mut` lends an exclusive `&mut [u16]` tied to the owner. Applications
can partition it with `split_at_mut`, then construct `Rgb565Framebuffer` views.
There is no required allocator or graphics dependency in the chip driver. This
borrowed CPU-memory contract does not itself promise DMA ownership. Consuming
the owner with `into_region` provides storage that can be split into independently
owned `Region` values. The experimental [display driver](../../src/content/docs/chips/d121/display.md) consumes
two regions, while the application retains the rest. Dropping either kind of
owner does not turn off the controller or release its token or storage.

## SRAM diagnostic

```sh
# Install the Rust CLI first; see docs/src/content/docs/start/install.mdx.
# Enter ROM download mode with BOOT + RESET first.
cd docs/internal/development/firmware/d121
weirdo --env psram run --initiate --seconds 60
```

The loader verifies every uploaded byte before EXEC. The diagnostic prints clock,
power, memory-map, and cache state, then reports identification/training/test
progress. On successful RAM tests it partitions two disjoint 480 x 272 RGB565
framebuffers, draws color bars through the standard `DrawTarget`, and verifies
every visible word. It does not drive the panel or change flash contents.

`weirdo --env console build` builds the Embassy UART/timer diagnostic. The PSRAM
diagnostic is a separate binary, built with `psram-diagnostic`. Both must fit the
existing SRAM linker and AIC packer checks, including a 4 KiB stack reserve.

## Initial hardware observation

On 2026-10-27, the board entered ROM stage 0. PLL_FRA0 was `0x081d1f10`, with
fractional and spread-spectrum configuration zero, giving nominal 384 MHz.
XSPI was gated off; the PSRAM supply was off. SYSMAP boundaries matched the
documented region, and the diagnostic read `MHCR=0`, with caches disabled.

The first image read `0x00c900c9` from mode-register address 2, then stopped at
its strict ID check without enabling mapped memory. The vendor driver explains
that this read alternates MR2 and writable MR4. The vendor PBP value
`0x80c980c9` includes the configured MR4 value, while the power-on MR4 here is
zero. The corrected implementation accepts either of these two states and
requires the configured value after writing MR4.

The corrected image passed on this board. At a nominal 96 MHz OPI clock, phases
0 through 9 passed the training checks and the driver selected phase 4. All six
full-capacity passes completed across 4,194,304 bytes. Two 480 x 272 RGB565
framebuffers also passed word-by-word readback after drawing through
`embedded-graphics`. Initialization, training, tests, zeroing, and progress
printing together took 8,675 ms. The SRAM console continued printing afterward.
See [the tested image and full result](validation/jc4827q343-psram-2026-10-27.md).

## Display work that follows

The experimental display driver now owns two uncached RGB565 buffers and waits
for shadow-register latch acknowledgement followed by a fresh vertical blank
before returning the old front to the CPU. An internal 12-flip test passed on
BAV with repeatable hardware CRCs; see [the validation record](validation/jc4827q343-scanout-2026-10-27.md).
Panel timing, bus pins, reset, and backlight configuration belong in the board
package. The Q343 profile now has factory-derived timing, RGB routing, and PE12
backlight control; the physical color-bar test passed. Touch remains an independent driver.

## Sources

- [ArtInChip product selection table](https://www.artinchip.com/upload/files/product/20260409/17757103751642877.pdf): BAV 4 MiB/8-bit and BBV 8 MiB/16-bit.
- [D12x user manual](https://aicdoc.artinchip.com/out/downloads/D12x_User_Manual.pdf): SYSMAP, CMU, LDO18, XSPI, LUT, status, and timeout registers.
- [Pinned Luban-Lite SDK](https://github.com/artinchip/luban-lite/tree/77fbe30dd2de366fae702ece84e1694153d94591): `bsp/artinchip/drv_bare/psram/xspi_psram.c`, `hal/xspi/xspi_hw_v1.0.h`, `hal/cmu/aic_hal_pll_clk.c`, and `sys/d12x/startup_gcc.S`.
- The same SDK's `target/d12x/demo68-nor/pack/pbp_cfg.json`: OPI profile, mode-register values, IO configuration, and XIP sequences.
