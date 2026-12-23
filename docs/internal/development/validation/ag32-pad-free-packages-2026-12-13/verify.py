"""Check the retained larger-package fabric images and the separate Diretta SRAM runs."""
import csv
import gzip
import hashlib
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CHIPDB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"


def image(path):
    data = gzip.decompress(path.read_bytes())
    assert len(data) == 99_944 and data[:8] == bytes.fromhex("402000010000ffff"), path
    crc = 0xffffffff
    for byte in data[:-4]:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04c11db7 if crc >> 31 else 0)) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(data[-4:], "big"), path
    return data


def check_rounds(path):
    rounds = path.read_text().splitlines()
    assert len(rounds) == 10, path
    for index, line in enumerate(rounds, 1):
        tag, seq, steps, observed, expected, errors = line.split()
        assert tag == "round" and int(seq, 16) == index and int(steps, 16) == 1000
        assert observed == expected and int(errors, 16) == 0, (path, line)
    return rounds


for name, digest in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / name).read_bytes()).hexdigest() == digest, name

with (CHIPDB / "pips_io.csv").open() as stream:
    fields = {(row["x"], row["y"], row["mux"], row["sel"]):
              (8 + int(row["byte"]), int(row["mask"])) for row in csv.DictReader(stream)}
assert len(set(fields.values())) == len(fields) == 9506

for package in ("L64", "L100"):
    shared = image(ROOT / "supra" / f"{package}-shared/image.bin.gz")
    outputs = {}
    for build, reference in (("xor", "xor"), ("select", "select"), ("counter", "shared"),
                             ("split", "hse"), ("empty-pcf", "shared")):
        case = ROOT / "source" / f"{package}-{build}"
        vendor = ROOT / "supra" / f"{package}-{reference}"
        emitted = image(case / "fabric.bin.gz")
        outputs[build] = emitted
        wanted = image(vendor / "image.bin.gz")
        assert emitted[8:121] == wanted[8:121], case
        assert all((emitted[byte] ^ wanted[byte]) & mask == 0 for byte, mask in fields.values()), case
        assert emitted[8:121] == shared[8:121], case
        delta = {key for key, (byte, mask) in fields.items() if (emitted[byte] ^ shared[byte]) & mask}
        expected = set()
        if build in ("xor", "select"):
            expected.add(("22", "4", "CFG_IOMUX11", "9"))
        if build == "split":
            expected.add(("22", "4", "CFG_IOMUX3", "9"))
        assert delta == expected, (case, delta)
        for byte, mask in ((67214, 0x10), (68489, 0x04)):
            assert bool(emitted[byte + 8] & mask) == (build == "split"), case
        diagnostics = (vendor / "batch.log").read_text()
        errors = 2 if reference in ("xor", "select") else 0
        assert f"Total 0 fatals, {errors} errors," in diagnostics, vendor
    assert outputs["counter"] == outputs["empty-pcf"]
    assert len(set(outputs.values())) == 4
    for case, message in {"external": "external port", "primitive": "package I/O cell",
                          "pcf": "PCF assigns package pins", "pullup": "pad-free",
                          "usb": "pad-free", "pin-clock": "pin_clock_hz requires Q32"}.items():
        refused = ROOT / "source" / f"{package}-{case}"
        assert message in (refused / "result.log").read_text(), refused
        assert not (refused / "fabric.bin.gz").exists(), refused

# Only the pin assignment varies. Inspect the final routed pad, since the
# batch tool writes a bitstream even when it substitutes an unassigned pin.
with (CHIPDB / "bondmap_L100.csv").open() as stream:
    pads = {row["pin"]: tuple(int(row[axis]) for axis in "xyz") for row in csv.DictReader(stream)}
assert "PIN_73" not in pads
common_rtl = (ROOT / "pin73/input-control/top.v").read_bytes()
for direction in ("input", "output"):
    variable, fixed = ("a", "q") if direction == "input" else ("q", "a")
    for trial, pin in (("control", "PIN_72"), ("73", "PIN_73")):
        d = ROOT / "pin73" / f"{direction}-{trial}"
        assert (d / "top.v").read_bytes() == common_rtl
        assignments = {line.split()[3]: line.split()[1] for line in (d / "pads.asf").read_text().splitlines()}
        assert assignments == {variable: pin, fixed: "PIN_76"}
        log = (d / "batch.log").read_text()
        assert ("Unrecognized IO pin PIN_73." in log) == (trial == "73")
        if trial == "73":
            assert f"IO {variable} is not assigned, placed at pin PIN_77." in log
        routed = gzip.decompress((d / "top_routed.v.gz").read_bytes()).decode()
        cells = {}
        for name, block in re.findall(r"^alta_rio (\w+)\((.*?)\);", routed, re.M | re.S):
            port = re.search(r"\.padio\((\w+)\)", block)[1]
            cells[port] = tuple(int(re.search(rf"defparam {name}\.coord_{axis} = (\d+);", routed)[1])
                                for axis in "xyz")
        assert cells == {fixed: pads["PIN_76"], variable: pads["PIN_77" if trial == "73" else pin]}, d

diretta = ROOT / "diretta"
control = image(diretta / "q32-control/fabric.bin.gz")
variant = image(diretta / "q32-vendor-clocks/fabric.bin.gz")
reference = image(ROOT / "supra/L64-hse/image.bin.gz")
expected = bytearray(control[:-4])
changes = 0
for mux, sel in ((0, 2), (0, 7), (1, 9), (3, 9), (11, 9)):
    byte, mask = fields["22", "4", f"CFG_IOMUX{mux}", str(sel)]
    changes += bool((expected[byte] ^ reference[byte]) & mask)
    expected[byte] = (expected[byte] & ~mask) | (reference[byte] & mask)
assert changes == 4 and expected == variant[:-4]
assert (check_rounds(diretta / "q32-control/rounds.uart") ==
        check_rounds(diretta / "q32-vendor-clocks/rounds.uart") ==
        check_rounds(diretta / "restore.uart"))
print("10 source images match the Supra I/O fields and pad controls. "
      "12 unsupported requests refused. Four L100 pin controls agree. Q32 control, variant and restore pass 10 rounds each.")
