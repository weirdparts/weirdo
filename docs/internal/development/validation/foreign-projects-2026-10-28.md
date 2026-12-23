# Complete foreign runtime projects

Both multitouch examples now contain `weird.toml`, `src/` and user instructions.
Weirdo selects `framework = "arduino"` or `"micropython"` and requires explicit
experimental opt-in. The current supported profile is the unmodified Q343/BAV
RAM configuration, with no executor. Unsupported wiring, clocks, memory layouts,
features or persistent boot fail validation before tool invocation or hardware.

The SDK includes `runtimes/d121`, the MicroPython port and C++ setup/loop entry.
The SRAM loader belongs to `crates/weirdo/firmware/d121`. The internal packer and
CLI share `weirdo::psram` image and transport code. Public projects no longer
reference internal development directories. The ABI conformance fixture builds
the same bootstrap source, and the normal project build omits UI timing probes.

## Software checks

- `check-foreign-projects.sh` passed for copies of both example directories
  outside the checkout, including paths with spaces and no `WEIRDO_SDK` override.
  It built each application with the bundled SDK, validated both run stages
  before failing to open a deliberately invalid port, and checked refusal of
  persistent flash and Cargo dependency commands.
- `check-multitouch-runtimes.sh` built both local projects through Weirdo. Host
  tests verified each actual example's alternating-buffer rendering.
- `check.sh`, `check-ffi.sh`, `check-loader.sh`, `check-foreign-runtimes.sh` and
  dependency audits passed after moving the shared sources. Image bounds,
  identity and AMO/LR/SC instruction checks remain enabled.
- A CI job now runs copied-project checks with LLVM and target newlib headers.
  Local checks passed; the remote CI job has not run in this session.

## Hardware

The optimized Arduino image passed the owner's responsive/clean multitouch
observation. Its [timing capture](jc4827q343-arduino-damage-2026-10-28.log) measured
435,553 us for a full clear, 4,832 us for two marker fills and 21,072 us for one
presentation. This was the internal measurement build, not the new project
artifact without the probe.

From the MicroPython project directory, a single `weirdo run --initiate`
invocation built the application and loader, verified 14,864 SRAM bytes and
handed off 118,720 initialized PSRAM bytes. The normal Weirdo terminal captured
`PSRAM ENTRY OK`, `PSRAM RUNTIME OK` and `PSRAM ADOPT OK`, then exited successfully.
The owner confirmed responsive, clean multiple-finger tracking and releases.
See the [capture](jc4827q343-micropython-project-2026-10-28.log).

The MicroPython envelope was 118,848 bytes, SHA-256
`b8786e272e2c7036949dfdbe06af43fcbfc75faadcd5f4bc1673f2aec073018c`.
Both uploads left flash unchanged. Persistent recovery, power-on acceptance,
other profiles and a complete Arduino core/MicroPython board port remain separate.

| Consumer | Status |
| --- | --- |
| Rust / Embassy projects | Existing workflow retained; repository checks passed |
| Arduino project | Copied-project build/run validation passed; optimized rendering hardware-passed in measurement build |
| MicroPython project | Copied-project checks and single-command hardware upload/display/touch passed |
| Shared C ABI/bootstrap | Host/link/runtime regression checks passed |
| Weirdo / SDK | Foreign project dispatch and both-stage upload implemented; `init` foreign templates remain unavailable |
| Recovery | Experimental projects are RAM-only; persistent flash rejected; existing Rust early-hook requirements retained |
