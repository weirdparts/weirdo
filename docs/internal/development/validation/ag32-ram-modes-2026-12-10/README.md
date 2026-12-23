# Native x18 RAM follow-up

Three normal projects use the unmodified managed 2026.12.10 engine, bundled
SDK and Tigard SRAM upload. No source-engine or SDK override is used. These
checks add two passing Q32, X13Y4, Port-A, 10 MHz shapes and retain two masked
write failures. They do not broaden physical admission or change `wbig12`.

## Read during write

The inferred memory has one shared read/write address. On a write edge the
read register captures the previous word. A one-clock-delayed write strobe
then captures that result into a stable snapshot, which firmware reads after
the transaction. The normal readout independently checks the new word.
The replay netlist connects all eighteen `core_ram.q` bits directly to the
single `ALTA_BRAM9K.DataOutA` bus, without a data bypass ahead of the snapshot.

Each request walks nine address bits and eighteen data bits across all 512
words. It performs 13824 old-word and 13824 new-word comparisons. Ten requests
pass 276480 comparisons with zero errors. This qualifies read-first behavior
for this exact single-port shape, not Port-A/Port-B collisions or other modes.
Seed 4's image is `95109a4975f4fbb6bcd03a74653bd4f9ccc8e8120de2a5ab0cc0785185160054`.

## Direct readout with explicit placement

The preceding [native x18 record](../ag32-native18-2026-12-10/README.md) retained
a direct word-to-bus placement failure. Adding the supported memory attribute
`BEL = "X13Y4_BRAM"` binds the BRAM before dependent slice placement. That
build succeeds with the additional `qout` register removed. Firmware passes
138240 address/data comparisons over ten requests. Seed 3's image is
`9349cba3b72caebd808b350b3fe0ea99b44d7832a523f496aec009aeed3efebe`.
The ordinary synchronous memory read remains; there is no extra readout register.
The automatic unconstrained placement limitation remains open. This is a
source-level placement solution, not a generic placer repair.

## Masked-write failures and source refusal

An inferred two-lane masked write splits into two physical memories. The
existing two-array byte-profile guard refuses it with `byte width`. No image
from that formulation was uploaded.

An explicit x18 primitive with two dynamic ByteEnA bits builds and uploads
through the same managed CLI, but fails hardware readback. The first request
performs 55296 comparisons over masks 00, 01, 10 and 11 and all 27 address/data
patterns; 28382 fail. Testing stops on that failure. The exact failing firmware,
image, generated design and raw serial result are retained under `native-mask18/`.
No cause, lane ordering or corrected native routing is established by this test.

At this stage the source packer refused connected nonconstant ByteEnA or ByteEnB inputs
before placement unless `AGRV2K_RESEARCH_UNSAFE` is explicitly set. Constant
controls retain their existing handling. A unit regression covers all four
pins, low/high constants and the research override. The immutable 2026.12.10
package does not contain that guard. A subsequent
[registered-ingress qualification](../ag32-masked-ram-2026-12-10/README.md)
now admits a bounded native/inferred masked-write profile. It does not qualify
the unregistered image retained here. Dynamic masks must not be used with
the original package outside separately qualified source experiments.
This distinction matters: a routed image is not a hardware qualification.

Each of the three emitted images rebuilds byte-identically from its frozen
request with replay inputs retained. Replay netlists are gzip-compressed;
decompress beside their metadata before using `agrv2k-pnr --meta`.
The restored managed `wbig12` image passes ten further 1000-step parallel
lane/sum/CRC rounds with zero errors. No persistent write occurs.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, read-first x18 and explicitly placed direct read | Hardware-passed normal managed projects | Unsupported AG32 adapter | Unsupported | Unsupported | Existing release and bundled SDK; exact projects retained | SRAM only, unchanged |
| Dynamic BRAM byte enables | Failed hardware; unsupported | Unsupported | Unsupported | Unsupported | Source-engine refusal added; released package still lacks it | No persistent change |
| Other RAM modes, clocks, packages or boot modes | No new qualification | Not affected | Not affected | Not affected | Existing limits retained | Not affected |

Run `python3 check-results.py` to check retained serial counts, mapped read
connectivity, image CRCs and artifact hashes. The broader clock, placement,
RAM-mode and electrical/package work remains in the
[roadmap](../../firmware/ag32-toolchain/roadmap.md).

The combined source checks pass 127 unit tests with five ignored, all 1236
parity tests and four unchanged golden builds. All-target Clippy passes with
warnings denied. The two earlier failures of the new unit test were fixture
errors, first missing constant metadata and then reusing a retired net alias;
both logs are retained. The final test uses the correct LUT geometry and unique
names. The retained failing hardware replay is refused by the source PNR, while
the read-first replay still routes successfully.
