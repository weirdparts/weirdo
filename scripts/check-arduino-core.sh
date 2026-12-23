#!/bin/sh
# Execute the Arduino compatibility core over the Rust host fixture.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
api=${WEIRD_RUNTIME_SOURCES:-"$root/reference-downloads/runtimes"}/ArduinoCore-API
test "$(git -C "$api" rev-parse HEAD)" = cd91833d90b4fe50e428021ba5051e2b7ceafc84
test -z "$(git -C "$api" status --porcelain --untracked-files=normal)"
out="$root/target/arduino-core"
CARGO_TARGET_DIR="$out/rust" cargo build --locked --release --features host-test,arduino-heap \
    --manifest-path "$root/docs/internal/development/ffi/Cargo.toml"
gc_sections=-Wl,--gc-sections
if test "$(uname -s)" = Darwin; then gc_sections=-Wl,-dead_strip; fi
# Upstream Common.h declares main with C linkage; suppress that host-only warning.
${CXX:-c++} -std=c++17 -Wall -Wextra -Werror -Wno-main \
    -ffunction-sections -fdata-sections "$gc_sections" -DWEIRD_CONSOLE_BAUD=115200 \
    -I "$root/runtimes/arduino/core" -I "$api" -I "$root/crates/weird-hal-ffi/include" \
    "$root/docs/internal/development/runtime-probes/arduino-core.cpp" \
    "$root/runtimes/arduino/core/Arduino.cpp" "$root/runtimes/arduino/core/Wire.cpp" \
    "$root/runtimes/arduino/core/SPI.cpp" \
    "$root/runtimes/arduino/core/Numbers.cpp" "$api/api/String.cpp" "$api/api/Common.cpp" \
    "$api/api/Print.cpp" "$api/api/Stream.cpp" \
    "$out/rust/release/libweird_ffi_proof.a" -lpthread -ldl -lm -o "$out/acceptance"
"$out/acceptance"
echo 'PASS: Arduino Serial, Print/Stream/String, heap, Wire, SPI, analog, GPIO IRQ and time'
