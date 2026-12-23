#!/bin/sh
# Build the IO18 blink and write it to main flash over SWD, so the board runs it at power-up.
# Needs BOOT0 low at reset (true on a diretta with the BOOT0 ground rework or a later layout).
# Option bytes are not written. To undo: erase the two ranges below.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../../../.." && pwd)
TOOL=${AGAMEMNON_ROOT:-"$ROOT/reference-downloads/AGaMEMnon"}
DEV="$ROOT/docs/internal/development"
PROJECT="$DEV/firmware/ag32-diretta-flash"
FLASHER="$DEV/tools/ag32_swd_flash.py"
: "${AG32_OPENOCD_CFG:?set AG32_OPENOCD_CFG to the probe config, e.g. firmware/ag32-probe/agrv2k-tigard.cfg}"

AGAMEMNON_UARCH_NEXTPNR="$TOOL/third_party/nextpnr/build/nextpnr-generic" \
    "$TOOL/.venv/bin/agamemnon" build --project "$PROJECT" \
    --seed 1 --attempt-timeout 120

SDK="$TOOL/agamemnon/sdk"
riscv64-unknown-elf-gcc -march=rv32imac_zicsr -mabi=ilp32 -Os -nostdlib -ffreestanding \
    -fno-builtin -I "$SDK/include" -T "$SDK/link_sram.ld" -Wl,--gc-sections \
    "$SDK/startup.S" "$DEV/tools/ag32_flash_crc.c" -o "$PROJECT/build/crc.elf"
riscv64-unknown-elf-objcopy -O binary "$PROJECT/build/crc.elf" "$PROJECT/build/crc.bin"
export AG32_CRC_STUB="$PROJECT/build/crc.bin"

# Fabric first: it is inert data until the loader at the boot address points at it.
python3 "$FLASHER" erase 0x80010000 "$(wc -c < "$PROJECT/build/fabric.bin")"
python3 "$FLASHER" write 0x80010000 "$PROJECT/build/fabric.bin"
python3 "$FLASHER" erase 0x80000000 0x1000
python3 "$FLASHER" write 0x80000000 "$PROJECT/build/mcu.bin"

echo
echo "Flashed. Power-cycle the board: IO18 and IO7 should blink at 1.192 Hz with no probe."
