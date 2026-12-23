# Automatic single-array RAM placement

The source engine now builds the previously failing direct-read RAM without
an RTL `BEL` attribute. It chooses X13Y4 before placing dependent slices, so
both ingress and egress packing see the same RAM ownership. The ordinary
placer still imports and binds the constraint. No readout register or clock
latency is added.

The released 2026.12.10-r1 engine fails placement on the retained unconstrained
seed-3 design. The patched engine, using the same source data and released
Yosys, synthesizes and builds it successfully. Its image is byte-identical to
the [explicitly placed qualification](../ag32-ram-modes-2026-12-10/README.md):
`9349cba3b72caebd808b350b3fe0ea99b44d7832a523f496aec009aeed3efebe`.
The paired logs distinguish placement failure from a routing conclusion.

A fresh project created with the R1 CLI uses the unpacked source-engine
override and R1's bundled Yosys. Ordinary `weirdo build` chooses seed 3 and
reproduces that image. `weirdo run <ELF> --no-monitor`, with the same override
and Tigard configuration, uploads the firmware and fabric to SRAM. Ten serial
requests pass 138240 comparisons across all 512 addresses, nine walking
address bits and eighteen walking data bits. Every word is initialized before
readback. Startup contents are not tested. `environment.json` identifies the
CLI and candidate engine; `project/`, `managed/`, `rounds.txt` and `results.json`
retain the exact project, firmware, image and observations. The board is left
running this SRAM probe. No persistent writes occur.

The change applies to a single unconstrained Q32 array. Existing explicit
placements stay unchanged. Multiple arrays retain their separate admission and
allocation path. Dynamic masks must pass their existing admission guard before
automatic selection, so the fix does not broaden masked-memory qualification.
A unit regression checks constraint ownership, explicit-site preservation and
the multiple-array boundary. A sixth end-to-end golden fixture retains the
actual unconstrained synthesis and hardware-qualified image; the preceding
five images must stay unchanged.

The 129 unit tests, replay-binary test, six golden builds and all 1236 parity
tests pass. Five
unit hardware/research tests and two Yosys-dependent pin-clock probes remain
ignored. All-target Clippy with warnings denied, formatting, Markdown links
and the 48-page documentation build pass. The initial golden recording used
an intermediate netlist by mistake; re-recording raw synthesis produces the
qualified image. Both logs are retained. The initial parity run exhausted disk
space while emitting temporary device databases. Completed, regenerable device
caches were removed, with their paths and sizes recorded, before rerunning.

The immutable R1 release assets and CLI pin remain unchanged. This improvement
currently requires the source engine override. It does not qualify other RAM
widths, port modes, collisions, clock domains, packages or higher clock rates,
and is not a general timing-driven or congestion-aware placer. The broader
[roadmap](../../firmware/ag32-toolchain/roadmap.md) remains open.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, single direct-read x18 array at 10 MHz | Fresh source-engine project hardware-passed | Unsupported AG32 adapter | Unsupported | Unsupported | Normal build/run with explicit source-engine override; R1 SDK | SRAM only, unchanged |
| Other RAM profiles and persistent boot | No new qualification | Not affected | Not affected | Not affected | Existing admission retained | Existing recovery unchanged |

No HAL, C ABI, startup, runtime adapter or persistent recovery changes. Run
`python3 check-results.py` here to verify retained synthesis, image CRC,
hardware counts and artifact hashes offline.
