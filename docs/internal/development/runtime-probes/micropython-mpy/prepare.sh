#!/bin/sh
# Internal acceptance fixture. No device access and no firmware build.
set -eu
cd "$(dirname "$0")/../../../../.."
root=$PWD
cross="$root/target/micropython-devices/mpy-cross/mpy-cross"
test -x "$cross" || { echo 'Run scripts/check-micropython-devices.sh first to build the pinned upstream mpy-cross.' >&2; exit 1; }
out="$root/target/mpy-compatibility"
for version in 1 2; do
    dir="$out/v$version"
    mkdir -p "$dir/lib/Probe/weirdo_mpy_probe" "$dir/source"
    cat > "$dir/weird.toml" <<'CONFIG'
schema = 1
default_env = "test"
[toolchain]
version = "2026.10.31"
[env.test]
board = "guition-jc4827q343"
framework = "micropython"
experimental = true
executor = "none"
[env.test.libraries]
Probe = { path = "lib/Probe" }
[env.empty]
extends = "test"
remove = ['libraries."Probe"']
CONFIG
    printf 'from .arithmetic import exercise\nVERSION = %s\n' "$version" > "$dir/source/__init__.py"
    "$cross" -msmall-int-bits=31 -s weirdo_mpy_probe/__init__.py -o "$dir/lib/Probe/weirdo_mpy_probe/__init__.mpy" "$dir/source/__init__.py"
    "$cross" -msmall-int-bits=31 -s weirdo_mpy_probe/arithmetic.py -o "$dir/lib/Probe/weirdo_mpy_probe/arithmetic.mpy" "$root/docs/internal/development/runtime-probes/micropython-mpy/arithmetic.py"
    (cd "$dir" && "$root/target/release/weirdo" lock --offline)
done
printf 'Prepared .mpy-only projects in %s\n' "$out"
