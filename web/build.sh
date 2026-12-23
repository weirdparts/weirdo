#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --locked --target wasm32-unknown-unknown --release --target-dir target
install -m 644 target/wasm32-unknown-unknown/release/weirdo_web.wasm weirdo.wasm
