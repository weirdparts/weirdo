# Diretta

Diretta is a board for making digital circuits and controlling them from
Rust. Its chip contains both a processor that runs your code and an FPGA
that runs your circuits. For example, you can build a light dimmer in
the FPGA and use Rust to set the brightness.

- [Upload over USB-C](https://docs.weirdware.net/hal/diretta-usb/)
- [Blink your first LED](https://docs.weirdware.net/boards/diretta/)
- [Find a pin on Diretta V1](https://docs.weirdware.net/reference/pinouts/#diretta)
- [Look up circuit settings and chip specifications](../../docs/reference/boards/diretta.md)

## Build and run

Diretta ships with a USB bootloader. Connect it to your computer with a
USB-C data cable. The starter program runs without any visible output.

```sh
weirdo init app --board diretta
cd app
weirdo run
```

The starter includes USB serial so weirdo can restart the board
automatically. Try the circuit below, then use
`weirdo flash` to keep it after you disconnect the board.

<details>
<summary>Updating an older FPGA project</summary>

Check the `version` in the `[toolchain]` section of `weird.toml`. Use
`2026.12.10-r2` for the updated PWM circuit, clock and pin settings,
timing exceptions, `scope` and placement fixes.

R2 also fixes full-word RAM write-first and no-change behavior. R1 used
read-first for both. Hardware checks covered one x18 Port-A array at
X13Y4 and 10 MHz.

</details>

## Fabric, console and flash

Add these two circuits to `weird.toml` to blink D2 and connect a serial
adapter. Each circuit is called a core. Give it a name such as `console`
to access it from Rust as `board.fabric.console` after `let board = board::init();`.

```toml
[env.prototype.fabric.cores.led]
core = "blink"
pins = { out = "IO18" }

[env.prototype.fabric.cores.console]
core = "uart0"
pins = { tx = "U0_TX", rx = "U0_RX" }
```

See the [list of available circuits](../../docs/src/content/docs/hal/ag32.md#fabric-cores)
for the pins and Rust functions each one provides. You can also
[add a Verilog module](../../docs/src/content/docs/hal/verilog.md#your-own-verilog).

For a serial console, open `weirdo --port PORT monitor` on the UART
adapter in a separate terminal. Use `weirdo run` to upload over USB-C.

## Recovery

If a saved project fails to start, run `weirdo flash` and double-tap **RESET**
when prompted. If the USB loader itself is missing, see
[restoring the loader](../../docs/reference/boards/diretta.md#restoring-the-usb-loader).

## Diretta v0 connections

These header numbers apply to **v0**. Check the board revision before wiring. The middle columns identify the same signal in two
places, on the chip and on the board.

| Signal | QFN-32 pin | Header | Notes |
| --- | ---: | --- | --- |
| IO18 / D2 | 18 | J4.11 | Active-high status LED through 1 kohm |
| JTMS | 24 | J3.5 | SWDIO |
| JTCK | 25 | J3.6 | SWCLK |
| U0_TX / U0_RX | 20 / 21 | J3.3 / J3.4 | Console with a `uart0` fabric core; also the ROM loader pins |
| BOOT0 / BOOT1 | 30 / 15 | none | Pull-down resistors only; see the v0 note below |
| NRST | 4 | J4.2 | 10 kohm pull-up and 100 nF; probe drives only low |
| IO26, IO27, IO28 | 26, 27, 28 | J3.7 to J3.9 | JTAG out of reset; write `SWJ_CNTL` to free them |

J3.1 carries 3.3 V and J4.14 carries USB power. See the
[full v0 header map](../../docs/internal/development/validation/ag32-diretta-2026-11-26.md).

Power the board from its own USB-C connector. Do not back-drive its regulated 3.3 V rail
from the probe.

## Bring-up records

The scripts under `docs/internal/development/firmware/` (`ag32-diretta`,
`ag32-diretta-flash` and the rest) are how the board was brought up before weirdo built
fabrics, kept as the record behind the 26 November validation note. Weirdo replaces them.
Every header I/O pin is measured there as a fabric input and output. The fabric toolchain
and what it still lacks are described in `ag32-toolchain/README.md` and
`ag32-toolchain/roadmap.md`.

## v0 layout fault

On the v0 layout the ground pour is split, and the BOOT0 pull-down sits on an island with
no path to ground, so BOOT0 floats. An unmodified board latches BOOT0 high at power-up and
sits in the UART ROM loader; it will not boot from flash. Tying that island to ground
fixes it, and a reworked board boots from flash on USB power. The layout fix is in the
board repository.

With BOOT0 low, SWD remains available to restore a missing USB loader.
