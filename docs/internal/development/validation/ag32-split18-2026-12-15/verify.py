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
    TILES = {}
    for row in csv.DictReader(f):
        if row["mux"] == "CFG_SEAMMUX" and int(row["sel"]) < 12:
            tile = "X" + row["x"] + "Y" + row["y"]
            TILES.setdefault(tile, {})[int(row["sel"])] = 8 + int(row["byte"]), int(row["mask"])
SEAMS = TILES["X13Y4"]
assert len(SEAMS) == 12 and len(set(SEAMS.values())) == 12
CRC = []
for n in range(256):
    c = n << 24
    for _ in range(8):
        c = ((c << 1) ^ (0x04c11db7 if c >> 31 else 0)) & 0xffffffff
    CRC.append(c)


def check_image(raw, gated, reverse):
    assert len(raw) == 99_944 and raw[:8] == bytes.fromhex("402000010000ffff")
    crc = 0xffffffff
    for b in raw[:-4]:
        crc = ((crc << 8) ^ CRC[(crc >> 24) ^ b]) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(raw[-4:], "big")
    assert {s for s, (i, mask) in SEAMS.items() if raw[i] & mask} == ({5, 6} if reverse else {0, 11})
    assert bool(raw[8 + 66170] & 0x10) == gated
    for table in ["q32_pin21_clock_entry"] + (["q32_pin5_clock_enable"] if gated else []):
        with (DB / (table + ".csv")).open() as f:
            for r in csv.DictReader(f):
                assert bool(raw[8 + int(r["byte"])] & int(r["mask"])) == int(r["value"]), r


def check_route(top, raw, reverse):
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
    counts = [0, 0]
    assert ram["attributes"]["agrv2k_system_ram_input"] == ("0" if reverse else "1")
    for c in cells:
        if c["type"] != "GENERIC_SLICE" or not int(c["parameters"]["FF_USED"], 2):
            continue
        a = c["attributes"]
        tile = a["NEXTPNR_BEL"].split("_")[0]
        system = a.get("agrv2k_clock_domain") == "core"
        counts[system] += 1
        assert {s for s, (i, m) in TILES[tile].items() if raw[i] & m} == {5 if system else 0}
    assert counts == ([10, 34] if reverse else [34, 10])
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
    log = z.read(name + "/build.log")
    assert b"PASS at 10.00 MHz" in log and b"split18: RAM Clk" in log
    reverse = name.startswith("reverse")
    raw = z.read(name + "/fabric.bin")
    check_image(raw, gated, reverse)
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
        load = z.read(name + "/load.log").decode()
        assert "PASS: " + digest in load and "0x20001020: 50494e43" in load
        status = re.search(r"0x20001000: 41473332 40200001 40801125 [0-9a-f]+ 000f0002 ([0-9a-f]+)", load)
        assert status and int(status[1], 16) & 3 == 2
        if name.startswith("good-"):
            before = (ROOT / (name + "-before.log")).read_text()
            assert before.count("place&route (") == (17 if gated else 18)
            assert log.count(b"place&route (") == (1 if gated else 2)
        check_route(json.loads(z.read(name + "/routed.json"))["modules"]["top"], raw, reverse)
        fixtures = {"good-free": "pin-split18", "good-gate": "gate-split18",
                    "reverse-free": "pin-reverse-split18", "reverse-gate": "gate-reverse-split18"}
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


def capture(name):
    with gzip.open(ROOT / "captures" / (name + ".csv.gz"), "rt") as f:
        reader = csv.reader(f)
        assert next(reader) == ["Time [s]", "Channel 4"]
        rows = [(float(t), int(v)) for t, v in reader]
    assert rows[0][0] == 0 and rows[-1][1] == rows[-2][1]
    assert all(t < u and b in (0, 1) for (t, b), (u, _) in zip(rows, rows[1:]))
    assert all(a != b for (_, a), (_, b) in zip(rows, rows[1:-1]))
    times = [t for t, _ in rows[1:-1]]
    intervals = [b - a for a, b in zip(times, times[1:])]
    if name.startswith("reverse"):
        # The system reader is already running when capture starts. Align
        # using its long gap and check every interval, including partial frames.
        ticks = [round(t * 10_000_000) for t in intervals]
        assert all(abs(t - n / 10_000_000) < 2.1e-8 + t * 0.0002 for t, n in zip(intervals, ticks))
        if name.endswith(("-before", "-blocked")):
            assert 1600 < len(times) < 2000
            # Releasing UART break can write the first word on an ungated pin.
            if name == "reverse-free-before":
                assert set(ticks) <= {1023, 384, 647}
            else:
                assert set(ticks) == {1024}
        else:
            pattern = [8] * 63 + [136, 384]
            assert len(times) >= 1600 * 65
            start = 64 - ticks.index(384)
            assert all(n == pattern[(start + i) % 65] for i, n in enumerate(ticks))
    elif name.endswith("-blocked"):
        assert not times
    else:
        offsets = [647] if name in ("bad-free", "redirected") else [*range(7, 512, 8), 647]
        cycles = [frame * 1024 + off for frame in range(250) for off in offsets]
        assert len(times) == len(cycles), (name, len(times))
        for t, a, b in zip(intervals, cycles, cycles[1:]):
            expected = (b - a) / 6_000_000
            assert abs(t - expected) < 1.01e-7 + expected * 0.0005, (name, t, expected)
    print(name, len(times), "transitions")


