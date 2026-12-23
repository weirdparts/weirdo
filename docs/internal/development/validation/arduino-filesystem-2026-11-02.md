# Arduino File/FS and shared LittleFS volumes

Arduino now builds the same LittleFS2 sources already pinned with MicroPython
v1.29.0. The filesystem algorithm and Rust partition driver are unchanged. A
local `fs::FS` / `File` adapter supplies Arduino Stream/Print conventions without
a C++ standard library, global filesystem owner, new register driver or new ABI.

`LittleFSFS` is an explicit owner of the configured filesystem partition.
Unknown volumes are preserved; formatting is a separate operation permitted
only while unmounted. Mount failures release the claim. File copies share a
cursor, explicit close invalidates copies, and owner teardown flushes and closes
open files before releasing the Rust handle. Checked allocations return errors
instead of invoking ordinary throwing `new`. LittleFS uses supplied buffers.

## Software checks

- `scripts/check-arduino-filesystem.sh`: real LittleFS over the Rust simulated
  NOR backend. Covers unknown-volume preservation, explicit format, conflicting
  owners, access modes, partial/EOF reads, Print/Stream, seek/truncate, file copy
  and move semantics, directory traversal, rename/removal, unclosed-file flush,
  stale handles after unmount/destruction, a full volume and 300 open/close cycles.
- The same test passed with Clang AddressSanitizer and UndefinedBehaviorSanitizer.
  [Host result](arduino-filesystem-host-2026-11-02.log).
- A real native MicroPython VFS creates a volume and files; Arduino mounts it,
  appends to one file and creates another; MicroPython remounts it and verifies
  both changes and an untouched file. The simulated block device enforces NOR
  erase/program rules.
- `scripts/check-micropython-devices.sh`: existing native device, GC, filesystem,
  timer, reset and portable-bytecode checks passed.
- `scripts/check-arduino-core.sh`: existing core compatibility checks passed.
- `scripts/check-ffi.sh`: generated header agreement, host ABI conformance,
  cross-language target links and image validation passed. ABI remains revision 7.
- `cargo test --locked -p weirdo foreign::`: four build-policy tests passed.
- `scripts/check-dependencies.sh`: all ten workspace audits passed. No new
  upstream dependency or toolchain pin was introduced.
- The managed D121 filesystem example and the RAM hardware probe build and pass
  the CLI's PSRAM image checks. CI includes the native interchange test and
  relocated RAM/persistent filesystem example builds.
- `scripts/check-foreign-projects.sh`: Q343 Arduino/MicroPython RAM and NOR
  projects, relocated File/FS example in both modes, generated projects, pinned
  library compatibility and synthetic D121BBV projects across all four runtimes
  passed. A later Stream copy-state correction passed the native sanitizer
  checks and a fresh target RAM probe build.
- Updated Weirdo installed at `/build/user/.cargo/bin/weirdo`, including the final
  adapter in its bundled SDK. No persistent firmware was replaced on the board.
  The installed CLI built the public filesystem example in both RAM and NOR
  environments after the Stream copy-state correction.

## Physical acceptance

Passed on the Q343 at 396 MHz from RAM. The initial attempt found no
`/dev/cu.usbserial-110`; the bridge subsequently enumerated as
`/dev/cu.usbserial-10`. An initiated ROM handshake and a bounded passive retry
window did not establish a connection. After the next confirmed button sequence,
the initiated handshake, verified SRAM loader upload and PSRAM application
handoff succeeded. No failed connection attempt uploaded an application or
wrote flash.

Tested probe SHA-256:
`e7836151f7370ff4c9767fc9c878803fef1f54a73678d20042a42a8440f67873`.

The [RAM probe](../runtime-probes/arduino-filesystem/README.md) verified the existing
MicroPython validation and finalizer files, exercised 10 KiB writes/reads,
shared cursors, directory traversal and remounts, removed its scratch directory
and left one persistence file. It emitted `ARDUINO_FS_PASS`, then requested a
whole-chip reset. The capture shows verified NOR startup and PSRAM adoption by
the original installed MicroPython image. Formatting was not part of this test.

`weirdo fs get /weird-arduino-fs-validation.txt` then downloaded the exact
29-byte string `Arduino LittleFS persistence\n` through MicroPython. SHA-256:
`d68d472a2fa5bda064dd510d6856262bc43e205de8f66b25945edbcda650e965`.
`weirdo fs rm` removed that test file successfully. The saved-file/REPL checker
passed with `--storage-verify --resume-demo`, including Ctrl-C, serial-break
handling, GC, raw REPL, repeated soft resets, display/touch owners and saved-file
contents. It requested a final soft reset to restart the original touch demo.

Evidence:

- [RAM execution and verified NOR restart](q343-arduino-filesystem-ram-2026-11-02.log)
- [MicroPython download/removal sessions](q343-arduino-filesystem-interchange-2026-11-02.log)
- [Restored MicroPython REPL and saved-file checks](q343-arduino-filesystem-restored-micropython-2026-11-02.log)

The persistent Arduino filesystem sketch was built but not flashed. No
first-stage or recovery code changed. There was no new cold-start or power-cut
test for this adapter.

| Board/part and mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343 / D121BAV RAM | Not affected | Not affected | Hardware-passed: File/FS, remount, saved-file preservation and explicit reset | Native and hardware interchange passed; installed image unchanged | Managed SDK includes adapter and pinned LittleFS sources | ROM upload and return to verified NOR boot passed; no writes to boot regions |
| Q343 / D121BAV NOR | Not affected | Not affected | Build-only; persistent File/FS hardware qualification pending | No firmware change | Persistent example passes managed build and retains partition/recovery configuration | Existing first stage unchanged |
| Custom D121BBV | Build passed | Build passed | Build-only, without a filesystem partition | Build-only | Generated/relocated portability fixtures passed | No new boot path |

File timestamps, SD/FAT, `fopen`, concurrent filesystem calls, vendor-specific
FS extensions and a serial Arduino file-transfer service are outside this adapter.
Physical power interruption during program/erase remains unqualified.
