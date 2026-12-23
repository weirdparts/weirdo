# CH32X035 examples

Example applications for the CH32X035G8U6, using a project-local custom board
definition. [`boards/splitflap-module.toml`](boards/splitflap-module.toml)
describes a splitflap module PCB used as a USB development board. It is an
example of a custom board, not a catalog board or a product definition.
Copy it as a starting point and replace the wiring with your own schematic.

| Environment | Source | Behavior |
| --- | --- | --- |
| `usb-echo` | [usb_echo.rs](src/bin/usb_echo.rs) | USB CDC echo and heartbeat LED; stepper inputs held low |
| `board-io` | [board_io.rs](src/bin/board_io.rs) | Hall edge interrupt, VDD and VBUS through the ADC, once a second |
| `storage` | [storage.rs](src/bin/storage.rs) | Boot counter and page tests in a 1 KiB internal-flash data partition |
| `watchdog` | [watchdog.rs](src/bin/watchdog.rs) | Reset cause; `w` starts a 1 s watchdog, `s` starves it, `r` resets |
| `crash` | [crash.rs](src/bin/crash.rs) | Panic/trap/watchdog reports; `l` (crashes) and `H` (masked hangs) loop into the ROM loader |

Select one with `--env`, for example `weirdo --env board-io build`. Each
application starts USB before other work, so 1200-baud ROM entry stays available.
The `crash` loop leaves the chip in the ROM loader. Reflash it with
`weirdo --device CHIP_UID flash` within about a minute.

From this directory:

```sh
weirdo board check boards/splitflap-module.toml
weirdo sync
weirdo build
weirdo ports
# Close any monitor on the board's port first.
weirdo --port /dev/cu.usbmodemSERIAL flash --initiate
```

The example board's MCU runs from 5 V (`supply_mv = 5000`). Its flash layout
keeps the original firmware's 28 KiB application region, so update staging
and the settings page at `0x0800F700` survive. The `storage` environment
splits that region into a 27 KiB application and a 1 KiB data partition. See the
[CH32X035 guide](../../docs/src/content/docs/chips/ch32x035.md) for USB
entry, recovery limits and the current support status.
