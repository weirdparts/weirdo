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



def crc_bytes(raw):
    crc = 0xffffffff
    for b in raw[:-4]:
        crc = ((crc << 8) ^ CRC[(crc >> 24) ^ b]) & 0xffffffff
    return (crc ^ 0xffffffff).to_bytes(4, "big")


def check_image(raw, ram=False, reverse=False, native=False):
    assert len(raw) == 99_944 and raw[:8] == bytes.fromhex("402000010000ffff")
    assert crc_bytes(raw) == raw[-4:]
    if ram:
        active = {s for s, (i, mask) in SEAMS.items() if raw[i] & mask}
        assert active == ({1, 6} if reverse else {0, 7}), active
    assert not raw[8 + 66170] & 0x10
    for i, mask in [(67214, 16), (67330, 16), (68489, 4)]:
        assert raw[8 + i] & mask, i
    for pin in ([5] if native else [5, 21]):
        with (DB / f"q32_pin{pin}_clock_entry.csv").open() as f:
            fields = list(csv.DictReader(f))
            assert len(fields) == (31 if pin == 5 else 81)
            for r in fields:
                assert bool(raw[8 + int(r["byte"])] & int(r["mask"])) == int(r["value"]), r


def check_route(top, raw, ram_design, reverse):
    cells = list(top["cells"].values())
    buffer, = [c for c in cells if c["type"] == "AG32_PIN_CLKBUF0"]
    clock = buffer["connections"]["CLK"]
    second = buffer["connections"]["SECOND"]
    assert len(second) == 1 and second != buffer["connections"]["I"]
    route, = {n["attributes"]["ROUTING"] for n in top["netnames"].values()
              if n["bits"] == second and "ROUTING" in n["attributes"]}
    path = ["X22Y3_InputMUX02", "X21Y3_BufMUX01", "X21Y3_RMUX19",
            "X21Y4_RMUX88", "X21Y4_OMUX14", "X22Y4_IOMUX02"]
    assert set(route.split(";")[1::3]) - {""} == {a + "." + b for a, b in zip(path, path[1:])}
    memories = [c for c in cells if c["type"] == "ALTA_BRAM9K"]
    assert len(memories) == int(ram_design)
    if ram_design:
        ram, = memories
        assert ram["attributes"]["NEXTPNR_BEL"] == "X13Y4_BRAM"
        assert ram["attributes"]["agrv2k_pin5_ram_input"] == ("0" if reverse else "1")
        pins = ram["connections"]
        assert not pins["WeA"] and len(pins["WeB"]) == 1
        assert len(pins["DataOutA"]) == len(pins["DataInB"]) == 18
        assert clock == pins["Clk0"] == pins["Clk1"]
    counts = [0, 0]
    for c in cells:
        if c["type"] != "GENERIC_SLICE" or not int(c["parameters"]["FF_USED"], 2):
            continue
        assert c["connections"]["CLK"] == clock
        a = c["attributes"]
        tile = a["NEXTPNR_BEL"].split("_")[0]
        bank = int(a.get("agrv2k_clock_domain") == "core")
        counts[bank] += 1
        assert {s for s, (i, m) in TILES[tile].items() if raw[i] & m} == {bank}
    assert counts == (([10, 34] if reverse else [34, 10]) if ram_design else [8, 3]), counts


