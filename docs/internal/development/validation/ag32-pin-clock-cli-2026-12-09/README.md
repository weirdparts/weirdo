# PIN21 clock through the CLI

The current source CLI builds and runs an autonomous counter on Diretta Q32
using `fabric.external_clock = { pin = "U0_RX", max_hz = 500000 }`.
This is a development qualification. The released R2 engine does not implement
this request, and capability discovery rejects it before probe access.

The project uses the bundled SDK, the normal board resolver, an SRAM image,
`weirdo build`, and `weirdo run --no-monitor`. A local engine override selects
the development engine. Its generated request retains the processor PLL at
10 MHz and specifies the independent PIN21 maximum rate at 500000 Hz.
The unmodified fabric image is SHA-256
`8c12c39d093f38c96493135e0a6a9cc6bb018086d5911febde77785b8e252691`.
The engine admits the [bounded buffer-0 profile](../ag32-clock-buffers-2026-12-09/README.md),
including its tile 19,12 restriction, exclusive input route and no BRAM.
This does not admit arbitrary pin clocks or additional clock domains.

## Hardware observations

Tigard's existing UART wire drives PIN21. Logic Pro8 channel 4 observes PIN14
at 10 MS/s with the 3.3 V IO setting. No other output connection was established.
The counter is eight bits in the project, but these captures qualify its least
significant output only.

| Stimulus | UART baud | Bytes | Expected transitions | Observed |
| --- | ---: | ---: | ---: | ---: |
| 0x55 | 115200 | 320 | 1600 | 1600 |
| 0xaa | 115200 | 320 | 1280 | 1280 |
| 0x00 | 115200 | 320 | 320 | 320 |
| 0xff | 115200 | 320 | 320 | 320 |
| 0x55 | 9600 | 64 | 320 | 320 |
| 0x55 | 1000000 | 1000 | 5000 | 5000 |
| Idle | 115200 | 0 | 0 | 0 |

All 8840 transitions match. The fastest UART pattern supplies a 500 kHz clock.
`python3 check-captures.py` verifies the counts, CSV digests and image digest.
The first attempt sent stimuli immediately after starting acquisition and captured no edges;
`early-captures-before-acquisition/` preserves that failed procedure. A controlled repeat keeps the same UART handle open across SWD upload, waits
1.5 seconds after starting acquisition, and observes all 1600 expected transitions.
`retained-uart-delay/` preserves that control. The seven-pattern passing
repeat waits 1.2 seconds after starting acquisition, opens the UART, sends the
pattern, flushes it and waits 0.2 seconds before stopping acquisition.

Processor startup also passes with PIN21 held low by UART break throughout
SRAM loading and `board::init()`. The alive marker at 0x20001020 was explicitly
cleared and read back as zero before loading. After normal CLI upload it reads
0x50494e43, configuration status is 0x000f0002, and CLK_CNTL is 0x76.
Releasing break produces exactly one rising edge on the observed counter bit.
`startup-final/` and the clear/startup logs retain this check.
The CLI reports that autonomous cores use PIN21 rather than claiming the PLL
clocks them. No persistent storage or recovery configuration was changed.

The board was restored to the released R2 `wbig12` image. Its restore log and
round check retain 1000 parallel lane updates, equal expected/observed CRC and
zero errors. The sum remains combinational with its original cycle timing.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32, autonomous PIN21 clock, SRAM | Hardware-passed blocking runtime and stopped-clock startup above | Unsupported: AG32 executor adapter unavailable | Unsupported: AG32 runtime unavailable | Unsupported: AG32 runtime unavailable | Source CLI and bundled SDK hardware-passed; released R2 refuses this request; host relocation/refusal checks added to `scripts/check-ag32.sh` | Not affected: SRAM only, no persistent writes |
| Diretta Q32, autonomous PIN21 clock, flash | Unsupported: persistent clock-path qualification pending; configuration refused | Unsupported | Unsupported | Unsupported | Explicit refusal before probe access | Existing released recovery unchanged |
| Diretta Q32, existing PLL-clock designs | Regression checks and restored `wbig12` hardware round | Unsupported | Unsupported | Unsupported | Existing configuration and cache identity preserved | Not affected |
| Other packages, arbitrary pin/global clocks, gated/multiple source domains | Unsupported by this profile | Unsupported | Unsupported | Unsupported | Unavailable | Not applicable |

No HAL startup sequence, memory layout or C ABI changed. Analog pulse widths,
jitter, electrical limits and voltage/temperature corners remain unqualified.
Other package boards and a fast oscilloscope are unavailable on this bench.

The engine passes 124 unit tests, four unchanged golden builds and 1235 parity
tests in the working tree containing the separate placement experiment. Release
clippy passes all engine targets. Board configuration passes 56 tests; the CLI
passes five library and 97 command tests, with 20 hardware/development tests
ignored as before. The complete `scripts/check.sh` coverage passes in segments:
`check-all-final3.log` reaches rustdoc, and `check-all-tail.log` verifies the
corrected rustdoc formatting and the remaining host examples. Earlier failed
rustdoc output remains visible in the first log. The script now checks the AG32
HAL with its exact part feature rather than the D121-only workspace feature set.

The required checks also found two unconditionally applied ELF section names
that prevented macOS host tests from compiling. `flash_start` and `flash_program`
now retain their SRAM sections specifically on RISC-V. Device instructions,
startup, flash programming behavior and recovery are unchanged. This is a host
build correction, not a new persistent path.

All dependency audits pass, with existing yanked-version warnings retained in
the log. The documentation site builds all 48 pages and its links pass. Hardware
uploads use the real Tigard; `scripts/check-ag32.sh` uses a fake engine/probe for
its negative cases and relocation checks and never accesses hardware.

The subsequent [2026.12.10 release record](../ag32-release-2026-12-10/README.md)
completes measured placement, four-host packaging and fresh managed-CLI
hardware checks. New Diretta projects now pin 2026.12.10; R2 remains available.
