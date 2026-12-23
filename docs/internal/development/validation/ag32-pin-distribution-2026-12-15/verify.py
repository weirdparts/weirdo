"""Verify the archived builds and bench evidence. Optionally replay with a packaged engine."""
import csv
import hashlib
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
PROFILE = json.loads((DB / "qualification/q32_pin21_clock_buffer0.json").read_text())
TILES = {(x, y) for x in range(1, 21) if x != 13 for y in range(1, 5 if x < 13 else 13)}
CLKSEL = json.loads((DB / "logictile_clksel0.json").read_text())
with (DB / "pips_full.csv").open() as f:
    SEAMS = {(int(r["x"]), int(r["y"]), int(r["sel"])): (int(r["byte"]), int(r["mask"]))
             for r in csv.DictReader(f) if r["mux"] == "CFG_SEAMMUX"}
assert len(TILES) == PROFILE["all_tiles"]["logic_tiles"] == 132
assert PROFILE["maximum_input_hz"] == 6_000_000
assert __debug__, "run with assertions enabled"
for path, digest in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / path).read_bytes()).hexdigest() == digest, path

CRC = []
for n in range(256):
    c = n << 24
    for _ in range(8):
        c = ((c << 1) ^ (0x04c11db7 if c >> 31 else 0)) & 0xffffffff
    CRC.append(c)


def check_image(raw, gated):
    assert len(raw) == 99_944 and raw[:8] == bytes.fromhex("402000010000ffff")
    crc = 0xffffffff
    for b in raw[:-4]:
        crc = ((crc << 8) ^ CRC[(crc >> 24) ^ b]) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(raw[-4:], "big")
    payload = raw[8:]
    assert bool(payload[66170] & 0x10) == gated
    for table in ["q32_pin21_clock_entry"] + (["q32_pin5_clock_enable"] if gated else []):
        with (DB / (table + ".csv")).open() as f:
            rows = list(csv.DictReader(f))
        assert len(rows) == (81 if "21" in table else 31)
        for r in rows:
            assert bool(payload[int(r["byte"])] & int(r["mask"])) == int(r["value"]), r


def check_route(name, top, raw):
    ffs = {k: c for k, c in top["cells"].items()
           if c["type"] == "GENERIC_SLICE" and int(c["parameters"]["FF_USED"], 2)}
    clock, = {c["connections"]["CLK"][0] for c in ffs.values()}
    route, = {n["attributes"]["ROUTING"] for n in top["netnames"].values()
              if n["bits"] == [clock] and "ROUTING" in n["attributes"]}
    leaves = set()
    tiles = set()
    for c in ffs.values():
        x, y, z = map(int, re.fullmatch(r"X(\d+)Y(\d+)_SLICE(\d+)", c["attributes"]["NEXTPNR_BEL"]).groups())
        assert (x, y) in TILES and 0 <= z < 16
        leaves.add(f"GCLK0.X{x}Y{y}_ClkMUX{z:02}")
        tiles.add((x, y))
        i, mask = CLKSEL[f"{x},{y}"]
        assert raw[8 + i] & mask
        assert [s for s in range(6) for i, mask in [SEAMS[x, y, s]] if raw[8 + i] & mask] == [0]
    assert len(leaves) == len(ffs) and set(filter(None, route.split(";")[1::3])) == leaves
    if name.startswith("snake"):
        assert tiles == TILES and len(ffs) == 132
        for i in range(132):
            cell = ffs[f"stage{i}"]
            assert int(cell["parameters"]["INIT"], 2) == (0xaaaa if i else 0x5555)
            assert cell["connections"]["I"][:1] == ffs[f"stage{(i - 1) % 132}"]["connections"]["Q"]
    elif name.startswith("old"):
        assert tiles == {(19, 12)} and len(ffs) == 8
    else:
        assert len(ffs) == int(name.split("-")[-1]) and len(tiles) > 1
    print(name, len(ffs), "registers on", len(tiles), "tiles")


