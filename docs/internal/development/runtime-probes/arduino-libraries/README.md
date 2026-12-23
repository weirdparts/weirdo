# Arduino library qualification

Pinned Adafruit GFX and CRC32 exercise the Rust-backed display, Print and heap
through Arduino's native dependency resolver. Touch reports come from the
existing owned GT911 adapter and drive GFX circles. This is a development probe.
It feeds the shared watchdog while running. After 60 seconds it deliberately
traps; `run --elf target/weirdo/q343/application.elf` must identify `fault_site`
in `src/main.cpp`. Watchdog expiry should then boot the installed application.

Run `weirdo sync`, `weirdo build`, then
`weirdo --port PORT run --elf target/weirdo/q343/application.elf` after BOOT/RESET.
Expect text, a yellow circle and a red diagonal briefly, then green circles under
fingers on blue. The probe selects 396 MHz, uses GFX fast-line overrides and keeps
separate marker histories for both display buffers. `DRAW_US` measures drawing;
`TOTAL_US` also includes presentation. Both exclude serial reporting.
The serial transcript must contain `LIBRARIES_DRAW_PASS` and changing
`GFX_TOUCH` contact counts, including zero on release. RAM execution preserves
the installed application and filesystem. File/FS has separate acceptance in
the [filesystem probe](../arduino-filesystem/README.md); this graphics fixture
does not exercise it.
