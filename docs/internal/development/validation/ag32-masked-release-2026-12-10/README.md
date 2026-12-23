# Masked RAM managed release

[ag32-fabric-2026.12.10-r1](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.10-r1)
packages the registered x18 masked-memory profile and its admission checks for
four hosts. The CLI now defaults to this version and pins it in new Diretta
projects. Earlier manifests stay unchanged. The engine tag points to
`3c3bd4b0c5c6c29a472537a8dffb7c730518c417`; CLI integration follows in the same
draft PR. The release is a prerelease. R2 retains GitHub's Latest designation.

## Packaging and source checks

Each initial candidate engine was cleaned and independently recompiled, then
its archive rebuilt byte-identically. A later data-only review correction
changed the new masked memory's read-register initialization declaration from
`any` to `zero`, because the native map does not implement programmable
read-register initialization. All Rust, lockfile and Yosys build inputs, and
all four binary hashes, remained unchanged. The final corrected archives were
each packed twice with identical bytes and checked against their entire staged
payload. This final step did not recompile the unchanged Rust binaries.
`repack-qualified.py`, initial and final logs, and both qualification records
retain that distinction.

| Host | Final archive SHA-256 |
| --- | --- |
| macOS ARM64 | `6d768676e08665e32e356711052f29bd9a56f9f993338f784fbde1c12b7035d2` |
| macOS x86_64 | `67627d7c4e6ca92f6f85f1a0e39af023f019edd7c7ad2383e4eca92901812af5` |
| Linux x86_64 | `e9061a6deddbdda6befc9b89f660d554d54256ce5efe5c701b4d5a48ec2f0326` |
| Linux ARM64 | `fb45dbabccb7908c9d1c9deae285d8bed2f491a051fed912ed08c8c00786be93` |

Every corrected archive performs real synthesis and reproduces all five
reference images under `corpus/`: scope, pin clock, registered gated clock,
masked x18 RAM and native full-word x18 RAM. macOS ARM64 runs natively,
x86_64 uses Rosetta, and both Linux hosts run in Ubuntu containers. Linux
packages target glibc 2.28. GitHub digests and sizes match all eight published
assets. The final native archive also reproduces the streaming image below.
Hosted CI is unavailable because of billing. Linux ARM's archive execution is
a local container check, not an execution step in the hosted x86_64 workflow.

Source checks pass 128 unit tests, five golden builds and 1236 parity tests.
Five engine hardware/research tests remain ignored. CLI checks pass five
library, 97 command and 56 board tests, with 20 command tests ignored. CLI and
engine all-target Clippy pass with warnings denied. The unchanged host-only
AG32 release checks pass SDK, relocation and refusal checks using a fake probe.
Dependency audits, formatting, Markdown links and the 48-page documentation
build pass. Logs retain the checks and existing dependency warnings.

## Fresh managed hardware checks

The tested CLI created three projects and exported its bundled SDK. Each of
their 761 SDK files matches the final repository byte-for-byte. Development
fabric, SDK and Yosys overrides were removed. Only the existing Tigard probe
configuration was selected. The build log records the download from the final
release URL. `managed-environment.json` identifies the exact CLI binary.
Projects, generated designs, requests, firmware ELFs, fabric images, build and
upload logs, raw serial results and SDK hashes are retained here. Uploads use
ordinary `weirdo run <ELF> --no-monitor` into SRAM.

| Project | Hardware result | Fabric SHA-256 |
| --- | --- | --- |
| masked | Ten requests, 552960 comparisons, zero errors | `013231daa25b78175eb098d1f5269e8e1ca115b40d12d397c8986d8934dce9a7` |
| stream | Three requests, 30000000 comparisons, zero errors | `09c4205b074f4b182483ca305ea9e869880ae2f895b20ad8c5a90b515665436d` |
| wbig12 | Ten rounds of 1000 updates, lane, immediate sum and CRC checks, zero errors | `52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff` |

The masked CPU probe covers all 512 addresses, nine walking address bits,
eighteen walking data bits and all four masks. It first initializes every
word. The preceding [native and inferred source checks](../ag32-masked-ram-2026-12-10/README.md)
contribute another 1105920 passing comparisons on their retained firmware.

The streaming RTL drives the registered interface every clock at 10 MHz. Its
four phases write a complete word, preserve both lanes, update the low lane,
and update the high lane. A read-first scoreboard checks the old value. It
skips the first 2048 transactions and pipeline warmup, then counts ten million
comparisons per request. A diagnostic negative image XORs bit zero of the
expected value. All ten million negative comparisons fail. `negative/`
retains that exact RTL, firmware, image and raw result, verifying that the
counter detects errors. The accepted streaming firmware here was built fresh
with the final managed release, separately from the earlier diagnostic run.

`wbig12` preserves its original RTL hash
`4bc1bcfc7c6913f953eafe7d545aa767d647e3a6a2a44c2b2e2e965d1ac16652`.
All twelve xorshift lanes update together and their sum remains combinational.
The board was left running this fresh managed SRAM image. No persistent writes
or recovery changes occurred.

## Qualification limits and runtime impact

Masked RAM support is Q32, X13Y4, HSE 8 MHz, one 10 MHz fabric clock, x18 Port A
and inactive Port B. Data, address, mask and strobe are explicitly registered
together in the RTL; mapping inserts no pipeline. Readout retains the memory
output register and an observation register. Startup RAM contents are not
qualified. Initialize each word before masked use. The failed unregistered
profile remains refused outside research mode. This work identifies no
particular faulty PIP and establishes no general direct-ingress timing repair.

General pin/global clocks, independent domains, unrelated-clock constraints,
placement/refinement/spreading, unconstrained direct-memory placement, other
RAM widths/modes/cross-port collisions and processor bus rates above 200 MHz
remain open. Only Diretta Q32 is physically qualified. Other package boards
and a fast oscilloscope are unavailable. See the
[roadmap](../../firmware/ag32-toolchain/roadmap.md).

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, registered masks and original-cycle wbig12 | Fresh managed hardware-passed | Unsupported AG32 adapter | Unsupported | Unsupported | Four-host release, current default, generated pin, SDK and relocation checked | SRAM only, no persistent change |
| Diretta Q32 flash and other RAM/clock profiles | No new qualification | Unsupported | Unsupported | Unsupported | Existing limits retained | Existing SWD recovery unchanged |
| L48/L64/L100 | No hardware available | Unsupported | Unsupported | Unsupported | No new claims | Not affected |

No C ABI, HAL, startup or persistent recovery contract changes. Run
`python3 check-results.py` here to check retained hashes, image CRCs and raw
hardware counts offline.
