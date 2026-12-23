#!/bin/sh
# Called by check-foreign-projects.sh after it installed the shared tools.
set -eu
cli=$1
project=$2
framework=$3
repo=$(cd "$(dirname "$0")/.." && pwd)
fixture="$project/library-check"
mkdir -p "$fixture/src" "$fixture/lib/Probe"
cat > "$fixture/weird.toml" <<EOF
schema = 1
[toolchain]
version = "2026.10.31"
[env.test]
framework = "$framework"
experimental = true
executor = "none"
board = "guition-jc4827q343"
[env.test.libraries]
Probe = { path = "lib/Probe" }
EOF
if test "$framework" = arduino; then
    mkdir -p "$fixture/lib/Probe/src"
    cat > "$fixture/lib/Probe/library.properties" <<'EOF'
name=Probe
version=1.0.0
author=Weird
maintainer=Weird
sentence=Dependency build check.
paragraph=Dependency build check.
category=Other
url=https://weird.parts
architectures=*
depends=CRC32 (>=2.0.0)
EOF
    cat > "$fixture/lib/Probe/src/Probe.h" <<'EOF'
#pragma once
#include <stdint.h>
uint32_t probe();
EOF
    cat > "$fixture/lib/Probe/src/Probe.cpp" <<'EOF'
#include <Probe.h>
#include <CRC32.h>
uint32_t probe() { const uint8_t data[] = {1,2,3,4}; return CRC32::calculate(data, sizeof(data)); }
EOF
    cat > "$fixture/src/main.ino" <<'EOF'
#include <Probe.h>
void setup() { Serial.begin(115200); Serial.println(later()); }
void loop() { delay(10); }
uint32_t later() { return probe(); }
EOF
else
    cat > "$fixture/lib/Probe/package.json" <<'EOF'
{"urls":[["probe.py","probe.py"]],"deps":[["operator","0.2.0"]]}
EOF
    cat > "$fixture/lib/Probe/probe.py" <<'EOF'
from operator import add
def probe():
    return add(40, 2)
EOF
    printf 'from probe import probe\nprint(probe())\n' > "$fixture/src/main.py"
fi
cd "$fixture"
"$cli" lock
cp weird.lock expected.lock
cp weird.toml expected.toml
"$cli" tree --offline
"$cli" sync --locked --offline
cmp weird.lock expected.lock
if test "$framework" = micropython; then
    # Deploy consumes the same lock and sources without consulting any compiler.
    # A deliberately invalid port stops before any hardware communication.
    if WEIRDO_HOME="$fixture/no-tools" "$cli" --port "$fixture" deploy --offline > deploy.log 2>&1; then
        echo 'ERROR: deploy accepted a directory as its port' >&2; exit 1
    fi
    grep -q 'opening' deploy.log
    test ! -e "$fixture/no-tools"
    cmp weird.lock expected.lock
    vm=${WEIRD_MICROPYTHON_VM:-"$repo/target/micropython-devices/unix/weird-micropython"}
    if test -x "$vm"; then
        "$vm" -c 'import sys; sys.path.insert(0, sys.argv[1]); from probe import probe; assert probe() == 42; print("Native MicroPython package import passed")' "$PWD/.weirdo/libraries/test"
    else
        echo 'Native package execution not checked; run check-micropython-devices.sh first' >&2
    fi
fi
"$cli" build
test -s target/weirdo/test/application.wapp

if test "$framework" = arduino; then
    # A direct pin conflicts with the local package's native depends constraint.
    if "$cli" add CRC32@1.0.0 --offline > conflict.log 2>&1; then
        echo 'ERROR: accepted incompatible Arduino requirements' >&2; exit 1
    fi
    cmp weird.toml expected.toml
    cmp weird.lock expected.lock
    # Global user directories must not satisfy an undeclared include.
    mkdir -p global/libraries/Ghost/src
    cp lib/Probe/library.properties global/libraries/Ghost/library.properties
    printf '#pragma once\n' > global/libraries/Ghost/src/Ghost.h
    cp src/main.ino main.saved
    printf '#include <Ghost.h>\n' >> src/main.ino
    if ARDUINO_DIRECTORIES_USER="$fixture/global" "$cli" build > undeclared.log 2>&1; then
        echo 'ERROR: global Arduino library leaked into a project' >&2; exit 1
    fi
    grep -q 'Ghost.h.*file not found' undeclared.log
    mv main.saved src/main.ino
    metadata=lib/Probe/library.properties
else
    metadata=lib/Probe/package.json
fi
cp "$metadata" metadata.saved
printf '\n' >> "$metadata"
if "$cli" sync --locked --offline > stale.log 2>&1; then
    echo 'ERROR: accepted changed dependency metadata with --locked' >&2; exit 1
fi
grep -q 'weird.lock is missing or stale' stale.log
mv metadata.saved "$metadata"
cmp weird.lock expected.lock
"$cli" remove Probe --offline
test -z "$("$cli" tree --offline)"
echo "$framework library resolution, offline sync and build checks passed"
