"""Check the raw D4 traces and optionally rebuild the CLI images."""
from pathlib import Path
from zipfile import ZipFile
import csv
import gzip
import hashlib
import json
import re
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
if not __debug__:
    sys.exit("Run with assertions enabled")


def capture(name):
    # Reconstruct every CSV line from 4 ns sample deltas. The last row
    # repeats the level at capture end, so it is not an edge.
    raw = gzip.decompress((ROOT / "captures" / (name + ".bin.gz")).read_bytes())
    initial = raw[32]
    assert initial in (0, 1)
    digest = hashlib.sha256(f"Time [s],Channel 4\n0.000000000,{initial}\n".encode())
    deltas = [4 * n for n, in struct.iter_unpack("<I", raw[33:])]
    t = 0
    for i, n in enumerate(deltas, 1):
        assert n > 0
        t += n
        level = initial ^ (min(i, len(deltas) - 1) % 2)
        digest.update(f"{t // 10**9}.{t % 10**9:09d},{level}\n".encode())
    assert digest.digest() == raw[:32], name
    return deltas[1:-1]


def check_edges(name):
    gaps = capture(name)
    bursts = [[]]
    for gap in gaps:
        if gap > 10_000_000:
            bursts.append([])
        else:
            bursts[-1].append(gap)
    counts = [len(part) + 1 for part in bursts]
    print(name, counts, flush=True)
    if name in ("matched", "registered", "direct"):
        if name == "direct":
            assert counts == [65536, 1, 102400]
            assert min(bursts[0]) >= 164
            assert sum(d in (164, 168) for d in bursts[0]) > 65000
        else:
            assert counts == [102400]
        assert all(d in (164, 168) for d in bursts[-1])
        return
    if name == "split":
        pattern = [8] * 63 + [136, 384]
    elif name == "negative":
        pattern = [1024]
    else:
        pattern = [448] + [8] * 63 + [72]
    if name == "bank":
        # The final matching word of the first 64 frames appears on
        # releasing break, before the UART starts its next 100 frames.
        assert counts == [4159, 1, 6500]
        bursts.pop(1)
    else:
        assert counts == [frames * len(pattern) for frames in [64, 100]]
    for source, burst in enumerate(bursts):
        # Tigard bit-bang data may stall between packets. Extra time is
        # allowed only for the IO5 burst. The UART burst has no such gaps.
        extended = 0
        for i, gap in enumerate(burst):
            clocks = pattern[i % len(pattern)]
            extra = gap - clocks * 1000 / 6
            assert extra >= -8, (name, source, i, gap)
            if extra > 8:
                assert source == 0, (name, source, i, gap)
                extended += 1
        assert extended <= 128


def check_image(data):
    assert len(data) == 99944 and data[:8] == bytes.fromhex("402000010000ffff")
    crc = 0xffffffff
    for b in data[:-4]:
        crc ^= b << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04c11db7 if crc >> 31 else 0)) & 0xffffffff
    assert data[-4:] == (crc ^ 0xffffffff).to_bytes(4, "big")


def compare_routes(raw):
    # Supra used a different PIN21 route for the gated example. Compare
    # each of our two owned input paths to its own native route witness.
    db = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
    seen = set()
    for table, count, witness in [
        ("q32_pin21_clock_entry", 81, "ag32-clock-buffers-2026-12-09/buffer0/buffer0-raw.bin"),
        ("q32_pin5_clock_enable", 31, "ag32-pin-gate-2026-12-10/gate5-mode0-native-raw.bin"),
    ]:
        reference = (ROOT.parent / witness).read_bytes()
        with (db / (table + ".csv")).open() as src:
            rows = list(csv.DictReader(src))
        assert len(rows) == count
        for row in rows:
            byte, mask = 8 + int(row["byte"]), int(row["mask"])
            assert (byte, mask) not in seen and mask.bit_count() == 1
            seen.add((byte, mask))
            assert raw[byte] & mask == reference[byte] & mask == int(row["value"]) * mask


def replay(z, name, reason=None):
    def read(path):
        return z.read(name + "/" + path)

    req = json.loads(read("request.json"))
    if reason:
        assert reason in read("result.log").decode()
    else:
        raw = read("fabric.bin")
        check_image(raw)
        compare_routes(raw)
        assert req["device"] == "AGRV2KQ32" and req["pin_clock_hz"] == 6000000
        assert req["pin_clock_enable"] == 5 and "pin_clock2_hz" not in req
        assert read("board.pcf").decode().splitlines() == [
            "set_io pin_clock PIN_21", "set_io pin_clock_enable PIN_5", "set_io probe_result PIN_14"]
        mode = req.get("pin_clock_enable_mode", "registered")
        registered = name in ("matched", "registered")
        assert mode == ("registered" if registered else "combinational")
        assert bool(raw[66178] & 0x10) == registered
        assert f"PIN5 enable mode = {mode}" in read("build.log").decode()
        assert b", 0 unmapped" in read("build.log")
        assert b"0x20001020: 50494e43" in read("load.log")
        if name != "matched":
            assert read("top.v").startswith(read("probe.v").rstrip())
            assert (b'enable_mode = "combinational"' in read("weird.toml")) == (not registered)
            seed = int(re.search(rb"Fabric built with placement seed (\d+)", read("cli.log"))[1])
            assert any(seed in wave for wave in req["seed_waves"])
            req["seed_waves"] = [[seed]]
        check_edges(name)
    if len(sys.argv) < 2:
        return
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        for f in ("top.v", "board.pcf"):
            (out / f).write_bytes(read(f))
        req["directory"] = tmp
        path = out / "request.json"
        path.write_text(json.dumps(req))
        process = subprocess.run([sys.argv[1], "build", path], capture_output=True, timeout=240)
        image = out / "fabric.bin"
        if reason:
            assert process.returncode and not image.exists() and reason in process.stderr.decode()
        else:
            assert not process.returncode and image.read_bytes() == raw, name


if __name__ == "__main__":
    for f, digest in json.loads((ROOT / "manifest.json").read_text()).items():
        assert hashlib.sha256((ROOT / f).read_bytes()).hexdigest() == digest, f
    with ZipFile(ROOT / "projects.zip") as z:
        for name in ("matched", "direct", "registered", "bank", "split", "negative"):
            replay(z, name)
        assert z.read("direct/top.v") == z.read("matched/top.v") == z.read("registered/top.v")
        assert z.read("negative/probe.v") == z.read("bank/probe.v").replace(
            b"expected2 <= data2 ^ 18'h00000", b"expected2 <= data2 ^ 18'h00001")
        original = bytearray(z.read("matched/fabric.bin"))
        original[66178] &= ~0x10
        assert original[:-4] == z.read("direct/fabric.bin")[:-4]
        for case, reason in [("unknown", "registered or combinational"),
                             ("type", "must be a string"),
                             ("missing", "requires pin_clock_enable"), ("dual", "no gate")]:
            replay(z, "reject-" + case, reason)
        assert b"lacks combinational IO5 gating" in z.read("cli-errors/old.log")
        assert b"unknown variant" in z.read("cli-errors/unknown.log")
        assert b"enable_mode requires enable" in z.read("cli-errors/missing.log")
        assert b"Fabric built with placement seed" in z.read("cli-errors/oldregistered.log")
    baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
    assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()
    log = (ROOT / "package.log").read_text()
    assert log.count("Fabric built with placement seed ") == 67 and "PASS: registered and combinational" in log
    print("PASS: six images, seven refusals, 67 archive builds and wbig12 recovery")
