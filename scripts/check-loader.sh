#!/bin/sh
# Internal second-stage build and validation only; never connects to hardware.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
out="$root/target/loader-proof"
manifest="$root/docs/internal/development/loader/Cargo.toml"
proof="$root/docs/internal/development/ffi"
mkdir -p "$out"
if test -z "${FFI_LLVM_BIN:-}"; then
    if test -x /opt/homebrew/opt/llvm@22/bin/clang; then
        FFI_LLVM_BIN=/opt/homebrew/opt/llvm@22/bin
    else
        FFI_LLVM_BIN=$(dirname "$(command -v clang)")
    fi
fi
host=$(rustc -vV | sed -n 's/^host: //p')
lld="$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"
target=riscv32imac-unknown-none-elf
cargo test --locked -p weird-app-image
cargo test --locked -p weirdo --lib
cargo clippy --locked -p weird-app-image --all-targets -- -D warnings
cargo test --locked --manifest-path "$manifest"
cargo clippy --locked --manifest-path "$manifest" --all-targets -- -D warnings
cargo build --locked --manifest-path "$manifest"
dev="${CARGO_TARGET_DIR:-$root/docs/internal/development/loader/target}/debug/weird-loader-dev"
cargo build --locked -p weirdo
cli="${CARGO_TARGET_DIR:-$root/target}/debug/weirdo"
(cd "$proof" && "$cli" --env q343 board config) > "$out/board.toml"
(cd "$proof" && "$cli" --env q343 board linker) > "$out/sram.x"
(
    cd "$root/docs/internal/development/firmware/d121"
    "$cli" --env ram-loader build
    "$cli" --env nor-loader build
    "$cli" --env nor-loader board config > "$out/nor-board.toml"
    WEIRDO_CONFIG="$out/nor-board.toml" cargo clippy --locked --manifest-path "$root/crates/weirdo/firmware/d121/Cargo.toml" --release --target "$target" \
        --features nor-loader --bin d121bav-nor-loader -- -D warnings
    if WEIRDO_CONFIG="$out/board.toml" cargo check --locked --manifest-path "$root/crates/weirdo/firmware/d121/Cargo.toml" --release --target "$target" \
        --features nor-loader --bin d121bav-nor-loader > "$out/nor-recovery-refusal.log" 2>&1; then
        echo 'ERROR: persistent first stage accepted SRAM configuration without recovery' >&2
        exit 1
    fi
    grep -q 'NOR first stage requires persistent early BOOT recovery' "$out/nor-recovery-refusal.log"
    WEIRDO_CONFIG="$out/board.toml" cargo clippy --locked --manifest-path "$root/crates/weirdo/firmware/d121/Cargo.toml" --release --target "$target" \
        --features ram-loader --bin d121bav-ram-loader -- -D warnings
)
WEIRDO_ENV=q343 CARGO_TARGET_DIR="$out/app" cargo build --locked --manifest-path "$proof/Cargo.toml" \
    --release --target "$target" --features d121bav,psram-runtime
WEIRDO_ENV=q343 CARGO_TARGET_DIR="$out/app" cargo clippy --locked --manifest-path "$proof/Cargo.toml" \
    --release --target "$target" --features d121bav,psram-runtime -- -D warnings
"$FFI_LLVM_BIN/clang" --target=riscv32-unknown-none-elf -march=rv32imac -mabi=ilp32 -mcmodel=medany \
    -x c++ -std=c++17 -Os -ffreestanding -fno-builtin -fno-stack-protector \
    -ffunction-sections -fdata-sections -fno-unwind-tables -fno-asynchronous-unwind-tables \
    -nostdinc++ -fno-exceptions -fno-rtti -fno-threadsafe-statics -Wall -Wextra -Werror \
    -I "$root/crates/weird-hal-ffi/include" -c "$proof/probe.c" -o "$out/probe.o"
"$lld" -flavor gnu --gc-sections --wrap=d121_trap -T "$root/runtimes/d121/application.x" \
    "$out/probe.o" "$out/app/$target/release/libweird_ffi_proof.a" -o "$out/application.elf"
"$FFI_LLVM_BIN/llvm-size" "$out/application.elf"
# The qualified uncached PSRAM mapping faults on atomic read/modify/write.
# Inspect the linked executable, including transitive dependencies, so future
# synchronization changes cannot silently reintroduce those instructions.
"$FFI_LLVM_BIN/llvm-objdump" -d "$out/application.elf" > "$out/application.dis"
if grep -Eq '[[:space:]](amo[a-z]+[.]|lr[.]|sc[.])' "$out/application.dis"; then
    echo 'ERROR: PSRAM application contains unsupported memory atomic instructions' >&2
    exit 1
fi
if "$lld" -flavor gnu --gc-sections -T "$out/sram.x" \
    "$out/probe.o" "$out/app/$target/release/libweird_ffi_proof.a" \
    -o "$out/wrong-layout.elf" > "$out/wrong-layout.log" 2>&1; then
    echo 'ERROR: PSRAM runtime accepted the normal SRAM linker' >&2
    exit 1
fi
grep -q '__psram_application_contract' "$out/wrong-layout.log"
# Only remove this script's generated artifact; the packer itself never overwrites.
rm -f "$out/application.wapp"
"$dev" --config "$out/board.toml" pack "$out/application.elf" "$out/application.wapp"
"$dev" --config "$out/board.toml" check "$out/application.wapp"
if (cd "$proof" && "$cli" --env q343 --port "$out" run "$out/application.elf" --no-monitor) > "$out/normal-cli-refusal.log" 2>&1; then
    echo 'ERROR: normal SRAM upload accepted the second-stage ELF' >&2
    exit 1
fi
grep -q 'expected little-endian RISC-V ELF32 executable linked at 0x30043100' "$out/normal-cli-refusal.log"
echo 'PASS: checked image, internal UART loader and PSRAM startup build'
