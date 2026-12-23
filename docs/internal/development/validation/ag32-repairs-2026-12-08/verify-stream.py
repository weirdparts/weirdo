#!/usr/bin/env python3
"""Verify the captured two-bit stream, including Saleae's end marker."""
import csv
import sys
from pathlib import Path

path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent / "wlm-digital.csv"
rows = list(csv.DictReader(path.open()))
values = [int(row["Channel 5"]) | int(row["Channel 6"]) << 1 for row in rows]
assert values[0] == 3, values[0]
assert values[-1] == values[-2], "missing capture-end marker"
assert values[1:-1] == [i % 4 for i in range(64)], values[1:-1]
print("PASS: all 64 two-bit values in order, initial state and end marker checked")