def redirected(raw):
    # Redirect only the memory writer. Its address, data and write-enable
    # registers keep clocking from the PLL while PIN21 is stopped.
    data = bytearray(raw)
    for sel in (6, 11):
        i, mask = SEAMS[sel]
        data[i] ^= mask
    crc = 0xffffffff
    for b in data[:-4]:
        crc = ((crc << 8) ^ CRC[(crc >> 24) ^ b]) & 0xffffffff
    data[-4:] = (crc ^ 0xffffffff).to_bytes(4, "big")
    load = (ROOT / "redirected.log").read_text()
    assert "PASS: " + hashlib.sha256(data).hexdigest() in load
    assert "0x20001020: 50494e43" in load and "000f0002" in load


with ZipFile(ROOT / "projects.zip") as archive:
    for name in ["good-free", "good-gate", "bad-free", "reverse-free", "reverse-gate", "cli-free", "cli-gate"]:
        project(archive, name)
        capture(name)
        if name.endswith("-gate"):
            capture(name + "-blocked")
        if name.startswith("reverse"):
            capture(name + "-before")
    redirected(archive.read("good-free/fabric.bin"))
    capture("redirected")

with ZipFile(ROOT / "refusals.zip") as z:
    for case, reason in {
        "write-address": "asynchronous data crossing", "read-address": "asynchronous data crossing",
        "write-data": "asynchronous data crossing", "cross-register": "asynchronous data crossing",
        "gate-as-data": "clock used as data", "wrong-site": "require X13Y4_BRAM",
        "frequency": "10 MHz system clock", "missing-pin": "requires Q32 PIN21",
        "common": "missing MCU_BUS_CLOCK",
    }.items():
        assert reason in z.read(case + "/build.log").decode()
        if len(sys.argv) > 1:
            with tempfile.TemporaryDirectory() as tmp:
                for source in ("board.pcf", "top.v"):
                    (Path(tmp) / source).write_bytes(z.read(case + "/" + source))
                request = json.loads(z.read(case + "/request.json"))
                request["directory"] = tmp
                path = Path(tmp) / "request.json"
                path.write_text(json.dumps(request))
                r = subprocess.run([sys.argv[1], "build", path], capture_output=True)
                # This archived Y3 refusal became a positive hardware case on December 17.
                if case == "wrong-site" and "X13Y3_BRAM" in json.loads(
                    subprocess.check_output([sys.argv[1], "--capabilities"])
                )["pin_clock"].get("external_ram_sites", []):
                    with ZipFile(ROOT.parent / "ag32-external-ram-sites-2026-12-17/projects.zip") as later:
                        assert r.returncode == 0
                        assert (Path(tmp) / "fabric.bin").read_bytes() == later.read("sys-3/fabric.bin")
                    continue
                assert r.returncode and not (Path(tmp) / "fabric.bin").exists()
                assert reason in (Path(tmp) / "seed-1/build.log").read_text(), case
baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()
report = (ROOT / "final-package.log").read_text()
assert report.count("Fabric built with placement seed ") == 40 and "PASS:" in report
profile = json.loads((DB / "qualification/q32_pin21_clock_buffer0.json").read_text())["split18"]
assert profile["system_hz"] == 10_000_000 and profile["maximum_input_hz"] == 6_000_000
assert profile["system_ports"] == ["A", "B"] and profile["collision"] == "unspecified"
print("PASS: both clock orders, IO5 controls, nine historical refusal cases and wbig12 restore")
