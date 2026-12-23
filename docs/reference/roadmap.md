# Roadmap

Use the [support matrix](support.md) for current capabilities.
The checks below describe remaining work, with no release dates attached.

## Chiare

- Measure D1 blink timing after cycling power. The [manual recovery test](../internal/development/validation/chiare-catalog.md#manual-recovery-with-the-arduino-tutorial)
  confirmed visible blinking and both BOOT sequences.

- Keep the [package limits](../src/content/docs/chips/ch32x035.md#packages) visible. Software
  cannot connect USB-C CC pins that the PCB leaves off the controller.

## Diretta

- Verify power-up and flash recovery on each PCB revision. The v0 BOOT0
  fault can prevent an otherwise verified image from starting.
- Check additional placement seeds and clock constraints against measurements.
  A routed design with a timing exception still needs hardware testing.
- Extend validation of fabric I/O, memory and peripheral combinations. See
  [Diretta measurements](boards/diretta.md#what-has-been-measured) and the
  [AG32 backlog](https://github.com/weirdparts/weirdo/blob/main/docs/AGMAG32-todo.md).

## Aria

- Verify [chip identification](../internal/development/validation/aria-identification.md)
  on an Aria V1 and confirm BOOT recovery with a saved program.
- Bring up startup, USB serial and D1 on PA11. Check the linker limits
  and recovery path before enabling uploads in Weirdo or the IDE.

## Custom boards

- On CH32X035, verify the routed buses with external devices, check timer
  waveforms at the load and qualify option-byte recovery on supported packages.
- On D121, test D121BBV memory initialization on hardware. Validate SPI
  transfers, ADC accuracy, PWM waveforms and recovery after interrupted
  writes on each relevant design.
- On AG32, verify package bonding, clock sources, fabric routes and boot
  straps for each new layout.

See [custom board configurations](../src/content/docs/hal/board-files.md) for the
parts the CLI accepts and [contributing](https://github.com/weirdparts/weirdo/blob/main/CONTRIBUTING.md) for
the checks to record when bringing up hardware.
