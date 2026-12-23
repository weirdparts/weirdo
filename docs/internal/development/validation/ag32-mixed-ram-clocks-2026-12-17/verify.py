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

DIRECT = ["sys-12", "sys-1234", "gate-2143", "dual-1234", "bad0-1234", "bad1-1234",
          "sys-1324", "sys-1423", "sys-1243", "sys-2134", "sys-3142", "fan-123",
          "fold-123", "fan-3214", "fold-4123-1"]
CLI = ["clisys-1234", "cligate-2143"]
FIXTURES = {name: "mixed-" + name for name in ("sys-12", "sys-1234", "gate-2143", "dual-1234", "fan-123", "fold-123")}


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


def observe(name, mode):
    count, gaps = capture(name)
    if mode == "dual":
        assert capture(name + "-fill")[0] == capture(name + "-copy")[0] == 0
        assert count == 65 and gaps[-1] == max(gaps)
    else:
        quiet = ["-before"]
        if mode == "gate":
            quiet.append("-blocked")
        if mode.startswith("bad"):
            quiet.append("")
        for suffix in quiet:
            n, intervals = capture(name + suffix) if suffix else (count, gaps)
            assert n > 10000 and all(abs(d - 1024) <= 1 for d in intervals), name
        if not mode.startswith("bad"):
            pattern = [8] * 63 + [136, 384]
            start = 64 - next(i for i, n in enumerate(gaps) if n > 300)
            assert count > 650000
            assert all(abs(n - pattern[(i + start) % 65]) <= 1 for i, n in enumerate(gaps)), name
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


def check_route(top, raw, rows, mode, forward):
    cells = list(top["cells"].values())
    rams = [c for c in cells if c["type"] == "ALTA_BRAM9K"]
    assert sorted(c["attributes"]["NEXTPNR_BEL"] for c in rams) == [
        f"X13Y{y}_BRAM" for y in sorted(rows)]
    clock = top["cells"]["clock_buffer"]["connections"]["CLK"]
    assert len(clock) == 1
    dual = mode == "dual"
    key = "agrv2k_pin5_ram_input" if dual else "agrv2k_system_ram_input"
    tag = "".join(f",X13Y{y}_BRAM={int(y in forward)}" for y in sorted(rows))
    for ram in rams:
        attrs = ram["attributes"]
        y = attrs["NEXTPNR_BEL"][4]
        assert attrs[key] == str(int(y in forward))
        assert attrs["agrv2k_split_registers"].endswith(tag)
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
            alt = c["attributes"].get("agrv2k_clock_domain") == "core"
            expected = (1 if dual else 5) if alt else 0
            assert {s for s, (i, mask) in TILES[tile].items() if raw[i] & mask} == {expected}


def project(z, name):
    mode, rows, *_ = name.removeprefix("cli").split("-")
    forward = rows[:1] if mode == "fan" else rows[:-1] if mode == "fold" else rows[::2]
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
    assert sorted(re.findall(r'BEL="X13Y(\d)_BRAM"', source)) == sorted(rows)
    assert sorted(re.findall(r'BEL="X13Y(\d)_BRAM" \*\) reg \[17:0\] forward', source)) == sorted(forward)
    alternate = 1 if mode == "dual" else 5
    for y in rows:
        bank = TILES[f"X13Y{y}"]
        expected = {0, alternate + 6} if y in forward else {alternate, 6}
        assert {s for s, (j, m) in bank.items() if raw[j] & m} == expected
    if mode not in ("fan", "fold"):
        for i in range(len(forward)):
            mask = (0x11265 ^ 0x1428a, 0x37c5b ^ 0x2f367)[i] ^ int(mode == f"bad{i}")
            assert re.search(rf"expected{i} <= pattern\(.*\) \^ 18'h{mask:05x};", source)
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
        check_route(json.loads(z.read(name + "/routed.json"))["modules"]["top"], raw, rows, mode, forward)
        if name in FIXTURES:
            fixture = CRATE / "tests/fixtures/fabric" / FIXTURES[name]
            assert (fixture / "fabric.sha256").read_text().strip() == digest
            assert (fixture / "top.v").read_text() == source
    observe(name, mode)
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
            "duplicate": "duplicate physical array", "same-source": "different source on each port",
            "write-address": "asynchronous data crossing", "write-data": "asynchronous data crossing",
            "read-address": "asynchronous data crossing", "write-enable": "asynchronous data crossing",
        }.items():
            assert reason in z.read(case + "/build.log").decode(), case
            replay(z, case, reason=reason)
    report = (ROOT / "package.log").read_text()
    assert report.count("Fabric built with placement seed ") == 63 and "PASS:" in report
    baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
    assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()
    print("PASS: 17 images, 6 refusals, 63 archive builds and wbig12 recovery")
