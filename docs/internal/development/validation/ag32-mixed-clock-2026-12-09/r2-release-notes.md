Corrects split-clock timing selection and source-specific multicycle validation. R2 selects the physical domain with the worst achievable-frequency/target ratio, then prints that domain's actual Fmax and target. A slower domain can no longer hide a faster domain's failed target. Multicycle rules require matching unambiguous physical rates, including beneath existing destination-wide exceptions.

All four host packages rebuilt the same qualified scope image. Each engine was forcibly cleaned and recompiled with dependency caches retained, then reproduced its archive byte-identically. Engine source: 32def35998a40d362bd8875bd27fd3e328f046f5.

Fresh managed CLI downloads passed 60 PWM/scope acquisitions, 200/100 MHz bus/RAM stress, and a 124/248 MHz PWM capture over 12,399 periods. The latter retains its conservative timing failure and explicit override. A fresh normal wbig12 build selected seed 3, reproduced the prior qualified bitstream exactly and passed ten rounds of 1,000 parallel updates per lane with the original combinational sum and zero state/sum/CRC errors.

Local checks passed 116 engine unit tests, four unchanged golden images, 1,234 parity tests, CLI suites of five and 97 tests, release clippy, dependency audits and a 48-page documentation build. Five engine hardware tests and twenty CLI integration tests remain ignored. Hosted CI remains blocked by billing.

Use the updated CLI and pin 2026.12.09-r2. Newly generated Diretta Rust projects select this release. R1 remains a prerelease with its known split-clock issue documented. Earlier assets and manifests are unchanged. This release inherits the December 9 PLL/RAM fixes and normal twelve-lane flow. No HAL, runtime startup or persistent boot path changed.

Evidence: docs/internal/development/validation/ag32-mixed-clock-2026-12-09/README.md. Other package silicon, fast electrical/PVT qualification, source-engine pin/gated clocks and unrelated-clock phase constraints remain open.
