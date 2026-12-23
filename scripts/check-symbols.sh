#!/bin/sh
# Real RV32 debug information, no serial port or target execution.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
llvm=${FFI_LLVM_BIN:-/opt/homebrew/opt/llvm@22/bin}
if test ! -x "$llvm/clang"; then llvm=/usr/lib/llvm-18/bin; fi
out="$root/target/symbol-check"
mkdir -p "$out"
"$llvm/clang" --target=riscv32-unknown-none-elf -march=rv32imac -mabi=ilp32 -g1 -O0 \
    -c docs/internal/development/runtime-probes/symbol-fixture.c -o "$out/probe.o"
host=$(rustc -vV | sed -n 's/^host: //p')
"$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld" -flavor gnu \
    -Ttext=0x40000000 "$out/probe.o" -o "$out/probe.elf"
pc=$("$llvm/llvm-nm" -n "$out/probe.elf" | awk '$3 == "fault_site" { print $1 }')
test -n "$pc"
WEIRDO_TEST_ELF="$out/probe.elf" WEIRDO_TEST_PC="$pc" \
    cargo test --locked -p weirdo dwarf_source_and_chunked_monitor -- --ignored --nocapture

# Exercise Cargo's generated runner with the real CLI. A directory as the
# explicit port proves dispatch reaches image validation without touching a board.
cargo build --locked -p weirdo
runner_root=$(mktemp -d "$out/runner.XXXXXX")
for runtime in rust embassy; do
    project="$runner_root/$runtime"
    "$root/target/debug/weirdo" init "$project" --board guition-jc4827q343 --runtime "$runtime"
    if (cd "$project" && PATH="$root/target/debug:$PATH" cargo run --release -- --port "$runner_root") > "$runner_root/$runtime.log" 2>&1; then
        echo 'ERROR: Cargo runner accepted a directory as a serial port' >&2; exit 1
    fi
    grep -q 'Error: opening' "$runner_root/$runtime.log"
    grep -q 'weirdo.*--env.*prototype.*run' "$runner_root/$runtime.log"
done
echo 'PASS: generated Rust and Embassy Cargo runners dispatch to Weirdo'

# Real Arduino builds: source paths must survive staging, macOS path
# canonicalization, spaces in the project path and main.ino renaming.
for extension in cpp ino; do
    project="$runner_root/arduino $extension"
    mkdir -p "$project/src"
    cp docs/internal/development/runtime-probes/debug-fault/weird.toml "$project/"
    cp docs/internal/development/runtime-probes/debug-fault/src/main.cpp "$project/src/main.$extension"
    (cd "$project" && "$root/target/debug/weirdo" build)
    elf="$project/target/weirdo/q343/application.elf"
    pc=$("$llvm/llvm-nm" -C "$elf" | awk '$3 == "fault_site()" { print $1 }')
    test -n "$pc"
    source_file="$(cd "$project/src" && pwd -P)/main.$extension"
    WEIRDO_TEST_ELF="$elf" WEIRDO_TEST_PC="$pc" WEIRDO_TEST_SOURCE="$source_file" \
        cargo test --locked -p weirdo dwarf_source_and_chunked_monitor -- --ignored --nocapture
    cp "$project/target/weirdo/q343/application.wapp" "$project/first.wapp"
    (cd "$project" && "$root/target/debug/weirdo" build)
    cmp "$project/first.wapp" "$project/target/weirdo/q343/application.wapp"
done
echo 'PASS: Arduino C++/ino project source locations and reproducible application bytes'
