#!/bin/sh
# The AG32 fabric toolchain's own tests: unit, parity and end-to-end image builds.
set -eu
cd "$(dirname "$0")/.."

cargo test --locked -p weird-agrv2k
cargo clippy --locked -p weird-agrv2k --all-targets -- -D warnings
python3 scripts/ag32-evidence.py
