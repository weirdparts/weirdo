AG32 fabric engine 2026.12.10 for experimental Diretta Q32 support in Weirdo.

- Adds the qualified PIN21 external clock path at up to 500 kHz and optional registered IO5 enable. The source CLI enforces the measured placement, clock and SRAM-only bounds.
- Uses bounded congestion feedback for close routing failures. The paired dense-design cases preserve their behavior; the original twelve parallel xorshift lanes and combinational sum remain unchanged.
- Captures congestion inputs in replay metadata so successful adaptive attempts can be reproduced after scratch cleanup.

All four macOS/Linux ARM64/x86_64 archives were independently recompiled and rebuilt byte-identically. Each archive generated the exact qualified scope, pin-clock and gated-clock images. Yosys is included.

Source engine commit: `1eb07a216157355d6fba1a61576dee97a8ba0dc0`. The CLI manifest pins all four SHA-256 digests. Previous releases remain available.

General external clocks, independent pin domains, additional RAM modes and higher clock limits remain unqualified. Other packages and electrical/PVT qualification require hardware beyond the available Diretta Q32 bench. See the source roadmap and committed validation records for exact limits.
