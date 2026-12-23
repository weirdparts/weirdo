# D121 loader payloads

Private firmware built and uploaded by weirdo. This package is not published
separately and does not appear in the application example catalog.

- `flash-agent` serves NOR identification, reads, erase and program requests
  over UART while running from SRAM. It starts with writes disarmed.
- `rom-recovery` attempts to return to the chip's ROM loader. It has no
  flash-writing code. SD boot into the flash agent is the validated Q343 path.
- `ram-loader` receives and validates Arduino/MicroPython applications before
  handing off to their PSRAM entry point.
- `nor-loader` performs required early BOOT recovery, then validates and loads
  the configured PSRAM application from flash. Missing or invalid applications
  return to the ROM loader.

The installed CLI includes these sources because flash and recovery commands
need them. It selects the board configuration, builds the required payload,
and validates the resulting image before upload. Use the CLI's `flash`, `dump`,
`flash --bin` and `info flash` commands rather than building these as application
examples. SD recovery packaging is an internal maintenance script described in
the development guide below.

Hardware acceptance tests are separate, under
[docs/internal/development/firmware/d121](../../../../docs/internal/development/firmware/d121).
