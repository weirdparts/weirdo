# Q343 MicroPython responsiveness investigation

The owner clarified that MicroPython feels slower than the Rust version, and
Arduino possibly does too. Earlier responsive/clean observations establish
functional multitouch behavior, not performance parity. Persistent programming
qualification was deferred to investigate this report. No flash writes occurred.

The installed Rust example explicitly configures 396 MHz and executes from SRAM.
The original foreign examples leave CPU frequency inherited and execute from
uncached PSRAM. Their identical panel and touch settings do not make these
equivalent execution conditions. The inherited CPU frequency was not measured.

## Initial inherited-clock probe

The RAM application was 120,456 bytes, SHA-256
`01f486e2cfcce1e6d86cd1a6843f242dc5e84b6db1b4e57ca00c41e2354f9212`.
The first stage and PSRAM application were verified and handed off successfully.
The standard upstream MicroPython time API passed the probe's wrapping-arithmetic
and minimum-sleep checks. See the
[raw capture](jc4827q343-micropython-performance-inherited-2026-10-28.log).

| Operation | Samples | Total microseconds | Mean microseconds |
| --- | ---: | ---: | ---: |
| Full-screen clear | 1 | 437409 | 437409 |
| Erase/draw one marker | 32 | 232636 | 7269.875 |
| Erase/draw five markers | 32 | 1073853 | 33557.90625 |
| Touch polling | 32 | 54501 | 1703.15625 |
| Presentation | 32 | 1059384 | 33105.75 |

These timings include Python loop and call overhead, exclude serial printing
between measurement groups, and are not an end-to-end latency or sustained FPS
measurement. Finger count here is synthetic rendering work, not observed touch
contacts. The touch-poll group did not record returned contact counts.

The subsequent `import demo` failed because the minimal port disabled upstream
external/frozen import resolution. Timing results were printed before that
failure; the application then entered its REPL instead of starting the demo.
The port now enables upstream import handling with a no-filesystem stat hook.
Both clock variants are being rebuilt; importing the demo and 396 MHz execution
still need hardware acceptance. The new importer changes executable layout, so
the initial sample is a diagnostic baseline, not a strict paired comparison
against a differently built 396 MHz image. Both corrected images built and
passed the PSRAM layout, identity, undefined-symbol and memory-atomic audits.
The corrected inherited image is 122,040 bytes; the 396 MHz image is 122,232
bytes. The 396 MHz upload is waiting for a fresh manual BOOT/RESET.

## 396 MHz probe

The corrected image was uploaded after manual BOOT/RESET. SHA-256:
`d641067db86a9e28e466f9c05189ceba5a8a0b2761ccecc63f080af881f1ec91`.
Weirdo verified 15,120 SRAM loader bytes and handed off 122,104 initialized
PSRAM bytes. Startup, adoption and the time API checks passed. No exception
appeared after `PERF DONE; starting multitouch demo`. Visible responsiveness
relative to Rust is awaiting the owner's observation.

| Operation | Samples | Total microseconds | Mean microseconds |
| --- | ---: | ---: | ---: |
| Full-screen clear | 1 | 225969 | 225969 |
| Erase/draw one marker | 32 | 123639 | 3863.71875 |
| Erase/draw five markers | 32 | 568977 | 17780.53125 |
| Touch polling | 32 | 37134 | 1160.4375 |
| Presentation | 32 | 1063191 | 33224.71875 |

Evidence: [396 MHz capture](jc4827q343-micropython-performance-396-2026-10-28.log).
Five-marker rendering took about 47% less time than the initial baseline.
Importer changes mean this is not a strict clock-only experiment. Presentation
time was similar; the shared display driver deliberately waits for latch
acknowledgement and a subsequent fresh vertical blank before retiring the old
buffer. Both Rust and foreign runtimes retain this ownership rule. It was not
weakened to improve the benchmark. No flash was written.

The [probe](../runtime-probes/performance/README.md) retains reproducible sources
and documents timing scope. Instruction/data caches remain disabled. No cache
or graphics ownership rules were relaxed to obtain a speedup.
