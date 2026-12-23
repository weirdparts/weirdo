# Full-word RAM read-during-write policies

The source mapper now implements the `OLD`, `NEW` and `NO_CHANGE` choices
advertised to Yosys. Released December 10 R1 silently selected native read-first
behavior for all three. A fresh ordinary R1 CLI project fails 13824 collision
snapshots for each of write-first and no-change. Filling and reading the memory
still passes, which explains why the earlier address/data probes missed this.

The fix keeps native RAM in its qualified read-first configuration. A registered
write selector and data bypass implement write-first; a registered prior output
implements no-change, including consecutive writes. These update on the same
edge as the memory. There is no additional logical read clock. Native
write-through configuration bits remain unqualified. Techmap uses `-autoproc`
to lower the added processes, and refuses unsupported policy names and negative
clock or enable polarity for the new policies.

## Hardware result

All tests use Diretta Q32, X13Y4, one 512 x 18 array, Port A, HSE 8 MHz and a
configured 10 MHz fabric clock. The Tigard loads firmware and fabric into SRAM;
no persistent writes occur. CPU tests use the normal R1 CLI and its SDK. The
fixed tests override only the fabric engine with the current source data and
the preceding source binary. That binary contains the same Rust implementation
as this change except the release version. Linked released Yosys performs real
synthesis. Exact inputs, mapped netlists, images, firmware and serial bytes are
retained under `cases`.

| Probe | Comparisons | Errors |
| --- | ---: | ---: |
| Released R1 read-first CPU control | 552960 | 0 |
| Released R1 write-first CPU | 55296 | 13824 collision snapshots |
| Released R1 no-change CPU | 55296 | 13824 collision snapshots |
| Fixed write-first CPU | 552960 | 0 |
| Fixed no-change CPU | 552960 | 0 |
| Fixed read-first cycle checker | 30000000 | 0 |
| Fixed write-first cycle checker | 30000000 | 0 |
| Fixed no-change cycle checker | 30000000 | 0 |
| Wrong-oracle write-first cycle control | 10000000 | 10000000 detected |

CPU collision tests establish three distinct words: previous output A, old
memory contents B and newly written B. Consequently OLD, NEW and NO_CHANGE have
different expected snapshots. The identical CPU firmware is used before and
after each policy correction. Each request covers all 512 addresses with 27
walking address/data patterns and checks initial readback, the prior output,
the collision snapshot and stored data separately.

The autonomous cycle checker writes A and B, reads A, writes B twice on
consecutive edges, then reads B. It checks the output following each relevant
edge against an independently computed oracle. Ten million comparisons complete
before the processor reads the counters. Each positive image passes three
requests. The negative image changes the oracle by one bit and detects every
comparison. This checks read latency and consecutive-write behavior; CPU
transactions alone would not establish either.

## Model and regression checks

`formal-source` retains six bounded eight-clock SAT checks, one for each policy
on each port against a reduced four-word read-first native model. Clock enable,
address, data and write enable vary freely. All six pass. `formal` retains the
same checks against `baseline-map.v`: OLD passes on both ports, and NEW and
NO_CHANGE fail on both. This is a bounded model result, not an unbounded proof
or Port-B hardware qualification. Zero initialization in the model is an
explicit assumption and does not qualify silicon startup contents.

The two new real-synthesis golden fixtures are `writefirst18` and `hold18`.
Their images exactly match the fixed CPU hardware images. Re-recording the
seven previous fixtures changes two OLD images because the added techmap
processes alter synthesis ordering. Neither contains policy logic, and both
retain their memory geometry and register counts. The replacements are accepted
only after ten hardware requests with their original retained firmware.

| Rebuilt legacy image | Hardware check |
| --- | --- |
| Unconstrained direct18 | 138240 comparisons, zero errors |
| Single-array word16 at 10 MHz | 128000 comparisons, zero errors |
| Registered native full-word release reference | 138240 comparisons, zero errors |
| PWM/Scope release reference | 20 captures of 512 samples, sample strides 1 and 3 |

Scope checks the wrapped trigger at index 211, zero pretrigger bytes, binary
samples and the settled period-10/duty-3 waveform. A duty-4 oracle is rejected
for every possible phase. Five other golden images retain their hashes.
`golden-images-before.json` and `golden-images-qualified.json` retain both sets.

Verification includes 132 engine units with five existing research/hardware
tests ignored, all 1239 parity cases, the replay-binary test, all nine golden
builds from real synthesis, all-target release Clippy with warnings denied,
and the 48-page documentation build. Final formatting is checked in the R2
release follow-up. The first parity run found a
stale assertion against a removed comment. A concurrent cache build exhausted
disk space during the next run. Both interrupted logs are retained; the final
run follows cache cleanup and is the qualification result.

Run `python3 check-results.py` for the offline serial, image CRC, model verdict,
firmware identity and artifact-digest checks. Operational scripts retain their
original local paths to document the session; adapt those paths before rerunning
hardware or Yosys checks.

## Qualification limits and runtime impact

Other clocks, widths, sites, memory/read-register startup contents, Port-B
writes on hardware and cross-port collision semantics remain unqualified. This
does not widen the separately admitted registered dynamic-mask profile or
qualify native write-through bits. Package and electrical qualification still
requires hardware absent from this bench.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, exact Port-A x18 profiles at 10 MHz | Hardware-passed CPU and cycle checks | Unsupported AG32 adapter | Unsupported | Unsupported | Source-engine override tested; R2 release qualification recorded separately | SRAM only, unchanged |
| Diretta Q32 SRAM, retained legacy RAM and Scope references | Hardware-passed replacements | Unsupported AG32 adapter | Unsupported | Unsupported | Exact frozen references rebuilt with real synthesis | Unchanged |
| Port B, other packages, clocks and boot modes | Bounded model only for B; otherwise no new qualification | Unsupported AG32 adapter | Unsupported | Unsupported | Existing admission retained | No new qualification |

No HAL, ABI, startup, runtime adapter or persistent recovery change.
