# Target C headers

Weirdo downloads newlib 4.6.0.20260123 from its upstream source archive and
installs its common and RISC-V headers in the project's managed toolchain.
The source archive includes `COPYING.NEWLIB` and per-file license notices.

`newlib.h` and `_newlib_version.h` are generated configuration headers from the
RISC-V newlib 4.6.0.20260123 package used to qualify the D121 foreign runtime.
This directory keeps them so installation does not need to compile newlib or
run its configure probes. They contain no host paths. The release manifest
pins the matching upstream archive by SHA-256.

These headers supply C types and declarations. The firmware links the selected
MicroPython libc routines and Rust implementations, not a full newlib library.
Do not expose more libc facilities until you have qualified their
implementations and ABI on the target.
