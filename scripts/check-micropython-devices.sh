#!/bin/sh
# Execute the actual native module over the Rust fixture in upstream MicroPython.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
source_dir=${WEIRD_RUNTIME_SOURCES:-"$root/reference-downloads/runtimes"}/micropython
revision=0fd6c573ea815774668bbb16b8e197c8822368b2
if test ! -e "$source_dir"; then
    git clone --depth 1 --branch v1.29.0 https://github.com/micropython/micropython.git "$source_dir"
fi
test "$(git -C "$source_dir" rev-parse HEAD)" = "$revision"
test -z "$(git -C "$source_dir" status --porcelain --untracked-files=normal)"
out="$root/target/micropython-devices"
flags='-DMICROPY_CPYTHON_COMPAT=1 -DMICROPY_ENABLE_SOURCE_LINE=1 -DMICROPY_PY_FRAMEBUF=1 -DMICROPY_LONGINT_IMPL=2 -DMICROPY_ENABLE_SCHEDULER=1 -DMICROPY_PERSISTENT_CODE_LOAD=1 -DMICROPY_PY_SYS_MAXSIZE=1 -DMICROPY_PY_GC=1 -DMICROPY_PY_THREAD=1 -DMICROPY_PY_BUILTINS_BYTEARRAY=1 -DMICROPY_PY_BUILTINS_MEMORYVIEW=1 -DMICROPY_PY_BUILTINS_SLICE=1 -DMICROPY_STREAMS_NON_BLOCK=1 -DMICROPY_PY_VFS=1 -DMICROPY_PY_IO=1 -DMICROPY_MODULE_BUILTIN_SUBPACKAGES=1'
# Upstream Make does not track changes to command-line feature flags.
if test "$(cat "$out/features.txt" 2>/dev/null || true)" != "$flags"; then
    rm -rf "$out/unix"
    mkdir -p "$out"
    printf '%s\n' "$flags" > "$out/features.txt"
fi
CARGO_TARGET_DIR="$out/rust" cargo build --locked --release --features host-test \
    --manifest-path "$root/docs/internal/development/ffi/Cargo.toml"
make -C "$source_dir/ports/unix" -j "${JOBS:-4}" VARIANT=minimal BUILD="$out/unix" PROG=weird-micropython \
    MICROPY_VFS_LFS2=1 \
    USER_C_MODULES="$root/runtimes/micropython $root/docs/internal/development/runtime-probes/micropython-devices" \
    WEIRD_FFI_INCLUDE="$root/crates/weird-hal-ffi/include" \
    WEIRD_FFI_ARCHIVE="$out/rust/release/libweird_ffi_proof.a" \
    CFLAGS_EXTRA="$flags"
"$out/unix/weird-micropython" "$root/docs/internal/development/runtime-probes/micropython-devices/acceptance.py"

# Exercise upstream persistent bytecode loading used by weirdo deploy.
make -C "$source_dir/mpy-cross" -j "${JOBS:-4}" BUILD="$out/mpy-cross"
mkdir -p "$out/deploy-lib"
printf 'VALUE = 42\n' > "$out/deploy-lib/deploy_bytecode.py"
"$out/mpy-cross/mpy-cross" -msmall-int-bits=31 -o "$out/deploy-lib/deploy_bytecode.mpy" "$out/deploy-lib/deploy_bytecode.py"
rm "$out/deploy-lib/deploy_bytecode.py"
"$out/unix/weird-micropython" -c 'import sys; sys.path.insert(0, sys.argv[1]); import deploy_bytecode; assert deploy_bytecode.VALUE == 42; print("PASS: deployed portable .mpy bytecode import")' "$out/deploy-lib"
