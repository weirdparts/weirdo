"""Build both mixed pin orders with single seeds and audit the pad bits against seed 1."""
import csv
import gzip
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

root = Path(__file__).resolve().parent
db = root.parents[4] / "crates/weird-agrv2k/data/chipdb"
engine = Path(sys.argv[1]).resolve()
with (db / "pips_io.csv").open() as f:
    cells = [(8 + int(r["byte"]), int(r["mask"])) for r in csv.DictReader(f)]
assert len(cells) == 9506
with (db / "pips_full.csv").open() as f:
    cells.extend((8 + int(r["byte"]), int(r["mask"])) for r in csv.DictReader(f)
                 if (r["y"] == "13" and r["mux"].startswith("CFG_RMUX")) or (r["x"], r["y"]) == ("0", "4"))
cells.extend((i + 8, m) for i, m in [(429, 3), (547, 24), (545, 64), (546, 128), (1009, 64),
                                  (1010, 128), (2517, 1), (2633, 194), (2519, 48), (2169, 192),
                                  (2170, 128), (2634, 128)])


def build(job):
    pkg, order, seed = job
    case = root / "source" / f"{pkg}-{order}"
    baseline = gzip.decompress((case / "fabric.bin.gz").read_bytes())
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        for name in ("top.v", "board.pcf"):
            shutil.copyfile(case / name, work / name)
        req = json.loads((case / "request.json").read_text())
        req.update(directory=tmp, seed_waves=[[seed]])
        request = work / "request.json"
        request.write_text(json.dumps(req))
        proc = subprocess.run([engine, "build", request], capture_output=True, text=True, timeout=300)
        if proc.returncode:
            log = (work / f"seed-{seed}/build.log").read_text()
            raise RuntimeError(f"{job} failed\n{proc.stderr}\n{log[-1500:]}")
        raw = (work / "fabric.bin").read_bytes()
        assert raw[:121] == baseline[:121] and len(raw) == len(baseline)
        assert all(not (raw[i] ^ baseline[i]) & mask for i, mask in cells), job
        log = (work / "build.log").read_text()
        assert "0 unmapped" in log and f"seed={seed}," in log
        mhz = re.findall(r"Max frequency for clock 'clk': ([0-9.]+) MHz \(PASS at 10.00 MHz\)", log)
        return [pkg, order, seed, mhz[-1], hashlib.sha256(raw).hexdigest()]


jobs = [(p, o, n) for n in range(1, 11) for p in ("L64", "L100") for o in ("mixed", "reverse")]
writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["package", "order", "seed", "timing_estimate_mhz", "image_sha256"])
with ThreadPoolExecutor(3) as pool:
    for row in pool.map(build, jobs):
        writer.writerow(row)
        sys.stdout.flush()
