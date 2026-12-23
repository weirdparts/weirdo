# Diretta and the AG32 FPGA

Diretta has a processor and an **FPGA** on the same chip. The processor
runs your program. The FPGA gives you building blocks you can connect
to make digital circuits.

Say you want a light to blink twice a second while you read a sensor.
Build a timer in the FPGA and connect it to the light. Even if the sensor
takes a whole second to respond, the light still blinks twice.

If you're new to Diretta, [build the blink circuit](https://docs.weirdware.net/boards/diretta/)
first. You can do it without writing any Rust.

## How the two parts work together

The processor reaches the board's input and output pins through the FPGA.
For example, the processor has a serial port called UART0. To send a
message over a wire, you need a circuit that connects UART0 to the pins
on the board.

In `weird.toml`, you choose a **core** (a reusable circuit) and the pins
it connects to. The `uart0` core makes the serial connection. The `blink`
core drives an LED on its own. You can use both at once.

Weirdo builds your Rust program and saves the circuit design in a file. You'll see the term **fabric** for the programmable
part of the FPGA and **fabric image** for that file. You can try both
pieces in temporary memory or [save them to flash](#flash-boot) so they
survive a power cycle.

### Chip details

| Part | Specification |
| --- | --- |
| Chip | AGM AG32VF303KCU6, 32-pin QFN package |
| Processor | RISC-V (RV32IMAFC) |
| FPGA | AGRV2K field-programmable gate array with 2,112 lookup tables (LUTs) |
| Working memory | 128 KiB of SRAM |

Diretta supports Rust, Rust with Embassy, Arduino and MicroPython. Support is experimental.
Test each new circuit on your board. [Choose your first program](https://docs.weirdware.net/programming/)
or review [the hardware checks](../../internal/development/validation/diretta-runtimes.md).

## Create a project

Diretta ships with a USB loader. Connect a USB-C data cable and run

```sh
weirdo init app --board diretta
cd app
weirdo run
```

The starter project restarts automatically for uploads. It has no visible output.
Follow [Blink an LED](https://docs.weirdware.net/boards/diretta/)
to try your first circuit. To save it, run `weirdo flash` from the same
folder. For [another runtime](../runtimes.md), add `--runtime embassy`,
`--runtime arduino` or `--runtime micropython` to the init command. These
projects use `weirdo flash` and replace your saved application. Run
`weirdo monitor` to open USB serial.

## Wiring

See the [V1 pinout](https://docs.weirdware.net/reference/pinouts/#diretta)
or the [older v0 header map](../../../boards/diretta/README.md#diretta-v0-connections).

### LED and serial connections

| Signal | Chip pin | Connection |
| --- | --- | --- |
| IO18 | 18 | Drives D2 through a 1 kΩ resistor. High turns it on. |
| U0_TX | 20 | Connect to RX on the serial adapter |
| U0_RX | 21 | Connect to TX on the serial adapter |

The serial pins need a [`uart0` core](#fabric-cores). The blink project
works without a serial adapter.

## Fabric cores

[Select a circuit and look up its pin names](https://docs.weirdware.net/hal/ag32/#fabric-cores).
See also [processor peripherals](https://docs.weirdware.net/hal/processor/),
[interrupts and DMA](https://docs.weirdware.net/hal/interrupts/),
[clocks and timing](https://docs.weirdware.net/hal/timing/) and [block RAM](https://docs.weirdware.net/hal/memory/).

## Console

Use a [serial adapter](https://docs.weirdware.net/hal/ag32/#console) or
[USB serial](https://docs.weirdware.net/hal/ag32/#usb-serial).

## Your own Verilog

[Add a module and capture signals](https://docs.weirdware.net/hal/verilog/).

## USB uploads

The [USB guide](https://docs.weirdware.net/hal/diretta-usb/) covers
temporary runs, saved projects and interrupted uploads. Weirdo selects
the RAM or flash layout for each command. The loader has its own copy
of the USB circuit and reserves 36 KiB for a saved program. An application
can use the USB port itself after startup.

On power-up, Diretta checks and starts the saved project. Press **RESET**
once to restart it or twice within half a second to stay in the loader.
If the project is missing or fails either checksum, the loader waits for
an upload.

If `weirdo ports` shows `Diretta`, close your serial monitor and
start the upload. Weirdo requests the loader at 1200 baud. New projects
include [USB serial](https://docs.weirdware.net/hal/ag32/#usb-serial).
After `board::init()`, the USB0 interrupt handles reset requests even
when the main loop never polls USB. Without `usb0`, use a double tap.

The bootloader appears as `Diretta Boot`. Direct SWD projects with a
USB serial port appear as `AG32 USB` by default and do not support
the 1200-baud reset.

Automatic reset needs both a recent project SDK and a compatible loader.
Early loaders open a four-second upload window on every boot. Updating
weirdo or flashing a project leaves the installed loader unchanged.

## Restoring the USB loader

Use this procedure to install or update the loader. If an
application upload failed, try `weirdo flash` over USB first.

> [!CAUTION]
> Installing the loader replaces existing firmware. Weirdo cannot
> reliably back up AG32 flash over the probe. On v0 boards check the
> [BOOT0 layout fault](../../../boards/diretta/README.md#v0-layout-fault) before installation.

Disconnect power before wiring. On **DIRETTA V1**, hold the board with
the components facing you and USB-C at the top. Count the eight bottom
pads between the corners from left to right. Connect SWDIO to pad 3
(JTMS), SWCLK to pad 4 (JTCK) and ground to pad 7. Optional reset is
pad 8 (NRST), open-drain only. Leave probe power disconnected. Use the
[v0 map](../../../boards/diretta/README.md#diretta-v0-connections) for older boards.

Connect the probe and power Diretta from USB-C. Choose the probe as
described below, then run

```sh
weirdo --board diretta bootloader --install
```

After verification, unplug power and disconnect the probe. Reconnect
USB-C and run `weirdo info` in a new Diretta project. Look for
`Diretta USB loader v1`. If installation was interrupted, repeat it
over SWD.

### Pico as a programming probe

This table applies to a Pico running CMSIS-DAP firmware with the pin
assignments below. The numbers in the last column refer to the chip package.

| Pico pin | Diretta signal | Chip pin |
| --- | --- | --- |
| GP20 (SWDIO) | JTMS | 24 |
| GP21 (SWCLK) | JTCK | 25 |
| GP11 (optional reset, open-drain only) | NRST | 4 |
| GND | Ground | Connect to board ground |

Leave the Pico's 3V3 and VBUS disconnected. Power Diretta from its USB-C
port. Leave BOOT0 and BOOT1 disconnected from the probe.

### Tigard

Weirdo's AG32 OpenOCD ships a configuration for
the Tigard v1 next to the CMSIS-DAP default:

```sh
export WEIRDO_AG32_PROBE_CFG=ag32/agrv2k-tigard.cfg
```

Set the Tigard's mode switch to SWD/I2C and its voltage switch to 3V3, and leave VTGT
unconnected. On its JTAG header, pin 3 (TCK) goes to JTCK and pin 4 (TDI) goes to JTMS.
The TDO pin does not work as SWDIO. Use this setting for the installer.

## Flash boot

For direct SWD programming only, set `boot = "ag32-flash"` and use
`weirdo flash --replace-bootloader`. **This removes USB recovery.**
With a fabric image at `0x80010000`, the direct program has 64 KiB.
Without fabric it has 256 KiB. To erase all main flash over SWD, including
the loader, use `weirdo erase --all --yes`. Neither command changes
option bytes. Follow the restoration steps above to return to USB uploads.

## What has been measured

On hardware, every header I/O pin has been measured as a plain fabric input and
as a plain fabric output, and 17 of the 19 as open-drain pins with pull-ups. The
`gpio` core with its interrupt, all five UARTs, both SPI masters, both I2C
controllers, all five timers and CAN were run from `weirdo` projects and checked
on a logic analyzer; I2C had no device to answer it, and CAN had no transceiver,
so it was checked in self-test mode with its receive line looped back in the
fabric. Timer PWM outputs ran at the set
frequency and duty on every channel tried, and capture inputs recorded the
interval of a known stimulus to the tick. A project with `blink`, `uart0`, `pwm` and a Verilog
module of its own was built by `weirdo`, run from SRAM and from flash, and
checked through its console, its PWM output and its registers. A `usb0` project
enumerated on macOS and echoed 200,000 bytes intact from SRAM and 100,000 from
flash. Two test designs
at 40 placements each gave no wrong output. That is not a qualification: check a
new image on the board.

See the [support matrix](../support.md), the
[first hardware record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ag32-diretta-2026-11-17.md)
and the [bench session](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ag32-diretta-2026-11-26.md)
with the measurements.
