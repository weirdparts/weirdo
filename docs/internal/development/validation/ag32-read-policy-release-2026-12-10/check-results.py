"""Verify four-host R2 release and managed CLI evidence offline."""

import hashlib
import json
from pathlib import Path
import re
import tomllib

root = Path(__file__).resolve().parent


def read(name):
    return json.loads((root / name).read_text())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def image(path):
    data = path.read_bytes()
    assert len(data) == 99944, path
    crc = 0xffffffff
    for byte in data[:-4]:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    assert int.from_bytes(data[-4:], "big") == crc ^ 0xffffffff, path


qualified, reproduced, binaries = read("qualification.json"), read("reproduced.json"), read("binary-checks.json")
assert len(qualified) == len(reproduced) == len(binaries) == 4
cases = read("cases.json")
assert len(cases) == 7
for host, result in qualified.items():
    assert result["engine_recompiled"] and result["byte_identical_rebuild"]
    assert reproduced[host]["archive_sha256"] == result["archive_sha256"]
    assert result["images"] == {name: r["sha256"] for name, r in cases.items()}
    assert binaries[host]["version"] == "ag32-fabric 2026.12.10-r2"
    if "linux" in host:
        assert tuple(map(int, binaries[host]["newest_glibc"].split("."))) <= (2, 28)
    checksum = root / "checksums" / (result["archive"] + ".sha256")
    assert checksum.read_text().split() == [result["archive_sha256"], result["archive"]]
    for name, sha in result["images"].items():
        path = root / "hosts" / host / name / "fabric.bin"
        image(path)
        assert digest(path) == sha
assert len({r["data_tree_sha256"] for r in binaries.values()}) == 1
assert all(r["data_files"] > 0 for r in binaries.values())
toolchain = tomllib.loads((root / "toolchain.toml").read_text())
previous = tomllib.loads((root / "previous-toolchain.toml").read_text())
assert toolchain["version"] == "2026.12.10-r2" and previous["version"] == "2026.12.10-r1"
for host, result in qualified.items():
    artifact = toolchain["hosts"][host]["ag32-fabric"]
    assert artifact["sha256"] == result["archive_sha256"] and artifact["url"].endswith("/" + result["archive"])
    toolchain["hosts"][host]["ag32-fabric"] = previous["hosts"][host]["ag32-fabric"]
toolchain["version"] = previous["version"]
assert toolchain == previous
published = read("published-verified.json")
assert len(published) == 8 and len({r["name"] for r in published}) == 8
for result in qualified.values():
    asset, = [r for r in published if r["name"] == result["archive"]]
    assert asset["sha256"] == result["archive_sha256"]
    checksum = root / "checksums" / (result["archive"] + ".sha256")
    asset, = [r for r in published if r["name"] == checksum.name]
    assert asset["sha256"] == digest(checksum) and asset["bytes"] == checksum.stat().st_size
for asset in published:
    assert asset["github_digest"] == "sha256:" + asset["sha256"]
assert read("published-api.json")["prerelease"]
assert read("latest-before.json") == read("latest-after.json")
assert "version = \"2026.12.10-r2\"" in (root / "generated-weird.toml").read_text()
assert not read("managed-environment.json")["development_overrides"]

sdks = []
for name, policy in [("write-first", 1), ("no-change", 2), ("wbig12", None)]:
    case = root / "managed" / name
    result = read("managed/" + name + "/results.json")
    assert not result["development_overrides"] and len(result["rounds"]) == 10
    image(case / "fabric.bin")
    assert digest(case / "fabric.bin") == result["fabric_sha256"]
    assert digest(case / "app.bin") == result["firmware_sha256"]
    sdk = read("managed/" + name + "/sdk-verified.json")
    assert len(sdk) == result["sdk_files"] and len(sdk) >= 761
    assert len({r["file"] for r in sdk}) == len(sdk)
    sdks.append({r["file"]: r["sha256"] for r in sdk})
    raw = (case / "rounds.txt").read_bytes()
    if policy is None:
        assert result["fabric_sha256"] == "52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff"
        assert digest(case / "top.v") == "4bc1bcfc7c6913f953eafe7d545aa767d647e3a6a2a44c2b2e2e965d1ac16652"
        rows = re.findall(rb"round ((?:[0-9a-f]{8} ){4}[0-9a-f]{8})", raw)
        assert len(rows) == 10
        for i, row in enumerate(rows):
            values = [int(x, 16) for x in row.split()]
            assert values == result["rounds"][i]
            assert values[0] == i + 1 and values[1] == 1000 and values[2] == values[3] and values[4] == 0
    else:
        assert result["fabric_sha256"] == cases[name]["sha256"]
        rows = re.findall(rb"policy18 ((?:[0-9a-f]{8} ){5}[0-9a-f]{8})", raw)
        assert len(rows) == 10
        for i, row in enumerate(rows):
            assert [int(x, 16) for x in row.split()] == result["rounds"][i] == [policy, 55296, 0, 0, 0, 0]
assert sdks[0] == sdks[1] == sdks[2]
assert sdks[0]["crates/weirdo/src/toolchain/2026.12.10-r2.toml"] == digest(root / "toolchain.toml")
source = read("source-git-verification.json")
assert source["sdk_files"] == len(sdks[0]) == 782
assert source["sdk_tree_sha256"] == hashlib.sha256(json.dumps(sdks[0], sort_keys=True).encode()).hexdigest()
assert source["cli_commit"] == (root / "cli-source-commit.txt").read_text().strip()
assert source["engine_commit"] == (root / "engine-commit.txt").read_text().strip()
assert source["data_files"] == 287 and source["data_tree_sha256"] == next(iter(binaries.values()))["data_tree_sha256"]

tests = (root / "logs/cli-tests.log").read_text()
for result in ["5 passed; 0 failed", "97 passed; 0 failed; 20 ignored", "56 passed; 0 failed"]:
    assert result in tests
assert "Finished `release` profile" in (root / "logs/cli-clippy.log").read_text()
assert (root / "logs/fmt.log").read_bytes() == b""
assert "48 page(s) built" in (root / "logs/docs.log").read_text()
assert (root / "logs/dependencies.log").read_text().count("advisories ok, bans ok, licenses ok, sources ok") == 15
assert "PASS:" in (root / "logs/archive-check.log").read_text()
assert "PASS: AG32 host dispatch, SDK, relocation and refusal checks" in (root / "logs/host-ag32.log").read_text()
for entry in read("manifest.json"):
    path = root / entry["file"]
    assert path.stat().st_size == entry["bytes"] and digest(path) == entry["sha256"], path
print("PASS: four reproducible R2 archives, 28 reference images, eight published assets, default managed policies, original-cycle wbig12, matching SDKs and artifact hashes")
