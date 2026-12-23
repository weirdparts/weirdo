"""Check all independent-clock Diretta logic captures and restoration records."""
import csv
from pathlib import Path
import runpy

root = Path(__file__).resolve().parent
pips = root.parents[4] / "crates/weird-agrv2k/data/chipdb/pips_full.csv"
redirected = runpy.run_path(str(root / "redirect-read.py"))["redirected"]
with pips.open() as table:
    expected = redirected((root / "y4-working/fabric.bin").read_bytes(), csv.DictReader(table))
assert expected == (root / "y4-redirected/fabric.bin").read_bytes()

for case in sorted(root.glob("y*-*")):
    rows = list(csv.reader((case / "digital.csv").open()))
    assert rows[0] == ["Time [s]", "Channel 4"]
    previous = rows[1][1]
    assert previous == "0"
    bursts = []
    last = None
    for timestamp, level in rows[2:]:
        if level == previous:
            continue
        t = float(timestamp)
        if last is None or t - last > 0.4:
            bursts.append(0)
        bursts[-1] += 1
        previous, last = level, t
    required = [512] if case.name.endswith("working") else [512, 511 if case.name.endswith("redirected") else 512]
    assert bursts == required, (case.name, bursts)
    log = (case / "load.log").read_text()
    assert "99944 bytes" in log and "532 bytes" in log and "000f0002 00000000" in log
    rounds = (case / "restore.uart").read_text().splitlines()
    assert len(rounds) == 10
    for i, row in enumerate(rounds, 1):
        tag, n, steps, observed, expected, bad = row.split()
        assert tag == "round" and int(n, 16) == i and int(steps, 16) == 1000
        assert observed == expected and int(bad, 16) == 0
    print(case.name, bursts)
