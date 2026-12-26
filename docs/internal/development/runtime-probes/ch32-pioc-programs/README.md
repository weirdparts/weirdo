# Ready-made PIOC programs on a Logica

Runs the programs of `crates/weird-pioc-programs` on the chip with nothing connected. The
main processor takes over PC18 and PC19 inside the chip and plays the encoder, load cell,
sensor or serial device. Copy the programs first, because they belong to the crate:

```sh
cp ../../../../../crates/weird-pioc-programs/programs/*.rs src/
cp ../../../../../crates/weird-pioc-programs/asm/{onewire,delay}.asm src/
weirdo flash
weirdo monitor
```

Send a letter: `e` encoder, `h` HX711, `u` serial port, `d` DHT22, `n` DHT22 without a
sensor, `1` 1-Wire, `s` then `S` DShot, `l` then `L` LEDs, `w` square wave, `t` text over
the serial port. `o` shows which steps set the output bits by themselves, and `p` what
wakes the PIOC. Record the pins in the IDE to see `S`, `L`, `w` and `t`.

The results are in the
[Logica record](../../validation/logica-debugger-recorder-pioc-2026-12-26.md).
