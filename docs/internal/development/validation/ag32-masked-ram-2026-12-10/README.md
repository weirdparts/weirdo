# Registered x18 masked RAM

Both an explicit native primitive and an inferred single-block memory pass
552960 comparisons each on Diretta Q32. Ten requests per image cover all 512
addresses, nine walking address bits, eighteen walking data bits and all four
two-lane masks. Mask 00 preserves both lanes, 01 and 10 preserve the other
nine-bit lane, and 11 replaces the complete word. All 1105920 comparisons pass.
Each pattern first initializes every word with mask 11. Startup RAM contents
are not checked by these probes.

This qualifies a registered write interface at 10 MHz, on X13Y4, using x18
Port A and an inactive Port B. Data, address, mask and write strobe are staged
together for one clock before the native write. The pipeline is explicit in
the RTL. The technology map adds no hidden latency. Readout retains the
existing registered memory output and one further observation register.
Firmware sets the address and issues a settling transaction before reading.
No persistent programming occurs.

The original unregistered native image remains silicon-negative. The
[earlier record](../ag32-ram-modes-2026-12-10/README.md) retains its exact image
and 28382 failed comparisons. A subsequent diagnostic with that image shows
bit-7 mismatches even after full-word writes, while the two lane masks otherwise
preserve and update their expected bits. Registering the complete interface
produces the passing profile here. This does not identify or repair a particular
physical PIP, establish the original failure's timing mechanism, or qualify
arbitrary direct MCU ingress.

## Source integration

The memory library adds a separate x18, two-nine-bit-lane block at cost 65.
The preceding full-word block stays at cost 64, preserving its mapping. The
new technology map uses the lane enables as ByteEnA and their OR as WeA.
The memory-BEL preservation pass recognizes the new type, keeping an explicit
`BEL = "X13Y4_BRAM"` attribute through inference.

The packer admits dynamic masks only for Q32, HSE=8, one 10 MHz clock,
X13Y4, x18 Port A, zero or unspecified initialization, and inactive Port B.
All live data and address inputs must come from same-clock registers, with an
exact identity presentation allowed after a register. That identity ignores
unused LUT inputs, which constant cofactoring may disconnect. Mask/write
logic may contain at most two LUT levels whose nonconstant leaves are
same-clock registers. Split clocks, pin clocks, oscillator reference,
different widths, alternate sites, nonzero initialization and direct MCU
inputs do not inherit this profile. Existing research mode remains explicit.

Unit coverage includes missing pins, register/clock mutations, field/scope
mutations, requested and already imported placement, exact identity truth
tables and disconnected unused inputs. The new masked-RAM golden fixture
reproduces the hardware-qualified inferred image. The archive workflow also
builds that fixture with the packaged engine and bundled Yosys, rather than
only replaying recorded synthesis. Linux ARM archive execution remains a local
container check because the hosted workflow cross-compiles it on x86_64.
Hosted CI itself remains unavailable because of billing.

## Images and evidence

The explicit native project uses the unmodified 2026.12.10 managed package.
The inferred project uses the normal source CLI with an unpacked candidate
engine and its source data, plus the preceding release's bundled Yosys. The
final R1 golden fixture reproduces the same inferred image. No unsafe option
was used for either accepted hardware image.

| Image | SHA-256 |
| --- | --- |
| Registered native, seed 4 | `e50587ac59dc314b59eceac532e2934e13ef407847e1548c9b488dccf848cb2a` |
| Registered inferred, seed 1 | `013231daa25b78175eb098d1f5269e8e1ca115b40d12d397c8986d8934dce9a7` |

Each directory retains the project, generated design, firmware, fabric,
request, build/upload logs and raw serial checks. Accepted replay inputs are
compressed under `replay/accepted/`; decompress beside the metadata before
replaying. Initial synthesis/admission failures are diagnostic and are not
accepted hardware results. The five prepack source builds reproduce the
preceding scope, pin-clock, gated-clock and full-word x18 images plus the new
masked memory image. The [managed release record](../ag32-masked-release-2026-12-10/README.md)
retains the four final packages, fresh projects, continuous-write scoreboard
and negative control.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, registered x18 masks | Native and inferred projects hardware-passed | Unsupported AG32 adapter | Unsupported | Unsupported | New synthesis mapping and bounded source admission; explicit project pipeline | SRAM only, no recovery change |
| Unregistered masks or other RAM profiles | No new qualification | Not affected | Not affected | Not affected | Refused outside research mode when not in the qualified profile | Not affected |
| Other packages, clocks or persistent boot | No new qualification | Not affected | Not affected | Not affected | Existing limits retained | Existing recovery unchanged |

The four preceding golden builds stay unchanged. The new fifth fixture is
recorded from real synthesis and reproduces the hardware-qualified image.
Final source regression and four-host release logs are retained with the release
follow-up. No C ABI, HAL, startup or persistent-recovery contract changes.
