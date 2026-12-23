#!/bin/sh
# Load the volatile AG32 blink image through the CMSIS-DAP probe and run it.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../../../.." && pwd)
TOOL=${AGAMEMNON_ROOT:-"$ROOT/reference-downloads/AGaMEMnon"}
PROJECT="$ROOT/docs/internal/development/firmware/ag32-diretta"

sh "$PROJECT/build.sh"
"$TOOL/.venv/bin/agamemnon" sram "$PROJECT/build/mcu.bin" \
    --fabric "$PROJECT/build/fabric.bin" --words 4 --sleep 500

echo
echo "Expected word[0] = 0x000f0002 (FCB configured). D2/IO18 should blink."
echo "No flash was written. Reset/power-cycle the target to clear the image."
