# Diretta Rust project

Connect Diretta with a USB-C data cable. The board comes with a USB
loader. Try your program with `weirdo run` or save it with `weirdo flash`.
The included [USB serial circuit](https://docs.weirdware.net/hal/ag32/#usb-serial)
lets weirdo restart the board automatically after `board::init()`.

The starter program has no visible output. To blink the onboard LED
twice a second, add this circuit at the end of `weird.toml` and run
`weirdo run` again.

```toml
[env.prototype.fabric.cores.led]
core = "blink"
pins = { out = "IO18" }
params = { hz = 2 }
```

The FPGA keeps the LED blinking while your Rust program runs.
Edit `src/main.rs` to add your own code.

- [USB uploads and recovery](https://docs.weirdware.net/hal/diretta-usb/)
- [Using the board from Rust](https://docs.weirdware.net/hal/diretta/)
- [FPGA circuits and pin names](https://docs.weirdware.net/hal/ag32/)

## Recovery

If an upload waits for the board, press **RESET** twice within half a
second. This also works if your program has stopped responding or you
removed the USB circuit from `weird.toml`.
