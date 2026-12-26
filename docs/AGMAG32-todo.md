# AGM AG32 parity backlog

Snapshot of the `ag32-diretta-bench` branch at `8b61192`, 2026-12-19.
This tracks known gaps against AGM Supra and the AG32VF303KCU6 SDK, plus
the work needed to ship the source features through Weirdo. The available
bench is a Diretta v0 Q32, Tigard, Logic Pro 8 and Nordic power analyzer.

For historical logs, traces, images and generated project locks, follow
the [campaign replay instructions](internal/development/validation/ag32-evidence/README.md)
before running the original verifiers.

**Start here.** The next work possible with this setup is to qualify a
four-host release, reproduce the remaining congested placements, and
extend the Q32 clock and RAM tests. The [equipment list](#equipment-needed)
identifies checks that need more hardware.

A checked vendor route establishes an encoding or placement. A source build
establishes what the compiler accepts. A bench result covers the named
board, circuit and conditions. Track these separately when closing a task.
Where hardware behavior is unknown, a documented limitation and a tested
compiler refusal can resolve the question. The checklist includes research
questions as well as confirmed vendor features.

## Baseline to preserve

| Area | Already demonstrated | Boundary |
| --- | --- | --- |
| Dense designs | [Original-cycle `wbig12`](internal/development/validation/ag32-cli-2026-12-08/README.md), [revised `wlm` at 100 MHz and `wbig10n` seeds 3, 4 and 7](internal/development/validation/ag32-repairs-2026-12-08/README.md) | Keep all 12 lanes updating in parallel and the same combinational sum readout. The streamer RTL changed, so the old frozen corpus has no new 45/45 result. |
| PLL and PWM | [Exact 248 MHz PWM](src/content/docs/boards/diretta.mdx#clock) with a 124 MHz processor | This image allowed a timing miss. Its room-temperature margin at 272 MHz does not increase the supported ceiling. |
| External clocks | [PIN21 through five buffers](internal/development/validation/ag32-pin-buffers-2026-12-18/README.md), [both IO5 gate modes](internal/development/validation/ag32-gated-buffers-2026-12-18/README.md), [20 ordered buffer pairs](internal/development/validation/ag32-dual-buffers-2026-12-19/README.md) | PIN21 up to 6 MHz. IO5 can gate PIN21 or supply an independent clock up to 7.5 MHz in bursts. |
| Three domains | [PIN21, IO5 and 10 MHz system together](internal/development/validation/ag32-three-clocks-2026-12-19/README.md) | All 20 pairs compiled. Nine images ran on Q32, including overlapping counters and transfers through four RAMs. All six direct register crossings were rejected. |
| Distribution | Managed 2026.12.25, the older [managed 2026.12.10-r2](internal/development/validation/ag32-read-policy-release-2026-12-10/README.md) and a [newer local Apple Silicon package](internal/development/validation/ag32-three-clocks-2026-12-19/package.log) | The 2026.12.10-r2 release has the earlier 500 kHz, single-tile pin-clock profile. The local package passed 106 builds. |

## Release and CLI

- [ ] **Ship the post-R2 engine.** Include the later RAM modes, package I/O,
  placement retries and external clocks. Build twice from clean inputs for
  macOS and Linux on arm64 and x86-64. Run each archive's bundled Yosys and
  [archive checks](../scripts/check-ag32-fabric-archive.py), compare data
  digests and reference images, and verify the Linux compatibility floor.
- [ ] **Exercise the managed install.** Publish a new version with matching
  manifests and checksums. Test fresh downloads, cache reuse, older-engine
  refusals and generated project pins. Repeat the clock, RAM and dense
  hardware checks through the installed CLI before changing the default.
  Keep previously published archives immutable.
- [ ] **Verify hosted CI.** The [roadmap](internal/development/firmware/ag32-toolchain/roadmap.md#tools-around-the-flow)
  records a billing blocker and partial local workflow coverage. Confirm
  runner availability and run the [fabric](../.github/workflows/ag32-fabric.yml)
  and [OpenOCD](../.github/workflows/ag32-openocd.yml) release workflows on
  their intended hosts. Record failures separately from local build results.

## Placement, routing and build time

- [ ] **Recover broad congestion.** Replay the seed-4 timeout using seed-7
  placement options in the [compaction experiments](internal/development/validation/ag32-compaction-refresh-2026-12-13/README.md).
  The normal seed-4 build and a forced single-wire stall already recover.
  Extend that recovery to multiple contested wires without relaxing route
  legality, clock budgets or processor-lane checks.
- [ ] **Measure placement quality.** Repeat the [frozen corpus](internal/development/validation/ag32-placement-2026-12-08/README.md)
  with fixed inputs, multiple seeds and paired runs. Track success rate,
  wall time, retry count, congestion and worst timing margin. Report revised
  RTL separately. Test spatial spreading, criticality refresh and timing-aware
  compaction on designs beyond the original ten- and twelve-lane cases.
- [ ] **Reduce time spent on doomed placements.** Predict congestion before
  the first route and evaluate parallel placement within one seed. The seed
  pool already runs in parallel. Check deterministic single-seed output and
  record which seed wins multi-seed runs.
- [ ] **Explain wrong-output routes.** Isolate the four suspect hops near
  IO18 and retest the five excluded hop families across more tiles and
  boards. Distinguish selector errors from silicon differences. Preserve
  the [edge exclusions](internal/development/firmware/ag32-toolchain/q32-edge-blacklist.txt)
  and [known failing designs](../crates/weird-agrv2k/src/validate/silicon_negatives.rs)
  until matched positive and negative controls justify a change. Include
  carry/reset, enable, handshake, pad input and initialized RAM cases.

## Clocks, timing and processor interface

- [ ] **Qualify continuous IO5.** Use a gap-free clock source at 7.5 MHz.
  Repeat edge counts and simultaneous four-bank transfers with PIN21 active.
  Check start, stop, duty cycle and lost edges. [USB-paced bursts](internal/development/validation/ag32-io5-rate-2026-12-18/README.md)
  contain extended intervals. Measure higher rates separately before raising
  either input limit.
- [ ] **Add pin and gate routes.** Start with the [PIN14 clock and PIN18
  enable experiments](internal/development/validation/ag32-clock-oracles-2026-12-09/README.md).
  Verify each pad, route, selector and gate mode against Supra, then test
  stopped-clock startup and disabled behavior on silicon. Cover additional
  independent sources and legal buffer combinations beyond the three current
  domains. Keep IO5's gate and clock roles mutually exclusive.
- [ ] **Broaden three-clock hardware coverage.** Run the remaining compiled
  buffer pairs on silicon. Exercise the system domain as a RAM reader and
  intermediate stage. Check each domain's own setup and hold paths. The
  [Supra comparison](internal/development/validation/ag32-three-clocks-2026-12-19/README.md#comparison-with-supra)
  matched all 25 register selectors and 15 controls. Investigate the 17
  differing input route bits if those alternate paths are to be admitted.
- [ ] **Define safe clock-domain crossings.** Add explicit synchronizers,
  handshakes or asynchronous FIFO support with structural checks and tests
  for unrelated phases, reset and stopped clocks. Retain the six unsafe
  crossing tests. Today the [external-clock configuration](../crates/weird-board-config/src/fabric.rs)
  requires autonomous project cores. Qualify processor registers, bus
  masters, interrupts, processor peripherals and `core_mhz` combinations
  separately before admitting them.
- [ ] **Close clock switching and timing gaps.** Resolve Supra's −1.515 ns
  PLL-to-HSE hold result and 5.7% uncovered constraints on the overlap
  probe. Verify glitch-free switching, clock loss and restart. Establish
  which additional PLL references, divider bypass and USB/core ratios are
  physically legal. Keep [unrelated-clock phase exceptions](internal/development/validation/ag32-mixed-clock-2026-12-09/README.md)
  rejected until their timing semantics are defined.
- [ ] **Improve the processor bridge.** The [bus ceiling](internal/development/firmware/ag32-toolchain/roadmap.md#processor-bus)
  is 200 MHz. The 248 MHz experiment reached about 198 MHz on lane paths
  and hung. Redesign the bridge and check reads, writes, waits, master
  transfers and interrupts before lifting the cap. Isolate why fabric-fed
  processor inputs depend on a running PLL.
- [ ] **Validate the timing model across conditions.** Compare more than
  the reference counter against Supra, including RAM, I/O, carry chains,
  mixed clocks and processor lanes. Repeat high-rate tests across boards,
  voltage and temperature. Track allowed timing misses separately from
  designs meeting the conservative model.

## Block RAM

- [ ] **Expand width, depth and site coverage.** Extend the [two-array byte
  profile](internal/development/validation/ag32-parity-2026-12-09/README.md#two-array-ram)
  beyond Y4/Y3 and test more arrays, narrow native widths, independent
  addresses and direct processor readout at lower sites. Check full-depth
  walking patterns, bank boundaries and one-read-per-clock latency. All four
  sites already work for [external x18 arrays](internal/development/validation/ag32-external-ram-sites-2026-12-17/README.md).
- [ ] **Broaden initialization and masking.** Test true cold starts,
  partial initialization, additional sites and rates beyond the qualified
  X13Y4 10/20 MHz profiles. Cover the first read and first masked write
  on both ports. Preserve [registered write ingress](internal/development/validation/ag32-masked-init-2026-12-11/README.md)
  and [Port-B lane retention](internal/development/validation/ag32-portb-init-2026-12-13/README.md).
  The direct dynamic-mask path previously corrupted disabled lanes.
- [ ] **Characterize native read and write modes.** Logical write-first and
  no-change use [forwarding and hold logic](internal/development/validation/ag32-read-policies-2026-12-10/README.md).
  Qualify native write-through and output registers, independent Port-B
  readback, mixed widths, and additional dual-port combinations. Verify
  inference, emitted bits and exact read-edge behavior together.
- [ ] **Set collision boundaries.** [Two-write inference](internal/development/validation/ag32-two-writes-2026-12-11/README.md)
  suppresses the losing same-address write. Simultaneous physical writes
  to one cell and asynchronous same-address accesses remain unqualified.
  Determine which cases the silicon defines and keep undefined cases out
  of supported behavior.
- [ ] **Extend separate core-clock RAM.** The [core-clock tests](internal/development/validation/ag32-core-ram-clock-2026-12-11/README.md)
  cover a full-word B writer and synchronous A reader with 10/20 and
  20/10 MHz processor/core clocks. Test other sites, a 40 MHz core,
  masked writes and two writers. Verify that both active ports follow
  the core clock while the processor retains its own clock.
- [ ] **Expand external RAM modes.** Test mixed common- and split-clock
  banks in one design, initial contents, masking, other widths and read
  policies. Preserve the existing [per-bank clock order](internal/development/validation/ag32-mixed-ram-clocks-2026-12-17/README.md)
  and disjoint-address concurrency tests.

## Package and pad qualification

The [bond-map checks](internal/development/validation/ag32-package-pads-2026-12-13/README.md)
cover 187 routed package assignments. Physical qualification is separate.

| Package | Evidence today | Remaining work |
| --- | --- | --- |
| Q32 | 26 mapped leads. [Diretta measurements](src/content/docs/boards/diretta.mdx#what-has-been-measured) cover all 19 header I/Os as plain inputs and outputs and 17 as open drain. | Complete open-drain, pull-up, hold, high-impedance, readback and switching checks per usable pad. Classify non-header and reserved leads. Preserve SWD recovery. |
| L48 | 34 mapped leads, 58 earlier fixtures and [all 15 combinations of left outputs 25–28](internal/development/validation/ag32-l48-left-outputs-2026-12-14/README.md). | Check the complete bank, mixed directions, enables, readback and clock inputs on an L48 board. |
| L64 and L100 | [Inputs](internal/development/validation/ag32-input-ring-2026-12-14/README.md), [outputs](internal/development/validation/ag32-output-ring-2026-12-14/README.md) and [bidirectional banks](internal/development/validation/ag32-package-enables-2026-12-14/README.md) compile across 49 and 78 pins. | Verify inferred input routes and composed output feeders, bank switching, readback and pin clocks on each package. Resolve the L100 79-pin metadata discrepancy. Keep PIN_73 unavailable while Supra rejects it. |

- [ ] **Measure pad behavior.** Capture rise/fall times, drive current
  under defined loads, thresholds, jitter and input/output delay across
  settings and operating conditions. Slow slew and low drive have known
  encodings. The logic analyzer cannot establish electrical limits.
- [ ] **Bring up actual boards.** For each new board, validate the part
  and board definition, pin reservations, startup, memory layout, SRAM
  run, persistent boot and recovery. Compare firmware and fabric behavior
  on the target package before advertising a board profile.

## Processor SDK and peripheral gaps

Use the [SDK inventory](internal/development/ag32-vendor-sdk-parity.md)
with the later [Diretta bench record](internal/development/validation/ag32-diretta-2026-11-26.md)
and [current HAL](../crates/weird-hal-agm/src/lib.rs). UART receive DMA,
SPI DMA, quad SPI and the Ethernet MAC driver have landed since the
original inventory.

- [ ] **Ethernet.** Test [MAC0 and MDIO](../crates/weird-hal-agm/src/mac.rs)
  with a real RMII PHY. Check MDIO read turnaround, negotiation, transmit
  and receive at 10/100 Mbit/s, ring wrap and error recovery. Existing
  evidence covers decoded pin traffic and fabric loopback.
- [ ] **Storage.** Add SPI flash and PSRAM helpers. Test quad transfers,
  DMA byte alignment, page and bank boundaries, erase, readback and
  recovery with actual parts. The [SPI DMA probe](internal/development/validation/ag32-diretta-2026-11-26.md#uart-receive-and-spi-dma)
  saw a one-bit shift with its fabric stimulus.
- [ ] **I²C and CAN.** Exercise both I²C controllers with responding
  devices, external pull-ups, repeated starts, reads and clock stretching.
  Bench traces cover address/NACK/STOP. Verify CAN through a transceiver
  with a second node, arbitration, filtering, errors and bus recovery.
  Existing CAN checks used self-test and loopback.
- [ ] **USB.** Reproduce [host-dependent reattachment](internal/development/validation/ag32-diretta-2026-11-26.md#usb-device).
  One external hub left D+ low after reset. A direct Mac port passed six
  cold boots and five resets without a debugger. Test pull-up behavior,
  hubs, resets and reconnects before removing the CLI workaround.
  [Diretta USB applications](internal/development/validation/diretta-usb-loader.md#automatic-uploads-from-the-starter-project)
  now service CDC ACM in the USB0 interrupt. Direct SWD projects and the
  loader still poll. Host and OTG need separate
  implementation and a suitable power and connector setup.
- [ ] **Timers, RTC, analog and interrupts.** Determine whether the package
  exposes RTC clock output and complementary timer outputs for break and
  dead-time control. Characterize the comparator mode bit beyond hysteresis.
  Audit interrupt sources against the implemented vectors and bench-test
  unmeasured sources, clearing, masking and wake behavior. Preserve the
  existing GPIO, external interrupt, timer, UART and DMA results.
- [ ] **Power and runtime clocks.** Resolve standby returning immediately
  or failing to wake. Verify wake causes, retained state and current with
  the Nordic analyzer. Sleep and RTC wake from stop already work. Keep
  live PLL-chain access disabled while reads can disturb the running PLL
  and halt debug access. The [FCB driver](../crates/weird-hal-agm/src/fcb.rs)
  supports RC trim through the separate I/O chain.

## Boot, recovery and runtime boundaries

- [ ] **Qualify external-clock flash boot.** The [board configuration](../crates/weird-board-config/src/ag32.rs)
  restricts external clocks to SRAM. Test cold power-up with clocks running,
  stopped and gated, then reset, erase, reflash and verify SWD recovery.
  Cover first-read RAM contents and processor startup without a probe.
  Ordinary internal-clock flash boot already works with BOOT0 held low.
- [ ] **Complete the ROM loader inventory.** Verify forced loader entry on
  a board with a working BOOT0 strap, the ROM's own fabric load and commands
  beyond the [existing identification, read, write and erase client](internal/development/tools/ag32_rom_loader.py).
  Distinguish the [v0 floating BOOT0 fault](../boards/diretta/README.md#v0-layout-fault)
  from firmware failures. Option-byte access is outside the current driver.
  Establish read semantics and a recovery plan before considering writes.
- [ ] **Keep runtime scope explicit.** Diretta supports experimental blocking
  Rust with `executor = "none"`. Embassy, Arduino, MicroPython and the
  `dump`, `deploy` and `fs` commands are unavailable. Track these as Weirdo
  integration decisions separately from Supra parity. Follow the
  [runtime matrix](internal/development/runtime-support.md) and
  [bring-up playbook](internal/development/board-bringup-playbook.md)
  for any expansion.
- [ ] **Reconcile historical documentation.** Update the [SDK inventory](internal/development/ag32-vendor-sdk-parity.md),
  [placement summary](internal/development/firmware/ag32-toolchain/rust-toolchain.md#current-placement-results)
  and [Diretta USB notes](src/content/docs/boards/diretta.mdx#usb-serial)
  to point to the later results. Keep dated measurements intact. Update
  public feature descriptions when the corresponding managed release ships.

## Equipment needed

| Available or needed | Work it enables |
| --- | --- |
| Available Q32, Tigard, Logic Pro and Nordic analyzer | Routing and RAM regressions, clock bursts, digital captures, reset and current measurements |
| Continuous clock generator and fast oscilloscope with suitable probes and loads | Sustained IO5, clock integrity, switching transients, pad slew, drive and delay |
| L48, L64 and L100 boards, additional Q32 samples, adjustable supply and temperature control | Physical pin and package checks, processor-lane timing and operating corners |
| RMII PHY, SPI flash, PSRAM, I²C targets, CAN transceiver and peer, USB host/OTG fixture | End-to-end peripheral tests |

## Evidence for closing an item

Record the package, board revision, source and engine versions, clock and
boot settings, seed, exact design and constraints. Keep the smallest
reproducer, expected result, failure control, logs, image hash and any
captures under [internal validation](internal/development/validation/).
For compiler changes, run the relevant regression suite and
[repository checks](../scripts/check.sh). For board changes, verify
recovery and compare the restored [ten-round `wbig12` result](internal/development/validation/ag32-three-clocks-2026-12-19/rounds.txt).
Mark source, hardware and release coverage individually.
