"""Verify before/after images, selector banks and UART measurements."""
import csv
import hashlib
from pathlib import Path
import runpy

root = Path(__file__).resolve().parent
checksum = runpy.run_path(str(root.parent / "ag32-split-ram-clock-2026-12-11/redirect-read.py"))["checksum"]
pips = root.parents[4] / "crates/weird-agrv2k/data/chipdb/pips_full.csv"
with pips.open() as f:
    table = {int(r["sel"]): (8 + int(r["byte"]), int(r["mask"])) for r in csv.DictReader(f)
             if (r["x"], r["y"], r["mux"]) == ("13", "4", "CFG_SEAMMUX")}
def counters(case):
    tag, mask, *counts = (case / "portb.uart").read_text().split()
    assert tag == "portb" and int(mask, 16) == 0x3ffff
    return [int(n, 16) for n in counts]

positive = [0, 0, 0, 0, 0, 13824, 0, 0, 0]
for rates, negative in [("20-10", [0, 0, 0, 0, 0, 0, 13824, 0, 0]),
                        ("10-20", [11520, 11520, 11520, 13824, 2304, 2304, 0, 9216, 13824])]:
    old = root / ("old-" + rates)
    fixed = root / ("fixed-" + rates)
    assert counters(old) == negative and counters(fixed) == positive
    assert (old / "firmware.bin").read_bytes() == (fixed / "firmware.bin").read_bytes()
    before = bytearray((old / "fabric.bin").read_bytes())
    assert len(before) == 99944 and checksum(before[:-4]) == before[-4:]
    assert [s for s in range(12) if before[table[s][0]] & table[s][1]] == [1, 11]
    for s in (7, 11):
        byte, mask = table[s]
        before[byte] ^= mask
    before[-4:] = checksum(before[:-4])
    assert before == (fixed / "fabric.bin").read_bytes()
    for kind in ("native", "inferred"):
        case = root / f"packcore-{kind}-{rates}"
        assert counters(case) == positive
        raw = (case / "fabric.bin").read_bytes()
        assert [s for s in range(12) if raw[table[s][0]] & table[s][1]] == [1, 7]
    print(rates, "same-placement selector correction and packaged readback passed")
fixtures = root.parents[4] / "crates/weird-agrv2k/tests/fixtures/fabric"
for case, fixture in [("fixed-10-20", "core-sdp18"), ("fixed-inferred-10-20", "core-inferred18")]:
    image = (root / case / "fabric.bin").read_bytes()
    assert hashlib.sha256(image).hexdigest() == (fixtures / fixture / "fabric.sha256").read_text().strip()
    assert counters(root / case) == positive

for name in ["secondary-20-10-restore.uart", "fixed-20-10-restore.uart", "packcore-restore.uart",
             "pre-core-infer-10-20-restore.uart"]:
    rows = (root / name).read_text().splitlines()
    assert len(rows) == 10
    for i, row in enumerate(rows, 1):
        tag, n, steps, actual, expected, bad = row.split()
        assert tag == "round" and int(n, 16) == i and int(steps, 16) == 1000
        assert actual == expected and int(bad, 16) == 0
