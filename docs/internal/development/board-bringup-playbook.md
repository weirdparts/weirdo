# Board bring-up playbook

Use this when adding a board or chip backend to weird-hal. It distills the
JC4827Q343/D121BAV bring-up into stages with separate hardware acceptance checks.
The linked records preserve what actually ran, including failed attempts.
Commands below use the current repository layout and Weirdo interface; commands
inside historical records may refer to retired tools.

Apply the [runtime support checklist](runtime-support.md) throughout bring-up.
It defines shared ownership of board facts, acceptance for each runtime and
default recovery requirements before persistent support is promoted.

## Choose the scope

For a new board using an already supported chip, start with a local board
definition and the existing console example. Reuse the runtime, loader and
peripheral drivers. Validate the new wiring, memory and boot configuration on
hardware before adding the board to the catalog. Follow the
[custom board guide](../../src/content/docs/hal/board-files.md).

For a new chip, first establish the CPU target, startup contract, memory map,
interrupt controller and ROM transport. A matching ISA does not establish a
matching runtime. Add the smallest backend that can boot an SRAM console, then
work through the peripheral stages below. Treat peripherals such as sensors and
codecs as portable device drivers, not new CPU backends. Some parts in the chip
catalog cannot run this Rust/Embassy stack; record that boundary explicitly.

Skip stages for hardware the board does not have. Mark them not applicable in
the board record. Do not add empty display, external-memory or async APIs just
to make every board appear equivalent.

## 1. Identify the hardware and preserve the sources

Record the chip's complete marking, PCB model/revision, connection path, power
source, BOOT/RESET controls and removable media. Photograph markings when
available. Enumerate ports before probing, and select an explicit port when
multiple devices are attached. A USB serial bridge's VID/PID identifies the
bridge, not the MCU, PCB wiring or flash capacity.

Collect the exact schematic, chip manual, memory datasheets and vendor SDK.
Record source URLs, SDK commits, file hashes and relevant manual sections.
Keep vendor downloads and factory binaries in ignored `reference-downloads/`
or other durable storage outside build output. Check source licensing before
copying implementation code into the project.

Maintain an evidence ledger for pins, clocks, memory geometry and boot behavior.
Label each value as documented, inferred, measured or unknown. A sibling board's
schematic is a lead, not a board definition. On Q343 the public archive supplied
a Q350 package, but no exact Q343 package. The panel and touch profiles came from
read-only inspection of this board's factory firmware instead.

**Exit check:** the target is unambiguous, conflicting sources are recorded, and
the initial diagnostic does not depend on guessed external wiring.

References: [source search](vendor-sources.md),
[panel evidence](validation/jc4827q343-panel-profile-2026-10-27.md),
[touch evidence](validation/jc4827q343-touch-profile-2026-10-27.md).

## 2. Establish a repeatable loader and SRAM console

Start with a read-only ROM query. Record the ROM revision, boot stage, supported
load range and entry convention. Work out reset and recovery behavior before
changing flash. On Q343, DTR/RTS did not reliably reset the board, so manual
BOOT/RESET remained part of the workflow.

Build an image whose code, data and stack stay in internal SRAM. Validate image
headers and load bounds, upload it, then read back the image before execution.
Have the image print a banner and bounded error reports before initializing
external memory or the panel. Keep a copy and digest of this known-good image.

Audit inherited hardware state before Rust memory initialization. Stop active
DMA and account for interrupts, caches and clock state. Q343's ROM left DMA
channel 0 consuming UART RX into a ROM buffer; UART echo worked only after the
runtime disabled and drained inherited DMA. A valid upload did not prove a clean
handoff to the application.

Test TX, RX, idle periods, timer progress, cancellation and receive rearming.
Keep raw serial captures. USB arrival timing is useful for detecting stalls but
is not a calibrated measurement of the chip oscillator.

**Exit check:** repeated loader entry and verified SRAM execution work, UART
echo survives idle/cancellation, and the timer continues advancing.

Reference: [initial UART and timer bring-up](validation/jc4827q343-2026-10-26.md).

## 3. Recover board configuration without depending on the application

Capture factory startup while the factory image is still available. Start the
listener before requesting RESET, and allow only one process to own the serial
port. Log which state is being observed: ROM, loader agent or application.

