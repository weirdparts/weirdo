# Managed AG32 release 2026.12.10

The four-host release is published at
[ag32-fabric-2026.12.10](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.10).
New Diretta projects pin it, and an unpinned AG32 project selects it. R2 remains
available through its unchanged manifest. The release is marked prerelease
while the board and PR remain experimental; it does not replace R2's GitHub
Latest designation.

The engine tag points to `1eb07a216157355d6fba1a61576dee97a8ba0dc0`.
The CLI manifest integration follows that engine commit in the same PR.

## Release checks

Each host archive was built, the engine crate was cleaned and recompiled, and
the archive was rebuilt byte-identically. Dependencies and the static Yosys
library were retained between the two builds. Each unpacked archive advertises
the registered IO5 enable and independently synthesizes, places, routes and
encodes all three frozen inputs under `corpus/`.

| Host | Archive SHA-256 |
| --- | --- |
| macOS ARM64 | `fa6d92476f87140631c845fde016a7bdc459a4e1f5c230f4b1872ac5baef5910` |
| macOS x86_64 | `86562166ab84a7f2d798c0b54eca9c2d4f3ba0dcf386e9946a46956dcaec5c4a` |
| Linux x86_64 | `d4c150407d20084eecbeb3e2e921cd09ec06175a2be182f63a1a31a2ffecf81e` |
| Linux ARM64 | `0edcc5f3b8de40eb00e6a52422c04639c7ab36a4bb42c988d11989fd4b6ec139` |

macOS ARM64 ran natively, macOS x86_64 under Rosetta, and both Linux hosts in
Ubuntu 24.04 containers. Linux packages target glibc 2.28. GitHub's SHA-256
digests and sizes match all eight published archives and checksum files.
`qualification.json`, `published-verified.json`, the packaging scripts and
per-host logs retain the checks. An initial Linux smoke failed because Docker
could not access a `/tmp` bind mount. The retained archive then passed from a
shared workspace path. The failed log remains available.

Every archive reproduces these images, including the preceding scope regression:

| Frozen input | Seed | Fabric SHA-256 |
| --- | ---: | --- |
| scope | 3 | `adfc283ca644d6a98ef1f38cf1e1504a5068a8ee0f4d75acbf06aae9b0c999ec` |
| PIN21 clock | 1 | `8c12c39d093f38c96493135e0a6a9cc6bb018086d5911febde77785b8e252691` |
| PIN21 clock with registered IO5 enable | 1 | `6e357c31cd021d91e654cfd8712b49f50f6f741f9cd5a6c91b906f65ac5613c3` |

The full combined engine checks pass 126 unit tests, one replay binary test,
1236 parity tests and four unchanged golden builds. Seven hardware or research
tests remain intentionally ignored. The [routing-feedback record](../ag32-feedback-2026-12-10/README.md)
retains those logs and its paired measurements. Final CLI checks pass 5 library,
97 command and 56 board-configuration tests, with 20 command tests intentionally
ignored. `check-ag32-release.sh` executes the unchanged host-only body of
`scripts/check-ag32.sh` against the separately built release CLI, including
bundled SDK, relocation and refusal checks. Its fake probe does not touch
hardware. All dependency audits pass with the existing yanked-version warnings
retained. Formatting, documentation links and the 48-page site build pass.

## Fresh managed CLI on Diretta

Three projects were created by the new CLI. `WEIRDO_SDK`, fabric, OpenOCD and
Yosys overrides were cleared. The real build log records the download from the
published release URL. All 755 vendored SDK files in each project match the
final repository byte-for-byte. `managed-environment.json` identifies the tested
CLI binary and cleared overrides. Only the Tigard probe configuration is set.
Firmware, fabric images, generated designs, requests and ordinary build/upload
logs are retained for each project. Uploads use `weirdo run <ELF> --no-monitor`.

