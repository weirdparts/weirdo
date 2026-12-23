# Arduino compatibility expansion

Scope: Wire, hardware SPI, upstream String, heap allocation, ADC/PWM and GPIO
interrupts. These use the shared Rust HAL and ABI revision 5. No independent
register drivers were added to C++ or MicroPython. No flash programming or
filesystem formatting is part of this validation.

## Implementation and sources

- ArduinoCore-API 1.5.2, commit `cd91833d90b4fe50e428021ba5051e2b7ceafc84`:
  Print, Stream, String, Common, HardwareI2C and HardwareSPI.
- Managed toolchain newlib sources provide integer/float parsing, character
  classification and locale support. Target allocation hooks call the Rust
  heap. Quiet NaN and fatal assertion hooks are freestanding target glue.
  Rust core provides floating-point formatting for Arduino's `dtostrf` hook.
- `embedded-alloc` 0.7.0, `llff` backend, and `linked_list_allocator` 0.10.6:
  a 64 KiB Arduino-only BSS arena. The checked application image reserves this
  before framebuffer memory adoption. MicroPython's GC heap is unchanged.
- ArtInChip Luban-Lite `77fbe30dd2de366fae702ece84e1694153d94591`: QSPI, GPAI,
  ADCIM, PWM, GPIO and I2C register definitions. Pin routes come from D12x
  datasheet Table 5-3. The SDK's generic D12x pin enum disagrees with this
  datasheet and was not used for routing.
- `bitbang-hal-ng` 0.5.0 supplies address-only I2C probes. A temporary borrow of
  the hardware bus pads supplies open drain and bounded SCL stretching; drop
  restores the mux. Hardware transactions remain in the existing I2C engine.

