Superseded by [2026.12.09-r2](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.09-r2).

R1 can select a slower physical domain's lower absolute Fmax over a faster domain's worse frequency margin when both share one logical clock net. This can hide a failed timing target. Do not use R1 to qualify split-clock timing. R2 corrects the selection and checks physical rates for source-specific multicycle rules. Published R1 assets are unchanged.

R1 introduced source-specific timing exceptions and physical-delay Fmax reporting. Its single-clock PWM/scope and wbig12 checks remain recorded, with the later issue and correction linked from docs/internal/development/validation/ag32-timing-2026-12-09/README.md. Use R2 and the updated CLI for current builds.
