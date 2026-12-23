#!/bin/sh
# Compile/link size probes and checked PSRAM applications. Never opens hardware.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
probe="$root/docs/internal/development/runtime-probes"
sources=${WEIRD_RUNTIME_SOURCES:-"$root/reference-downloads/runtimes"}
out="$root/target/runtime-probes"
: "${NEWLIB_INCLUDE:?Set NEWLIB_INCLUDE to the target newlib include directory}"
test -f "$NEWLIB_INCLUDE/newlib.h"
if test -z "${FFI_LLVM_BIN:-}"; then
    if test -x /opt/homebrew/opt/llvm@22/bin/clang; then
        FFI_LLVM_BIN=/opt/homebrew/opt/llvm@22/bin
    else
        FFI_LLVM_BIN=$(dirname "$(command -v clang)")
    fi
fi
for tool in clang llvm-size llvm-nm llvm-readelf llvm-objcopy llvm-objdump; do test -x "$FFI_LLVM_BIN/$tool"; done
mkdir -p "$sources" "$out"

checkout() {
    name=$1 tag=$2 revision=$3 url=$4
    if test ! -e "$sources/$name"; then
        git clone --depth 1 --branch "$tag" "$url" "$sources/$name"
    fi
    if test "$(git -C "$sources/$name" rev-parse HEAD)" != "$revision" ||
        test -n "$(git -C "$sources/$name" status --porcelain --untracked-files=normal)"; then
        echo "ERROR: $name must be a clean checkout of $revision" >&2
        exit 1
    fi
}
checkout ArduinoCore-API 1.5.2 cd91833d90b4fe50e428021ba5051e2b7ceafc84 https://github.com/arduino/ArduinoCore-API.git
checkout micropython v1.29.0 0fd6c573ea815774668bbb16b8e197c8822368b2 https://github.com/micropython/micropython.git
sh scripts/check-arduino-core.sh

host=$(rustc -vV | sed -n 's/^host: //p')
lld="$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"
archive="$out/rust/riscv32imac-unknown-none-elf/release/libweird_ffi_proof.a"
include="$root/crates/weird-hal-ffi/include"
WEIRDO_ENV=q343 CARGO_TARGET_DIR="$out/rust" cargo build --locked \
    --manifest-path "$root/docs/internal/development/ffi/Cargo.toml" \
    --release --target riscv32imac-unknown-none-elf --features d121bav
cargo build --locked -p weirdo
cli="${CARGO_TARGET_DIR:-$root/target}/debug/weirdo"
(cd "$root/docs/internal/development/ffi" && "$cli" --env q343 board linker) > "$out/sram.x"

cc="$FFI_LLVM_BIN/clang"
{
    "$cc" --version
    rustc -vV
    printf 'newlib headers: %s\n' "$NEWLIB_INCLUDE"
    "$cc" --target=riscv32-unknown-none-elf -isystem "$NEWLIB_INCLUDE" \
        -include newlib.h -dM -E -x c /dev/null | grep NEWLIB
} > "$out/toolchain.new"
if ! cmp -s "$out/toolchain.new" "$out/toolchain.txt"; then
    mv "$out/toolchain.new" "$out/toolchain.txt"
else
    rm "$out/toolchain.new"
fi
set -- --target=riscv32-unknown-none-elf -march=rv32imac -mabi=ilp32 -mcmodel=medany \
    -Os -ffreestanding -fno-builtin -fno-stack-protector -ffunction-sections -fdata-sections \
    -fno-unwind-tables -fno-asynchronous-unwind-tables -Wall -Wextra -Werror
# Reuse the pinned upstream minimal libc, compiled with our ABI. No newlib
# binary is linked; its headers provide declarations only.
"$cc" "$@" -std=c11 -c "$sources/micropython/shared/libc/string0.c" -o "$out/string0.o"
for unit in arduino-print Print; do
    source="$probe/arduino-print.cpp"
    if test "$unit" = Print; then source="$sources/ArduinoCore-API/api/Print.cpp"; fi
    "$cc" "$@" -x c++ -std=c++17 -nostdinc++ -fno-exceptions -fno-rtti -fno-threadsafe-statics \
        -I "$include" -iquote "$sources/ArduinoCore-API/api" -isystem "$NEWLIB_INCLUDE" \
        -c "$source" -o "$out/$unit.o"
done
"$lld" -flavor gnu --gc-sections -T "$out/sram.x" -Map="$out/arduino-print.elf.map" \
    "$out/arduino-print.o" "$out/Print.o" "$out/string0.o" "$archive" -o "$out/arduino-print.elf"

"$cc" "$@" -std=c11 -c "$probe/psram-app.c" -o "$out/psram-app.o"
"$lld" -flavor gnu --gc-sections -T "$probe/psram-app.x" \
    "$out/psram-app.o" -o "$out/psram-app.elf"
test -z "$("$FFI_LLVM_BIN/llvm-nm" --undefined-only "$out/psram-app.elf")"
"$FFI_LLVM_BIN/llvm-readelf" -h -A "$out/psram-app.elf" > "$out/psram-app.elf.attributes"
grep -q 'Entry point address:.*0x40010000' "$out/psram-app.elf.attributes"
grep -q 'Flags:.*0x1, RVC' "$out/psram-app.elf.attributes"
"$FFI_LLVM_BIN/llvm-objcopy" -O binary "$out/psram-app.elf" "$out/psram-app.bin"
export WEIRD_PSRAM_PROBE="$out/psram-app.bin"
(
    cd "$root/docs/internal/development/firmware/d121"
    "$cli" --env psram-app build
    WEIRDO_ENV=psram-app cargo clippy --locked --release --target riscv32imac-unknown-none-elf \
        --features psram-app --bin d121bav-psram-app -- -D warnings
)