Primary source links:
[Luban-Lite](https://github.com/artinchip/luban-lite/tree/77fbe30dd2de366fae702ece84e1694153d94591/bsp/artinchip),
[D12x datasheet](https://atta.szlcsc.com/upload/public/pdf/source/20240410/D5612FCB0B2F355609C569A31A5BA706.pdf),
[ArduinoCore-API](https://github.com/arduino/ArduinoCore-API/tree/cd91833d90b4fe50e428021ba5051e2b7ceafc84).

## Ownership and configuration decisions

SPI1 owns its controller and SCK/MOSI/MISO pads. QSPI0 remains reserved for NOR.
Hardware transfers use 64-byte FIFO chunks and copy through a local buffer to
support exact in-place C buffers without aliasing Rust references. Chip select
stays caller-owned. A transfer failure faults the HAL owner until it is closed
and reopened; the returned byte count includes only completed chunks.

Wire owns an unused I2C controller and its pads. Stop-free segments hold SCL
until the next segment to the same address. Address-only probes with STOP use
the upstream bitbang adapter instead of writing a dummy byte. Slave mode,
empty stop-free probes and changing target during a held sequence are explicitly
unsupported. Standard and fast modes use the vendor's 24 MHz timing values.

ADC retains the shared ADCIM/GPAI controller while each foreign input owns its
pad. Only the internal reference is supported; readings are uncalibrated counts.
PWM uses two counter tokens, each with one A or B output. Counter divider math
rounds upward, so it cannot exceed the requested frequency. Neither driver
retunes a shared PLL. PWM and ADC clocks initialize lazily.

GPIO callbacks are detached on close and input-to-output conversion. Callback
state uses critical sections, not memory AMOs in uncached PSRAM. The PSRAM trap
wrapper now forwards maskable interrupts to the normal runtime while retaining
fatal exception diagnostics. `gpio-irq` gates the handler table and dispatch;
unrelated SRAM firmware does not pay their memory cost. `i2c-probe` separately
gates the bitbang dependency. Both feature boundaries are in the check matrix.

## Software coverage

The host Arduino acceptance exercises Wire buffering, repeated-start calls,
NACKs, empty probes, overflow, clock changes and ownership; upstream String
mutation and numeric conversion; heap reuse, alignment, zeroing, overflow and
failed-realloc preservation; SPI modes/order, large buffers, wrong-kind handles
and interrupt-mask restoration; ADC scaling, PWM release, and interrupt
attachment/detachment. The host SPI/ADC fixtures are models, not hardware proof.

The internal [compatibility project](../runtime-probes/arduino-compatibility/)
links all adapters and numeric String operations into a real PSRAM image. It
exercises software and invalid-pad paths without driving external test pins.
It is also built after relocation by `scripts/check-foreign-projects.sh`.
The image checker audits executable instructions for PSRAM-incompatible AMOs.

Checks performed in this change:

| Check | Status |
| --- | --- |
| Arduino host core and heap acceptance | Passed |
| HAL register-model tests and divider boundary tests | Passed |
| Generated C header, host C/C++ conformance, target links, feature isolation | Passed |
| Upstream MicroPython device, GC and LittleFS tests | Passed |
| Foreign runtime links and checked PSRAM images | Passed |
| Dependency advisories, licenses, bans and sources for all workspaces | Passed; existing duplicate-version warnings |
| Full workspace/custom-board matrix | Passed; after a host-test dead-code lint fix, resumed from the target matrix through simulator acceptance |
| Relocated native projects and bundled SDK | Passed: Q343, synthetic D121BBV/UART2, all four runtimes, RAM/NOR stages and identity refusals |

The final release Weirdo binary was installed at `~/.cargo/bin/weirdo` and
compared byte-for-byte with `target/release/weirdo`. New project builds therefore
use the updated bundled core. No commit or publication was performed.

## Hardware record

Application SHA-256:
`d6dc1408467f7964309bf956efdebbc51a15421febb821b6551fc4cf9351f75c`.
The envelope is 94,924 bytes, built from the internal compatibility project.

After formatting the C++ sources, the target rebuild and instruction audit also
passed, with SHA-256
`381fca0a2c681f08d1ec82576fd34fff810dfede2cda22dcccb47a0b4d841bf5`.
This rebuild was not uploaded. Temporary build paths embedded in diagnostics
mean these images are not currently byte-for-byte reproducible across builds.

The first RAM attempt stopped with `Broken pipe` after verifying 14,336 of
14,864 loader bytes. The application had not been sent. A subsequent read-only
query confirmed ROM boot stage 0, and upload was retried without another reset.
The retry uploaded and verified all 14,864 loader bytes, then 94,796 application
payload bytes. Startup printed `PSRAM RUNTIME OK`, `PSRAM ADOPT OK` and
`ARDUINO COMPATIBILITY PASS`. See the
[raw console capture](q343-arduino-compatibility-retry-2026-10-31.log).
These commands cannot write NOR.

After RESET without BOOT, the existing MicroPython image booted from flash.
The checker verified its saved files, input, GC, friendly/raw REPL and repeated
soft reset, then restarted the multitouch demo. See the
[post-test REPL capture](q343-post-arduino-compatibility-repl-2026-10-31.log).
This verifies preservation of the installed firmware; it is not hardware
qualification of a newly built MicroPython image.

No external test equipment is available. SPI electrical behavior, I2C
100/400 kHz and probe waveforms, ADC accuracy, PWM frequency/duty and physical
GPIO interrupt execution remain pending. Do not infer hardware acceptance from
the host models, linked image or software-only RAM probe.

## Runtime impact

| Board/boot | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV SRAM | New HAL APIs build-only; physical checks pending | Same; GPIO dispatch shares runtime, no new async bus API | String, heap, C++ allocation and invalid-resource paths hardware-passed; external peripherals pending | Existing device tests pass; 400 kHz accepted; SPI/ADC/PWM/Pin.irq adapters remain outstanding | ABI 5 and new runtime sources bundled; relocated matrix passed | Installed first-stage hook unchanged; no flash writes |
| Q343/D121BAV NOR | Existing profiles checked by workspace matrix | Existing profiles checked by workspace matrix | New second-stage compatibility requires normal/cold/recovery acceptance before promotion | Installed previously verified firmware and filesystem preserved | Native persistent image builds checked; no programming in this change | Final new persistent runtime acceptance pending |
| Synthetic D121BBV/UART2 | Build-only | Build-only | Build-only | Build-only | Relocated matrix passed | Build/image refusal checks only; no physical board |

This completes software implementation of the requested Arduino APIs, not full
Arduino ecosystem compatibility or hardware qualification. MicroPython's new
SPI/ADC/PWM/IRQ bindings are a separate outstanding adapter task. Existing APIs
continue through the shared ABI and retain their reset/GC checks. Public limits
are listed in [the Arduino guide](../../../reference/arduino.md).
