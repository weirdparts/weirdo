# Foreign-runtime multitouch build checks

Date: 2026-10-28. Both actual public example sources compile and package for
the Q343/D121BAV PSRAM runner. Physical display/touch acceptance is pending for
each language. These RAM uploads leave installed firmware unchanged.

`scripts/check-multitouch-runtimes.sh` passed using LLVM 22 and target newlib
headers. It builds upstream runtime dependencies, checks image layout and
identity, rejects undefined symbols and unsupported PSRAM AMO/LR/SC, and
verifies that selecting a persistent environment fails compilation.
`scripts/check-ffi.sh`, `scripts/check.sh` and dependency checks also passed.

| Image | Envelope bytes | SHA-256 |
| --- | ---: | --- |
| Arduino multitouch | 31,320 | `81f47f592241593e210e384107cb66babf16d975ce9f23cafb170dab9c8d9ee2` |
| MicroPython multitouch | 118,176 | `4914a99181a3310e96ff2616d295b08d9908e1ecc3fa1a4ac1be581d6abd39ff` |

Both images use a 16 KiB stack. MicroPython also has a 64 KiB GC heap.
Rust owns scanout buffers, touch bus and control pins. Adapters exchange copied
contacts and drawing operations through ABI v2, with no foreign framebuffer
pointers. Each fresh touch report redraws the frame, with color selected by ID.

| Q343 mode | Rust / Embassy | Arduino | MicroPython | Weirdo / templates | Recovery |
| --- | --- | --- | --- | --- | --- |
| Existing SRAM / persistent Rust | Existing examples retained; software checks passed | C ABI link checks passed | Not applicable | Rust workflows retained | Shared early hook required for persistent builds |
| Experimental PSRAM applications | Shared HAL and C ABI checks passed | Multitouch build-only | Multitouch build-only | Internal runner; public foreign projects unavailable | RAM-only; persistent environment rejected |

Next hardware check: upload each image separately, observe multiple simultaneous
contacts, overlapping squares, partial release and complete release. Record
language and contact count separately. Existing Print and minimal REPL hardware
passes do not establish multitouch behavior. Follow the
[test procedure](../runtime-probes/multitouch.md).

## Arduino upload

After the owner confirmed BOOT/RESET readiness, Weirdo verified and executed
the 13,840-byte SRAM first stage. The internal uploader verified and handed off
31,192 initialized application bytes from the Arduino image listed above.
The application reported `PSRAM ENTRY OK`, `PSRAM RUNTIME OK` and
`PSRAM ADOPT OK`. The ten-second capture exited successfully with no reported
trap. See the [raw capture](jc4827q343-arduino-multitouch-2026-10-28.log).

The owner reported that it appears to work, but is "super slow." This is a
functional observation, not a full contact-count/overlap acceptance or a measured
frame rate. The initial examples cleared 130,560 pixels per fresh report.
MicroPython multitouch has not been uploaded. Neither upload wrote flash.

## Redraw cost correction

Both examples now keep a separate contact history for each physical buffer,
erase its old markers and draw current markers. They initialize both buffers
once and advance history only after a successful presentation. At five previous
and five current contacts, an update requests at most 6,250 pixel writes. One
old and one new contact need 1,250, compared with 131,185 for the initial clear
and marker. These are work counts, not measured speedups.

The host tests run each actual example through 100 reports and intervening
not-ready responses, comparing each displayed buffer to an independent full
redraw. They include corner clipping, overlaps, changing IDs, partial releases
and all-finger release. Both passed. The private RAM runner now measures clear,
marker-pair and presentation durations before entering either runtime.
The revised images still need hardware measurement and user observation.

The revised Arduino image subsequently ran on Q343. Its one-shot timing probe
reported `clear=435553`, `marker_pair=4832`, `present=21072`, all microseconds.
These are individual operation measurements, not a sustained frame-rate test.
The owner confirmed the revised demo is responsive and clean with multiple
fingers and release. See the
[capture](jc4827q343-arduino-damage-2026-10-28.log). Flash was unchanged.

The revised runtime build, Clippy, image validation and PSRAM instruction audit
passed. The images include the one-shot timing probe in the private runner.

| Revised image | Envelope bytes | SHA-256 |
| --- | ---: | --- |
| Arduino | 35,088 | `6e863eb7924cd7dc7223c50230bd6d6971c4c0690f9d73034179a524d68e09b8` |
| MicroPython | 120,728 | `034dae4cb246ac2c2bcc94f785fed827c945ae8478b42def97b3fd611d474c14` |

The shared HAL, C ABI, clocks, cache policy and buffer-retirement rules are
unchanged. Rust/Embassy already use per-buffer history; both foreign examples
now follow that behavior. Weirdo's public runtime availability and persistent
recovery restrictions are unchanged.
