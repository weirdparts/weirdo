# IO5 gating on all five PIN21 buffers

On Diretta v0 Q32, a single 6 MHz PIN21 input can now use either IO5
gate mode on buffers 1 through 4 as well as [buffer 0](../ag32-combinational-gate-2026-12-18/README.md).
The default is buffer 0 with falling-edge sampling when an enable is
specified. An independent IO5 clock still requires PIN21 buffer 0.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, buffer = 4, enable = "IO5", enable_mode = "combinational" }
lut_adders = true
```

For full pulses in combinational mode, **change IO5 only while PIN21 is
low**. The gate implements AND. Changing IO5 while PIN21 is high can
create or truncate pulses. In registered mode hold IO5 stable around
the falling edge. The declared clock rate cannot enforce either condition.

The CLI checks `pin_clock.gated_buffers` and the requested mode before
using a cached image. The buffer and gate mode both contribute to the
cache key. An older engine supporting ungated buffers 1 through 4
accepted the default registered gate on buffer 0 and rejected gated
buffers 1 and 4. The project parser rejected buffer 5 and an independent
IO5 clock paired with PIN21 buffer 2.

## Routes

The [PIN21 paths](../ag32-pin-buffers-2026-12-18/README.md) already own
81 selector bits each. Reusing the buffer 0 gate route would collide
with PIN21 on buffers 3 and 4. Each route below starts with IO5 at
X22Y3 InputMUX02 and X21Y3 BufMUX01. The four following selectors
own 31 bits including zeros, separate from the selected PIN21 path.

| Buffer | X21Y3 RMUX | X21Y4 RMUX | X21Y4 OMUX | X22Y4 IOMUX | Native seed |
| --- | --- | --- | --- | --- | --- |
| 0 | 19 | 89 | 14 | 01 | [Earlier gate](../ag32-pin-gate-2026-12-10/README.md) |
| 1 | 19 | 94 | 15 | 03 | 42 |
| 2 | 19 | 88 | 14 | 05 | 7 |
| 3 | 19 | 94 | 15 | 07 | 1 |
| 4 | 09 | 29 | 04 | 09 | 1 |

To reproduce each [native reference](native/), use Supra 2026.03.b0 with
[top.v](native/top.v) in a fresh directory. Set `buffer` and `seed` from
the table.

```sh
af --setup --design top --top_module top --device AGRV2KQ32 --verilog top.v
for cell in gate clock_buffer; do
    echo "set_instance_assignment -extension -name FIXED_COORD -to $cell {22 4 $buffer}" >> top.asf
done
yosys -c af_map.tcl top.v
af --batch --mode NATIVE --seed "$seed" -X 'set db_io_name_priority true'
```

The verifier decodes the LZW payload of each native image to check the
IO5 selectors. It checks PIN21 separately against the earlier vendor
counter builds. Only source-built images went onto the board. With the
same placement seed, the two modes differed only at payload byte
`66170 + 696 * buffer`, mask 0x10 (set for registered), and in the CRC.

## Measurements

Tigard V1.1 UART TX drove PIN21. Channel B SRST drove IO5. Logic Pro 8
recorded IO14 on D4 at 250 MS/s with the 3.3 V setting. UART break held
PIN21 low during SRAM startup. The Rust program wrote 0x50494e43 on
successful initialization. The processor ran on its own 10 MHz clock.

The [stimulus](../ag32-combinational-gate-2026-12-18/stimulus.py) deliberately
pulsed IO5 with PIN21 stationary high to distinguish the modes, then
enabled IO5 after a falling edge and released PIN21. Finally 20,480 bytes
of 0x55 at 12 Mbaud supplied 102,400 rising edges. No output transitions
occurred during 32,768 IO5 pulses with PIN21 low or either disabled
20,480-edge PIN21 burst. These are digital burst tests. They do not
qualify continuous operation, setup or hold times, or electrical margins.

Each count below is the number of IO14 transitions in one phase of
a capture. Each row applies separately to all buffers in its first column.

| Buffers | Probe | Gate | IO5 burst with PIN21 high | PIN21 release | Enabled PIN21 burst |
| --- | --- | --- | ---: | ---: | ---: |
| 1–4 | Toggle | Registered | 0 | 0 | 102,400 |
| 1–4 | Toggle | Combinational | 65,536 | 1 | 102,400 |
| 1–4 | 132-tile ring | Registered | 0 | 0 | 775 |
| 1–4 | 132-tile ring | Combinational | 496 | 0 | 776 |
| 1, 3 | Common RAM | Registered | 0 | 0 | 6,499 |
| 1, 3 | Common RAM | Combinational | 4,159 | 1 | 6,500 |
| 2, 4 | Split RAM | Registered | 0 | 0 | 6,500 |
| 2, 4 | Split RAM | Combinational | 4,160 | 0 | 6,500 |

The ring changes output every 132 gated rising edges. Each RAM probe
checks 512 words at each of four sites per 1,024-cycle frame. Eight
marker increments and 512 successful comparisons produce 65 transitions
of counter bit 3. In the common-clock probe the final comparison is
registered one cycle beyond the frame. A registered gate starting at
step zero therefore produces 6,499 transitions in exactly 100 frames.
In combinational mode the release edge completes the preceding frame.
The split probe instead writes on system buffer 5, reads on the selected
PIN21 buffer and places the marker after the comparisons.

## Replay

Run `python3 verify.py` in this directory to check the [manifest](manifest.json),
reconstruct and hash each original CSV from [4 ns sample deltas](../ag32-evidence/ag32-gated-buffers-2026-12-18.sha256),
check the expected transitions and intervals, and verify image CRCs,
routing and clock selections. Pass an extracted `bin/ag32-fabric` as the
first argument to rebuild each image at its winning seed.

The [archive](projects.zip) contains the requests, HDL, constraints, images,
build and startup logs. The name suffix gives the buffer and mode, with
`r` for registered and `c` for combinational. The `div` and `q32-gate-all`
images used the standard DAP loader. The eight RAM projects used the
source CLI and a local [Apple Silicon package](archive.sha256). To repeat
a RAM test, initialize a Diretta Rust project and copy [main.rs](main.rs)
to `src/`, the archived `weird.toml` to the project root and `probe.v`
to `fabric/`. Set `WEIRDO_AG32_FABRIC` to the extracted package directory
and `WEIRDO_AG32_PROBE_CFG` to `ag32/agrv2k-tigard.cfg`. Run
`weirdo run --no-monitor` with PIN21 held low. Release UART break and
close both the UART and OpenOCD before running the
[stimulus procedure](../ag32-combinational-gate-2026-12-18/README.md#replay).

All 24 archived images reproduced byte for byte with the local package.
The package passed [83 regression builds](package.log), including both
gate modes on all five buffers across 132 tiles. The published release
has not changed.

| Board and boot | Rust | Embassy, Arduino and MicroPython | CLI and recovery |
| --- | --- | --- | --- |
| Diretta v0, AGRV2KQ32, experimental DAP SRAM | Blocking, executor none | Unsupported for this profile, unchanged | Source build and run. No flash, template, HAL or ABI changes. Restored wbig12 and matched [ten rounds](rounds.txt) |
