"""Replay a retained compaction attempt with a local strict-PCF graph and PNR binary."""
import argparse
import gzip
import json
import os
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument("case", choices=("fixed", "timed", "fixed-seed3", "timed-seed3", "fixed-seed4", "timed-seed4",
                                    "fixed-twelve", "timed-twelve", "fixed-feedback4", "timed-feedback4", "wbig12",
                                    "auto-single", "reroute-critical", "narrow-ripup", "seed4-reroute-critical"))
parser.add_argument("bin_dir", type=Path, help="directory containing agrv2k-pnr and agrv2k-bitgen")
parser.add_argument("devdb", type=Path, help="strict-PCF graph identified in the spatial spreading record")
parser.add_argument("out", type=Path)
args = parser.parse_args()
out, bins, devdb = (p.resolve() for p in (args.out, args.bin_dir, args.devdb))
out.mkdir(parents=True, exist_ok=True)
design = "wbig12" if args.case == "wbig12" or args.case.endswith("twelve") else "spatial"
if args.case.endswith("feedback4") or args.case in ("auto-single", "reroute-critical", "narrow-ripup"):
    netlist = (root.parent / "ag32-feedback-2026-12-10/candidate/wbig10n-seed4/replay"
               / "seed4-run1-attempt02.json.gz")
else:
    netlist = root.parent / "ag32-spatial-spreading-2026-12-10" / design / "attempt.json.gz"
data = root.parents[4] / "crates/weird-agrv2k/data"
meta = json.loads((root / args.case / "attempt.meta.json").read_text())
command = meta["command"]
command[command.index("-o") + 1] = f"chipdb={devdb}"
meta["environment"].update(AGRV2K_SPECIAL_ROUTE_DEVDB=str(devdb), AGRV2K_DATA=str(data / "chipdb"),
                           AGRV2K_NATIVE_ENABLE_INFEASIBLE_REPORT=str(out / "native-enable.json"))
(out / "attempt.meta.json").write_text(json.dumps(meta))
(out / "attempt.json").write_bytes(gzip.decompress(netlist.read_bytes()))
env = {k: v for k, v in os.environ.items() if not k.startswith(("AGRV2K_", "NPR_", "NEXTPNR_"))}
with (out / "pnr.log").open("w") as log:
    subprocess.run([bins / "agrv2k-pnr", "--meta", out / "attempt.meta.json", "--write", out / "routed.json"],
                   env=env, cwd=out, stdout=log, stderr=subprocess.STDOUT, check=True,
                   timeout=240 if args.case in ("fixed-seed4", "timed-seed4", "seed4-reroute-critical") else None)
subprocess.run([bins / "agrv2k-bitgen", out / "routed.json", out / "fabric.bin", "--data", data],
               env=env | meta["environment"], cwd=out, check=True)
