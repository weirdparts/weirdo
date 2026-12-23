#!/bin/sh
# Carry UART0 of the processor to two pins and load an echo program from SRAM.
# The header's U0_TX and U0_RX pins (package pins 20 and 21), 115200 8N1. The
# program prints a banner, echoes what it receives, and prints "U" about once a
# second while idle.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../../../.." && pwd)
TOOL=${AGAMEMNON_ROOT:-"$ROOT/reference-downloads/AGaMEMnon"}
PROJECT="$ROOT/docs/internal/development/firmware/ag32-diretta-uart"

AGAMEMNON_UARCH_NEXTPNR="$TOOL/third_party/nextpnr/build/nextpnr-generic" \
    "$TOOL/.venv/bin/agamemnon" build --project "$PROJECT" \
    --seed 1 --attempt-timeout 120

"$TOOL/.venv/bin/agamemnon" sram "$PROJECT/build/mcu.bin" \
    --fabric "$PROJECT/build/fabric.bin" --words 2 --sleep 800
