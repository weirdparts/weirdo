"""Check the Diretta observations offline, optionally replay with an extracted ag32-fabric."""
import csv
import gzip
import hashlib
import json
import re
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
for file, digest in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / file).read_bytes()).hexdigest() == digest, file

with (DB / "pips_full.csv").open() as f:
    SEAMS = {int(r["sel"]): (8 + int(r["byte"]), int(r["mask"])) for r in csv.DictReader(f)
             if (r["x"], r["y"], r["mux"]) == ("13", "4", "CFG_SEAMMUX") and int(r["sel"]) < 12}
assert len(SEAMS) == 12 and len(set(SEAMS.values())) == 12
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
    assert {s for s, (i, mask) in SEAMS.items() if raw[i] & mask} == {0, 6}
    assert bool(raw[8 + 66170] & 0x10) == gated
    for table in ["q32_pin21_clock_entry"] + (["q32_pin5_clock_enable"] if gated else []):
        with (DB / (table + ".csv")).open() as f:
            for r in csv.DictReader(f):
                assert bool(raw[8 + int(r["byte"])] & int(r["mask"])) == int(r["value"]), r


def check_route(top):
    cells = list(top["cells"].values())
    ram, = [c for c in cells if c["type"] == "ALTA_BRAM9K"]
    assert ram["attributes"]["NEXTPNR_BEL"] == "X13Y4_BRAM"
    assert ram["parameters"] == dict(PORTA_WIDTH="00000", PORTB_WIDTH="00000", CLKMODE="00",
                                     PORTB_CLKIN_EN="1", PORTB_CLKOUT_EN="1")
    pins = ram["connections"]
    assert not pins["WeA"] and len(pins["WeB"]) == 1
    assert len(pins["DataOutA"]) == len(pins["DataInB"]) == 18
    buffer, = [c for c in cells if c["type"] == "AG32_PIN_CLKBUF0"]
    clock = buffer["connections"]["CLK"]
    assert clock == pins["Clk0"] == pins["Clk1"]
    assert all(c["connections"]["CLK"] == clock for c in cells
               if c["type"] == "GENERIC_SLICE" and int(c["parameters"]["FF_USED"], 2))
    route, = {n["attributes"]["ROUTING"] for n in top["netnames"].values()
              if n["bits"] == clock and "ROUTING" in n["attributes"]}
    # This is the logical tree. The two physical selector banks are checked above.
    assert {"GCLK0.X13Y0_BufMUX05", "X13Y0_BufMUX05.X13Y4_SeamMUX01",
            "X13Y4_SeamMUX01.X13Y4_TileClkMUX01"} <= set(route.split(";")[1::3])


def project(z, name):
    request = json.loads(z.read(name + "/request.json"))
    gated = name.endswith("-gate")
    assert request["device"] == "AGRV2KQ32" and request["pin_clock_hz"] == 6_000_000
    assert request.get("pin_clock_enable") == (5 if gated else None)
    assert b"PASS at 6.00 MHz" in z.read(name + "/build.log")
    raw = z.read(name + "/fabric.bin")
    check_image(raw, gated)
    digest = hashlib.sha256(raw).hexdigest()
    if name.startswith("cli-"):
        seed = int(re.search(r"Fabric built with placement seed (\d+)", (ROOT / (name + ".log")).read_text())[1])
        request["seed_waves"] = [[seed]]
        log = (ROOT / name.replace("cli-", "run-")).with_suffix(".log").read_text()
        assert "0x20001020: 50494e43" in log and "external PIN21 clock" in log
        image = (ROOT / (name + ".log")).read_text().split("Fabric image: ")[-1].strip()
        assert image.endswith("/fabric.bin") and image in log
        assert (ROOT / "project/fabric/probe.v").read_bytes().strip() in z.read(name + "/top.v")
    else:
        assert "PASS: " + digest in z.read(name + "/load.log").decode()
        check_route(json.loads(z.read(name + "/routed.json"))["modules"]["top"])
        fixtures = {"good-free": "pin-sdp18", "collision-gate": "gate-sdp18", "always-free": "pin-always18"}
        if name in fixtures:
            fixture = fixtures[name]
            assert digest == (CRATE / "tests/fixtures/fabric" / fixture / "fabric.sha256").read_text().strip()
    if len(sys.argv) > 1:
        with tempfile.TemporaryDirectory() as tmp:
            for source in ("board.pcf", "top.v"):
                (Path(tmp) / source).write_bytes(z.read(name + "/" + source))
            request["directory"] = tmp
            path = Path(tmp) / "request.json"
            path.write_text(json.dumps(request))
            subprocess.run([sys.argv[1], "build", path], check=True)
            assert (Path(tmp) / "fabric.bin").read_bytes() == raw, name
    print(name, digest[:12])


