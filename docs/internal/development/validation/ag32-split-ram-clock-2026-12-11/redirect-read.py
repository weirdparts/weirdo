"""Redirect only the X13Y4 BRAM read clock in the retained independent-clock image."""
import csv
from pathlib import Path
import sys

def checksum(data):
    crc = 0xffffffff
    for byte in data:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    return (crc ^ 0xffffffff).to_bytes(4, "big")

def redirected(raw, table):
    assert len(raw) == 99944 and checksum(raw[:-4]) == raw[-4:]
    rows = {int(r["sel"]): (8 + int(r["byte"]), int(r["mask"])) for r in table
            if (r["x"], r["y"], r["mux"]) == ("13", "4", "CFG_SEAMMUX")}
    assert len(rows) == 36
    assert [s for s in range(12) if raw[rows[s][0]] & rows[s][1]] == [0, 7]
    out = bytearray(raw)
    for s in (6, 7):
        byte, mask = rows[s]
        out[byte] ^= mask
    out[-4:] = checksum(out[:-4])
    return bytes(out)

if __name__ == "__main__":
    original, pips, target = map(Path, sys.argv[1:])
    with pips.open() as f:
        target.write_bytes(redirected(original.read_bytes(), csv.DictReader(f)))
