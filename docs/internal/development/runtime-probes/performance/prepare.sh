#!/bin/sh
# Prepare a disposable complete project; keep application source single-sourced.
set -eu
cd "$(dirname "$0")/../../../../.."
root=$PWD
out="$root/target/runtime-performance"
mkdir -p "$out/src"
cp docs/internal/development/runtime-probes/performance/weird.toml "$out/"
cp docs/internal/development/runtime-probes/performance/main.py "$out/src/"
cp examples/micropython/multitouch/src/main.py "$out/src/demo.py"
# Reuse this checkout's verified project tool installation for development only.
if test ! -e "$out/.weirdo"; then
    ln -s "$root/examples/micropython/multitouch/.weirdo" "$out/.weirdo"
fi
echo "Prepared $out; build with weirdo --env inherited build or --env cpu396 build."
