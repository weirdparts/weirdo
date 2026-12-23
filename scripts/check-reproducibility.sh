#!/bin/sh
# Build each runtime twice: once in the repository with the default tool store,
# once copied to another path (with a space) using a second WEIRDO_HOME. The
# deployable images must be identical. Does not connect to a device.
#
# Both builds use the same CLI binary and so the same SDK cache. Cargo hashes the
# absolute path of path dependencies outside the build's workspace, so builds
# from a different SDK location (another user's cache directory) can differ.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
cargo build --release --locked -p weirdo
cli="$root/target/release/weirdo"
test_root=$(mktemp -d)
trap 'status=$?; if test "$status" = 0; then rm -rf "$test_root"; else echo "Comparison artifacts retained in $test_root" >&2; fi' EXIT
unset WEIRDO_SDK WEIRDO_ENV WEIRDO_CONFIG
home="${WEIRDO_HOME:-$HOME/.weirdo}"
other="$test_root/other weirdo home"
mkdir -p "$home/downloads" "$other"
# Reuse verified archives; every tool is still extracted into the second store.
ln -s "$home/downloads" "$other/downloads"

check() { # name, example directory, environment, image path relative to the project
    project="$test_root/copied $1"
    mkdir -p "$project"
    cp "$2/weird.toml" "$project/"
    if test -d "$2/src"; then cp -R "$2/src" "$project/"; fi
    (cd "$2" && WEIRDO_HOME="$home" "$cli" --env "$3" build)
    (cd "$project" && WEIRDO_HOME="$other" "$cli" --env "$3" build)
    cmp "$2/$4" "$project/$4"
    echo "PASS: $1 image is identical across project paths and tool stores"
}
check rust examples/d121 q343 \
    target/weirdo/q343/riscv32imac-unknown-none-elf/release/weird-hal-d121bav-interactive.aic
for runtime in arduino micropython; do
    check "$runtime" "examples/$runtime/multitouch" q343-flash target/weirdo/q343-flash/application.wapp
done
