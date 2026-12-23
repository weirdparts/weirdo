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


cases = [(f"{form}-{rate}", rate, False) for form in ("native", "inferred") for rate in (10, 20)]
cases += [("package-inferred-20", 20, False), ("package-inferred-20-zero", 20, True)]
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

for form in ("native", "inferred"):
    for rate in (10, 20):
        case = root / f"first-{form}-{rate}"
        request = json.loads((case / "request.json").read_text())
        assert (request["device"], request["hse_mhz"], request["sysclk_mhz"]) == ("AGRV2KQ32", 8, rate)
        assert f"PASS at {rate}.00 MHz" in (case / "fabric-build.log").read_text()
        for rotation in range(4):
            assert "Fabric configured" in (case / f"load-{rotation}.log").read_text()
            tag, *fields = (case / f"first-{rotation}.uart").read_bytes().split()
            assert tag == b"first" and len(fields) == 3 * len(pattern)
            memory = pattern.copy()
            write_first_mismatches = 0
            for address, old in enumerate(pattern):
                previous, on_edge, later = (int(v, 16) for v in fields[3*address:3*address+3])
                mask = lane_masks[(address + rotation) % 4]
                assert (previous, on_edge, later) == (memory[address ^ 256], old, old ^ mask), (case, address)
                memory[address] = later
                write_first_mismatches += on_edge != later
            assert write_first_mismatches == 384

for prefix in ("source", "package", "first"):
    rounds = (root / f"{prefix}-restore.uart").read_bytes().splitlines()
    assert len(rounds) == 10
    for i, line in enumerate(rounds, 1):
        tag, seq, steps, crc, expected, errors = line.split()
        assert tag == b"round" and (int(seq, 16), int(steps, 16), int(errors, 16)) == (i, 1000, 0)
        assert crc == expected

for control in ("partial", "address", "mask", "rate", "site"):
    reason = (root / f"guard-{control}/reason.log").read_text()
    assert ("must be placed at X13Y4_BRAM" if control == "site" else "dynamic BRAM byte-enable") in reason
fixture = root.parents[4] / "crates/weird-agrv2k/tests/fixtures/fabric/sdpmaskinit18/fabric.sha256"
assert hashlib.sha256((root / "inferred-20/fabric.bin").read_bytes()).hexdigest() == fixture.read_text().strip()
for name, digest in json.loads((root / "sha256.json").read_text()).items():
    assert hashlib.sha256((root / name).read_bytes()).hexdigest() == digest, name
print("Verified 37 powered SRAM loads, 8,192 first-write read collisions, 331,776 stress comparisons and three wbig12 restorations.")
