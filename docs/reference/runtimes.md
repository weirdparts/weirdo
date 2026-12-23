# Choose a runtime

When weirdo asks for a **runtime**, it's asking how you want to write
your program. For example, choose Arduino to write a sketch with `setup()`
and `loop()` or MicroPython to type Python commands on a running board.
The chip determines which choices appear.

## What runs where

| Board or chip | Rust, no executor | Embassy | Arduino | MicroPython |
| --- | --- | --- | --- | --- |
| [Chiare](https://docs.weirdware.net/boards/chiare/) · CH32X035G8U6 | Yes | Yes | Yes, without `Wire` or `SPI` | No |
| [Diretta](boards/diretta.md) · AG32VF303KCU6 | Yes | Yes | Digital I/O, timing and Serial | Pin, time and USB REPL |
| [Aria](https://docs.weirdware.net/boards/aria/) · CH572D | No | No | No | No |
| [Custom boards](../src/content/docs/hal/board-files.md) · CH32X035G8U6 | Yes | Yes | Yes, without `Wire` or `SPI` | No |
| Custom CH32X035C8T6 | Yes | Yes | Yes, including `Wire` and `SPI` | No |
| Custom AG32VF303KCU6 | Yes | No | No | No |
| Custom D121BAV or D121BBV | Yes | Yes | Yes | Yes |

“Yes” means `weirdo init` accepts the combination. Check the
[support matrix](support.md) for hardware coverage. Aria has
no CH572D backend, even with a custom board file.

MicroPython does not run on either CH32X035 part. The smallest upstream build
with an on-device compiler, REPL and Ctrl-C is 66362 bytes for RV32IMC. The
chip has 63488 bytes of flash, and that is before adding a USB console. `weirdo
init` refuses the combination, and the interactive menu does not offer it.

## How each runtime runs

- **CH32X035** uses internal flash, written over USB ISP. The Rust and
  Embassy templates echo USB serial input. Arduino also blinks a named
  `status_led` when the board definition provides one.
- **Diretta** defaults to Rust. Try that project in RAM with `weirdo run`
  or save it with `weirdo flash`. Embassy, Arduino and MicroPython need
  `weirdo flash`. All four use the [USB loader](https://docs.weirdware.net/hal/diretta-usb/).
  Custom AG32 boards use the blocking Rust runtime and SWD by default.
- **D121** uses one SRAM image for Rust and Embassy. Arduino and MicroPython
  use a first stage in SRAM and an application in PSRAM. `weirdo run`
  loads RAM. A project configured for SPI NOR can use `weirdo flash` for
  persistent boot.

## Picking one

Rust without an executor gives you control of the main loop and access to
blocking drivers without an Embassy dependency.

Rust with Embassy adds `async` drivers and Embassy's timer and task model.
Both Rust modes are `no_std`.

Arduino gives you `setup()` and `loop()`, ArduinoCore-API's `Serial`, `Print`,
`Stream` and `String`, and part of the Wiring peripheral API. An Arduino
Library Manager package works if it only calls APIs the port has. See
[Arduino](arduino.md).

MicroPython gives you a Python prompt over USB on Diretta. The project
files are bundled with the program. Custom D121 boards use PSRAM and
also support LittleFS and package deployment without rebuilding firmware.
See [MicroPython](micropython.md).

## Create a project

Each command creates a separate project. The Chiare and Diretta presets
include the wiring for the onboard LED. For a custom PCB, edit
`boards/custom.toml` to match your wiring.

**Rust**

```sh
weirdo init chiare --board chiare --runtime rust
weirdo init diretta --board diretta --runtime rust
weirdo init panel --custom --chip d121bav --runtime rust
```

**Embassy**

```sh
weirdo init chiare-async --board chiare --runtime embassy
weirdo init diretta-async --board diretta --runtime embassy
weirdo init panel-async --custom --chip d121bbv --runtime embassy
```

**Arduino**

```sh
weirdo init chiare-sketch --board chiare --runtime arduino
weirdo init spi-sketch --custom --chip ch32x035c8t6 --runtime arduino
weirdo init diretta-sketch --board diretta --runtime arduino
weirdo init panel-sketch --custom --chip d121bav --runtime arduino
```

**MicroPython**

```sh
weirdo init diretta-repl --board diretta --runtime micropython
weirdo init panel-repl --custom --chip d121bav --runtime micropython
```

Diretta blinks D2 three times. D121 prints a greeting. Both then wait for
commands at the Python prompt.

Run `weirdo init my-app` with no flags to choose the board and runtime from a
menu. Without a terminal, specify the board or custom chip and runtime.

New Arduino and MicroPython projects on D121 start with display and touch
disabled. To use them, define the wiring and enable the corresponding
`display` and `touch` features in `weird.toml`.

## Next

- [Rust and Embassy](../src/content/docs/rust.md) covers features and runtime ownership.
- [Arduino](arduino.md) describes project layout, API coverage and limits.
- [MicroPython](micropython.md) covers the REPL, device API and storage.
