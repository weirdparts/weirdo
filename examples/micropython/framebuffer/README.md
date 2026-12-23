# MicroPython framebuffer

This example draws text, lines and a moving square with upstream `framebuf`. A
128 x 32 RGB565 buffer uses 8 KiB of the Python heap. `Display.blit_buffer`
copies it into the owned back buffer, and `show` presents it. A virtual
`machine.Timer` updates a counter. After 240 frames, the example releases its
timer and display and enters the REPL.

```sh
weirdo sync
weirdo build
# Close other monitors and remove recovery SD.
# Hold BOOT, tap RESET, wait two seconds, then release BOOT.
weirdo --port PORT run
```

Use `weirdo ports` to find PORT. The default environment runs in RAM. To boot
from flash, use `--env q343-flash flash`. It keeps the separate filesystem
partition. If the filesystem holds a `main.py`, that file runs instead of this
frozen example. `Ctrl-C` interrupts the example.

The VM defers timer callbacks, so a long native call can delay them. There is
no hard real-time or hard-IRQ callback.