The ungated clock's first-success seed was 3, producing
`a51159a6f9f446dc92f483e67374fc7055d17c87b0ede3576410508d5962dc1d`.
It independently passes all 8840 expected transitions. The gated build selected
seed 1 and reproduces `6e357c31cd021d91e654cfd8712b49f50f6f741f9cd5a6c91b906f65ac5613c3`.
It also passes 8840 transitions, produces zero transitions when enable is
asserted with the clock already high, and zero from 5000 clock edges while
disabled. Both tests use Logic Pro8 channel 4 on IO14 at 10 MS/s and 3.3 V.
The seven enabled patterns, UART rates, 1.2-second acquisition delay and retained
UART handle follow the [source gate record](../ag32-pin-gate-2026-12-10/README.md).
The first separately started ungated capture was diagnostic; acceptance uses
only the seven captures listed in `captures/pin-clock-results.json`.

Both clock projects start the processor with PIN21 held low throughout upload.
The alive marker was explicitly cleared to zero before each upload, then read
as `0x50494e43`, with fabric status `0x000f0002` and CLK_CNTL `0x76`.
The gated project also holds IO5 low. The control OpenOCD is stopped before
every normal CLI upload. It supplies no image loading RPC. An initial running
target read failed; accepted status reads halt, inspect and resume through
separate commands, as retained in the stopped-status logs.

The fresh `wbig12` build selects seed 3 and reproduces the original qualified
image `52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`.
Its generated RTL remains
`4bc1bcfc7c6913f953eafe7d545aa767d647e3a6a2a44c2b2e2e965d1ac16652`.
All twelve xorshift lanes update in parallel and the sum remains combinational.
Fabric timing is 39.79 MHz and processor-lane timing 16.90 MHz against 10 MHz.
The new bundled-SDK firmware is
`6b033ab0807aacb5c632460abe088076ed15257182ea79529bc56091e4ee3ed4`.
Ten fresh hardware rounds each pass 1000 parallel updates, lane readback,
immediate sum and CRC checks, with zero errors. The board is left running this
managed `wbig12` SRAM image. No persistent programming was performed.

Run `python3 check-release.py` here to verify the retained hashes, six image
CRCs, sixteen accepted capture checks and ten dense hardware rounds. The
packaging scripts retain their original local paths; adjust their root and
output constants before repeating a release build on another machine.

## Limits and runtime impact

This release qualifies Q32 PIN21/buffer 0, at most 500 kHz, ordinary flip-flops
at X19Y12, optional registered IO5 enable and SRAM boot. It adds no general pin
clock routing, independent clock domains, unrelated-clock phase constraints,
new RAM modes, processor-bus rates above 200 MHz or package/electrical claims.
The existing [native 512 x 18 RAM](../ag32-native18-2026-12-10/README.md) and
[512 x 16 composition](../ag32-ram16-2026-12-10/README.md) qualifications remain
bounded to their recorded shapes. Timing-driven placement, local refinement
and general congestion-aware spreading remain open. L48/L64/L100 boards and a
fast oscilloscope are unavailable. The [roadmap](../../firmware/ag32-toolchain/roadmap.md)
keeps these software gaps separate from unavailable hardware qualification.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, bounded pin clock and registered enable | Hardware-passed fresh managed projects, including stopped-clock startup | Unsupported AG32 adapter | Unsupported AG32 adapter | Unsupported AG32 adapter | Four-host packages, capability refusals, bundled SDK, new default and relocation passed | SRAM only, persistent recovery unchanged |
| Diretta Q32 SRAM, original-cycle wbig12 | Ten fresh hardware rounds passed | Unsupported | Unsupported | Unsupported | Fresh default-managed build reproduces qualified fabric image | SRAM only |
| Diretta Q32 flash | Not affected by this packaging update; external-clock profile refused | Unsupported | Unsupported | Unsupported | Existing flash support retained; no new persistent qualification | Existing SWD recovery unchanged |
| L48/L64/L100 and other clock profiles | No new hardware qualification | Unsupported | Unsupported | Unsupported | Existing support limits retained | Not affected |
