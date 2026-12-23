AG32 fabric 2026.12.10-r2 corrects full-word RAM read-during-write behavior. R1 advertised write-first and no-change to Yosys but silently emitted read-first for both. R2 implements the logical policies at the same read edge with forwarding/hold logic around native read-first RAM. Native write-through bits remain unqualified.

The qualified profile is Diretta Q32, X13Y4, x18 Port A, HSE8 and 10 MHz. Each corrected CPU probe passes 552960 comparisons; each policy passes 30000000 cycle comparisons, including consecutive writes. A wrong-oracle control detects all ten million injected errors. Port-B hardware writes, startup contents and cross-port collisions remain unqualified.

This release also packages source-engine automatic RAM placement, spatial spreading and timing-aware compaction. It preserves the original twelve-lane cycle contract. These retry heuristics are not a general build-speed or Fmax guarantee.

All four host engines are recompiled twice after cleaning the engine crate, with byte-identical archives. Each archive's bundled Yosys regenerates seven qualified reference images. Mac x86-64 executes under Rosetta, and both Linux architectures execute in Ubuntu 24.04 containers. Linux requires glibc 2.28 or later. The current PR #1 CLI recognizes R2 and uses it in new Diretta projects; older projects need their explicit pin updated with that CLI.

This is an experimental prerelease. Existing release assets and manifests stay immutable, and GitHub Latest remains unchanged. AG32 Embassy, Arduino and MicroPython adapters remain unavailable. Package-wide electrical and PVT qualification is limited by the available Q32 bench.

Source and hardware record: https://github.com/weirdparts/weirdo/blob/ag32-diretta-bench/docs/internal/development/validation/ag32-read-policies-2026-12-10/README.md

SHA-256 archive digests:

- `ag32-fabric-2026.12.10-r2-aarch64-apple-darwin.tar.xz`: `db9239732736c7af4dc9049dc88e9a88edcb6f3e0daeaf5a5878d815654b5d22`
- `ag32-fabric-2026.12.10-r2-x86_64-apple-darwin.tar.xz`: `0e678a27fe1ca705a1b8ab93146a78ab5acc55da40258aabb5165c7eac591b03`
- `ag32-fabric-2026.12.10-r2-x86_64-unknown-linux-gnu.tar.xz`: `38ef11563ced2f18d744936f2afc50dbca4dd1f4b48ef0848934558494e4ee9f`
- `ag32-fabric-2026.12.10-r2-aarch64-unknown-linux-gnu.tar.xz`: `9cf2b8ef9616e94b0ea76cad603ff5a626a717eccc6e35a547522a83a4d44ecd`
