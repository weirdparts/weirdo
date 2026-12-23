# Selecting the IO5 gate mode on Diretta Q32

The source CLI can now select the combinational mode of the PIN21 global
clock gate. The default remains falling-edge registered. The two modes
have the same pins, Verilog and route. Changing the mode at the same seed
changed only payload byte 66170, mask 0x10, and the four CRC bytes. The
[earlier hardware differential](../ag32-clock-buffers-2026-12-09/README.md)
identified the bit. Here the source compiler emitted both complete images.
The verifier compares the 81 PIN21 selector bits against the
[buffer 0 reference](../ag32-clock-buffers-2026-12-09/buffer0/buffer0-raw.bin)
and the 31 IO5 selector bits against the
[gate reference](../ag32-pin-gate-2026-12-10/gate5-mode0-native-raw.bin).
Supra used a different PIN21 path in the latter build.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, enable = "IO5", enable_mode = "combinational" }
lut_adders = true
```

Use a development engine advertising `pin_clock.combinational_enable_pin = 5`.
Omit `enable_mode` or set it to `"registered"` for the existing gate. The CLI
preserves the old registered request and cache identity. It checks the new
capability before a cache lookup and gives combinational builds a separate
cache key. The engine accepts `pin_clock_enable_mode` only with the IO5 gate.
The gate cannot also use IO5 as a second clock.

**For full clock pulses, change the combinational enable only while PIN21
is low.** The gate passes the logical AND, so IO5 edges while PIN21 is high
can create extra edges or shorten pulses. The registered gate samples IO5
on the falling PIN21 edge. An enable change after that edge waits for the
next falling edge. The timing model budgets the declared maximum clock
rate. It cannot enforce a waveform at the pins.

## Board results

Tigard V1.1 UART TX drives PIN21. Channel B SRST drives IO5 as an input.
Logic Pro 8 D4 observes IO14 at 250 MS/s with the 3.3 V setting. The
processor starts from its own 10 MHz clock. All six SRAM loads reached the
application marker 0x50494e43. The matched registered control used the
standard DAP loader and the CLI-generated application. The other five
loads used `weirdo run --no-monitor`.

| Test | IO5 burst with PIN21 high | PIN21 release | PIN21 burst with IO5 high |
| --- | ---: | ---: | ---: |
| Registered toggle, explicit mode at seed 1 | 0 | 0 | 102,400 |
| Registered toggle, default CLI mode | 0 | 0 | 102,400 |
| Combinational toggle at seed 1 | 65,536 | 1 | 102,400 |
| Four common-clock RAMs | 4,159 | 1 | 6,500 |
| Four split RAMs | 4,160 | 0 | 6,500 |
| Common-clock RAMs with one incorrect bit | 64 | 0 | 100 |

Counts are IO14 transitions. The toggle changes on every gated rising
edge. No transitions occurred during the 32,768 IO5 pulses with PIN21 low
or either 20,480-edge PIN21 burst with IO5 low. The test deliberately
toggles IO5 with a stationary high PIN21 to distinguish modes. It does
not change IO5 near a moving PIN21 edge. The IO5 burst has 164 or 168 ns
regular intervals and occasional USB pauses. The enabled PIN21 burst
has 102,399 intervals, all 164 or 168 ns. This is a digital burst test,
without pulse-width, setup/hold, continuous-rate or PVT qualification.

The RAM checkers compare 512 18-bit words per bank at each of the four
sites. Each 1,024-cycle frame includes eight reference increments and
512 increments conditional on all four banks matching. Bit 3 of that
counter produces 65 transitions. In the common-clock design the final
transition of the first 64 frames appears on release of PIN21. In the
split design the system clock fills all banks before readout and the
reference marker follows the comparisons. The negative control inverts
one expected bit in bank three. Only reference transitions remain.

## Replay

Run `python3 verify.py` here to authenticate the [traces](../ag32-evidence/ag32-combinational-gate-2026-12-18.sha256),
reconstruct and hash every original CSV, check the intervals and image
CRCs, and compare the matched pair. Give the verifier an extracted
`bin/ag32-fabric` as its first argument to rebuild all six images at
their winning seeds and repeat four engine refusals. The [project archive](projects.zip)
also retains the CLI refusals for an unpaired mode, unknown mode and
older engine, plus the older engine's successful registered build.

For a bench repeat, initialize a Diretta Rust project with the source CLI,
copy [main.rs](main.rs) into `src/`, and use the chosen archived
`weird.toml` with its `probe.v` in `fabric/`. Set `WEIRDO_AG32_FABRIC` to
the extracted development package and `WEIRDO_AG32_PROBE_CFG` to
`ag32/agrv2k-tigard.cfg`. Build and run with PIN21 held low via UART break.
Release break and close both UART and OpenOCD after verifying startup.
Use [stimulus.py](stimulus.py) with pyserial and libftdi1, the Tigard
USB serial and its channel A device path. Use only the wiring above with
no other drivers on these pins. The script holds channel B at the SWD
idle pattern while driving bit 5. Follow the prompts to start and stop
recording. Closing channel B may release IO5 high.

The [Apple Silicon archive](archive.sha256) passed [67 builds](package.log).
Three repeat the logic-tile, common-RAM and mixed-order split-RAM fixtures
in combinational mode at the registered seed. This is a local development
package. The managed release has not changed.

| Board and boot | Rust | Embassy, Arduino and MicroPython | CLI and recovery |
| --- | --- | --- | --- |
| Diretta v0, AGRV2KQ32, experimental DAP SRAM | Blocking, executor none, hardware passed | Unsupported for this profile, unchanged | Source build and run. No flash, template, HAL or ABI changes. Reloaded wbig12 and matched [ten rounds](rounds.txt) |
