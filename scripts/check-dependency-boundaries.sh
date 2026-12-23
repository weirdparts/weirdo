#!/bin/sh
# Assert graph boundaries as well as compiling code: dead stripping is not enough.
set -eu
cd "$(dirname "$0")/.."
for manifest in Cargo.toml crates/weird-board-config/Cargo.toml examples/d121/Cargo.toml; do
    test -f "$manifest"
done
reject() {
    if printf '%s\n' "$graph" | grep -Eq "$1"; then
        printf '%s\n' "$graph" >&2
        echo "Unexpected dependency in $scope: $1" >&2
        exit 1
    fi
}
scope=board-config
graph=$(cargo tree --locked --manifest-path crates/weird-board-config/Cargo.toml -e normal,build --prefix none)
reject '^(weird-hal|embedded-|critical-section|embassy-)'
scope=weirdo
graph=$(cargo tree --locked -p weirdo -e normal,build --prefix none)
reject '^(weird-hal |weird-hal-artinchip |weird-nor |embedded-)'
scope=basic-d121
graph=$(cargo tree --locked -p weird-hal --no-default-features --features d121bav -e normal --prefix none)
reject '^(weird-nor |embedded-storage |embassy-|weird-app-image |crc |ch32-|qingke|weird-hal-wch |usb-device |usbd-serial )'
scope=ffi-d121
graph=$(cargo tree --locked -p weird-hal-ffi --no-default-features --features d121bav -e normal --prefix none)
reject '^(embassy-|serde |serde_json |cargo_metadata |cbindgen |libc |bitbang-hal-ng |weird-nor |embedded-storage )'
# USB-PD, its policy-engine traits and the HID/MIDI classes stay opt-in for
# both CH32X035 parts.
for chip in ch32x035g8u6 ch32x035c8t6; do
    scope=basic-$chip
    graph=$(cargo tree --locked -p weird-hal --no-default-features --features "$chip,usb" --target all -e normal --prefix none)
    reject '^(usbpd|usbd-hid|usbd-midi|weird-hal-artinchip |weird-nor )'
done
for feature in flash-agent rom-recovery; do
    scope=$feature
    graph=$(cargo tree --locked --manifest-path crates/weirdo/firmware/d121/Cargo.toml --no-default-features --features "d121bav,$feature" -e normal,build --prefix none)
    reject '^(embassy-|static_cell )'
done
scope=interactive
graph=$(cargo tree --locked --manifest-path examples/d121/Cargo.toml --no-default-features --features d121bav,interactive-demo -e normal --prefix none)
reject '^gt911 '
echo 'Dependency boundaries passed'
