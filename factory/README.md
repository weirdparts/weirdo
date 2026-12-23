# Factory firmware

This is our corner of the repo: the welcome firmware we at weirdware install
on boards before they ship. You don't need anything here to use weirdo or to
program a board you own. It's public because it runs on the same code as
everything else, so have a look, or borrow it for your own boards.

The [Diretta USB loader](../docs/src/content/docs/hal/diretta-usb.md)
uses its own `loader` environment and the `weirdo bootloader` command.
The [hardware record](../docs/internal/development/validation/diretta-usb-loader.md)
covers its memory layout and qualification.

Each welcome project contains one board's firmware, as a weirdo project named
after the board definition's id. The project has a single environment,
`welcome`, which is also its default.

| Board | Project | Current image |
| --- | --- | --- |
| [ch32-pico](../boards/ch32-pico/README.md) | [ch32-pico](ch32-pico/README.md) | `welcome-1.elf`, `welcome/1` |

Our station installs these with `weirdo provision`. It's left out of
`weirdo --help` because only the factory uses it.

The [factory runbook](../docs/internal/development/factory/index.md) has two parts.

- [Factory firmware](../docs/internal/development/factory/firmware.md) covers
  cutting and pinning an image, why a rebuild gets a different hash, the
  images we've shipped, and adding a board.
- [Provisioning station](../docs/internal/development/factory/provisioning.md)
  covers running the station, its checks, the log and option bytes.