def check_project(z, name):
    req = json.loads(z.read(name + "/request.json"))
    raw = z.read(name + "/fabric.bin")
    gated = "-gate" in name
    rate = 500_000 if name.startswith("old") else 6_000_000
    assert req["device"] == "AGRV2KQ32" and req["pin_clock_hz"] == rate
    assert req.get("pin_clock_enable") == (5 if gated else None)
    assert f"PASS at {rate / 1e6:.2f} MHz" in z.read(name + "/build.log").decode()
    check_image(raw, gated)
    digest = hashlib.sha256(raw).hexdigest()
    if name.startswith("cli"):
        log = (ROOT / ("run-" + name.split("-")[1] + ".log")).read_text()
        assert "0x20001020: 50494e43" in log and "external PIN21 clock" in log
        assert "Fabric built with placement seed 4" in (ROOT / (name + ".log")).read_text()
        req["seed_waves"] = [[4]]
    else:
        check_route(name, json.loads(z.read(name + "/routed.json"))["modules"]["top"], raw)
    if name.startswith("snake"):
        assert digest == PROFILE["all_tiles"]["gated_sha256" if gated else "plain_sha256"]
        assert "PASS: " + digest in (ROOT / ("gated-load.log" if gated else "ungated-load.log")).read_text()
    if name == "old-free":
        assert digest == PROFILE["cli_image_sha256"]
    if len(sys.argv) > 1:
        with tempfile.TemporaryDirectory() as tmp:
            for path in ("board.pcf", "top.v"):
                (Path(tmp) / path).write_bytes(z.read(name + "/" + path))
            req["directory"] = tmp
            request = Path(tmp) / "request.json"
            request.write_text(json.dumps(req))
            subprocess.run([sys.argv[1], "build", request], check=True)
            assert (Path(tmp) / "fabric.bin").read_bytes() == raw, name


with ZipFile(ROOT / "projects.zip") as archive:
    projects = sorted({f.split("/")[0] for f in archive.namelist()})
    assert len(projects) == 12
    for project in projects:
        check_project(archive, project)
assert "does not support the PIN21 external clock" in (ROOT / "legacy.log").read_text()
assert (ROOT / "package.log").read_text().count("Fabric built with placement seed") == 33


def capture(name, baud, count, rises=5, enabled=True):
    with (ROOT / "captures" / (name + ".csv")).open() as f:
        rows = csv.reader(f)
        assert next(rows) == ["Time [s]", "Channel 4"]
        samples = [(float(t), int(bit)) for t, bit in rows]
    assert samples[0][0] == 0 and samples[-1][1] == samples[-2][1]
    assert all(t < u and bit in (0, 1) for (t, bit), (u, _) in zip(samples, samples[1:]))
    assert all(a != b for (_, a), (_, b) in zip(samples, samples[1:-1]))
    expected, remainder = divmod(count * rises, 132)
    times = [t for t, _ in samples[1:-1]]
    assert remainder == 0 and len(times) == (expected if enabled else 0), name
    # One 100 ns sample plus UART rate quantization and oscillator tolerance.
    interval = 132 * 10 / (baud * rises)
    assert all(abs(b - a - interval) < 1.01e-7 + interval * 0.0005
               for a, b in zip(times, times[1:])), name
    return len(times)


patterns = {
    "idle": (115200, 0), "slow": (9600, 132), "mid": (115200, 528),
    "zero": (115200, 1320, 1), "fast": (1000000, 2640), "burst": (12000000, 52800),
    **{str(b): (b, 5280) for b in [2000000, 3000000, 6000000, 12000000]},
}
for mode in ("plain", "gated"):
    assert sum(capture(mode + "-" + k, *args) for k, args in patterns.items()) == 2935
    assert capture("cli-" + mode, *patterns["burst"]) == 2000
capture("gated-disabled", *patterns["fast"], enabled=False)
for blocked in ("gated-block", "cli-block"):
    capture(blocked, *patterns["burst"], enabled=False)
baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()
print("PASS: 12 builds, 25 captures, 9870 transitions, three blocked bursts, wbig12 restored")
