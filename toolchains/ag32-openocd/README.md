# AG32 OpenOCD

The AG32's RISC-V debug module sits behind an ARM ADIv5 DAP, so OpenOCD needs
`target create riscv -dap`. Stock OpenOCD does not have it yet; this builds
OpenOCD change [9590](https://review.openocd.org/c/openocd/+/9590) (Tomas
Vanek, patchset 2, commit `9aa0f976`) with `patches/`, and links libusb and
hidapi statically.

- `build.sh <rust target> <dir>` builds and packs one host, plus the exact
  source as `ag32-openocd-<version>-source.tar.xz`. Linux builds use zig
  against glibc 2.28 (`GLIBC=2.28`); they run on any distribution since.
- `agrv2k.cfg` (CMSIS-DAP probe) and `agrv2k-tigard.cfg` (Tigard) are
  installed as `ag32/…` on OpenOCD's script path; weirdo uses `ag32/agrv2k.cfg`
  unless `WEIRDO_AG32_PROBE_CFG` names another.
- Releases are dated (`VERSION`). Push the tag `ag32-openocd-<date>` and
  `.github/workflows/ag32-openocd.yml` publishes every host, then pin the
  archives in a toolchain release manifest.

OpenOCD is GPL-2.0 (`share/licenses` in each archive); libusb is LGPL-2.1 and
hidapi BSD.
