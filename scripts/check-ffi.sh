#!/bin/sh
# Host conformance and mixed C/C++ + Rust links. Does not connect to hardware.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
if ! command -v cbindgen >/dev/null 2>&1 || test "$(cbindgen --version)" != 'cbindgen 0.29.4'; then
    echo 'Install the pinned header generator: cargo install cbindgen --version 0.29.4 --locked' >&2
    exit 1
fi
header=crates/weird-hal-ffi/include/weird_hal.h
if test "${1:-}" = --update-header; then
    cbindgen --quiet --config crates/weird-hal-ffi/cbindgen.toml --crate weird-hal-ffi --output "$header"
    exit
fi
if test "$#" != 0; then
    echo 'Usage: scripts/check-ffi.sh [--update-header]' >&2
    exit 1
fi
out="${CARGO_TARGET_DIR:-$root/target}/ffi-proof"
mkdir -p "$out"
cbindgen --quiet --config crates/weird-hal-ffi/cbindgen.toml --crate weird-hal-ffi --output "$out/weird_hal.h"
cmp "$header" "$out/weird_hal.h"
# Apple clang lacks RISC-V. Prefer the separately installed LLVM on macOS.
if test -z "${FFI_LLVM_BIN:-}"; then
    if test -x /opt/homebrew/opt/llvm@22/bin/clang; then
        FFI_LLVM_BIN=/opt/homebrew/opt/llvm@22/bin
    elif test -x /usr/lib/llvm-18/bin/clang; then
        FFI_LLVM_BIN=/usr/lib/llvm-18/bin
    else
        FFI_LLVM_BIN=$(dirname "$(command -v clang)")
    fi
fi
for tool in clang llvm-nm llvm-readelf llvm-size; do
    if test ! -x "$FFI_LLVM_BIN/$tool"; then
        echo "Set FFI_LLVM_BIN to an LLVM bin directory containing $tool" >&2
        exit 1
    fi
done
cc="$FFI_LLVM_BIN/clang"
host=$(rustc -vV | sed -n 's/^host: //p')
lld="$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"
proof="$root/docs/internal/development/ffi"
manifest="$proof/Cargo.toml"
include="$root/crates/weird-hal-ffi/include"
cargo fmt --manifest-path "$manifest" -- --check
cargo test --locked -p weird-hal-ffi --features host-test
cargo clippy --locked -p weird-hal-ffi --all-targets --features host-test -- -D warnings
CARGO_TARGET_DIR="$out/host" cargo build --locked --manifest-path "$manifest" --release --features host-test
CARGO_TARGET_DIR="$out/host" cargo clippy --locked --manifest-path "$manifest" --release --features host-test -- -D warnings
# Host tests use the system C toolchain/stdlib; only cross-compilation uses LLVM.
host_cc=${CC:-cc}
host_cxx=${CXX:-c++}
"$host_cc" -std=c11 -Wall -Wextra -Werror -I "$include" -c "$proof/conformance.c" -o "$out/host-c.o"
"$host_cxx" -x c++ -std=c++17 -Wall -Wextra -Werror -I "$include" -c "$proof/conformance.c" -o "$out/host-cpp.o"
for language in c cpp; do
    # std's native dependencies on the supported Unix host platforms.
    "$host_cxx" "$out/host-$language.o" "$out/host/release/libweird_ffi_proof.a" -lpthread -ldl -lm -o "$out/host-$language"
    "$out/host-$language"
done
c++ -std=c++17 -Wall -Wextra -Werror -I "$include" \
    -I "$root/runtimes/arduino/libraries/Weird/src" "$proof/arduino-devices.cpp" \
    "$out/host/release/libweird_ffi_proof.a" -lpthread -ldl -lm -o "$out/arduino-devices"