def project(z, name):
    request = json.loads(z.read(name + "/request.json"))
    assert request["device"] == "AGRV2KQ32" and request["pin_clock_hz"] == 6_000_000
    assert not request.get("pin_clock_enable") and request["sysclk_mhz"] == 10
    ram = "regs" not in name
    reverse = name.startswith("reverse") or name == "cli-read"
    log = z.read(name + "/build.log")
    if ram:
        assert b"PASS at 10.00 MHz" in log
        assert (b"RAM Clk0 on PIN5" if reverse else b"RAM Clk1 on PIN5") in log
    else:
        assert b"PASS at 6.00 MHz" in log and b"independent PIN21 and PIN5" in log
    raw = z.read(name + "/fabric.bin")
    check_image(raw, ram, reverse)
    digest = hashlib.sha256(raw).hexdigest()
    load = z.read(name + "/load.log").decode()
    assert "0x20001020: 50494e43" in load
    if name.startswith("cli-"):
        build = (ROOT / (name + ".log")).read_text()
        seed = int(re.search(r"Fabric built with placement seed (\d+)", build)[1])
        request["seed_waves"] = [[seed]]
        image = build.split("Fabric image: ")[-1].strip()
        assert image.endswith("/fabric.bin") and image in load
        assert "Fabric configured with independent PIN21 and IO5 clocks" in load
        source = {"cli-read": "read", "cli-write": "probe", "cli-regs": "regs"}[name]
        assert (ROOT / f"project/fabric/{source}.v").read_bytes().strip() in z.read(name + "/top.v")
        assert b"set_io pin_clock2 PIN_5" in z.read(name + "/board.pcf")
    else:
        assert "PASS: " + digest in load and "000f0002" in load
        check_route(json.loads(z.read(name + "/routed.json"))["modules"]["top"], raw, ram, reverse)
        fixtures = {"good-dual": "dual-pin-write", "reverse-dual": "dual-pin-read",
                    "regs-dual": "dual-pin-registers"}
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
    if name.endswith("-write") or name == "reverse-patch-read":
        assert not times, name
    elif name.startswith("reverse") or name == "cli-read-read":
        assert len(times) == (2 if name.startswith("reversebad") else 130)
        if len(times) == 130:
            # Host-stepped IO5 has no fixed cadence. Look for the two marker
            # gaps and the longer pause between the two 512-word sweeps.
            assert sorted(sorted(range(129), key=intervals.__getitem__)[-3:]) == [63, 64, 128]
    elif "regs" in name:
        part = name.split("-")[-1]
        assert len(times) == {"fast": 2000, "slow": 64, "mixed": 2032, "concurrent": 2032}[part]
        if part in ("fast", "mixed"):
            fast = intervals if part == "fast" else intervals[16:2015]
            assert len(fast) == 1999 and all(abs(dt - 128 / 6_000_000) < 1.2e-7 for dt in fast)
    else:
        offsets = [647] if name in ("bad-dual-read", "good-patch-read") else [*range(7, 512, 8), 647]
        cycles = [frame * 1024 + off for frame in range(250) for off in offsets]
        if name == "good-both-read":
            cycles = cycles[1:]  # UART break released before the first write
        assert len(times) == len(cycles), (name, len(times))
        for t, a, b in zip(intervals, cycles, cycles[1:]):
            expected = (b - a) / 6_000_000
            assert abs(t - expected) < 1.01e-7 + expected * 0.0005, (name, t, expected)
    print(name, len(times), "transitions")


with ZipFile(ROOT / "projects.zip") as archive:
    for name in ("native-1", "native-666"):
        assert b"Total 0 fatals, 0 errors," in archive.read(name + "/batch.log")
        check_image(archive.read(name + "/raw.bin"), native=True)
    for name in ("good-dual", "bad-dual", "reverse-dual", "reversebad-dual", "regs-dual",
                 "cli-write", "cli-read", "cli-regs"):
        project(archive, name)
        for part in (["fast", "slow", "mixed"] if "regs" in name else ["write", "read"]):
            capture(name + "-" + part)
    for prefix in ("good", "reverse"):
        raw = bytearray(archive.read(prefix + "-dual/fabric.bin"))
        for variant in ("both", "patch"):
            name = prefix + "-" + variant
            if variant == "patch":
                for byte in (67214, 67330):
                    raw[8 + byte] &= ~16
                raw[-4:] = crc_bytes(raw)
            assert "PASS: " + hashlib.sha256(raw).hexdigest() in archive.read(name + "/load.log").decode()
            capture(name + "-read")
            if name != "reverse-patch":
                capture(name + "-write")
    capture("good-both-repeat")
    capture("regs-concurrent")

with ZipFile(ROOT / "refusals.zip") as z:
    for case, reason in {
        "write-address": "asynchronous data crossing", "read-address": "asynchronous data crossing",
        "write-data": "asynchronous data crossing", "cross-register": "asynchronous data crossing",
        "logic-cross": "asynchronous data crossing", "wrong-site": "require X13Y4_BRAM",
        "frequency": "10 MHz system clock", "missing-pin": "requires Q32 PIN21",
        "clock-as-data": "clock used as data", "wrong-pad": "wrong physical pad",
        "gate": "both an enable and a clock", "fanout": "unqualified fanout",
        "third-clock": "only two clocks",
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
                        assert (Path(tmp) / "fabric.bin").read_bytes() == later.read("good-3/fabric.bin")
                    continue
                assert r.returncode and not (Path(tmp) / "fabric.bin").exists()
                assert reason in (Path(tmp) / "seed-1/build.log").read_text(), case
baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()
report = (ROOT / "package.log").read_text()
assert report.count("Fabric built with placement seed ") == 43 and "PASS:" in report
profile = json.loads((DB / "qualification/q32_pin21_clock_buffer0.json").read_text())["second_clock"]
assert profile["pin"] == 5 and profile["buffer"] == 1 and profile["pin5_maximum_hz"] is None
print("PASS: two external clocks, both RAM directions, 13 historical refusal cases and wbig12 restore")
