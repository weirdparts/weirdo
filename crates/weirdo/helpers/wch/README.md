# WCH ISP helper

This separate GPL-2.0-only executable uses the pinned upstream `wchisp` Rust
library for USB ISP. Weirdo builds it with the project-managed host toolchain
and invokes it as a subprocess. Its source and license ship with the SDK. The
MIT/Apache-licensed weirdo executable does not link `wchisp`.

The helper checks the exact chip and UID on the same open USB connection it
uses for programming. It erases and programs only the configured application
region and verifies bytes through the ROM. It never disables SWD, unprotects
flash or retries a failed write. USB ISP cannot read code flash back, so `dump`
needs a different transport.

`option-bytes` reads and decodes the user option bytes with the ROM's
READ_CONFIG command. Its only write is RST_MODE (PA21 RST or GPIO) on
CH32X035C8T6. Before writing, it reads the option bytes, prints a diff and
requires an explicit `--write`. The write uses upstream's WRITE_CONFIG encoding
and sends RDPR, DATA and WRPR back exactly as read. The helper refuses the
write unless read and write protection are off and every complement byte
matches. It reads the result back once and never retries.

`flash --reset-pin` checks RST_MODE on the same connection before erasing.
With `--fix-reset-pin`, which only `weirdo provision` uses, it makes the same
checked write instead of refusing and reports the verified bytes.
`flash --require-unprotected` refuses read- or write-protected parts.
`flash --erase-all` erases all code flash instead of only the image's pages,
still on the same connection. `erase` erases all code flash and resets. Both
are explicit factory-reset requests from `weirdo provision --erase-first` and
`weirdo erase --yes`. `--report` prints JSON lines with the detected device and
the option bytes, for station logs.

These are internal process commands, not a separate user-facing CLI. Use
`weirdo info` and `weirdo flash`. The internal CH32 bring-up record tracks
hardware qualification.

USB transfers use `nusb` through upstream's `Transport` trait. A small vendored
feature patch disables upstream libusb and leaves WCH command encoding
unchanged. [vendor/README.md](vendor/README.md) records its provenance.
The helper has its own dependency audit policy in `deny.toml`.
