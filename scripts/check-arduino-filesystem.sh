#!/bin/sh
# Execute the real LittleFS/Arduino adapter over the Rust NOR fixture.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
sources=${WEIRD_RUNTIME_SOURCES:-"$root/reference-downloads/runtimes"}
api="$sources/ArduinoCore-API"
mp="$sources/micropython"
if test ! -e "$api"; then
    git clone --depth 1 --branch 1.5.2 https://github.com/arduino/ArduinoCore-API.git "$api"
fi
test "$(git -C "$api" rev-parse HEAD)" = cd91833d90b4fe50e428021ba5051e2b7ceafc84
test "$(git -C "$mp" rev-parse HEAD)" = 0fd6c573ea815774668bbb16b8e197c8822368b2
test -z "$(git -C "$api" status --porcelain --untracked-files=normal)"
test -z "$(git -C "$mp" status --porcelain --untracked-files=normal)"
out="$root/target/arduino-filesystem"
mkdir -p "$out"
CARGO_TARGET_DIR="$out/rust" cargo build --locked --release --features host-test,arduino-heap \
    --manifest-path "$root/docs/internal/development/ffi/Cargo.toml"
for unit in lfs2 lfs2_util; do
    ${CC:-cc} -std=c11 -Wall -Wextra -Werror -DLFS2_NO_DEBUG -DLFS2_NO_WARN \
        -DLFS2_NO_ERROR -DLFS2_NO_MALLOC -c "$mp/lib/littlefs/$unit.c" -o "$out/$unit.o"
done
${CXX:-c++} -std=c++17 -fno-exceptions -fno-rtti -Wall -Wextra -Werror -Wno-main \
    -DWEIRD_CONSOLE_BAUD=115200 -DLFS2_NO_MALLOC \
    -I "$root/runtimes/arduino/core" -I "$api" -I "$mp/lib/littlefs" \
    -I "$root/runtimes/arduino/libraries/Weird/src" -I "$root/crates/weird-hal-ffi/include" \
    "$root/docs/internal/development/runtime-probes/arduino-filesystem.cpp" \
    "$root/runtimes/arduino/core/FS.cpp" "$root/runtimes/arduino/core/Arduino.cpp" \
    "$root/runtimes/arduino/core/Numbers.cpp" "$api/api/String.cpp" "$api/api/Common.cpp" \
    "$api/api/Print.cpp" "$api/api/Stream.cpp" "$out/lfs2.o" "$out/lfs2_util.o" \
    "$out/rust/release/libweird_ffi_proof.a" -lpthread -ldl -lm -o "$out/acceptance"
"$out/acceptance"
vm=${WEIRD_MICROPYTHON_VM:-"$root/target/micropython-devices/unix/weird-micropython"}
test -x "$vm" || { echo 'Run scripts/check-micropython-devices.sh first' >&2; exit 1; }
exchange="$root/docs/internal/development/runtime-probes/micropython-devices/arduino-volume.py"
"$vm" "$exchange" create "$out/volume.bin"
WEIRD_FS_IMAGE="$out/volume.bin" "$out/acceptance"
"$vm" "$exchange" verify "$out/volume.bin"
