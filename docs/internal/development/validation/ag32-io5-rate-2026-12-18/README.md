# Independent IO5 bursts on Diretta v0

The Q32 accepted **7.5 MHz bursts** through the IO5 global buffer with
PIN21 configured for 6 MHz. A register toggled on every requested rising
edge. Four 512 × 18 RAMs passed in both directions and with both clock
inputs active on disjoint address ranges. The 7.5 MHz setting bounds the
tested burst profile. USB pauses prevent a continuous-rate claim.

## Using the clock

Use the source CLI, its board configuration crate and a development
engine with `pin_clock.second_pin = 5` and `pin_clock.second_max_hz = 7500000`.
The [local Apple Silicon package](archive.sha256) has these capabilities.
The published 2026.12.10-r2 package predates them.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, second = "IO5", second_max_hz = 7500000 }
lut_adders = true
```

The optional limit applies to `clk2`. The CLI includes it in the cache key
and sends it to the engine as `pin_clock2_hz`. A request requires both
buffers after synthesis. Register setup budgets and launch rates follow
the two classes separately even though the router shares a logical clock
net. Omitting the limit retains the previous 10 MHz budget on the second
class. The processor still runs at 10 MHz from HSE8. The aggregate timing
report cannot establish a pad's electrical limit or resolve asynchronous
RAM collisions.

## Measurements

Logic Pro 8 D4 sampled IO14 at 250 MS/s with the 3.3 V threshold setting.
The toggle probe XORs two registers, with PIN21 idle during measurement.
Each IO5 rising edge makes one IO14 transition. The table counts intervals
within each burst. A 4 ns sample grid accounts for adjacent period bins.

| Nominal IO5 | Requested and observed rising edges | Regular periods | Longer intervals |
| --- | ---: | --- | ---: |
| 4 MHz | 65,536 | 248 or 252 ns | 0 |
| 6 MHz | 65,536 | 164 or 168 ns | 107 |
| 7.5 MHz | 262,144 | 132 or 136 ns | 1,023 |

The longest interval in the retained 7.5 MHz burst was 204 ns. A separate
exploratory run had a 55 µs pause. The 6 MHz capture includes a 428 µs
pause. Tigard released IO5 high after closing, adding one isolated
transition after all three bursts. The verifier requires that transition
and excludes it from the pulse counts. Keep the adapter open between
write and read bursts.

| CLI build | What the checker observed on IO14 |
| --- | --- |
| write | IO5 filled four banks, PIN21 returned 250 frames with 16,250 transitions |
| read | PIN21 filled four banks, IO5 returned 256 frames with 16,640 transitions |
| mixed | IO5 filled two banks, PIN21 transformed the words into two return banks, IO5 returned 256 frames with 16,640 transitions |
| negative | Inverting one expected bit on the second return path left only the 256 reference transitions |
| overlap | IO5 writer and PIN21 reader ran together for four visible windows with 6,684 transitions |
| reverse | PIN21 writer and IO5 reader ran together for three visible windows with 7,798 transitions |

The checker increments once per matching word across all reader banks and
adds eight reference increments per 1,024 reader clocks. Bit 3 changes
every eight increments. A complete passing frame repeats 63 intervals
of eight clocks, one of 136 and one of 384. The negative control leaves
one interval of 1,024 clocks.

In both concurrent probes, the writer first fills logical addresses
0–255 and then alternates data at addresses 256–511. Each bank permutes
its own address bits identically for both ports. The reader repeatedly
checks 0–255. Writer counter bit 15 masks the checker at the **output pad**
so the windows show both clocks advancing. Window length follows 32,768
writer cycles and the pattern within each window follows the reader.
Only the boundary intervals can be clipped. This checks the read half
during write activity. The separate full-bank tests cover readback of
all addresses. Same-address collisions and arbitrary register crossings
remain outside the profile.

## Reproduction

Run `python3 verify.py` here. Supply the extracted `bin/ag32-fabric` as
the first argument to rerun the seven builds with their winning placement
seeds, compare every image byte and repeat three compiler refusals.
[projects.zip](projects.zip) includes each CLI configuration, core,
generated wrapper, constraints, request, image and logs. The verifier
also checks three CLI refusals, the [archive smoke test](package.log),
and [recovery rounds](rounds.txt). The [traces](../ag32-evidence/ag32-io5-rate-2026-12-18.sha256) store a SHA-256
of the original Logic CSV, its initial level and 32-bit little-endian
sample deltas including capture end. The verifier reconstructs the CSV.

For a bench repeat, initialize a Diretta Rust project with the source CLI,
copy [main.rs](main.rs) to `src/` and install one archived `weird.toml`
and its `probe.v` under `fabric/`. Set `WEIRDO_AG32_FABRIC` to the
extracted package and `WEIRDO_AG32_PROBE_CFG` to `ag32/agrv2k-tigard.cfg`.
Use `weirdo build` and `weirdo run --no-monitor` with UART TX held low.
Check the startup marker at 0x20001020 before handing channel B to the
stimulus program. The bench uses Tigard V1.1 SRST wired to IO5 as an input,
UART TX wired to PIN21, and IO14 as the only output. Disconnect other
drivers and close OpenOCD before running [pulse.c](pulse.c).

```sh
cc -O2 pulse.c -o pulse $(pkg-config --cflags --libs libftdi1)
printf '400000 65536 1\n600000 65536 1\n750000 262144 1\n' | ./pulse "$TIGARD_SERIAL"
```

Those three lines reproduce the toggle stimulus. The first field is the
libftdi baud argument, the second is the rising-edge count and the third
is one sample per half-cycle. Use the measured output to determine rate.
The helper selects only channel B by description and serial and holds the
SWD pins at their idle pattern. For RAM use 750000 as the baud argument.
Drive PIN21 with 0x55 bytes at 12 Mbaud, 8N1.

- For write, mixed, negative and overlap, send 512 IO5 pulses before
  releasing UART break. Write then uses 51,201 UART bytes. Mixed and
  negative use 256 bytes followed by 262,144 IO5 pulses.
- For read and reverse, send 256 UART bytes first. Read then uses
  262,144 IO5 pulses.
- For overlap and reverse, send 196,608 UART bytes and start 262,144 IO5
  pulses about 40 ms into the transmission. The alignment varies with USB
  scheduling. Shorter UART trials sometimes missed the observation windows.
  The verifier checks the retained captures with their observed alignments.

| Board and boot path | Rust | Embassy, Arduino and MicroPython | CLI and recovery |
| --- | --- | --- | --- |
| Experimental Diretta Q32, DAP SRAM | Blocking, executor none, seven CLI loads with startup marker 0x50494e43 | Unavailable in this profile, unchanged | No flash, HAL, ABI or template changes. Restored wbig12 and matched ten rounds |
