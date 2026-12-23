# PIN21 memory at all four Q32 sites

A Diretta v0 returned the expected data at X13Y1, X13Y2 and X13Y3 in
27 direct builds and three normal CLI projects. X13Y4 retains the earlier
[shared clock](../ag32-pin-ram-2026-12-15/README.md),
[system clock](../ag32-split18-2026-12-15/README.md) and
[two external clock](../ag32-dual-pin-2026-12-16/README.md) results.
The [shared-clock](../ag32-pin-ram-banks-2026-12-17/README.md) and
[split-clock](../ag32-split-ram-banks-2026-12-17/README.md) extensions
use up to four sites simultaneously. The tests here use one uninitialized
512 × 18 array, full-word writes on B and synchronous reads on A.

## Using it

Set `BEL` on the memory. For example, the following array uses the second
site with independent clocks.

```verilog
(* ram_style="ag32_split18", BEL="X13Y2_BRAM" *) reg [17:0] words [0:511];
always @(posedge clk2) if (we) words[waddr] <= data;
always @(posedge clk) q <= words[raddr];
```

Use the [external clock configuration](../../firmware/ag32-toolchain/rust-toolchain.md#using-io5-as-an-independent-clock)
to get `clk` from PIN21 and `clk2` from IO5. For one shared clock use
`ag32_sdp18` and `clk` on both ports. The split profile can also use
`MCU_BUS_CLOCK` with PIN21. In that case IO5 is available as a registered
enable for PIN21. Each input must come from the clock domain of its port.
Keep same-address operations apart on independent clocks.

Use an engine listing the chosen BEL under `pin_clock.external_ram_sites`
in `ag32-fabric --capabilities`. The [archive digest](archive.sha256)
identifies the local Apple Silicon development build. Its filename contains
the existing version string. The published R2 package lacks these changes.

## Observations

Each row below covers a separate image at each of the three new sites.
Counts are transitions on IO14. The free-running processor clock starts
before capture, so those runs have variable lengths.

| Probe | X13Y1 | X13Y2 | X13Y3 |
| --- | ---: | ---: | ---: |
| IO5 writes, PIN21 reads | 16,250 | 16,250 | 16,250 |
| Same, with one expected bit inverted per word | 250 | 250 | 250 |
| PIN21 writes, IO5 reads one frame | 65 | 65 | 65 |
| System writes, PIN21 reads | 16,250 | 16,250 | 16,250 |
| System writes, gated PIN21 reads | 16,250 | 16,250 | 16,250 |
| PIN21 writes, system reads | 1,198,131 | 1,347,861 | 1,098,264 |
| Gated PIN21 writes, system reads | 1,173,140 | 1,048,361 | 1,173,141 |
| Both ports on PIN21 | 16,250 | 16,250 | 16,250 |
| Both on gated PIN21, including read-first collisions | 16,250 | 16,250 | 16,250 |

In the CLI runs the IO5 writer at Y1, the gated collision probe at Y2 and
the system writer at Y3 each produced 16,250 transitions. Each application
reached marker `50494e43` after board initialization. All captures with a
stopped reader had zero transitions. A running system reader continued to
report frame markers while the PIN21 writer was gated off.

Logic Pro 8 sampled IO14 on D4 at 10 MS/s with a 3.3 V threshold. Use
Tigard UART TX on PIN21 and [Tigard SRST on IO5](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg).
Hold UART break while loading. For IO5 writes keep break asserted for
560 host steps before releasing it. For IO5 reads pulse 1,024 times after
the UART burst. Steps have 1 ms high and low sleeps plus command latency.
Send 51,200 bytes of 0x55 as 8N1 at 12 Mbaud for 256,000 rising edges.
Shared-clock tests send one extra byte to drain the pipeline. For gated
runs send a burst with IO5 low before the burst with IO5 high. In a
split-clock test let the writer finish before scoring the readout.

Each 1,024-cycle frame checks 512 words. Eight successful comparisons
toggle the output once. Eight independent marker increments add one
transition per frame. The comparator control leaves only the marker.
For system readers, capture before and after writing. The verifier checks
the sequence of all gaps after writing, including both partial frames.
A released UART break can write one word before the main burst.

## Routing and reproduction

The earlier [vendor reference](../ag32-split-ram-clock-2026-12-11/README.md)
proved the physical arrays. The new graph adds a clock branch for each
lower row, full-width read exits and the B write-enable path. Bit generation
looks up the corresponding mux and selector at the occupied row. The
four-branch graph has a distinct digest. The ordinary Y4 and two-array
processor graphs retain their original digests. A mismatched clock branch,
wrong site, extra memory or unsupported port profile fails validation.

Run `python3 verify.py` in this directory for the offline checks. Pass the
extracted `bin/ag32-fabric` as the first argument to rebuild each image in
a fresh directory with the recorded seed and rerun the 11 refusals.
[projects.zip](projects.zip) contains wrappers, PCFs, requests, images,
logs and direct routes. The three CLI entries also include the config and
core for a fresh `weirdo init demo --board diretta --runtime rust` project.
Copy [main.rs](main.rs) to `src/main.rs` and the selected core to
`fabric/probe.v`. Point `WEIRDO_AG32_FABRIC` at the extracted directory.

The 56 traces use a lossless encoding to keep the long continuous captures
small. Each gzip stream stores the original CSV SHA-256, the initial level
and little-endian 32-bit sample deltas. The last delta reaches capture end
without changing the level. The verifier reconstructs and hashes every CSV.
The three historical X13Y3 refusal inputs now reproduce the corresponding
positive images when the selected engine advertises this capability.

| Board and boot | Rust | Embassy | Arduino | MicroPython | Weirdo | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32, experimental DAP SRAM, HSE8, 10 MHz system clock | Blocking, hardware passed | Unsupported for this profile | Unsupported for this profile | Unsupported for this profile | Source CLI and local package, three projects | Original-cycle wbig12 restored, ten matching rounds |

Startup, HAL, C ABI, flash behavior and generated defaults are unchanged.
The tests establish neither an IO5 rate limit nor asynchronous collision
behavior, simultaneous use of these four arrays, dynamic write masks or
initialized external-clock RAM.
