# macOS linker interfaces

`libiconv.tbd` and `libcharset.1.tbd` are unmodified from cargo-zigbuild commit
`2ffd80658c96b5ff971085dd509e58e5b441f1c8`, under its included MIT license:
https://github.com/rust-cross/cargo-zigbuild/tree/2ffd80658c96b5ff971085dd509e58e5b441f1c8/src/macos

Rust's host standard library links iconv. Zig includes macOS libc interfaces but
not these two linker interfaces. The stubs refer to libraries supplied by macOS;
no implementation of iconv, Apple SDK or OS binary is bundled here. Keeping
these existing upstream stubs lets Rust build scripts and proc macros link
without requiring Xcode command-line tools.

`IOKit.framework/IOKit.tbd` and `CoreFoundation.framework/CoreFoundation.tbd`
are project-authored linker symbol declarations under this repository's
MIT/Apache-2.0 license. They list the framework imports of `nusb`, `serialport`
and their CoreFoundation dependencies for aarch64/x86_64 macOS. They contain no
Apple SDK headers or framework implementation. The native WCH helper links to
the frameworks supplied by macOS through these interfaces.

When updating those dependencies, compare undefined framework symbols from
managed LLVM's `llvm-nm --undefined-only` against these lists, then rebuild and
run the helper on macOS. Do not add symbols merely to hide a wrong deployment
target or an ABI mismatch.
