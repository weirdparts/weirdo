#!/bin/sh
# Run inside a minimal Ubuntu container. Mount the CLI at /opt/weirdo and
# repository examples at /examples; all build tools must come from Weirdo.
set -eu
export PATH=/usr/bin:/bin
for tool in cargo rustc clang gcc make python3 git; do
    if command -v "$tool"; then echo "Unexpected external tool: $tool"; exit 1; fi
done
mkdir -p /projects
/opt/weirdo init /projects/rust --board guition-jc4827q343 --runtime embassy
cd /projects/rust
grep -Fx '/.weirdo/' .gitignore
grep -F 'version = "2026.10.31"' weird.toml
/opt/weirdo sync
/opt/weirdo build
/opt/weirdo sync --offline --locked
mkdir -p /projects/foreign
cd /projects/foreign
cp /examples/arduino/multitouch/weird.toml .
cp -R /examples/arduino/multitouch/src .
/opt/weirdo sync --locked
/opt/weirdo build
cp target/weirdo/q343/application.wapp /projects/arduino.wapp
cp /examples/micropython/multitouch/weird.toml .
rm src/main.cpp
cp /examples/micropython/multitouch/src/main.py src/
/opt/weirdo sync --locked
/opt/weirdo build
/opt/weirdo sync --offline --locked
cp target/weirdo/q343/application.wapp /projects/micropython.wapp
# Every project shares one tool store; prune keeps what live projects pin.
home=${WEIRDO_HOME:-$HOME/.weirdo}
test -d "$home/store"
test ! -e /projects/foreign/.weirdo/toolchains
test -d "$home/toolchains/2026.10.31"
/opt/weirdo cache prune
test -d "$home/toolchains/2026.10.31"
/opt/weirdo sync --offline --locked
/opt/weirdo build
cmp target/weirdo/q343/application.wapp /projects/micropython.wapp
rm -rf /projects/rust
/opt/weirdo cache prune
test -d "$home/toolchains/2026.10.31"
/opt/weirdo build
cd /projects
rm -rf /projects/foreign
/opt/weirdo cache prune
test ! -e "$home/toolchains/2026.10.31"
echo 'PASS: Linux with no external development tools; Rust, Arduino, MicroPython, offline sync and shared-store prune'