"$out/arduino-devices"
cargo build --locked -p weirdo
cli="${CARGO_TARGET_DIR:-$root/target}/debug/weirdo"
for env in q343 q343_flash bbv; do
    chip=d121bav
    if test "$env" = bbv; then chip=d121bbv; fi
    target_dir="$out/$env"
    WEIRDO_ENV="$env" CARGO_TARGET_DIR="$target_dir" cargo build --locked --manifest-path "$manifest" \
        --release --target riscv32imac-unknown-none-elf --features "$chip"
    WEIRDO_ENV="$env" CARGO_TARGET_DIR="$target_dir" cargo clippy --locked --manifest-path "$manifest" \
        --release --target riscv32imac-unknown-none-elf --features "$chip" -- -D warnings
    archive="$target_dir/riscv32imac-unknown-none-elf/release/libweird_ffi_proof.a"
    # Cargo build and Clippy can retain different OUT_DIRs. Generate the linker
    # through the shared board resolver instead of guessing a Cargo cache path.
    linker_script="$target_dir/link.x"
    (cd "$proof" && "$cli" --env "$env" board linker) > "$linker_script"
    for language in c cpp; do
        standard=c11
        set -- -x c
        if test "$language" = cpp; then
            standard=c++17
            set -- -x c++ -nostdinc++ -fno-exceptions -fno-rtti -fno-threadsafe-statics
        fi
        object="$target_dir/probe-$language.o"
        elf="$target_dir/probe-$language.elf"
        "$cc" --target=riscv32-unknown-none-elf -march=rv32imac -mabi=ilp32 -mcmodel=medany \
            -std="$standard" -Os -ffreestanding -fno-builtin -fno-stack-protector \
            -ffunction-sections -fdata-sections -fno-unwind-tables -fno-asynchronous-unwind-tables \
            -Wall -Wextra -Werror "$@" -I "$include" -c "$proof/probe.c" -o "$object"
        "$lld" -flavor gnu --gc-sections -T "$linker_script" "$object" "$archive" -o "$elf"
        if test "$env" = q343_flash; then
            # Even a linked image retaining its board marker must fail if a
            # linker override redirects recovery to the empty SRAM stub.
            if "$lld" -flavor gnu --gc-sections -T "$linker_script" \
                --defsym=d121_board_pre_init=d121_default_pre_init \
                "$object" "$archive" -o "$target_dir/invalid-$language.elf" \
                > "$target_dir/recovery-$language.log" 2>&1; then
                echo 'ERROR: persistent image accepted an empty recovery hook' >&2
                exit 1
            fi
            grep -q 'Persistent boot requires an early BOOT recovery implementation' "$target_dir/recovery-$language.log"
        fi
        "$FFI_LLVM_BIN/llvm-size" "$elf"
        "$FFI_LLVM_BIN/llvm-readelf" -h -A "$elf" > "$elf.attributes"
        grep -q 'Entry point address:.*0x30043100' "$elf.attributes"
        grep -q 'Flags:.*0x1, RVC' "$elf.attributes"
        grep -q 'Stack alignment is 16-bytes' "$elf.attributes"
        "$FFI_LLVM_BIN/llvm-nm" --defined-only "$elf" > "$elf.symbols"
        for symbol in _start main weird_abi_version weird_gpio_open weird_gpio_read weird_gpio_write \
            weird_console_open weird_console_write weird_console_read weird_console_flush \
            weird_close weird_release_all weird_time_now weird_delay_us; do
            test "$(grep -c " T $symbol\$" "$elf.symbols")" = 1
        done
        start=$(sed -n 's/^\([0-9a-f]*\) [A-Za-z] __init_array_start$/\1/p' "$elf.symbols")
        end=$(sed -n 's/^\([0-9a-f]*\) [A-Za-z] __init_array_end$/\1/p' "$elf.symbols")
        if test "$language" = cpp; then
            test "$((0x$end - 0x$start))" = 4
        else
            test "$start" = "$end"
        fi
        # The CLI validates and packs the actual ELF before opening a port. A
        # directory is deliberately not a serial device. Reaching its connection
        # message proves the normal image/identity/recovery checks accepted it.
        if (cd "$proof" && "$cli" --env "$env" --port "$out" run "$elf" --no-monitor) > "$elf.validation" 2>&1; then
            echo 'ERROR: directory accepted as a serial port' >&2
            exit 1
        fi
        grep -F "guition-jc4827q343 on $out." "$elf.validation"
    done
done
# Both foreign runners use this bootstrap. Keep persistent refusal in the CI
# check that needs no upstream Arduino/MicroPython checkout or newlib headers.
for features in d121bav d121bav,i2c d121bav,spi d121bav,analog d121bav,irq d121bav,soft-spi d121bav,storage d121bav,touch d121bav,display d121bav,display,touch; do
    WEIRDO_ENV=q343 CARGO_TARGET_DIR="$out/capabilities" cargo clippy --locked \
        --manifest-path "$manifest" --release --target riscv32imac-unknown-none-elf \
        --features "$features" -- -D warnings
done
# Independent startup must also keep unrelated driver dependencies out.
for capability in display touch; do
    cargo tree --locked -p weird-hal-ffi --target riscv32imac-unknown-none-elf \
        --no-default-features --features "d121bav,$capability" -e normal --prefix none \
        > "$out/$capability-dependencies.txt"
done
if grep -q '^weird-gt911 ' "$out/display-dependencies.txt" ||
    grep -q '^embedded-graphics-core ' "$out/touch-dependencies.txt"; then
    echo 'ERROR: independent capabilities pulled in an unrelated driver' >&2
    exit 1
fi
for features in psram-runtime psram-runtime,display psram-runtime,touch psram-runtime,display,touch; do
    if WEIRDO_ENV=q343_flash CARGO_TARGET_DIR="$out/recovery-refusal" cargo check --locked \
        --manifest-path "$manifest" --release --target riscv32imac-unknown-none-elf \
        --features "d121bav,$features" > "$out/recovery-$features.log" 2>&1; then
        echo 'ERROR: experimental PSRAM runtime accepted persistent boot' >&2
        exit 1
    fi
    grep -q 'PSRAM runtime is RAM-only' "$out/recovery-$features.log"
done
# A fixture backend must never become a firmware implementation.
if cargo check --locked -p weird-hal-ffi --target riscv32imac-unknown-none-elf --features d121bav,host-test > "$out/mock-refusal.log" 2>&1; then
    echo 'ERROR: host test backend accepted in firmware' >&2
    exit 1
fi
grep -q 'host-test is only for host conformance tests' "$out/mock-refusal.log"
echo 'PASS: generated C ABI, C/C++ host conformance, RV32IMAC/ILP32 links and image validation'
