# Dependency policy

Project creation uses the host-only `rustix` dependency on Linux/macOS for an
atomic no-replace directory rename. An ordinary Unix rename can overwrite an
existing empty directory. Windows uses its native no-replace rename behavior.
This reuses the version already locked through `tempfile`; it adds no firmware
dependency. Generated Rust projects without an executor use only the HAL's `rt`
feature and are checked for the absence of Embassy dependencies.

The HAL uses Rust embedded ecosystem traits for portable interfaces. Chip
register access and startup remain in the backend. Host configuration uses
`weird-chip-config`, a dependency-free crate shared with the backend, rather
than depending on hardware code. The portable GT911 reader uses only
`embedded-hal`; graphics and Embassy belong to its consumers.

Library commands use the host-only `cargo_metadata` crate for workspace/member
selection. Cargo itself edits manifests, resolves versions, maintains lockfiles
and fetches sources. This adds JSON/path metadata dependencies only to the host
CLI; the firmware dependency graph is unchanged.

## Checks

Software SPI uses `bitbang-hal-ng` 0.5.0 under MIT, behind the FFI `soft-spi`
feature. The HAL's optional `i2c-probe` feature uses the same crate for address-only
probes, with a borrowed open-drain adapter providing bounded clock stretching.
It implements embedded-hal 1.0 over owned GPIO and the HAL delay.
Arduino uses pinned ArduinoCore-API 1.5.2 Print, Stream, String and Common sources.
Its 64 KiB C heap uses rust-embedded's `embedded-alloc` 0.7.0 with the `llff`
backend, which depends on `linked_list_allocator` 0.10.6. Only the Arduino runtime
enables this feature. MicroPython keeps its GC allocator. Numeric parsing uses
the already pinned newlib sources; float formatting uses Rust core.
Both runtimes use the LittleFS2 sources bundled with the pinned MicroPython
revision, retaining their BSD-3-Clause notices. MicroPython supplies its upstream
VFS adapter; Arduino supplies File/FS conventions over upstream Stream/Print.
ArduinoCore-API has no FS implementation, and the ESP cores' FS wrappers depend
on C++ standard-library ownership facilities absent from this port. The local
adapter uses checked allocations and shared file state without adding libstdc++.
Both reach the same partition-limited Rust NOR driver. No separate filesystem
or flash implementation is maintained here.

Run both checks from a repository checkout:

```sh
sh scripts/check.sh
cargo install cargo-deny --version 0.20.2 --locked
sh scripts/check-dependencies.sh
```

The first command checks dependency boundaries, tests, Clippy, documentation,
chip selections and firmware images. The second script audits the workspace
manifests listed in it and their lockfiles with the policy in `deny.toml`. CI runs both.
All features and platforms are included in the audit graph, including the
optional desktop SDL dependency. This does not compile mutually exclusive chip
features together. Local packages, build dependencies and dev dependencies are
included in the license check.

Known advisories have no exceptions. The checker fetches the RustSec database
at run time. Unknown registries, Git sources, wildcard version requirements
and licenses outside the allowlist fail the check. Unversioned path
dependencies are allowed for unpublished local crates. Duplicate transitive
versions produce warnings because ecosystem compatibility adapters can need
different major versions. Review these warnings during upgrades rather than
forcing unrelated crate versions together.

`anyhow` has a minimum of 1.0.103. Applications use Embassy’s main macro
rather than depending directly on `static_cell` for executor storage.
The lockfiles currently select patched releases. Keep workspace lockfiles in
version control and rerun both scripts after dependency changes. Existing
registry versions are preserved when local crates are added or moved.

The experimental PSRAM loader shares `weird-app-image` between host and target.
It uses `crc` with `NoTable`, avoiding a checksum table in the SRAM first stage.
`rt-psram` enables it in the application runtime; ordinary HAL/SRAM builds do not
depend on it. ELF decoding stays in host tooling through the existing `object`
crate. The internal uploader uses the same `serialport` release as Weirdo.

Peripheral acquisition and the C ABI borrow guard use `critical-section` and
`Cell`. The Q343's uncached PSRAM mapping faults on memory atomic read/modify/write
instructions. Guard acquisition/release use short critical sections, with no
interrupt masking across a foreign transfer or delay. This reuses the existing
dependency and upstream RISC-V provider; host conformance uses its `std` provider.
The loader build checks the linked application for AMO and LR/SC instructions.

`CARGO_DENY=/path/to/cargo-deny sh scripts/check-dependencies.sh` selects an
explicit checker binary. Extra arguments select checks for local investigation,
for example `sh scripts/check-dependencies.sh advisories sources`. CI always
runs the complete policy.

## Licensing

Foreign package management adds host-only `toml_edit` for comment-preserving
manifest edits, `serde_json` for upstream metadata, and `url` for URL parsing and
relative references. Arduino CLI owns Arduino version resolution and sketch
processing. MicroPython's host adapter consumes mip metadata and adds project
locking; it does not resolve PyPI packages. These dependencies do not enter the
embedded HAL or the C ABI. Managed Arduino CLI and ctags are separate executable
tools, with their upstream licenses retained in their installations.

Project source is available under `MIT OR Apache-2.0`, at the recipient's
choice. See [LICENSE-MIT](../../../LICENSE-MIT) and
[LICENSE-APACHE](../../../LICENSE-APACHE). Every local crate declares this expression,
including unpublished firmware, board packages and host examples. Crates remain
`publish = false` while APIs and release packaging are under development.

Third-party dependencies retain their own licenses. Downloaded vendor SDKs,
datasheets and factory firmware under `reference-downloads/` are not covered by
the project's license. They are excluded from version control. Hardware facts
and protocol references in the source do not relicense those reference files.

