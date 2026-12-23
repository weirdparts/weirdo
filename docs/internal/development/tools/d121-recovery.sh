#!/bin/sh
# Maintainer-only Q343 SD recovery packaging. Uses Weirdo's Rust build/packer.
set -eu
if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
    echo 'Usage: sh d121-recovery.sh NEW_DIRECTORY [--rom]' >&2
    exit 2
fi
mode=flash-agent
if [ "$#" -eq 2 ]; then
    if [ "$2" != '--rom' ]; then
        echo 'Only --rom is accepted as the second argument' >&2
        exit 2
    fi
    mode=rom-recovery
fi
case "$1" in
    /*) output=$1 ;;
    *) output=$PWD/$1 ;;
esac
if [ -e "$output" ] || [ -L "$output" ]; then
    echo "Recovery output already exists: $output" >&2
    exit 1
fi
repo=$(CDPATH= cd -- "$(dirname -- "$0")/../../../.." && pwd)
cli=${WEIRDO_BIN:-weirdo}
# Resolve the executable before changing directory; relative CLI paths work too.
cli=$(command -v "$cli")
case "$cli" in
    /*) ;;
    *) cli=$PWD/$cli ;;
esac
cd "$repo/docs/internal/development/firmware/d121"
"$cli" --env "sd-$mode" build
image="target/weirdo/sd-$mode/riscv32imac-unknown-none-elf/release/d121bav-$mode.aic"
# mkdir refuses existing paths even if one appeared during the build.
mkdir -- "$output"
cp -- "$image" "$output/RECOVER.AIC"
printf 'boot0=RECOVER.AIC\n' > "$output/bootcfg.txt"
printf 'Recovery files: %s\n' "$output"
if [ "$mode" = flash-agent ]; then
    echo 'The SRAM agent starts disarmed at 115200 baud. Use weirdo info flash --attach --baud 115200 after SD boot.'
else
    echo 'ROM-entry recovery is experimental and has not been qualified on Q343.'
fi
