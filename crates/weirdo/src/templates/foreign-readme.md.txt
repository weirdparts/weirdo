# Application (`{framework}`)

Board: `{board}`. Chip: `{chip}`. This runtime is experimental.

## Build and run

```sh
weirdo board check {board_path}
weirdo sync
weirdo build
# Enter download mode using the board's BOOT/RESET sequence.
weirdo --port PORT run --initiate
```

Use `weirdo ports` to find PORT. The first stage runs in SRAM and loads the
application into PSRAM. Flash stays unchanged. ROM download uses UART0 on
PA0/PA1. The board definition sets the application console wiring. If the
console is on another UART, upload with `--no-monitor` and connect a separate
console adapter. Press Ctrl-] to leave the terminal.

MicroPython enters its REPL when `main.py` returns. Ctrl-C interrupts running
Python. Ctrl-D performs a soft reset.

## Edit the project

Edit `src/{source}` for application code, `{board_path}` for wiring, and
`weird.toml` for build settings. Display and touch are off by default. Enable
their features only if the board definition describes them.

Arduino provides `setup()`/`loop()`, console `Serial`, upstream
`Print`/`Stream`, GPIO, timing and the Weird device adapters. The full Arduino
API is not finished, and arbitrary libraries may not work yet.

## Tools

`weirdo sync` installs pinned tools in the shared `~/.weirdo/` store. This
project needs no system compiler, newlib or Python. Firmware builds from the SDK
bundled with the installed Weirdo version. Keep that version for reproducible
builds.

## Install in flash

Booting from flash needs explicit application and storage partitions and a
verified board recovery button. Configure these before you select
`boot = "d121-spi-nor"`. The default RAM profile needs none. See the Arduino
and MicroPython guides at https://docs.weirdware.net.
