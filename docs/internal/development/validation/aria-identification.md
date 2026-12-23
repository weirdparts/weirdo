# Aria V1 chip identification, 2026-12-22

Aria was unavailable. No physical CH572 reply, boot, flash write, reset,
serial console, RF operation or measured blink is recorded here.

| Board and boot | Rust | Embassy | Arduino | MicroPython | Weirdo and templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Aria V1, CH572D | SRAM diagnostic cross-linked only | Unsupported | Unsupported | Unsupported | Experimental CLI and WebUSB identification. No project preset or upload | BOOT at power-up pending physical test. PA8 reset depends on chip configuration |
| Custom CH572 boards | Unsupported | Unsupported | Unsupported | Unsupported | The model reply cannot verify board wiring | Unknown |
| Chiare and custom CH32X035 | Unchanged | Unchanged | Unchanged | Unsupported | Shared WCH discovery. Chiare upload covered by simulated ROM tests | Unchanged |
| Diretta, custom AG32 and D121 | Unchanged | Unchanged | Unchanged | Unchanged | No new board selection | Unchanged |

## Hardware evidence

- [Aria design](https://github.com/weirdparts/weird.parts/blob/c8e8b6a98e21b32bb7d78d6f2a7ba1f316735387/boards/first-run/aria/aria.board.json)
  specifies CH572D in QFN20. D1 is active high on PA11. USB D− and D+
  share PA0 and PA1 with debug. BOOT pulls PA1 high through 5.1 kΩ.
  The right button pulls PA8 low. External reset is disabled by default.
  Check the PCB marking and actual behavior before treating it as RESET.
- [WCH CH572/CH570 V1.1](https://github.com/openwch/ch570/blob/432b527f0aad18941e706a09b3810112ac34f175/Datasheet/CH572DS1_en.PDF),
  tables 2-1 through 2-3, lists 12 KiB SRAM starting at 0x20000000,
  240 KiB CodeFlash starting at zero, then 8 KiB DataFlash and 8 KiB
  InfoFlash. The older V1.0 translation calls the 0x3C000 region BootLoader.
  Leave everything above 0x3BFFF out of application images. The
  [vendor linker](https://github.com/openwch/ch570/blob/432b527f0aad18941e706a09b3810112ac34f175/EVT/EXAM/SRC/Ld/Link.ld)
  agrees on the application and SRAM limits. The schematic notes disagree
  on crystal load capacitance. Check the fitted crystal before tuning it.
- [WCH ISP device table](../../../../crates/weirdo/helpers/wch/vendor/wchisp/devices/0x13-CH57x.yaml)
  assigns model 0x72 in family 0x13. A successful reply identifies a CH572.
  It cannot distinguish CH572D from CH572Q or CH572R.

## Read-only test

Run `weirdo --board aria info` or use **Identify chip** in the
[Aria guide](../../../src/content/docs/boards/aria.mdx). Hold BOOT while
connecting USB, release it and select the WCH loader if prompted. Keep
only one WCH loader connected for the CLI. Record the observed VID/PID,
model reply, loader timeout and restart behavior before attempting firmware
work. Check recovery independently before any persistent test.

Both paths send one IDENTIFY request on endpoint 2 and expect a six-byte
response on 0x82. These are test vectors, not a USB capture.

```text
OUT  a1 12 00 00 00 4d 43 55 20 49 53 50 20 26 20 57 43 48 2e 43 4e
IN   a1 00 02 00 72 13
```

[CLI tests](../../../../crates/weirdo/src/backends/wch.rs) reject malformed
frames and other chips. With Chiare and Diretta running their applications,
the CLI timed out after 60 seconds without a loader. The
[WebUSB tests](../../../../web/test/chiare.test.js) check the packet sequence
and device closure. Chrome 159 on macOS ran the built guide with simulated
CH572, Chiare, canceled selection and WebUSB unavailable. No hardware picker
or physical transfer was tested.

## Offline SRAM diagnostic

The [ID probe](../firmware/aria/id.rs) reads R8_CHIP_ID at 0x40001041,
leaves the byte in a0 and loops. It neither needs a stack nor initializes
peripherals. The [linker script](../firmware/aria/sram.x) defines SRAM only.
This is a debugger diagnostic. No USB SRAM execution path has been established.

```sh
cd docs/internal/development/firmware/aria
rustc --edition 2024 --target riscv32imc-unknown-none-elf -C panic=abort \
  -C opt-level=s -C link-arg=-Tsram.x -C strip=symbols id.rs -o /tmp/aria-id.elf
llvm-readelf --program-headers /tmp/aria-id.elf
llvm-objdump -d /tmp/aria-id.elf
```

Rust 1.95.0 produced one 10-byte executable segment at 0x20000000.
Disassembly showed one byte load and no stores. ELF SHA-256
`812797d7b5ace4ee8ec1c23479ca8dc4d70355ec438e26ced034316f35a7b254`.

### D1 diagnostic

[blink.rs](../firmware/aria/blink.rs) uses the same SRAM-only link command
as the ID probe. Enter it with interrupts disabled after checking the part
and board. It selects 5 mA output drive on PA11 and alternates D1 using
the port's set and clear registers. The delay is an uncalibrated loop.
The 78-byte executable segment at 0x20000000 was checked by disassembly
against WCH CH572SFR.h and GPIOA_ModeCfg. The board was unavailable.
This does not qualify USB programming, boot or recovery.
