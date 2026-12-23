# Which board do you have?

- [Chiare](https://docs.weirdware.net/boards/chiare/) — run an Arduino sketch over USB. First-run boards say **LOGICA V1**.
- [Diretta](https://docs.weirdware.net/boards/diretta/) — make a circuit that blinks an LED while the processor runs your program.
- [Aria](https://docs.weirdware.net/boards/aria/) — find the pins and buttons. Weirdo can't program its Bluetooth chip yet.
- [Your own board](https://docs.weirdware.net/boards/custom-boards/) — start with the chip on your board, then describe the wiring.

## Where do I change a pin?

Open the `boards` folder **in your project**. Weirdo puts a copy of the
board settings there when you create a project.

| Project | File | Example |
| --- | --- | --- |
| Chiare | `boards/chiare.toml` | The sketch uses `status_led` to find the light on PB12 |
| Diretta | `boards/diretta.toml` | The board file identifies the LED pin. The FPGA circuit in `weird.toml` connects its output to `IO18` |
| Custom | `boards/custom.toml` | Match each pin to your wiring diagram |

For example, to check a custom board after editing the file, run these
commands from the project folder.

```sh
weirdo board check boards/custom.toml
weirdo board config
weirdo build
```

The first command checks for conflicts. The second shows the settings
weirdo will use. The last builds the program on your computer.

See the [board file reference](../docs/src/content/docs/hal/board-files.md)
for more settings, or [check which chips and languages work together](../docs/reference/support.md).
