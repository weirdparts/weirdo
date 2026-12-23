# MicroPython display timing

The owner reported that MicroPython feels slower than the Rust demo, despite
earlier functional acceptance. The persistent Rust example selects 396 MHz and
executes from SRAM. The original foreign examples inherit the ROM CPU clock
and execute from uncached PSRAM. Do not attribute that difference to language
overhead without controlling the clock and measuring individual operations.

From the repository root:

```sh
sh docs/internal/development/runtime-probes/performance/prepare.sh
cargo build -p weirdo
cd target/runtime-performance
../../target/debug/weirdo --env inherited build
../../target/debug/weirdo --env cpu396 build
```

Each environment is RAM-only. Upload with its matching `--env` and capture the
terminal. Keep fingers off the panel during the initial measurement. The probe
prints a full-clear duration and totals over 32 samples for one/five-marker
erase/draw work, touch polls and presentation. Printing occurs outside timed
operations. Python dispatch and loop overhead are included. This is not a
measurement of end-to-end finger-to-pixel latency or a hardware cycle count.

The standard upstream `time` module supplies `ticks_us`, `ticks_diff` and
`ticks_add`, preserving its wrapping small-integer semantics. Its HAL hooks use
the shared Rust monotonic clock. `ticks_cpu` currently has the same microsecond
resolution as `ticks_us`; it is not a CPU cycle counter. No wall-clock/calendar
API is enabled. The probe checks wrapping arithmetic and minimum sleep time.

After measurement it imports a copied, unmodified public multitouch demo.
`prepare.sh` places copies only in ignored `target/runtime-performance` and
reuses the MicroPython example's local tools through a development-only symlink.
No duplicate application source is maintained here. A fresh manual BOOT/RESET
is needed between the inherited and 396 MHz images. Neither upload writes NOR.

The 396 MHz foreign profile is under qualification. It uses the existing shared
clock driver and leaves cache behavior unchanged. Results must distinguish a
successful build, startup, functional touch behavior and measured timing.
