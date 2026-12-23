#!/bin/sh
# Build the volatile QFN-32 IO18 blink image with the pinned open toolchain.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../../../.." && pwd)
TOOL=${AGAMEMNON_ROOT:-"$ROOT/reference-downloads/AGaMEMnon"}
PROJECT="$ROOT/docs/internal/development/firmware/ag32-diretta"

# Strict routing: only edges whose encoding the toolchain has seen in a vendor image.
AGAMEMNON_UARCH_NEXTPNR="$TOOL/third_party/nextpnr/build/nextpnr-generic" \
    "$TOOL/.venv/bin/agamemnon" build --project "$PROJECT" \
    --seed 1 --attempt-timeout 120 \
    --write-routed "$PROJECT/build/routed.json"

echo
echo "Built volatile Q32 research image. IO18 blink:"
echo "  fabric $PROJECT/build/fabric.bin"
echo "  loader $PROJECT/build/mcu.bin"
