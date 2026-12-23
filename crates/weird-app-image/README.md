# weird-app-image

weird-app-image is the experimental, unpublished `no_std` image validation
shared by the D121 PSRAM first stages and weirdo's build/upload tooling. It
allocates no memory and contains no unsafe code, device drivers, ELF parser or
execution API.

The versioned header binds a payload to an exact chip and resolved board
fingerprint. Validation checks image bounds, entry alignment, stack separation
and global pointer placement. A table-free CRC32 from upstream `crc` detects
corruption in the header and payload. CRC32 is not an authenticity signature.

Callers supply trusted loader policy separately from the incoming image. A
validated layout only describes storage. It does not make arbitrary machine
code safe to run. The loader must keep exclusive memory ownership and verify
received bytes before handoff.

The initial format supports fixed-address RV32IMAC/ILP32 applications on D121BAV
and D121BBV. The board configuration and runtime still handle physical memory
initialization. The [internal loader](../../docs/internal/development/loader/README.md)
documents the format and development workflow. The format is not a stable SDK
upload interface yet.
