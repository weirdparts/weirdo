AG32 fabric 2026.12.10-r1 adds native and inferred 512 x 18 masked RAM to experimental Diretta Q32 support.

The qualified profile uses X13Y4, one 10 MHz crystal-derived clock, registered write data/address/mask/strobe, and inactive Port B. Each mask controls nine data bits. The RTL explicitly stages writes by one clock; the mapper adds no hidden pipeline. Direct MCU ingress and other unqualified dynamic-mask profiles are refused outside research mode. Fully initialize each word with a full write before masked updates; startup contents and other RAM modes remain unqualified.

Native and inferred projects pass 1,105,920 independent address/data/mask comparisons. A streaming probe passes 30 million one-per-clock read-first comparisons with changing masks. Its deliberately wrong expected bit produces 10 million errors in 10 million comparisons, verifying the error detector.

All four macOS/Linux ARM64/x86_64 packages reproduce five real-synthesis images, including the new masked RAM and unchanged scope, pin-clock, gated-clock and full-word RAM images. Binaries were independently recompiled and reproduced. A final data-only correction restricts masked read-register initialization to zero; the binaries remain byte-identical, and the corrected archives independently repack byte-identically and pass all five image cases.

The source passes 128 unit tests, 1,236 parity tests and five golden builds. Yosys is bundled. Source tag target: 3c3bd4b0c5c6c29a472537a8dffb7c730518c417. Previous releases remain available. See PR #1 and its masked-RAM validation record for exact projects, images, failures and limits.

General clock routing/domains, automatic placement improvements, other RAM widths/port modes and collisions, processor-bus rates above 200 MHz, other packages and electrical/PVT qualification remain open. This release does not claim full vendor parity.

Known issue corrected by 2026.12.10-r2: full-word write-first and no-change inference silently maps to native read-first behavior in this R1 release. The read-first baseline is unaffected. Use the current PR #1 CLI and update the project's explicit toolchain pin to 2026.12.10-r2 for corrected logical policies. See the [R2 release](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.10-r2) for the qualified profile and evidence. R1 assets remain unchanged.
