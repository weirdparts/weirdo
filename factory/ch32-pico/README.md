# ch32-pico factory firmware

The welcome program on new [ch32-pico](../../boards/ch32-pico/README.md)
boards. Our [provisioning station](../../docs/internal/development/factory/provisioning.md)
installs it.

- The LED flashes three times at boot, then blinks at 1 Hz.
- When a terminal connects, it prints a banner with the board, chip UID,
  firmware version, VDD and VBUS, a health line, how to get started, and any
  crash report from the previous boot.
- `?` prints one `WEIRD-SELFTEST` JSON line for the station. `h` prints the
  banner again.
- 1200-baud ROM entry, BOOT held through RESET and crash-loop recovery work
  as in any weirdo firmware for this board.

It uses the 60 KiB application layout of `weirdo init --board ch32-pico`
projects. `FIRMWARE` (`welcome/1`), `BOARD_REV` and `DOCS_URL` are at the top
of [src/main.rs](src/main.rs). Bump `BOARD_REV` along with `BOARD_REVISION` in
the hardware repository's `hardware/design.py`.

```sh
weirdo sync
weirdo build
weirdo flash      # or install it on a station with weirdo provision
```
