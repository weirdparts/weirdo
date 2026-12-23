"""Verify both mixed banks, the independent pad controls and the combinational drivers."""
import csv
import gzip
import hashlib
import itertools
import json
import re
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
LEFT = ROOT.parent / "ag32-l48-left-outputs-2026-12-14"
TOP = ROOT.parent / "ag32-top-bank-2026-12-14"
VENDOR = ROOT.parent / "ag32-package-pads-2026-12-13"
for name, sha in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / name).read_bytes()).hexdigest() == sha, name


# The original runs precede the X1Y0 and X6Y0 idle-pad correction.
prior_images = json.loads((ROOT.parent / "ag32-output-ring-2026-12-14/prior-images.json").read_text())


def rows(name):
    with (DB / name).open() as f:
        return list(csv.DictReader(f))


def decode(raw):
    # Supra packs codes MSB first and resets its dictionary at CLEAR.
    data = int.from_bytes(raw[8:], "big")
    remaining = (len(raw) - 8) * 8
    output = bytearray(raw[:8])
    table = [bytes([n]) for n in range(256)] + [None, None]
    width, previous = 9, b""
    while remaining >= width:
        remaining -= width
        code = (data >> remaining) & ((1 << width) - 1)
        if code == 256:
            del table[258:]
            width, previous = 9, b""
            continue
        if code == 257:
            break
        word = previous + previous[:1] if code == len(table) else table[code]
        assert word
        if previous:
            table.append(previous + word[:1])
            if len(table) == 1 << width:
                width += 1
        output.extend(word)
        previous = word
    return output


def image(path):
    raw = path.read_bytes()
    raw = gzip.decompress(raw) if path.suffix == ".gz" else decode(raw)
    assert len(raw) == 99944 and raw[:8] == bytes.fromhex("402000010000ffff"), (path, len(raw))
    crc = 0xffffffff
    for byte in raw[:-4]:
        crc = ((crc << 8) ^ crc_table[(crc >> 24) ^ byte]) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(raw[-4:], "big"), path
    return raw


crc_table = []
for n in range(256):
    c = n << 24
    for _ in range(8):
        c = ((c << 1) ^ (0x04c11db7 if c >> 31 else 0)) & 0xffffffff
    crc_table.append(c)

io = rows("pips_io.csv")
muxes = rows("pips_full.csv")
left = {(r["mux"], int(r["sel"])): (int(r["byte"]) + 8, int(r["mask"]))
        for r in io + muxes if (r["x"], r["y"]) == ("0", "4")}
assert len(left) == 852
assert len(io) == 9506
top_feeds = [r for r in muxes if r["y"] == "13" and r["mux"].startswith("CFG_RMUX")]
outside = [(int(r["byte"]) + 8, int(r["mask"])) for r in io + top_feeds
           if (r["x"], r["y"]) != ("0", "4")]
outside += [(8 + i, m) for i, m in [(429, 3), (547, 24), (545, 64), (546, 128), (1009, 64),
                                   (1010, 128), (2517, 1), (2633, 194), (2519, 48), (2169, 192),
                                   (2170, 128), (2634, 128)]]
lanes = {z: [(r["src_wire"], r["dst_wire"]) for r in rows("special_routes_l48_left_output.csv")
             if int(r["lane"]) == z] for z in range(4)}


def check_vendor(pkg, base):
    controls = {}
    for mode in ("0", "1", "remap"):
        case = VENDOR / f"{pkg}-{mode}"
        raw = image(case / "top.bin")
        pins = {line.split()[3]: line.split()[1] for line in (case / "pads.asf").read_text().splitlines()}
        routed = gzip.decompress((case / "top_routed.v.gz").read_bytes()).decode()
        for name, block in re.findall(r"^alta_rio (\w+)\((.*?)\);", routed, re.M | re.S):
            pad = re.search(r"\.padio\((pad\d+)\)", block)
            if not pad or ".oe(vcc)" not in block:
                continue
            z = int(pins[pad[1]][4:]) - base
            if z not in range(4):
                continue
            for axis, coord in zip("xyz", (0, 4, z)):
                assert f"defparam {name}.coord_{axis} = {coord};" in routed
            for bank in range(6):
                i, mask = left[f"CFG_IOMUX{bank}", z * 7 + 6]
                assert bool(raw[i] & mask) == (bank >= 4), (case, z, bank)
            controls[z] = raw
    assert len(controls) == 4
    return controls