If the factory shell exposes registers, inspect them after the relevant device
is enabled. Early display registers can describe a disabled controller. If the
application takes over the UART before commands complete, stop repeating the
same timing-dependent capture. Use a bounded read-only inspector and verified
flash ranges instead.

Correlate extracted configuration with vendor structures, pointer references and
the code that consumes it. For Q343 this established the active timing object,
RGB route, backlight output and GT911 reset sequence. Similar-looking constants
alone would not have established any of those facts. Leave unexplained pins
untouched and keep unknown physical functions in the board record.

**Exit check:** every enabled external peripheral has a traceable pin and timing
profile; observations of factory firmware remain separate from tests of ours.

Reference: [factory inspection](factory-inspection.md).

## 4. Bring up external memory independently

Keep the diagnostic executable and stack in SRAM throughout memory setup.
Establish the supply, clock source, protocol, capacity, channel count and mapping
attributes. Read identity and mode registers before enabling mapped access.
Distinguish immutable ID fields from writable mode fields. Q343 initially failed
because the driver treated an unconfigured latency register as part of the ID.

Train at the selected clock, record passing phases and test address-derived,
inverted and fixed data patterns across the full advertised capacity. Record
whether accesses are cached or uncached. Test framebuffer partitions with CPU
readback before enabling scanout. Initialize memory before exposing initialized
Rust slices, and allocate disjoint regions through a single owner.

Keep exhaustive tests available as diagnostics. Normal startup can train and
clear memory without repeating every full-capacity pattern. Do not infer cache
coherency, DMA suitability, voltage/temperature margins or another package's
memory geometry from a single uncached test.

**Exit check:** identity, training, full-capacity patterns and partition bounds
pass on the physical variant, with an SRAM console still alive on failure.

References: [PSRAM sequencing](psram.md),
[BAV memory test](validation/jc4827q343-psram-2026-10-27.md).

## 5. Separate rendering, scanout and the physical panel

Use `embedded-graphics-core::DrawTarget` for drawing into portable framebuffers.
Keep the memory controller in the chip HAL, framebuffer layout in portable code,
scanout ownership in the display driver, and timings/pins/backlight in the board
definition. External RAM should also remain usable without a display.

First exercise scanout without assigning physical panel pins. Alternate known
frames and compare hardware CRCs where available. Check that software cannot
mutate buffers still owned by the controller. Canceling a wait future must not
release a pending buffer; require completion or a documented stopped state.

Then enable the verified panel route and backlight sequence. Ask for a specific
visual check: color order, border, clipping, flicker and orientation. Q343 used
eight vertical bars plus a one-pixel border, followed by a moving yellow square
on blue. UART success cannot establish that the physical image is correct.

Test the exact portable renderer on the desktop against an independent full
redraw. With two physical buffers, retain each buffer's previous damage history.
Erase all old markers before drawing new ones so overlapping contacts do not
erase each other.

**Exit check:** buffer ownership/cancellation checks pass, the observer confirms
the expected picture, and concurrent timer/UART work progresses during presents.

References: [scanout test](validation/jc4827q343-scanout-2026-10-27.md),
[physical panel](validation/jc4827q343-panel-2026-10-27.md),
[async panel test](validation/jc4827q343-embassy-panel-2026-10-27.md),
[graphics checks](graphics-tests.md).

## 6. Add input, then the integrated async example

Validate the bus separately. Read device identity, configured dimensions and
contact count before rewriting configuration. Distinguish volatile protocol
acknowledgements from persistent controller configuration. Put reset/address
selection in board wiring helpers and register transactions in a portable driver.

Check each corner, horizontal/vertical drags and release using raw coordinates
before introducing transforms. For multitouch, test tracking-ID reordering,
overlaps, partial releases, zero contacts, not-ready reports and invalid records.
A not-ready report is not a release. Record how many contacts were physically
observed separately from the driver's maximum and host-test coverage.

Compose the working pieces into an ordinary async example. Keep startup ABI,
interrupt glue and singleton initialization in the runtime. Use upstream
`embedded-hal`, `embedded-io` and their async traits where implemented; let
Embassy own application scheduling. Document synchronous initialization and
blocking bus calls rather than presenting them as async drivers.

