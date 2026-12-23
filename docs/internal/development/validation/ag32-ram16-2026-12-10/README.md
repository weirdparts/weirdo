# Two byte arrays for 512 x 16 RAM

The Diretta Q32 passes 128,000 complete-word write/read comparisons and
30,001,068 continuous read comparisons for a 512 x 16 shared-address memory.
Both read bytes arrive with one clock of latency at the selected 10 MHz rate.
The source CLI builds these normal projects with the released R2 fabric engine,
without fabric-engine, Yosys or OpenOCD overrides. The Tigard probe selection is
explicit for SRAM upload. No persistent storage was written.

This qualifies a composition of two byte memories. It does not qualify the upper
data lanes of a single physical x18 RAM, independent addresses on two arrays,
read/write collision behavior, live Port B, or other clock rates.

## Mapping and hardware checks

A single `reg [15:0] mem [0:511]` maps to one x18 physical memory. This uses the
upper physical data lanes whose read conduction is still unqualified. The tested
source declares separate `reg [7:0] low [0:511]` and `high [0:511]` arrays and
combines their outputs. Yosys maps these to two x18 primitives, each using its
low eight data lanes. The two retained mapping reports show the distinction.

The existing [two-array qualification](../ag32-parity-2026-12-09/README.md)
already admits this physical composition: Q32, HSE 8 MHz, one 10 MHz clock,
two x18 Port-A byte memories at Y4/Y3, constant clock/read enables, inactive
Port B and zero initialization. The normal build independently checks that
profile before allocation and before emission. Both build logs retain the
`qualified two-array Q32 byte RAM` decision and report zero unmapped or predicted
data pips. No engine admission rule was widened for this test.

| Test | Image SHA-256 | Result |
| --- | --- | --- |
| CPU write/read | `d2233d6bfd53420a94c7f2d6a412feab9eaa7d2be6f7969387e7bb7a0eb8d215` | 128,000 full-word comparisons, zero errors |
| Continuous reads | `2e5a1dad97b870572170c17226c366f3287699a6fa922061d6619de5d31c7c22` | 30,001,068 comparisons, one-cycle latency, zero errors |

The CPU test walks all nine address bits and all sixteen data bits across all
512 addresses, with alternating data polarity. Each request checks 25 patterns
for 12,800 complete-word comparisons. Ten requests pass. Read and write share
the same address register; the unused separate read-address register is not
part of this claim.

The continuous test fills both byte arrays with a pattern that distinguishes
all 512 addresses and both bytes. It then changes the read address every clock
and compares the result against the preceding address. It skips only the first
pipeline cycle. Missing, swapped or delayed byte outputs fail the comparison.
Three requests each exceed ten million comparisons and report zero errors.
Neither test observes read-during-write data, so collision modes remain open.

The first design reports 193.25 MHz physical Fmax and 119.43 MHz processor-lane
Fmax. The continuous design reports 57.88 MHz and 103.86 MHz respectively.
These are model results; hardware qualification here is at the selected 10 MHz.

`shared/` and `cycle/` retain their exact projects, generated requests and source,
linked firmware, uploaded fabric images, build/upload logs and raw serial lines
in JSON. To rebuild, create a Diretta Rust project with `weirdo init` and replace
its generated project files with the corresponding `project/` files. The
bundled SDK comes from the CLI. Keep the selected R2 toolchain pin. Placement
seed pools can select another successful seed, so retain the actual uploaded
image when comparing hardware results.

Run `python3 check-results.py` to verify all serial counts, image hashes, build
profiles and retained artifact digests. The board was restored to R2 `wbig12`;
its restore round has 1000 parallel updates per lane, equal CRC and zero errors.
The original combinational sum timing is unchanged.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32, 512 x 16 byte-array composition, SRAM | Hardware-passed blocking runtime, CPU tests and continuous one-cycle reads above | Unsupported: no AG32 executor adapter | Unsupported: no AG32 runtime | Unsupported: no AG32 runtime | Normal generated project and source CLI with released R2 engine passed | Not affected: SRAM only, no persistent write |
| Diretta Q32, flash | Not tested for these exact designs; no new persistent claim | Unsupported | Unsupported | Unsupported | Existing flash workflow unchanged | Existing recovery unchanged |
| Other packages or wider native RAM modes | Unqualified by this record | Unsupported | Unsupported | Unsupported | Existing availability unchanged | Not applicable |

No HAL, ABI, startup, linker, board resolver, synthesis rule or release package
changed for this qualification. The [roadmap](../../firmware/ag32-toolchain/roadmap.md)
keeps the remaining native RAM modes and package/electrical limits explicit.
