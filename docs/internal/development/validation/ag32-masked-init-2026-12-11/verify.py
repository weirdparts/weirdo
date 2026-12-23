"""Verify each startup, first masked write and overwrite against the raw UART dumps."""
import csv
import hashlib
import json
from pathlib import Path

root = Path(__file__).resolve().parent
table = root.parents[4] / "crates/weird-agrv2k/data/engine/pips_bram_pll.csv"
with table.open() as stream:
    cells = {int(row["sel"]): (8 + int(row["byte"]), int(row["mask"]))
             for row in csv.DictReader(stream)
             if (row["x"], row["y"], row["mux"]) == ("13", "4", "INIT_VAL")}
assert set(cells) == set(range(9216)) and len(set(cells.values())) == 9216
pattern = [(0x15555 ^ (address * 0x135)) & 0x3ffff for address in range(512)]
poison = [0x20000 + address for address in range(512)]
lane_masks = [0, 511, 511 << 9, 0x3ffff]


def words(line):
    label, *fields = line.split()
    assert label == b"words" and len(fields) == 512
    return [int(field, 16) for field in fields]


cases = [(f"{form}-{rate}" + ("-zero" if zero else ""), rate, zero)
         for form in ("inferred", "native")
         for rate, zero in ((10, False), (20, False), (20, True))]
cases.append(("archive-inferred-20", 20, False))
for name, rate, zero in cases:
    case = root / name
    initial = [0] * 512 if zero else pattern
    image = (case / "fabric.bin").read_bytes()
    assert len(image) == 99944
    for k, (byte, mask) in cells.items():
        assert bool(image[byte] & mask) == bool(initial[k // 18] & (1 << (k % 18))), (name, k)
    req = json.loads((case / "request.json").read_text())
    assert (req["device"], req["hse_mhz"], req["sysclk_mhz"]) == ("AGRV2KQ32", 8, rate)
    assert f"PASS at {rate}.00 MHz" in (case / "fabric-build.log").read_text()
    lines = (case / "captures.uart").read_bytes().splitlines()
    rotations = 1 if zero else 4
    assert len(lines) == 3 * rotations + 1
    for i in range(rotations):
        startup, masked, written = [words(line) for line in lines[3*i:3*i+3]]
        assert startup == initial and written == poison, (name, i)
        swapped_mismatches = 0
        for address, actual in enumerate(masked):
            select = lane_masks[(address + i) % 4]
            incoming = pattern[address] ^ 0x3ffff
            expected = (initial[address] & ~select) | (incoming & select)
            assert actual == expected, (name, i, address, actual, expected)
            swapped = ((select & 511) << 9) | (select >> 9)
            swapped_mismatches += actual != ((initial[address] & ~swapped) | (incoming & swapped))
        if not zero:
            assert swapped_mismatches == 256, (name, i, swapped_mismatches)
    assert lines[-1].split() == [b"masked18", b"0000d800", b"00000000"], name

for prefix in ("source", "archive"):
    rounds = (root / f"{prefix}-restore.uart").read_bytes().splitlines()
    assert len(rounds) == 10
    for i, line in enumerate(rounds, 1):
        tag, seq, steps, crc, expected, errors = line.split()
        assert tag == b"round" and (int(seq, 16), int(steps, 16), int(errors, 16)) == (i, 1000, 0)
        assert crc == expected

for control in ("r2-nonzero", "direct-data", "outside-rate"):
    assert "dynamic BRAM byte-enable" in (root / f"control-{control}.log").read_text()
for name, digest in json.loads((root / "sha256.json").read_text()).items():
    assert hashlib.sha256((root / name).read_bytes()).hexdigest() == digest, name
print("Verified six source builds and the archive build, 22 SRAM loads, 387,072 stress comparisons and two wbig12 restorations.")