Before adding a local abstraction or device driver, evaluate maintained upstream
implementations against the actual protocol and memory budget. Record a concrete
reason for any replacement. The Q343 multitouch reader needed bounded storage
and had to fit the SRAM image budget; this does not justify rewriting unrelated
embedded Rust components.

**Exit check:** input and drawing work together without trails or stale contacts,
timer/UART tasks continue, and ordinary application entry needs no unsafe glue.

References: [touch test](validation/jc4827q343-touch-2026-10-27.md),
[multitouch](validation/jc4827q343-multitouch-2026-10-27.md),
[runtime entry](runtime-entry.md), [dependency review](idiomatic-review.md).

## 7. Qualify recovery before persistent boot

Before the first flash change, make an explicit verified factory dump and keep
the binary and completion manifest together outside `target/`. This is a bring-up
milestone, not an automatic step in every flash operation. `weirdo dump` performs
two complete reads; `flash` does not make a backup.

Establish an independent recovery route before relying on a new image's software
BOOT hook. Do not assume a BOOT button overrides valid flash or that a secondary
boot slot contains a usable image. Q343 had neither assumption established.
Losing loader entry required SD recovery. The tested route boots the flash agent
directly; the separate SD-to-ROM payload remains unqualified on this board.

Keep temporary flash agents private to the CLI and hardware recovery utilities
under internal development. The agent should start with writes disarmed, probe
the memory, and require an explicitly bounded write range. Validate image and
board identity before port access. Keep CRC/sequence checks and bounded waits.
Do not blindly retry a write after losing its acknowledgement.

Qualify the initial baud before increasing speed. Q343 starts at 115200 and has
a tested 460800 handshake. Busy UART divisor updates and the ROM-to-agent
handoff needed fixes. An agent unexpectedly back at 115200 may have reset;
reestablish its state rather than continuing the old session.

Program only the intended image range, preserve partial-sector neighbors, verify
changed sectors and write the boot header last. Header-last programming reduces
risk but does not make an update atomic. Verify both normal boot and recovery
on the exact final image with recovery media removed.

**Exit check:** a durable verified dump exists, recovery has been exercised,
programming readback passes, normal RESET starts the app, and BOOT/RESET returns
to the loader. Record untested power-loss cases rather than claiming resilience.

