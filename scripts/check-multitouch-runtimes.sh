#!/bin/sh
# Build the complete example projects through the same CLI users invoke.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
sh scripts/check-multitouch-examples.sh
cargo build --locked -p weirdo
cli="$root/target/debug/weirdo"
for framework in arduino micropython; do
    (cd "examples/$framework/multitouch" && "$cli" build)
done
echo 'PASS: complete Arduino/MicroPython example projects built and images validated'
