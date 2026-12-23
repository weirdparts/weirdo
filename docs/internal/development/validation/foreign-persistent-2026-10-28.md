# D121 persistent PSRAM runtime qualification

Target: Guition JC4827Q343, D121BAV, Puya P25Q128 NOR, USB serial
`/dev/cu.usbserial-110`. Managed toolchain release `2026.10.28`.

Status: MicroPython persistent cold boot and full REPL acceptance pass on the
D121BAV reference board. The installed NOR stage matches the physically tested
BOOT-recovery artifact. First-byte receive errors after power-on or break remain
documented; CR/Ctrl-C connection synchronization passes. See the
[console and persistent boot record](micropython-console-persistent-2026-10-28.md)
for the installed artifact and current evidence. Arduino persistent hardware
acceptance remains pending. The sections below retain the earlier qualification
sequence and intermediate artifacts.

## Storage and ownership

The explicit `q343-flash` profile reserves the two ROM slots at
`0x00000..0x40000`. Its WAPP application region is `0x40000..0x240000`.
The remaining `0x240000..0x1000000` is reserved for a future filesystem.
These are new application-owned partitions, not the factory resource layout.
Initial installation replaces factory bytes covered by the new application.
The filesystem is not formatted or mounted by this milestone.

Weirdo validates partition alignment, overlap and device bounds before opening
the port. The resolved layout participates in both image identities. Firmware
updates program the WAPP application first, then the checked primary-slot SRAM
loader. Each image's header sector is written last. The secondary ROM slot,
filesystem and untouched partial-sector bytes are preserved. No automatic dump
is taken. Updates are not atomic and do not provide A/B rollback.

The existing verified factory dump and completion manifest remain at
`reference-downloads/guition/factory/jc4827q343-full-20261027.bin{,.toml}`.
Its SHA-256 was rechecked before this qualification and remains
`b10bde5e9c19587d174371fdb58cf5d4c0a70b59f2111c4876b759b18014829c`.
The previously qualified independent recovery route is the SD flash agent,
documented in the [bring-up record](jc4827q343-flash-2026-10-27.md).

## Shared boot path

The NOR first stage reuses the HAL startup and mandatory early PA0 BOOT hook.
This executes before PSRAM training, console pinmux or foreign runtime code.
The loader probes NOR, validates the WAPP header and partition extent, trains
PSRAM, reads the application, verifies its physical-memory CRC and initializes
BSS/heap/stack. UART and NOR loaders share this finalization and assembly handoff.
QSPI is stopped before handing ownership to the application.

The second stage retains the RAM execution contract. Its identity includes the
flash layout, but its code does not sample BOOT or attempt NOR boot itself. A
missing/invalid header, invalid extent, failed PSRAM initialization, failed read
or payload checksum mismatch takes the SRAM failure path to ROM download mode.
This route has no dependency on an application, VM or filesystem. Recovery on an
unknown ROM revision remains unavailable; the current ROM lookup fails closed.

## Checks

Host tests cover partition rejection, configuration identity, header-inclusive
storage bounds, preservation of unrelated flash, application-before-loader
ordering, header-last writes and unchanged-sector skips. Existing mutation
timeout/CRC tests continue to prohibit automatic write retries.

Pending hardware checks, in order:

1. Passed: upload the NOR stage to SRAM and establish ROM recovery on the
   existing non-WAPP application region, without writing flash.
2. Program Arduino; normal reset, multitouch, early BOOT re-entry and power-on.
3. Program MicroPython without touching filesystem storage; normal reset,
   multitouch, early BOOT re-entry and power-on.
4. Exercise payload-corruption recovery on a controlled test image, then restore
   the valid application and verify normal boot again.

Holding BOOT must work even when the application cannot run. An interrupted
first-stage replacement or erased boot region still needs independent SD
recovery. No power-loss resilience claim is made.

| Consumer | Status |
| --- | --- |
| Existing Rust / Embassy SRAM and NOR applications | Shared configuration regression checks running |
| Arduino / MicroPython RAM | Both passed before the common handoff refactor; regression build checks running |
| Arduino / MicroPython persistent | Build-only; hardware checks pending |
| Custom boards / BBV foreign runtimes | Unsupported; existing validation retained |
| Weirdo / bundled SDK | Partition-aware builds and bounded writes implemented; integration checks running |
| Recovery | Early hook required by linker/image checks; new missing-app path pending hardware |

Software checks passed: `scripts/check.sh`, `scripts/check-foreign-projects.sh`,
`scripts/check-loader.sh`, focused board/image/CLI tests, and Clippy. Copied
Arduino and MicroPython projects built both stages, reached deliberate invalid
port errors only after validation, and rejected mismatched partition identities.

The persistent Arduino application is 31,640 bytes, SHA-256
`83a83ccc35237a3171a491fd7e45f0b75fda6c2e51d94c84ed0c3067976079e4`.
MicroPython is 118,600 bytes, SHA-256
`1c975ec3b7fb80846847e62a3c046dfe36e020f974d542661e740d5d9a3d4eb6`.
Both bundled-SDK builds produced the same 13,840-byte NOR stage, SHA-256
`e47da977cb4108d35f8181655fca3f8b3049afe1fcbadab999a1904a41cb3d9b`.

## Read-only missing-application recovery

The 13,840-byte first stage was uploaded and verified in SRAM. SHA-256:
`8dfef814502ed58404878cc8c430a56afdcaccc8cfccd9384e573099ab63f5e6`.
It reported `WEIRDO NOR BOOT V1` and `NOR FAIL HEADER; ROM RECOVERY`, followed
by ROM beacons. After the capture completed, `weirdo info --initiate` returned
ROM protocol information and boot stage 0 without another physical reset.
No flash was written. This establishes the header-rejection recovery path from
SRAM; it does not yet establish persistent boot or post-PSRAM failure recovery.

Evidence: [startup capture](jc4827q343-nor-loader-missing-app-2026-10-28.log),
[ROM query](jc4827q343-nor-loader-missing-app-rom-2026-10-28.log).

The subsequent persistent Arduino attempt failed at the fresh ROM handshake,
before uploading the flash agent or issuing any flash operation. A successful
query does not establish that a second CLI process can reconnect to the same
ROM session. Another manual BOOT/RESET was requested. The failed attempt is in
the [programming capture](jc4827q343-arduino-persistent-program-2026-10-28.log).

The owner subsequently reported MicroPython lag relative to Rust. Persistent
qualification was deferred for a RAM-only
[performance investigation](micropython-performance-2026-10-28.md). The next
BOOT/RESET readiness was used for that timing probe, not flash programming.
The previously installed Rust firmware remains intact.

Work resumed to finish persistent MicroPython boot and interruptible REPL access.
The updated implementation, software checks, exact 396 MHz images and remaining
hardware steps are in the [console and persistent boot record](micropython-console-persistent-2026-10-28.md).