References: [persistent flash and recovery history](validation/jc4827q343-flash-2026-10-27.md),
[current flash commands](../../reference/chips/d121/flash-and-recovery.md),
[SD recovery procedure](firmware/d121/README.md#sd-recovery).

## 8. Optimize only against a measured baseline

Keep the working artifact and change one boot-time variable at a time. Measure
individual phases with the chip timer, identifying intervals that exclude ROM
loading or early startup. Treat ROM upload, warm RESET and power-on as distinct
initial states. Record which were tested.

A blank panel needs an early UART error, not speculative clock changes. Q343's
`PSRAM FAIL 00021022` identified `LUT_INSTRUCTION_ERROR`. The driver was updating
mapped-memory LUT state during direct register transfers, before both mapped
profiles existed. Separating these operations fixed startup; reverting the CPU
clock alone had not. Later, a separately tested 396 MHz configuration reduced
main-to-first-frame from about 4.11 s to 0.81 s, excluding ROM and early startup.

Check linked code, data, BSS, heap, stack reserve and async task storage after
every integration change. ELF file size is not the SRAM footprint. Q343's image
must fit below the reserved 4 KiB stack; reducing that reservation is not a fix
for a growing example. Preserve actionable failure reporting even when detailed
diagnostics must move to a separate binary.

**Exit check:** the final clock/memory combination passes the application and
recovery checks, timing has a stated scope, and linker limits remain intact.

Reference: [startup failures, LUT fix and timing](validation/jc4827q343-fast-boot-2026-10-27.md).

## 9. Promote support and leave a reproducible record

Keep chip selection separate from board wiring and application policy. Validate
pin conflicts, memory partitions, geometry/stride and image identity in board
configuration. Exercise custom layouts and relocated projects so support does
not depend on one checkout path. Build conflicting chip features separately.

Put reusable applications in `examples/`, hardware experiments in
`docs/internal/development/firmware/`, and required host-loader payloads beside
their CLI backend. Keep public help focused on normal operations. Packaging
belongs to build/run/flash; internal recovery generation need not become a
public command. Public READMEs describe current use and limits.

Run `sh scripts/check.sh` for implementation changes and
`sh scripts/check-dependencies.sh` when qualifying dependencies or a release.
Retain targeted regression cases for the failures found during bring-up. Host
tests and cross-builds cannot substitute for the physical acceptance checks.

Archive the final build configuration, artifact SHA-256, upload/program log,
runtime log and observer result under `validation/`. A canceled monitor or a
later disconnected cable is not proof of a failed flash; classify the result at
each stage. If cleanup rebuilds the identical artifact, record the byte-for-byte
comparison instead of claiming another hardware run.

**Exit check:** the catalog and public docs distinguish hardware-tested,
cross-build-only and unsupported features, and another developer can reproduce
the build without reconstructing the conversation.

Reference: [final Q343 flash, runtime and recovery evidence](validation/jc4827q343-reorganized-flash-2026-10-27.md).

## Working commands for Q343

These are separate operations, not a script to run unattended. Enter the required
loader state before each new upload. `--attach` is only for an agent already
running at the stated baud. Use the actual enumerated port, not a remembered path.

From the repository root, build the current host CLI and select checkout sources:

```sh
cargo build --locked -p weirdo
export PATH="$PWD/target/debug:$PATH"
export WEIRDO_SDK="$PWD"
weirdo ports
weirdo --board guition-jc4827q343 --port PORT info --initiate
```

The source override matters because installed Weirdo normally builds its bundled
SDK. From `docs/internal/development/firmware/d121/`, choose a diagnostic:

```sh
weirdo --env console build
weirdo --env psram --port PORT run --initiate --seconds 60
weirdo --env panel --port PORT run --initiate --seconds 60
weirdo --env touch --port PORT run --initiate --seconds 120
```

From `examples/d121/`, build and test the integrated application:

```sh
weirdo --env q343 --port PORT run --initiate --seconds 120
weirdo --env q343-flash build
# Use the persistent image path printed by build as APP.aic.
weirdo --env q343-flash --port PORT dump factory.bin
weirdo --env q343-flash --port PORT flash APP.aic --attach --baud 460800
weirdo --env q343-flash --port PORT monitor --seconds 120 --no-input --log runtime.log
```

Start the final monitor before normal RESET. Then stop it, enter BOOT/RESET and
query the ROM again. The dump leaves an agent running for the attached flash
command. If the board resets between those operations, reenter the loader and
omit `--attach`. See [CLI usage](../../reference/weirdo/cli.md) for handshake options.

To restore a completed dump, use `flash --bin factory.bin` with its matching
`factory.bin.toml`. This replaces the full device. It does not accept arbitrary
raw binaries and does not save the current contents first.

## New board record template

Create `validation/BOARD-YYYY-MM-DD.md` and fill in these fields. Use explicit
unknown or untested values rather than borrowing results from a sibling board.

```text
Board model / PCB revision / chip marking:
Connection, port identification, power, reset and recovery controls:
Sources, revisions, hashes and unresolved contradictions:
ROM revision and tested entry method:
Resolved board configuration and source revision or dirty-tree snapshot:
Toolchain / CLI version or source revision / SDK source:
Artifact path, size, SHA-256 and linked SRAM/stack budget:
Clock, external memory, cache policy and training result:
Panel route/timing and touch reset/address/coordinates:
Factory dump location, digest and completion manifest:
Exact commands and raw capture links:
SRAM upload/readback and UART/timer result:
Memory, scanout, visible panel and input results:
Flash readback, normal boot and recovery results:
Warm reset / power-on cycles actually tested:
Observer report, including observed simultaneous contacts:
Host tests / cross-build-only coverage:
Known limitations and next unverified check:
```

For the reference Q343, D121BAV, uncached 4 MiB PSRAM, physical RGB output,
396 MHz configured CPU, touch and persistent/recovery boot have hardware evidence.
D121BBV remains cross-build coverage. PCB revision and panel-controller identity
remain unrecorded or unverified. The final reorganized image's capture observed
four simultaneous contacts; five-contact host coverage is a separate claim.
Keep these distinctions when using this board as the model for the next one.