make -C "$root/runtimes/micropython/port" -j "${JOBS:-4}" \
    MICROPY_DIR="$sources/micropython" BUILD="$out/micropython" \
    LLVM_BIN="$FFI_LLVM_BIN" NEWLIB_INCLUDE="$NEWLIB_INCLUDE" \
    MEASUREMENT_LINKER="$probe/measurement.x" FFI_INCLUDE="$include" FFI_ARCHIVE="$archive" RUST_LLD="$lld" \
    TOOLCHAIN_STAMP="$out/toolchain.txt"

# A scanned escaped identifier can compile while interning the wrong text.
# Check the generated value, not just the presence of a QSTR symbol.
grep -F 'MP_QSTR__slash_lib,' "$out/micropython/genhdr/qstrdefs.generated.h" | grep -F '"/lib"'

for elf in "$out/arduino-print.elf" "$out/micropython/measurement-only.elf"; do
    "$FFI_LLVM_BIN/llvm-readelf" -h -A "$elf" > "$elf.attributes"
    grep -q 'Flags:.*0x1, RVC' "$elf.attributes"
    grep -q 'Stack alignment is 16-bytes' "$elf.attributes"
    test -z "$("$FFI_LLVM_BIN/llvm-nm" --undefined-only "$elf")"
done
"$FFI_LLVM_BIN/llvm-nm" "$out/micropython/measurement-only.elf" > "$out/micropython/symbols.txt"
for symbol in nlr_push gc_helper_get_regs_and_sp gc_helper_collect_regs_and_stack mp_compile pyexec_friendly_repl; do
    grep -q " T $symbol$" "$out/micropython/symbols.txt"
done
# A deliberately non-device directory catches accidental connection attempts.
# Arduino fits the supported layout; the measurement-only VM must be rejected
# BEFORE reaching the connection stage.
for name in arduino micropython; do
    elf="$out/arduino-print.elf"
    if test "$name" = micropython; then elf="$out/micropython/measurement-only.elf"; fi
    if (cd "$root/docs/internal/development/ffi" && "$cli" --env q343 --port "$out" run "$elf" --no-monitor) > "$out/$name.validation" 2>&1; then
        echo "ERROR: $name unexpectedly accepted the non-device port" >&2
        exit 1
    fi
done
grep -F "guition-jc4827q343 on $out." "$out/arduino.validation"
if grep -F "guition-jc4827q343 on $out." "$out/micropython.validation"; then
    echo 'ERROR: measurement-only ELF reached the hardware connection stage' >&2
    exit 1
fi
grep -q 'expected little-endian RISC-V ELF32 executable linked at 0x30043100' "$out/micropython.validation"
"$FFI_LLVM_BIN/llvm-size" "$out/arduino-print.elf" "$out/micropython/measurement-only.elf" | tee "$out/sizes.txt"
echo 'PASS: upstream runtime size probes linked; MicroPython ELF is measurement-only'

# Reuse the checked loader, startup archive and image format. The measurement
# ELF remains deliberately unbootable; these are separate PSRAM artifacts.
FFI_LLVM_BIN="$FFI_LLVM_BIN" sh scripts/check-loader.sh
psram_archive="$root/target/loader-proof/app/riscv32imac-unknown-none-elf/release/libweird_ffi_proof.a"
psram_linker="$root/runtimes/d121/application.x"
"$lld" -flavor gnu --gc-sections --wrap=d121_trap -T "$psram_linker" \
    -Map="$out/arduino-psram.elf.map" "$out/arduino-print.o" "$out/Print.o" \
    "$out/string0.o" "$psram_archive" -o "$out/arduino-psram.elf"
make -C "$root/runtimes/micropython/port" -j "${JOBS:-4}" psram \
    MICROPY_DIR="$sources/micropython" BUILD="$out/micropython" \
    LLVM_BIN="$FFI_LLVM_BIN" NEWLIB_INCLUDE="$NEWLIB_INCLUDE" \
    MEASUREMENT_LINKER="$probe/measurement.x" FFI_INCLUDE="$include" FFI_ARCHIVE="$archive" RUST_LLD="$lld" \
    FFI_PSRAM_ARCHIVE="$psram_archive" PSRAM_LINKER="$psram_linker" \
    TOOLCHAIN_STAMP="$out/toolchain.txt"
dev="${CARGO_TARGET_DIR:-$root/docs/internal/development/loader/target}/debug/weird-loader-dev"
for name in arduino-psram micropython/psram; do
    elf="$out/$name.elf"
    "$FFI_LLVM_BIN/llvm-objdump" -d "$elf" > "$elf.dis"
    if grep -Eq '[[:space:]](amo[a-z]+[.]|lr[.]|sc[.])' "$elf.dis"; then
        echo "ERROR: $name contains unsupported PSRAM memory atomic instructions" >&2
        exit 1
    fi
    test -z "$("$FFI_LLVM_BIN/llvm-nm" --undefined-only "$elf")"
    rm -f "$out/$name.wapp"
    "$dev" --config "$root/target/loader-proof/board.toml" pack "$elf" "$out/$name.wapp"
    "$dev" --config "$root/target/loader-proof/board.toml" check "$out/$name.wapp"
done
"$FFI_LLVM_BIN/llvm-size" "$out/arduino-psram.elf" "$out/micropython/psram.elf" | tee "$out/psram-sizes.txt"
echo 'PASS: Arduino Print and MicroPython checked PSRAM applications built; hardware tests separate'