def check_combinational_design(name, cells):
    source, = cells["mcu_haddr2"]["connections"]["DIN"]
    luts = {c["connections"]["F"][0]: c for c in cells.values() if c["type"] == "GENERIC_SLICE"}
    for address_bit in (0, 1):
        def values(bit):
            if bit == source:
                return {address_bit}
            if isinstance(bit, str) and bit in ("0", "1"):
                return {int(bit)}
            if bit not in luts:
                return {0, 1}
            lut = luts[bit]
            assert int(lut["parameters"]["FF_USED"], 2) == 0
            init = int(lut["parameters"]["INIT"], 2)
            combinations = itertools.product(*(values(b) for b in lut["connections"]["I"]))
            return {(init >> sum(v << i for i, v in enumerate(inputs))) & 1 for inputs in combinations}

        for cell in cells.values():
            if cell["type"] == "GENERIC_IOB":
                slot = int(cell["attributes"]["NEXTPNR_BEL"].removeprefix("X0Y4_OPAD"))
                inverse = name.startswith("invert") or (name == "complement" and slot == 3)
                assert values(cell["connections"]["I"][0]) == {address_bit ^ inverse}, (name, slot)


for pkg, base in [("L64", 33), ("L100", 51)]:
    controls = check_vendor(pkg, base)
    print(f"{pkg} controls verified")
    bonds = {r["pin"]: tuple(int(r[k]) for k in "xyz") for r in rows(f"bondmap_{pkg}.csv")}
    top_pins = [pin for pin, xyz in bonds.items() if xyz[1] == 13]
    left_pins = [f"PIN_{base + z}" for z in range(4)]
    idle = image(ROOT.parent / f"ag32-large-top-outputs-2026-12-14/supra/{pkg}-idle/image.bin.gz")
    projects = {f"mask-{n}": [pin for z, pin in enumerate(left_pins) if n & (1 << z)] for n in range(1, 16)}
    projects.update({f"{style}-{z}": [pin] for z, pin in enumerate(left_pins) for style in ("wire", "invert")})
    projects.update({"mixed": top_pins + left_pins, "reverse": (top_pins + left_pins)[::-1],
                     "swap": left_pins[::-1], "complement": [left_pins[0], left_pins[3]]})
    assert len(projects) == 27
    for name, pins in projects.items():
        case = ROOT / "source" / f"{pkg}-{name}"
        assignments = [line.split()[1:] for line in (case / "board.pcf").read_text().splitlines()]
        assert [pin for port, pin in assignments] == pins
        assert json.loads((case / "request.json").read_text())["device"] == "AGRV2K" + pkg
        assert "0 unmapped" in (case / "build.log").read_text()
        raw = image(case / "fabric.bin.gz")
        module = json.loads(gzip.decompress((case / "top_routed.json.gz").read_bytes()))["modules"]["top"]
        if name.startswith(("wire-", "invert-")) or name == "complement":
            check_combinational_design(name, module["cells"])
        mask = 0
        for port, pin in assignments:
            x, y, z = bonds[pin]
            pad, = [c for k, c in module["cells"].items() if k.endswith("." + port) and c["type"] == "GENERIC_IOB"]
            assert pad["attributes"]["NEXTPNR_BEL"] == f"X{x}Y{y}_OPAD{z}"
            bit, = pad["connections"]["I"]
            route, = {n["attributes"]["ROUTING"] for n in module["netnames"].values()
                      if n["bits"] == [bit] and "ROUTING" in n["attributes"]}
            edges = [tuple(pip.split(".")) for pip in route.split(";")[1::3] if pip]
            assert any(dst == f"X{x}Y{y}_IOMUX{z:02}" for src, dst in edges)
            if pin in left_pins:
                assert (x, y, z) == (0, 4, int(pin[4:]) - base)
                mask |= 1 << z
                for src, dst in lanes[z][-2:]:
                    assert [s for s, d in edges if d == dst] == [src]
                for bank in range(6):
                    i, m = left[f"CFG_IOMUX{bank}", z * 7 + 6]
                    assert not (controls[z][i] ^ raw[i]) & m
        # The L48 reference has the same desired selectors but different upstream routing.
        ref = image(LEFT / f"source/mask-{mask:02}/fabric.bin.gz")
        for key, (i, m) in left.items():
            assert not (raw[i] ^ ref[i]) & m, (case, key)
        other = idle
        if name.startswith(("wire-", "invert-")) or name == "complement":
            # MCU_DIN haddr2 selects X22Y4 CFG_IOMUX11[9] in both packages.
            other = image(ROOT.parent / f"ag32-pad-free-packages-2026-12-13/supra/{pkg}-xor/image.bin.gz")
        if name in ("mixed", "reverse"):
            order = "full" if name == "mixed" else name
            other = image(TOP / f"source/{pkg}-{order}/fabric.bin.gz")
        assert raw[8:121] == idle[8:121]
        for i, m in outside:
            assert not (raw[i] ^ other[i]) & m, (case, i, m)
        if name in ("mixed", "complement"):
            fixture = "mixed-bank" if name == "mixed" else "left-complement"
            assert hashlib.sha256(raw).hexdigest() == prior_images[f"{pkg.lower()}-{fixture}"]

