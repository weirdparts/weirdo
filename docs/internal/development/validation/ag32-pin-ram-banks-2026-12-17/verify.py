"""Verify the four-site PIN21 measurements and optionally replay builds."""
import csv
import gzip
import hashlib
import json
import re
import struct
import subprocess
import sys
import tempfile
from pathlib import Path
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
CRATE = ROOT.parents[4] / "crates/weird-agrv2k"
DB = CRATE / "data/chipdb"
if not __debug__:
    sys.exit("Run with assertions enabled")

SUBSETS = "12 13 14 23 24 34 123 124 134 234 1234".split()
DIRECT = (["good-" + rows for rows in SUBSETS]
          + [f"bad{y}-1234" for y in range(1, 5)] + ["gate-12", "gate-1234"])
CLI = ["clifour-1234", "cligate-1234"]
FIXTURES = {"good-14": "bank-14", "good-123": "bank-123",
            "good-1234": "bank-1234", "gate-1234": "bank-gate-1234"}


def capture(name):
    # A lossless encoding of the original Logic CSV. Each delta is a
    # 100 ns sample count. The last CSV row repeats the level at capture end.
    raw = gzip.decompress((ROOT / "captures" / (name + ".bin.gz")).read_bytes())
    first = raw[32]
    assert first in (0, 1)
    digest = hashlib.sha256(f"Time [s],Channel 4\n0.000000000,{first}\n".encode())
    deltas = [n for n, in struct.iter_unpack("<I", raw[33:])]
    t = 0
    for i, n in enumerate(deltas, 1):
        assert n > 0
        t += n
        level = first ^ (min(i, len(deltas) - 1) % 2)
        digest.update(f"{t // 10000000}.{t % 10000000:07d}00,{level}\n".encode())
    assert digest.digest() == raw[:32], name
    return len(deltas) - 1, deltas[1:-1]


def observe(name):
    if "gate" in name:
        assert capture(name + "-blocked")[0] == 0
    count, gaps = capture(name)
    offsets = [71] if name.startswith("bad") else [71, *range(519, 1024, 8)]
    cycles = [1024 * frame + offset for frame in range(250) for offset in offsets]
    assert count == len(cycles), (name, count)
    for n, a, b in zip(gaps, cycles, cycles[1:]):
        nominal = (b - a) * 10 / 6
        assert abs(n - nominal) < 1.01 + nominal * 0.0005, (name, n, nominal)
    print(name, count, "transitions", flush=True)


def replay(z, name, expected=None, reason=None):
    if len(sys.argv) < 2:
        return
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for f in ("top.v", "board.pcf"):
            (root / f).write_bytes(z.read(name + "/" + f))
        req = json.loads(z.read(name + "/request.json"))
        req["directory"] = tmp
        if name in CLI:
            log = z.read(name + "/cli.log").decode()
            req["seed_waves"] = [[int(re.search(r"Fabric built with placement seed (\d+)", log)[1])]]
        path = root / "request.json"
        path.write_text(json.dumps(req))
        result = subprocess.run([sys.argv[1], "build", path], capture_output=True)
        image = root / "fabric.bin"
        if reason:
            assert result.returncode and not image.exists()
            assert reason in (root / "seed-1/build.log").read_text(), name
        else:
            assert not result.returncode and image.read_bytes() == expected, name


def check_route(top, raw, rows):
    cells = list(top["cells"].values())
    rams = [c for c in cells if c["type"] == "ALTA_BRAM9K"]
    assert sorted(c["attributes"]["NEXTPNR_BEL"] for c in rams) == [
        f"X13Y{y}_BRAM" for y in rows]
    clock = top["cells"]["clock_buffer"]["connections"]["CLK"]
    assert len(clock) == 1
    for ram in rams:
        pins = ram["connections"]
        assert len(pins["DataOutA"]) == len(pins["DataInB"]) == 18
        assert not pins["WeA"] and len(pins["WeB"]) == 1
        assert pins["Clk0"] == pins["Clk1"] == clock
    paths = {n["attributes"]["ROUTING"] for n in top["netnames"].values()
             if n["bits"] == clock and "ROUTING" in n["attributes"]}
    route, = paths
    branches = {p for p in route.split(";")[1::3] if "SeamMUX" in p}
    assert branches == {edge for y in rows for edge in (
        f"X13Y0_BufMUX05.X13Y{y}_SeamMUX01", f"X13Y{y}_SeamMUX01.X13Y{y}_TileClkMUX01")}
    for c in cells:
        if c["type"] == "GENERIC_SLICE" and int(c["parameters"]["FF_USED"], 2):
            tile = c["attributes"]["NEXTPNR_BEL"].split("_")[0]
            assert {s for s, (i, mask) in TILES[tile].items() if raw[i] & mask} == {0}


