#!/bin/sh
# Called with a built CLI after the shared managed tools are installed.
set -eu
cli=$1
project=$2
framework=$3
repo=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$project/target"
fixture=$(mktemp -d "$project/target/upstream-library-check.XXXXXX")
cp "$repo/docs/internal/development/runtime-probes/$framework-libraries/weird.toml" "$fixture/"
cp "$repo/docs/internal/development/runtime-probes/$framework-libraries/weird.lock" "$fixture/"
cp -R "$repo/docs/internal/development/runtime-probes/$framework-libraries/src" "$fixture/"
trap 'rm -rf "$fixture"' EXIT HUP INT TERM
cd "$fixture"
"$cli" sync --locked
"$cli" build
test -s target/weirdo/q343/application.wapp
if test "$framework" = micropython; then
    vm=${WEIRD_MICROPYTHON_VM:-"$repo/target/micropython-devices/unix/weird-micropython"}
    test -x "$vm"
    "$vm" -c 'import sys; sys.path.insert(0, sys.argv[1]); from defaultdict import defaultdict; from operator import add; d=defaultdict(int); d[1]=add(d[1],1); assert d[1]==1; print("PASS: upstream defaultdict and operator execution")' "$PWD/.weirdo/libraries/q343"
fi
printf 'PASS: pinned %s libraries build with the bundled SDK; hardware acceptance is separate\n' "$framework"