with (ROOT / "seeds.csv").open() as stream:
    trials = list(csv.DictReader(stream))
assert len(trials) == 40
assert {(t["package"], t["order"], int(t["seed"])) for t in trials} == set(
    itertools.product(("L64", "L100"), ("mixed", "reverse"), range(1, 11)))
for trial in trials:
    assert float(trial["timing_estimate_mhz"]) >= 10
    assert re.fullmatch("[0-9a-f]{64}", trial["image_sha256"])
    if trial["seed"] == "1":
        key = trial["package"] + "-" + trial["order"]
        raw = image(ROOT / "source" / key / "fabric.bin.gz")
        assert hashlib.sha256(raw).hexdigest() == trial["image_sha256"]

rejected = (ROOT / "rejections.log").read_text().splitlines()
assert len(rejected) == 16
assert {tuple(line.split()[:2]) for line in rejected} == set(itertools.product(
    ("L64", "L100"), ("input", "bidirectional", "tristate", "duplicate",
                        "outside", "gap", "unassigned", "wrong-port")))
assert all("Error: the fabric did not build" in line for line in rejected)
baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/fabric.bin"
assert (ROOT / "q32-wbig12/fabric.sha256").read_text().strip() == hashlib.sha256(baseline.read_bytes()).hexdigest()
print("Verified 54 projects, 852 bits per left tile, six Supra controls, 40 trials, 16 rejections and the wbig12 digest.")


def replay(case):
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        for name in ("top.v", "board.pcf"):
            shutil.copyfile(case / name, work / name)
        req = json.loads((case / "request.json").read_text())
        req["directory"] = str(work)
        request = work / "request.json"
        request.write_text(json.dumps(req))
        subprocess.run([engine, "build", request], check=True, timeout=300)
        # Current engines also park the bottom corner. Recalculate the CRC
        # after applying only those masks to the archived reference.
        raw = bytearray(image(case / "fabric.bin.gz"))
        for byte, mask in ((99105, 4), (99569, 4), (97692, 128), (98156, 128),
                           (98155, 192), (97691, 192)):
            raw[8 + byte] |= mask
        crc = 0xffffffff
        for byte in raw[:-4]:
            crc = ((crc << 8) ^ crc_table[(crc >> 24) ^ byte]) & 0xffffffff
        raw[-4:] = (crc ^ 0xffffffff).to_bytes(4, "big")
        assert (work / "fabric.bin").read_bytes() == raw, case.name
        print("Reproduced", case.name, flush=True)


if len(sys.argv) == 2:
    engine = Path(sys.argv[1]).resolve()
    with ThreadPoolExecutor(3) as pool:
        list(pool.map(replay, sorted((ROOT / "source").iterdir())))
