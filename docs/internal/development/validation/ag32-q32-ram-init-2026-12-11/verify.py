"""Replay the X13Y4 bit mapping and verify the retained Diretta captures offline."""
import csv
import hashlib
import json
from pathlib import Path

here = Path(__file__).resolve().parent
root = here.parents[4]
zero = here.parent / "ag32-zero-init-2026-12-11"
control = (zero / "fabric-fabric.bin").read_bytes()
table = root / "crates/weird-agrv2k/data/engine/pips_bram_pll.csv"
with table.open() as stream:
    rows = [r for r in csv.DictReader(stream)
            if (r["x"], r["y"], r["mux"]) == ("13", "4", "INIT_VAL")]
cells = {int(r["sel"]): (8 + int(r["byte"]), int(r["mask"])) for r in rows}
field_count = 512 * 18
assert len(rows) == len(set(cells.values())) == field_count
assert set(cells) == set(range(field_count))
assert all(mask in (1, 2, 4, 8, 16, 32, 64, 128) and not control[byte] & mask
           for byte, mask in cells.values())


def crc(data):
    value = 0xffffffff
    for byte in data:
        value ^= byte << 24
        for _ in range(8):
            poly = 0x04c11db7 if value & 0x80000000 else 0
            value = ((value << 1) ^ poly) & 0xffffffff
    return (value ^ 0xffffffff).to_bytes(4, "big")


def encode(words):
    image = bytearray(control)
    for selector, (byte, mask) in cells.items():
        address, lane = divmod(selector, 18)
        if words[address] & (1 << lane):
            image[byte] |= mask
    image[-4:] = crc(image[:-4])
    return image


def read_words(path):
    label, *fields = path.read_bytes().split()
    assert label == b"words" and len(fields) == 512, path
    words = [int(field, 16) for field in fields]
    assert all(0 <= word < 1 << 18 for word in words), path
    return words


assert crc(control[:-4]) == control[-4:]
hashes = json.loads((here / "tag-image-sha256.json").read_text())
assert set(hashes) == {"all", *(f"tag-{k}" for k in range(14))}
signatures = [0] * field_count
for name, digest in hashes.items():
    tag = None if name == "all" else int(name.split("-")[1])
    words = [sum(1 << lane for lane in range(18)
                 if tag is None or ((18 * address + lane + 1) >> tag) & 1)
             for address in range(512)]
    assert hashlib.sha256(encode(words)).hexdigest() == digest, name
    actual = read_words(here / "tags" / f"{name}.uart")
    assert actual == words, name
    if tag is not None:
        for k in range(field_count):
            signatures[k] |= ((actual[k // 18] >> (k % 18)) & 1) << tag
assert signatures == list(range(1, field_count + 1))

pattern = [(0x15555 ^ (address * 0x135)) & 0x3ffff for address in range(512)]
written = [0x20000 + address for address in range(512)]
assert encode(pattern) == (here / "fabric.bin").read_bytes()
for attempt in range(3):
    assert read_words(here / f"startup-{attempt}.uart") == pattern
    assert read_words(here / f"written-{attempt}.uart") == written

assert read_words(here / "cli/startup.uart") == pattern
assert read_words(here / "cli/written.uart") == written
for policy in ("read-first", "no-change", "20-read-first", "20-write-first", "20-no-change"):
    directory = here / "cli" / policy
    image = (directory / "fabric.bin").read_bytes()
    mhz = 20 if policy.startswith("20-") else 10
    assert f"PASS at {mhz}.00 MHz" in (directory / "fabric-build.log").read_text()
    if mhz == 20:
        index = ("20-read-first", "20-write-first", "20-no-change").index(policy)
        rows = (directory / "collision.uart").read_bytes().splitlines()
        assert len(rows) == 3
        for row, label, expected in zip(
            rows, (b"startup", b"policy18", b"policy18"),
            ([512, 0], [index, 55296, 0, 0, 0, 0],
             [(index + 1) % 3, 55296, 0, 0, 13824, 0]),
        ):
            kind, *values = row.split()
            assert kind == label and [int(value, 16) for value in values] == expected, policy
        request = json.loads((directory / "request.json").read_text())
        assert request["sysclk_mhz"] == 20 and request["hse_mhz"] == 8
    assert crc(image[:-4]) == image[-4:]
    assert all(bool(image[byte] & mask) == bool(pattern[k // 18] & (1 << (k % 18)))
               for k, (byte, mask) in cells.items()), policy
    assert read_words(directory / "startup.uart") == pattern
    assert read_words(directory / "written.uart") == written

for path in (here / "restore.uart", here / "cli/restore.uart", here / "cli/restore-policies.uart",
             here / "cli/restore-20.uart", here / "cli/restore-collisions.uart"):
    rounds = path.read_bytes().splitlines()
    assert len(rounds) == 10
    for index, row in enumerate(rounds, 1):
        label, number, steps, actual, expected, bad = row.split()
        assert label == b"round" and int(number, 16) == index
        assert int(steps, 16) == 1000 and actual == expected and int(bad, 16) == 0

for name, digest in json.loads((here / "sha256.json").read_text()).items():
    assert hashlib.sha256((here / name).read_bytes()).hexdigest() == digest, name
print("Verified 9,216 selector signatures, the source-built image, "
      "three reload/write cycles, the CLI profiles and all wbig12 restorations.")
