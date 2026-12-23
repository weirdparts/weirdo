"""Check the saved managed R2 PWM capture without hardware."""
from pathlib import Path
import csv
import gzip
import hashlib
import io
import json
import statistics

root = Path(__file__).resolve().parent
raw = gzip.decompress((root / "pwm-edges.csv.gz").read_bytes())
expected = json.loads((root / "r2-pwm-results.json").read_text())
assert hashlib.sha256(raw).hexdigest() == expected["csv_sha256"]
rows = list(csv.reader(io.StringIO(raw.decode())))[1:]
edges = [(float(b[0]), int(b[1])) for a, b in zip(rows, rows[1:]) if a[1] != b[1]]
rising = [t for t, level in edges if level]
periods = [b - a for a, b in zip(rising, rising[1:])]
highs = [b[0] - a[0] for a, b in zip(edges, edges[1:]) if a[1] == 1 and b[1] == 0]
assert len(periods) == expected["periods"] and len(periods) > 10000
for values, ticks, label in [(periods, 2400, "period"), (highs, 600, "high")]:
    bins = sorted(set(round(v * expected["sample_hz"]) for v in values))
    assert bins == expected[label + "_sample_bins"]
    assert len(bins) <= 2 and bins[-1] - bins[0] <= 1
    mean = statistics.mean(values) * 248000000
    assert abs(mean - ticks) < .25
    assert max(abs(v * 248000000 - ticks) for v in values) < 1.25
    print(label, "mean nominal ticks", mean, "sample bins", bins)
print("PASS:", len(periods), "periods at the expected 2400/600-tick setting")
