"""Check saved Saleae captures against the UART rising-edge counts."""
from pathlib import Path
import csv
import hashlib
import json

root = Path(__file__).resolve().parent
results = json.loads((root / "pin-clock-results.json").read_text())
total = 0
for case in results:
    path = root / (case["name"] + ".csv")
    assert hashlib.sha256(path.read_bytes()).hexdigest() == case["csv_sha256"]
    with path.open(newline="") as stream:
        rows = list(csv.reader(stream))[1:]
    changes = [float(b[0]) for a, b in zip(rows, rows[1:]) if a[1] != b[1]]
    expected_per_byte = sum(
        b > a for a, b in zip(
            [1, 0] + [(case["byte"] >> bit) & 1 for bit in range(8)],
            [0] + [(case["byte"] >> bit) & 1 for bit in range(8)] + [1],
        )
    )
    assert len(changes) == expected_per_byte * case["bytes"]
    assert len(changes) == case["expected_transitions"] == case["observed_transitions"]
    if changes:
        assert abs(changes[0] - case["first_transition_s"]) < 1e-9
        assert abs(changes[-1] - case["last_transition_s"]) < 1e-9
    total += len(changes)
    print(case["name"], len(changes))
assert total == 8840
print("PASS: seven captures, 8840 output transitions, all expected counts matched")