def project(z, name):
    rows = name.split("-")[1]
    req = json.loads(z.read(name + "/request.json"))
    assert req["device"] == "AGRV2KQ32" and req["pin_clock_hz"] == 6000000
    assert req["sysclk_mhz"] == 10 and req["hse_mhz"] == 8
    gated = "gate" in name
    assert req.get("pin_clock_enable") == (5 if gated else None)
    raw = z.read(name + "/fabric.bin")
    assert len(raw) == 99944 and raw[:8] == bytes.fromhex("402000010000ffff")
    crc = 0xffffffff
    for b in raw[:-4]:
        crc = ((crc << 8) ^ CRC[(crc >> 24) ^ b]) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(raw[-4:], "big")
    assert bool(raw[8 + 66170] & 16) == gated
    source = z.read(name + "/top.v").decode()
    assert sorted(re.findall(r'BEL="X13Y(\d)_BRAM"', source)) == list(rows)
    for i, y in enumerate(rows):
        bank = TILES[f"X13Y{y}"]
        assert {s for s, (j, m) in bank.items() if raw[j] & m} == {0, 6}
        fault = int(name.startswith("bad" + y))
        assert f"expected{i} <= data{i} ^ 18'h{fault:05x};" in source
    log = z.read(name + "/build.log")
    assert b"0 unmapped" in log and b"PASS at" in log
    load = z.read(name + "/load.log").decode()
    assert "0x20001020: 50494e43" in load
    if name in CLI:
        image = z.read(name + "/cli.log").decode().split("Fabric image: ")[-1].strip()
        assert image.endswith("/fabric.bin") and image in load
        assert z.read(name + "/probe.v").strip() in z.read(name + "/top.v")
    else:
        digest = hashlib.sha256(raw).hexdigest()
        assert "PASS: " + digest in load and "000f0002" in load
        check_route(json.loads(z.read(name + "/routed.json"))["modules"]["top"], raw, rows)
        if name in FIXTURES:
            fixture = CRATE / "tests/fixtures/fabric" / FIXTURES[name]
            assert (fixture / "fabric.sha256").read_text().strip() == digest
            assert (fixture / "top.v").read_text() == source
    observe(name)
    replay(z, name, raw)


if __name__ == "__main__":
    for path, digest in json.loads((ROOT / "manifest.json").read_text()).items():
        assert hashlib.sha256((ROOT / path).read_bytes()).hexdigest() == digest, path
    TILES = {}
    with (DB / "pips_full.csv").open() as f:
        for r in csv.DictReader(f):
            if r["mux"] == "CFG_SEAMMUX" and int(r["sel"]) < 12:
                tile = "X" + r["x"] + "Y" + r["y"]
                TILES.setdefault(tile, {})[int(r["sel"])] = 8 + int(r["byte"]), int(r["mask"])
    CRC = []
    for n in range(256):
        c = n << 24
        for _ in range(8):
            c = ((c << 1) ^ (0x04c11db7 if c >> 31 else 0)) & 0xffffffff
        CRC.append(c)
    with ZipFile(ROOT / "projects.zip") as projects:
        for name in DIRECT + CLI:
            project(projects, name)
    with ZipFile(ROOT / "refusals.zip") as z:
        for case, reason in {
            "duplicate": "duplicate physical array", "invalid": "not a device BRAM site",
            "implicit": "agm_constrained_memories", "init": "no valid mapping found",
            "split": "split18 missing MCU_BUS_CLOCK",
        }.items():
            assert reason in z.read(case + "/build.log").decode(), case
            replay(z, case, reason=reason)
    report = (ROOT / "package.log").read_text()
    assert report.count("Fabric built with placement seed ") == 53 and "PASS:" in report
    baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
    assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()
    print("PASS: 19 images, 5 refusals, 53 archive builds and wbig12 recovery")
