#!/bin/sh
# Build a one-register External AHB slave in the fabric and load it from SRAM.
# The MCU (or the debugger) then reads and writes it at 0x60000000:
#   bits 7:0 read/write, bits 31:8 read 0x414741, bit 0 drives IO7.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../../../.." && pwd)
TOOL=${AGAMEMNON_ROOT:-"$ROOT/reference-downloads/AGaMEMnon"}
DEV="$ROOT/docs/internal/development"
PROJECT="$DEV/firmware/ag32-diretta-bus"

# The bus port binding is upstream RTL; prepend it instead of copying it here.
cat "$TOOL/agamemnon/rtl/mcu_ahb_port.v" "$PROJECT/logic/register.v" > "$PROJECT/logic/top.v"

AGAMEMNON_UARCH_NEXTPNR="$TOOL/third_party/nextpnr/build/nextpnr-generic" \
    "$TOOL/.venv/bin/agamemnon" build --project "$PROJECT" \
    --seed 1 --attempt-timeout 120

"$TOOL/.venv/bin/agamemnon" sram "$PROJECT/build/mcu.bin" \
    --fabric "$PROJECT/build/fabric.bin" --words 3 --sleep 800

echo
echo "Loaded. With the AG32-aware OpenOCD: halt; mww 0x60000000 1; mdw 0x60000000"
echo "should read 0x41474101 and raise IO7."