The host CLI uses `serialport` 4.10.1 and the cache-directory library's
`option-ext` 0.2.0 dependency under MPL-2.0. Both have exact-version exceptions
in `deny.toml`; other MPL dependencies require review. A CLI binary
release must include third-party notices and tell recipients where to obtain
the corresponding MPL source, including any changes to covered files. Keep the
MPL notice and license with that source. Mozilla describes these requirements
in its [MPL FAQ](https://www.mozilla.org/en-US/MPL/2.0/FAQ/), questions 8 and 9.
The core HAL depends on neither of these packages.

For the current unmodified serialport dependency, the exact source is available
from the [4.10.1 crate archive](https://crates.io/api/v1/crates/serialport/4.10.1/download).
Update this reference and the exception when changing versions. Release
packaging must collect license texts and notices for the actual locked binary
graph, not just copy the project's two license files. No binary release or
crates.io publication is performed by these checks.

`option-ext` comes through `directories` and `dirs-sys`, only in the host CLI.
Its unmodified source is available in the
[0.2.0 crate archive](https://crates.io/api/v1/crates/option-ext/0.2.0/download).
The review checked its three Option helper implementations and exact dependency
path before adding the scoped exception.

The policy uses cargo-deny's
[license allowlist and per-crate exceptions](https://embarkstudios.github.io/cargo-deny/checks/licenses/cfg.html).
It checks declared dependency metadata and license texts, but is not a source
provenance audit or a replacement for the licenses themselves.

## CH32 additions, 2026-11-02

`ch32-hal` is pinned to `e1943152807529a810cae4c4a46aaf79700a4ef1`.
It supplies GPIO, clock setup, peripheral ownership, the QingKe runtime and
Embassy SysTick and TIM2 time drivers. X035 lacks an upstream USBFS device driver. The small
`weird-hal-wch` extension implements that controller over ch32-metapac and uses
upstream `usb-device`/`usbd-serial` for USB requests and CDC. It does not copy the
C USB stack or define another descriptor/class protocol. The USB dependencies
remain absent from D121 firmware dependency graphs.

The pinned HAL brings three maintenance advisories. `deny.toml` records exact
IDs, not blanket suppression: RUSTSEC-2026-0110 for bare-metal via the PAC's
cortex-m compatibility dependency, RUSTSEC-2026-0247 for bitmaps used by the
upstream OTG driver, and RUSTSEC-2024-0370 for proc-macro-error used by QingKe's
build-time entry macros. Our X035 driver does not use bitmaps or the OTG driver.
These advisories describe deprecated/unmaintained dependencies, not a diagnosed
vulnerability in this build. Recheck them on each upstream HAL/runtime upgrade
and remove the exceptions when those dependencies disappear. Unmodified bitmaps
has an explicit MPL-2.0 license exception; do not move its source into a
permissively licensed local driver.

The native WCH USB ISP helper is a separate GPL-2.0 executable. Its vendored
source and license ship in the SDK, and managed Cargo builds it per project.
Weirdo invokes the process; it does not link the GPL protocol library. `nusb`
provides USB transfers without a system libusb or Apple headers. The helper's
separate audit allows upstream's deprecated `GPL-2.0` SPDX spelling and the exact
serialport MPL exception. Its only maintenance-advisory exception is
RUSTSEC-2024-0449: upstream's unsafe-libyaml parses compile-time vendored device
tables, never user or USB input. Remove this exception when upstream replaces
serde_yaml. Both audit policies run in `scripts/check-dependencies.sh`.

## CH32X035C8T6 and ch32-pico, 2026-11-11

The LQFP48 part uses the same pinned `ch32-hal` and metapac; the X035 pin and
AFIO tables are shared across packages, so no new upstream source is needed.
Upstream's I2C and SPI drivers take compile-time pins and its blocking I2C
cannot hold a bus between calls, which Arduino `endTransmission(false)` needs.
`weird-hal-wch` therefore adds small run-time-routed I2C1 and SPI1 masters that
implement `embedded-hal` 1.0, following upstream's register sequences. This adds
`embedded-hal` to `weird-hal-wch`; it was already in every CH32 graph.

USB-PD reuses upstream's PHY. The optional `usbpd` feature adds `usbpd-traits`
2.0.0 (MIT, no dependencies) and `embassy-time` (already present through the
CH32 time driver) to adapt that PHY to the `usbpd` policy engine. The engine
itself, `usbpd` 3.0.0 (MIT) with `heapless` 0.9, `uom-ng`, `proc-bitfield` and
`thiserror`, is a dependency of the `examples/ch32-pico` USB-PD example only.
`scripts/check-dependency-boundaries.sh` keeps `usbpd*` out of the default CH32
graphs, and `scripts/check-dependencies.sh` audits the example's lockfile.

The composite USB functions add two optional dependencies to `weird-hal-wch`:
`usbd-hid` 0.10.2 (MIT OR Apache-2.0; its build-time `usbd-hid-macros`,
`usbd-hid-descriptors` and `bitfield` 0.19) for the HID class, used with raw
report descriptors, and `usbd-midi` 0.5.1 (MIT, `default-features = false`,
no runtime dependencies beyond `usb-device`) for USB-MIDI. Both sit behind
the `usb-hid` and `usb-midi` features. `usb-device` became an untargeted
`weird-hal-wch` dependency so host tests can run the composite descriptors;
the composite features also enable its `control-buffer-256` feature. The
compact `pd-sink` USB-PD sink has no new dependency: it uses upstream's PAC
and `embassy-time`. The boundary check keeps `usbd-hid` and `usbd-midi` out
of the default CH32 graphs.
