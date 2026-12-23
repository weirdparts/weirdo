#!/bin/sh
# Size-only USB console builds for CH32X035. Nothing here runs on hardware.
#   sh console.sh TOOLCHAIN_ROOT OUT_DIR
# Prints loadable flash (llvm-objcopy -O binary) and static RAM for:
#   rust-usb-device: board::init + weird-hal's usb-device/usbd-serial console
#     with 1200-baud ROM entry, panics halting, C echo stub (console-rust/).
#   c-cdc-prototype: hand-written CDC-ACM, startup and SysTick (console-c/).
set -eu
tc=$(cd "$1" && pwd); mkdir -p "$2"; out=$(cd "$2" && pwd)
port=$(cd "$(dirname "$0")" && pwd)
host=$(ls "$tc/rust/lib/rustlib" | grep -v '^riscv\|^components\|^etc\|^install\|^manifest' | head -n 1)
llvm="$tc/rust/lib/rustlib/$host/bin"
cc() { "$tc/zig/zig" clang --target=riscv32-unknown-none-elf -march=rv32imc -mabi=ilp32 -resource-dir "$tc/zig/lib" \
    -isystem "$tc/newlib/newlib/libc/include" -Oz -ffunction-sections -fdata-sections -Wall -Werror "$@"; }
report() {
    "$llvm/llvm-objcopy" -O binary "$2" "$out/$1.bin"
    "$llvm/llvm-size" -A "$2" | awk -v n="$1" -v f="$(wc -c < "$out/$1.bin")" '
        $1 == ".data" || $1 == ".bss" || $1 == ".uninit" {r += $2}
        END {printf "%-18s flash %6d static RAM %5d\n", n, f, r}'
}
cc -c "$port/console-rust/stub.c" -o "$out/stub.o"
(cd "$port/console-rust" && CONSOLE_STUB="$out/stub.o" CARGO_TARGET_DIR="$out/rust" \
    cargo build --offline --release --target riscv32imc-unknown-none-elf -q)
report rust-usb-device "$out/rust/riscv32imc-unknown-none-elf/release/ch32-console-size"
for f in startup cdc echo; do cc -c "$port/console-c/$f.c" -o "$out/$f.o"; done
"$llvm/rust-lld" -flavor gnu --gc-sections -T "$port/console-c/ch32.x" -o "$out/cdc.elf" \
    "$out/startup.o" "$out/cdc.o" "$out/echo.o"
report c-cdc-prototype "$out/cdc.elf"