def capture(name, frames, rate=6_000_000):
    with gzip.open(ROOT / "captures" / (name + ".csv.gz"), "rt") as f:
        reader = csv.reader(f)
        assert next(reader) == ["Time [s]", "Channel 4"]
        rows = [(float(t), int(v)) for t, v in reader]
    assert rows[0][0] == 0 and rows[-1][1] == rows[-2][1]
    assert all(t < u and b in (0, 1) for (t, b), (u, _) in zip(rows, rows[1:]))
    assert all(a != b for (_, a), (_, b) in zip(rows, rows[1:-1]))
    times = [t for t, _ in rows[1:-1]]
    # The 8 marker increments give one edge. Each group of eight matching
    # words in the read half of a frame gives one more. Pipeline delay cancels.
    offsets = [71] if name.startswith("bad") else [71, *range(519, 1024, 8)]
    cycles = [frame * 1024 + off for frame in range(frames) for off in offsets]
    assert len(times) == len(cycles), (name, len(times), len(cycles))
    for i in range(1, len(times)):
        expected = (cycles[i] - cycles[i - 1]) / rate
        assert abs(times[i] - times[i - 1] - expected) < 1.01e-7 + expected * 0.0005, (name, i)
    return len(times)


with ZipFile(ROOT / "projects.zip") as archive:
    projects = sorted({f.split("/")[0] for f in archive.namelist()})
    assert set(projects) == {f"{case}-{mode}" for mode in ("free", "gate")
                             for case in ("good", "collision", "always", "bad", "cli", "reverse")}
    for name in projects:
        project(archive, name)
total = 0
for name in projects:
    total += capture(name, 25 if name == "good-free" else 250)
    if name.endswith("-gate"):
        capture(name + "-blocked", 0)
total += capture("good-free-long", 250)
total += capture("good-free-slow", 5, 57600)
baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()
assert total == 164950
for log, expected in (("package.log", 35), ("final-package.log", 36)):
    report = (ROOT / log).read_text()
    assert report.count("Fabric built with placement seed ") == expected and "PASS:" in report
assert len(list((ROOT / "captures").glob("*.csv.gz"))) == 20
profile = json.loads((DB / "qualification/q32_pin21_clock_buffer0.json").read_text())["sdp18"]
assert profile["site"] == "X13Y4_BRAM" and profile["common_clock"] and profile["buffer"] == 0
assert profile["maximum_input_hz"] == 6_000_000 and profile["collision"] == "read-first"
assert "DataOutA[12]" in (ROOT / "placement-before.log").read_text()
assert "none of them is free for an identity bridge" in (ROOT / "placement-before.log").read_text()
assert "X14Y4_SLICE0.I[1]" in (ROOT / "placement-after.log").read_text()
print(len(projects), "images,", total, "transitions, wbig12 restored")


def check_refusals():
    diagnostics = {
        "wrong-site": "require X13Y4_BRAM",
        "implicit-site": "agm_constrained_memories",
        "masked": "no valid mapping found for memory",
        "other-clock": "more than one whole-device clock owner",
    }
    with ZipFile(ROOT / "refusals.zip") as z:
        for case, diagnostic in diagnostics.items():
            prefix = "reject-" + case + "/"
            assert diagnostic in z.read(prefix + "build.log").decode()
            if len(sys.argv) == 1:
                continue
            with tempfile.TemporaryDirectory() as tmp:
                for f in ("board.pcf", "top.v"):
                    (Path(tmp) / f).write_bytes(z.read(prefix + f))
                request = json.loads(z.read(prefix + "request.json"))
                request["directory"] = tmp
                path = Path(tmp) / "request.json"
                path.write_text(json.dumps(request))
                result = subprocess.run([sys.argv[1], "build", path], capture_output=True)
                # This archived Y3 refusal became a positive hardware case on December 17.
                if case == "wrong-site" and "X13Y3_BRAM" in json.loads(
                    subprocess.check_output([sys.argv[1], "--capabilities"])
                )["pin_clock"].get("external_ram_sites", []):
                    with ZipFile(ROOT.parent / "ag32-external-ram-sites-2026-12-17/projects.zip") as later:
                        assert result.returncode == 0
                        assert (Path(tmp) / "fabric.bin").read_bytes() == later.read("common-3/fabric.bin")
                    continue
                assert result.returncode != 0 and not (Path(tmp) / "fabric.bin").exists(), case
                assert diagnostic in (Path(tmp) / "seed-1/build.log").read_text(), case


check_refusals()
print("Verified four historical refusal cases")
