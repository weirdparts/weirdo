# Weirdo

Make a light blink, then try controlling it from your keyboard or changing
its brightness. `weirdo` creates the project, installs the tools and sends
the program to your board.

## Start here

[Try a starter in the browser](https://app.weirdware.net/) or
[install Weirdware Desktop or the CLI](https://docs.weirdware.net/start/install/).
Windows builds currently support Chiare with Rust or Embassy. On macOS and
Linux you can also use Arduino, MicroPython and the Diretta FPGA tools.

| Board | First project |
| --- | --- |
| [Chiare](https://docs.weirdware.net/boards/chiare/) | Blink the LED with an Arduino sketch over USB |
| [Diretta](https://docs.weirdware.net/boards/diretta/) | Build a circuit that keeps the LED blinking while your program does other work |
| [Aria](https://docs.weirdware.net/boards/aria/) | Look up the buttons and pins. Weirdo can't program Aria yet |
| [Custom board](https://docs.weirdware.net/boards/custom-boards/) | Describe your own CH32X035, AG32 or D121 wiring |

Once the LED blinks, [control it from your keyboard or change its brightness](https://docs.weirdware.net/examples/).

After Blink, [choose a language and a project](https://docs.weirdware.net/programming/).
Try Arduino or Rust on either board, run two tasks with Embassy, or open
[Diretta's Python console](https://docs.weirdware.net/programming/micropython/).

## Use the Rust HAL

The [weird-hal guide](https://docs.weirdware.net/hal/) shows how to use
the hardware on [weird.parts](https://weird.parts) boards from Rust. Start with a project or look up a peripheral.

- [Chiare](https://docs.weirdware.net/hal/chiare/) — turn an analog reading into an LED indicator.
- [Diretta](https://docs.weirdware.net/hal/diretta/) — use the processor and FPGA together.
- [Custom D121 boards](https://docs.weirdware.net/hal/d121/) — read a button, send serial data and set a pulse width.

For exact method signatures, [build the API reference for your chip](https://docs.weirdware.net/hal/api/).

## Inside this repository

Depending on the chip, you can write Rust, use Embassy, build Arduino
sketches or run MicroPython. The software is experimental and the crates
are unpublished.

- [Technical reference](docs/reference/README.md) for the CLI, APIs and chip details
- [Project guides](docs/src/content/docs/) and [local site setup](docs/README.md)
- [Contributing](CONTRIBUTING.md) and [development notes](docs/internal/development/index.md)

## License

Source is dual licensed under [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE), at your option. Vendor SDKs, datasheets and
factory binaries keep their original terms.
