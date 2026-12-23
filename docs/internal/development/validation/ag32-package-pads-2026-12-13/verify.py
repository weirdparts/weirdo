"""Compare the final vendor I/O cells and their direction to the package CSVs."""
import csv
import gzip
import hashlib
import json
import re
from pathlib import Path

root = Path(__file__).resolve().parent
db = root.parents[4] / "crates/weird-agrv2k/data/chipdb"

for filename, sha in json.loads((root / "manifest.json").read_text()).items():
    assert hashlib.sha256((root / filename).read_bytes()).hexdigest() == sha, filename

for package, count in [("Q32", 26), ("L48", 34), ("L64", 49), ("L100", 78)]:
    with (db / f"bondmap_{package}.csv").open() as stream:
        pads = {r["pin"]: tuple(int(r[k]) for k in "xyz") for r in csv.DictReader(stream)}
    assert len(set(pads.values())) == len(pads) == count
    directions = {}
    images = set()
    for mode in ("0", "1", "remap"):
        case = root / f"{package}-{mode}"
        source = (case / "top.v").read_text()
        if mode == "remap":
            assert source == (root / f"{package}-0/top.v").read_text()
        declared = {port: kind for kind, port in re.findall(r"(input|output) wire (pad\d+)", source)}
        asf = (case / "pads.asf").read_text().splitlines()
        mapping = {}
        for line in asf:
            cmd, pin, to, port = line.split()
            assert cmd == "set_location_assignment" and to == "-to" and port not in mapping
            mapping[port] = pin
        assert set(mapping) == set(declared) and set(mapping.values()) == set(pads)
        routed = gzip.decompress((case / "top_routed.v.gz").read_bytes()).decode()
        cells = re.findall(r"^alta_rio (\w+)\((.*?)\);", routed, re.M | re.S)
        observed = set()
        for instance, block in cells:
            port = re.search(r"\.padio\((pad\d+)\)", block)[1]
            assert port not in observed
            observed.add(port)
            kind = {"gnd": "input", "vcc": "output"}[re.search(r"\.oe\((gnd|vcc)\)", block)[1]]
            assert kind == declared[port]
            target = mapping[port]
            orig = "PIN_" + port.removeprefix("pad")
            assert (target != orig) == (mode == "remap")
            if mode != "remap":
                directions.setdefault(target, set()).add(kind)
            coords = tuple(int(re.search(rf"defparam {instance}\.coord_{k} = (\d+);", routed)[1])
                           for k in "xyz")
            assert coords == pads[target], (case.name, port, target, coords, pads[target])
        assert observed == set(mapping)
        images.add(hashlib.sha256((case / "top.bin").read_bytes()).digest())
    assert len(images) == 3 and all(v == {"input", "output"} for v in directions.values())
    print(f"{package}: {count} input locations, {count} output locations, {count} reassigned locations.")
