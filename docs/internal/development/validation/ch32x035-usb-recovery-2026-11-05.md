# CH32X035 corrected USB recovery

## Device and scope

The owner connected a module running the original splitflap USB application.
It enumerated as `1209:d035`, serial `x035`, at `/dev/cu.usbmodemx0351`.
The [ROM identification](ch32x035-restored-rom-info-2026-11-05.log) reported
CH32X035G8U6, 63488 flash bytes and UID `a1b2c3d400000001`.
This differs from the first chip's UID `a1b2c3d400000002`; successful recovery
on this module does not establish that the first module was repaired.

The local board configuration remains
`/workspace/project/firmware/weirdo/boards/module.toml`, with a 5 V MCU
supply, PC16/PC17 USB and a 28 KiB application partition. The installed program
is the Embassy LED/USB echo probe. It holds motor outputs low and does not
implement splitflap positioning or the original module protocol.

## Artifact and software checks

`weirdo build` checked 18292 flash bytes against the 28672-byte application
budget. ELF SHA-256:
`bdf38c00141cdae2ed59397bb08477dc82d48e3b0ec963f4e865bfb72f81d7a2`.

The recovery handler uses upstream RISC-V's finite instruction-loop delay.
Disassembly confirms no `mcycle` or `cycle` reads in the image, and the handoff
writes the flash unlock keys, BOOT_MODE and keyed PFIC_CFGR reset request.
Both PFIC reset registers are documented as valid; the unsupported counter read
was the defect in the first image. The host USB controller/CDC test passed.

Reinstalled `/build/user/.cargo/bin/weirdo` with `cargo install --path
crates/weirdo --locked --force`. A fresh `weirdo init --custom --chip
ch32x035g8u6 --runtime embassy` project contained the corrected bundled HAL
source, including `asm::delay` and the keyed reset. This prevents newly generated
projects from inheriting the first image's unsupported counter read.

## Hardware sequence and results

Commands ran from the splitflap-local project, using the installed native Rust
Weirdo CLI. No Python flasher or external programmer was used.

1. `weirdo --port /dev/cu.usbmodemx0351 info --initiate` entered the ROM through
   the original application and identified the exact chip above.
2. `weirdo --device a1b2c3d400000001 flash
   target/weirdo/module/riscv32imc-unknown-none-elf/release/splitflap-bringup`
   [programmed and verified](ch32x035-corrected-usb-flash-2026-11-05.log)
   18296 padded bytes after erasing 18432 bytes. ROM reset was acknowledged.
3. The new application enumerated at `/dev/cu.usbmodem1101`, serial
   `A1B2C3D400000001FFFFFFFF`, product `splitflap-module-ch32x035`.
   The [echo probe](ch32x035-corrected-usb-echo-2026-11-05.log) passed binary
   messages of 1, 63, 64, 65, 127, 128, 129, 1024 and 4096 bytes over three port
   open/close cycles.
4. `weirdo --port /dev/cu.usbmodem1101 --device a1b2c3d400000001 info --initiate`
   [entered the ROM from the corrected firmware](ch32x035-corrected-rom-entry-2026-11-05.log)
   and returned the same chip UID. This is the previously failing operation.
5. A [second flash](ch32x035-second-usb-flash-2026-11-05.log) of the same image
   verified and reset successfully. The
   [echo probe passed again](ch32x035-second-flash-echo-2026-11-05.log).

The second update tests the actual new-firmware-to-ROM-to-new-firmware path.
Staging and calibration were outside the erase/program ranges. Their contents
could not be independently read back through this USB ISP backend.

## Qualification limits

Embassy USB operation, port reopen, normal ROM entry, flash verification and
post-update application startup passed on this module. Executor-free Rust is
cross-build coverage; Arduino and MicroPython remain unavailable for CH32.
Entry with an intentionally stalled application, 3.3 V PHY behavior,
independent recovery and interrupted programming
remain untested. Software-assisted recovery still needs working initialization
and enabled interrupts. No protected resident update bootloader was installed.

## Additional checks without flash writes

The [echo check before recovery](ch32x035-final-echo-before-recovery-2026-11-05.log)
passed again. The [ROM query](ch32x035-final-rom-entry-2026-11-05.log) through
the reinstalled CLI entered ISP and identified UID `a1b2c3d400000001`.
The ROM remained active beyond a 25-second application-port wait, then returned
to the installed application on its own. An internal reset-only helper was
prepared during the wait, but [its attempt](ch32x035-final-rom-exit-2026-11-05.log)
found no ISP device and sent no reset; the application had already returned.
That temporary helper operation was removed from source.

The [echo check after recovery](ch32x035-final-echo-after-recovery-2026-11-05.log)
passed all packet sizes and three open/close cycles. No erase, program or option
byte writes occurred during these additional checks. The owner was asked for a
full unplug/reconnect cycle with a host watcher waiting for actual USB removal
and return; that cold-start check is pending.

## Cold-start follow-up

The first watcher expired without observing USB removal. This was a host wait
timeout, not evidence of a firmware startup failure. The owner subsequently
reported unplugging for five seconds and reconnecting to the same USB port.
After that report, the application enumerated at `/dev/cu.usbmodem1101` with
serial `A1B2C3D400000001FFFFFFFF`, matching the tested chip.

The [post-power-cycle echo check](ch32x035-cold-echo-2026-11-05.log) passed all
nine binary message sizes, including USB packet boundaries and 4096-byte
messages, across three port reopen cycles. This establishes application startup
and USB communication after the owner-reported power cycle; the host did not
capture the power-off interval itself. No flash writes or further bootloader
requests occurred during this check. The board was left running the verified
LED/USB echo firmware.

## Later software changes, not installed

The splitflap module definition moved into the SDK as an example custom board,
`examples/ch32x035/boards/splitflap-module.toml`, with the same wiring, 5 V
supply and 28 KiB application partition. It is not a catalog board.
`scripts/check-ch32.sh` now validates it and builds the `usb-echo` example.

The USB driver's IRQ state moved from an inline `Option<State>` in `.data` to
a `StaticCell` in `.bss`, removing a ~1 KiB flash initializer. The template
Embassy image shrank from 17996 to 16832 bytes; `usb-echo` builds at 17080
bytes, SHA-256 `7f2fe266c2699e37da06acc11840acfd7e4aa039146785cc9ac21646f8a4afb0`.
The host controller/CDC test passed. This changes the code that carries ROM
entry, so the installed `bdf38c00…` image remains the only hardware-verified
one. Before relying on the new image, repeat flash/verify, echo, port reopen,
1200-baud ROM entry and a second update on the exact build.
