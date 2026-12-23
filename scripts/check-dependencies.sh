#!/bin/sh
# Audit each lockfile, including optional features and every target platform.
set -eu
cd "$(dirname "$0")/.."
checker=${CARGO_DENY:-cargo-deny}
if ! command -v "$checker" >/dev/null 2>&1; then
    echo 'Install the CI version: cargo install cargo-deny --version 0.20.2 --locked' >&2
    exit 1
fi
# Forward explicit check names for focused local audits; CI uses all checks.
if [ "$#" -eq 0 ]; then
    set -- advisories bans licenses sources
fi
for manifest in \
    Cargo.toml \
    web/Cargo.toml \
    boards/guition-jc4827q343/Cargo.toml \
    factory/diretta/Cargo.toml \
    examples/d121/Cargo.toml \
    examples/ch32x035/Cargo.toml \
    examples/ch32-pico/Cargo.toml \
    crates/weirdo/firmware/d121/Cargo.toml \
    docs/internal/development/firmware/d121/Cargo.toml \
    docs/internal/development/firmware/ch32x035/Cargo.toml \
    docs/internal/development/ffi/Cargo.toml \
    runtimes/d121/Cargo.toml \
    runtimes/ag32/Cargo.toml \
    runtimes/ch32/Cargo.toml \
    docs/internal/development/loader/Cargo.toml \
    examples/embassy-host/Cargo.toml \
    examples/graphics-simulator/Cargo.toml
do
    echo "Auditing $manifest"
    "$checker" --locked --workspace --manifest-path "$manifest" \
        --config deny.toml check "$@" --hide-inclusion-graph
done

# The GPL WCH subprocess is a separate distribution/license boundary.
"$checker" --locked --workspace --manifest-path crates/weirdo/helpers/wch/Cargo.toml \
    --config crates/weirdo/helpers/wch/deny.toml check "$@" --hide-inclusion-graph
