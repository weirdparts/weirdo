# Arduino compatibility acceptance

This internal project tests upstream String formatting/parsing, the Rust-backed
heap, C++ allocation and invalid-resource paths through the compatibility core.
It does not drive external SPI, I2C, ADC or PWM pins, and does not prove physical
interrupt dispatch. Host adapter tests live in `../arduino-core.cpp`.

From this directory:

```sh
weirdo build
weirdo --port /dev/cu.usbserial-110 run target/weirdo/q343/application.wapp \
  --initiate --seconds 30 --no-input
```

Enter ROM mode first with BOOT, RESET, release BOOT, with recovery SD removed.
The checked SRAM loader sends the program to PSRAM. Flash and the MicroPython
filesystem remain unchanged. Expect `ARDUINO COMPATIBILITY PASS`. Any `FAIL:`
line, trap or missing final marker fails acceptance. Reset without BOOT returns
to installed firmware. Keep this probe out of public examples and the SDK.

See the [validation record](../../validation/arduino-compatibility-2026-10-31.md)
for artifact identity, coverage and pending electrical checks.
