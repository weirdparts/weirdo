# Pinned WCH ISP source

Source: https://github.com/ch32-rs/wchisp
Commit: `553327eeeea9fdc30414f1e5c74d1ff14b228a26`
License: GPL-2.0, retained in `wchisp/LICENSE`.

`src/`, `devices/`, Cargo.toml, LICENSE and README.md are copied from that
revision. The only local source changes add the `usb-libusb` feature and gate
`rusb`, `UsbTransport` and `Flashing::new_from_usb` behind it. Defaults preserve
upstream behavior. The helper disables default features and supplies an `nusb`
transport through upstream's existing `Transport` trait.

This avoids requiring a system libusb or Apple SDK headers when building the
helper with Weirdo's managed Rust/Zig tools. WCH command encoding, device
identification, UID checks, programming and verification remain upstream code.
No flash protocol has been reimplemented. Remove this local feature patch when
upstream supports a build without libusb. Refresh this record and Cargo.lock
when updating the vendored revision.
