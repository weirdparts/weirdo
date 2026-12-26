# CH32X035 test coverage

## What the tests establish

The [Logica preset](https://docs.weirdware.net/boards/logica/) targets QFN28.
The [Arduino, Rust and Embassy starters](../../../internal/development/validation/logica-catalog.md#physical-logica)
passed USB upload, serial echo and automatic reset on a physical Logica.
The same board ran an Arduino sketch built and uploaded offline in the IDE.

The bench results below come from separate test hardware. Check your own
PCB before depending on its wiring, boot circuit or peripheral timings.

| Test | G8U6 (QFN28) | C8T6 (LQFP48) |
| --- | --- | --- |
| USB ISP and recovery | Flash verification, 1200-baud ROM entry, crash recovery | Flash verification, watchdog recovery, D+ button at power-up |
| USB console | Rust, Embassy and Arduino echo | All three runtimes, plus HID gamepad enumeration |
| Storage | Read, erase, write and retention after reflashing | Also tested Arduino LittleFS persistence |
| Timers and GPIO | PB12 PWM, PA0 and PB11 interrupts | Pad-level PWM and remap checks. Scope measurements pending |
| Analog | ADC readings | ADC, touch detection, comparator and op-amp self-tests |
| Buses | USART2 test. USB and SWD occupy the I2C routes | UART and SPI pad tests. Wired SPI and I2C targets still needed |
| PIOC | Programs on PC18 and PC19. PC7 unavailable | Mailbox and timing self-tests |
| USB-PD | Logica lacks the CC routes | A 5 V sink contract on a wired test setup |
| Debugger and pin recorder | [Tested on a Logica](../../../internal/development/validation/logica-debugger-recorder-pioc-2026-12-26.md) with Arduino and Embassy | Tested with an emulated processor |
| Live PIOC changes, commands and queues | Tested on a Logica | Tested in the simulator |
| Ready-made PIOC programs | Tested on a Logica, where the main processor played each device. No real devices yet | Tested in the simulator |

## Check a custom design

1. Verify the exact chip, supply voltage, USB wiring and SWD access. Run
   `weirdo board check boards/custom.toml` and compare the file to the schematic.
2. [Check the application budget](../../../src/content/docs/chips/ch32x035/flash-budget.md) and
   preserve calibration and storage ranges. Test [ROM entry](usb-and-recovery.md)
   independently of the application.
3. Check the USB identity and echo, then verify peripheral signals at the
   actual pads. Internal readback cannot measure edge quality or timing at the load.

## Flash size work

The Arduino runtime shrank in two rounds. The table gives flash bytes with
managed toolchain 2026.11.02. "Original" is before any of this work. "Merged" is after the
SysTick time driver, TIM2 PWM, SPI DMA and I2C target mode arrived. "Now" adds
the I2C target group, `__udivdi3` and `Spi::exchange`.

| Build | Original | Merged | Now |
| --- | --- | --- | --- |
| LQFP48 default sketch | 32904 | 25520 | 24884 |
| LQFP48 default and LittleFS (self-test `littlefs`) | 60336 | 46012 | 45216 |
| LQFP48 every binding (`check-ch32.sh`) | 42068 | 45664 | 41604 |
| LQFP48 every binding and LittleFS | 68780 | 64556 | 61232 |
| LQFP48 self-test `prototype` | 47812 | 51228 | 46972 |
| QFN28 default sketch | 24680 | | 22952 |
| QFN28 every binding and LittleFS | 59568 | | 50868 |

What changed, CH32 only unless noted:

- C and C++ build at `-Oz`. The objects go into an archive linked whole,
  instead of being merged with `ld -r`. `ld -r` joined same-named sections
  from different files (such as `-Oz`'s `OUTLINED_FUNCTION_n`) and kept dead
  code.
- A failed LittleFS assertion traps at its own site. It trapped before too, in
  `__assert_func`. The file and expression strings are gone, and with them the
  temporary build path that made LittleFS images differ between builds.
- `Wire`'s buffers have no initializer, so the global `Wire` is static data
  instead of a constructor, and an unused `Wire` is dropped (D121 too).
- The C ABI state moved from `.data` to `.bss`. Its borrow guard is no longer
  inlined into every export (shared with D121).
- `Divide.c` provides `__udivdi3`. Time reads call it to divide the SysTick
  count by its six counts per microsecond. It replaces compiler_builtins' weak
  generic routine (about 1 KB). It uses RV32M word divisions for 16-bit
  divisors and a shift-subtract loop otherwise. `check-ch32.sh` compares it
  with the host's division on edge cases and 20 million random operands.
- SPI transfers from the C ABI use one raw `Spi::exchange` instead of the four
  `SpiBus` methods, with the same DMA and polling rules.

In the first round, LittleFS assertions saved 4.6 KB, `-Oz` and the archive
3.1 KB, the out-of-line guard 1.2 KB and the `.bss` state 0.9 KB. Static
`Wire` added 0.5 KB (568 bytes of initialized data replace a constructor).
Group selection saved 6.6 KB on the default sketch. After the merge, the I2C
target group saved 2.7 KB, `__udivdi3` 0.8 KB and `Spi::exchange` 0.8 KB on
that sketch.

Of the merged growth, SPI DMA (about 1.1 KB) and the SysTick driver stay.
`weird_spi_transfer` chooses DMA per call. `SPIClass` is
`arduino::HardwareSPI`, so libraries call `transfer(buffer, n)` through the
vtable. A sketch's symbols therefore cannot show whether it needs DMA.

Measured and not applied:

- Rust `opt-level = "z"` for the runtime saved about 0.4 KB before the merge
  and now adds 1 KB.
- LLVM's machine outliner for Rust
  (`-C llvm-args=-enable-machine-outliner=always`) saves 0.3 KB but changes
  the I2C and SPI poll loops, whose timeout budgets are loop counts calibrated
  at `"s"`.
- lld `--icf=all` saves 0.1 KB at the cost of function-pointer identity.
- `-DLFS2_NO_ASSERT`, as MicroPython builds LittleFS, saves about 0.6 KB but
  lets a failed invariant continue instead of trapping.
- Splitting `weird_interrupts_set` out of `irq` would save about 1.1 KB on
  sketches without `attachInterrupt`.

D121 Arduino still links every binding. Its Rust archive builds before the
sketch compiles, and PSRAM has room.

The Rust examples are already smallest at `opt-level = "s"`. At `"z"`,
`board-io` grows by 216 bytes, `i2c-scan` by 392 and `spi-loopback` by 384.
`usb-pd-engine` (about 61 KB of 63488) overflows the chip, and `"z"` for the
`usbpd` crate alone overflows it by 5 KB. lld `--icf=all` saves 64 bytes on
`usb-pd-engine`. The target already aborts on panic. Replacing
`panic-handler` with `panic-halt` saves about 2 KiB but drops panic crash
reports, so the examples keep `panic-handler`.

Console-only USB images compile none of the composite code. Their size
matches the build before composite support within 8 bytes (`.text` +6).

### Adding a C ABI group

A new group needs one row in `FFI_FEATURES`
([`crates/weirdo/src/foreign/ch32.rs`](https://github.com/weirdparts/weirdo/blob/main/crates/weirdo/src/foreign/ch32.rs))
and its feature in
[`runtimes/ch32/Cargo.toml`](https://github.com/weirdparts/weirdo/blob/main/runtimes/ch32/Cargo.toml).
A unit test fails when a feature-gated export has no row.

## Validation records

The [development records](https://github.com/weirdparts/weirdo/tree/main/docs/internal/development/validation)
contain the original test setups, logs and measurement limits.

The runtime probes are under
[`docs/internal/development/runtime-probes`](https://github.com/weirdparts/weirdo/tree/main/docs/internal/development/runtime-probes).
