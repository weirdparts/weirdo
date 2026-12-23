#!/usr/bin/env python3
"""Erase, write and check AG32 main flash over SWD with OpenOCD.

    ag32_swd_flash.py erase  <addr> <length>
    ag32_swd_flash.py write  <addr> <file>
    ag32_swd_flash.py verify <addr> <file>

Uses the flash-controller sequence from AGaMEMnon's program.py. Every check is a
CRC-32 computed on the chip by a small SRAM stub (ag32_flash_crc.c), not a read
back over the wire: on a Tigard, bulk reads of flash that is not blank are
unreliable, and SWD's single parity bit does not catch every error.

Environment:
    AG32_OPENOCD      OpenOCD with the AG32 RISC-V-over-DAP target
                      (default ~/.agamemnon/tools/openocd/0.1.0/bin/openocd)
    AG32_OPENOCD_CFG  probe and target config (required)
    AG32_CRC_STUB     ag32_flash_crc.c built for SRAM at 0x20000000 (required)

Main flash only (0x80000000 to 0x8003ffff). Option bytes are never touched.
"""
import os
import subprocess
import sys
import tempfile
import zlib

OPENOCD = os.environ.get(
    "AG32_OPENOCD", os.path.expanduser("~/.agamemnon/tools/openocd/0.1.0/bin/openocd"))
FLASH_BASE, FLASH_END, SECTOR = 0x80000000, 0x80040000, 0x1000
FC = 0x40001000
KEYR, CR, AR = FC + 0x04, FC + 0x10, FC + 0x14
UNLOCK = ["mww %#x 0x45670123" % KEYR, "mww %#x 0xCDEF89AB" % KEYR]
CR_ERASE, CR_PROGRAM, CR_LOCK = 0x42, 0x8211, 0x80
MAILBOX = 0x20001000
PIECE = 1024


def openocd(commands, timeout=120):
    cfg = os.environ.get("AG32_OPENOCD_CFG")
    if not cfg:
        sys.exit("set AG32_OPENOCD_CFG")
    args = [OPENOCD, "-f", cfg]
    for command in commands:
        args += ["-c", command]
    try:
        result = subprocess.run(args, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        sys.exit("OpenOCD timed out; kill it and reset the probe before retrying")
    if result.returncode or "Error" in result.stderr:
        errors = [line for line in result.stderr.splitlines() if "rror" in line]
        sys.exit("OpenOCD failed:\n" + "\n".join(errors[-8:]))
    return result.stderr


def chip_crc(addr, length):
    stub = os.environ.get("AG32_CRC_STUB")
    if not stub or not os.path.exists(stub):
        sys.exit("set AG32_CRC_STUB to the built ag32_flash_crc.bin")
    done = 0xC0DE0000 | (length & 0xFFFF)
    for _ in range(3):
        log = openocd([
            "halt", "load_image %s 0x20000000 bin" % stub,
            "mww %#x %#x" % (MAILBOX, addr), "mww %#x %d" % (MAILBOX + 4, length),
            "mww %#x 0" % (MAILBOX + 8), "mww %#x 0" % (MAILBOX + 12),
            "reg pc 0x20000000", "resume", "sleep 4000", "halt",
            "mdw %#x 4" % MAILBOX, "mdw %#x 4" % MAILBOX, "resume", "shutdown",
        ])
        rows = [tuple(int(word, 16) for word in line.split(":")[1].split())
                for line in log.splitlines() if line.startswith("%#010x" % MAILBOX)]
        if len(rows) == 2 and rows[0] == rows[1] and rows[0][:2] == (addr, length) \
                and rows[0][3] == done:
            return rows[0][2]
    sys.exit("CRC stub did not report a stable result: %r" % rows)


def matches(addr, data):
    got, want = chip_crc(addr, len(data)), zlib.crc32(data) & 0xFFFFFFFF
    print("%#x +%d: chip crc %08x, expected %08x" % (addr, len(data), got, want))
    return got == want


def main():
    if len(sys.argv) != 4 or sys.argv[1] not in ("erase", "write", "verify"):
        sys.exit(__doc__)
    operation, addr = sys.argv[1], int(sys.argv[2], 0)
    if operation == "erase":
        length = int(sys.argv[3], 0)
        length += -length % SECTOR
        if addr % SECTOR or not FLASH_BASE <= addr < addr + length <= FLASH_END:
            sys.exit("erase range must be whole sectors inside main flash")
        commands = ["halt"]
        for sector in range(addr, addr + length, SECTOR):
            commands += UNLOCK + ["mww %#x %#x" % (AR, sector), "mww %#x %#x" % (CR, CR_ERASE),
                                  "mww %#x %#x" % (CR, CR_LOCK), "sleep 200"]
        openocd(commands + ["resume", "shutdown"])
        sys.exit(0 if matches(addr, b"\xff" * length) else "erase check failed")

    data = open(sys.argv[3], "rb").read()
    data += b"\xff" * (-len(data) % 4)
    if not FLASH_BASE <= addr < addr + len(data) <= FLASH_END:
        sys.exit("range is outside main flash")
    if operation == "write":
        if not matches(addr, b"\xff" * len(data)):
            sys.exit("target range is not blank; erase it first")
        with tempfile.TemporaryDirectory() as directory:
            piece = os.path.join(directory, "piece.bin")
            for offset in range(0, len(data), PIECE):
                with open(piece, "wb") as stream:
                    stream.write(data[offset:offset + PIECE])
                openocd(["halt"] + UNLOCK + [
                    "mww %#x %#x" % (CR, CR_PROGRAM),
                    "load_image %s %#x bin" % (piece, addr + offset),
                    "mww %#x %#x" % (CR, CR_LOCK), "sleep 100", "resume", "shutdown",
                ])
    sys.exit(0 if matches(addr, data) else "flash does not match the file")


if __name__ == "__main__":
    main()
