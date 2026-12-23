#!/bin/sh
# Resolve the exported SDK from the development workspace's exact pins.
# Cargo removes unused packages and optional edges for the smaller workspace.
set -eu
cd "$(dirname "$0")/.."
case "${1:-}" in
    --check|--update) ;;
    *) echo "usage: sh scripts/sdk-lock.sh --check|--update" >&2; exit 2 ;;
esac
cargo build --locked -p weirdo
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT HUP INT TERM
"${CARGO_TARGET_DIR:-target}/debug/weirdo" init "$tmp/project" --board diretta --runtime rust
sdk="$tmp/project/vendor/weird-hal"
cp Cargo.lock "$sdk/Cargo.lock"
(cd "$sdk" && cargo metadata --format-version 1 >/dev/null)
if [ "$1" = --update ]; then
    cp "$sdk/Cargo.lock" sdk/Cargo.lock
elif ! cmp sdk/Cargo.lock "$sdk/Cargo.lock"; then
    echo 'Refresh the exported SDK lock with sh scripts/sdk-lock.sh --update' >&2
    exit 1
fi
