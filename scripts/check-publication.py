#!/usr/bin/env python3
"""Check tracked files or a build directory without printing private values."""
import argparse
import gzip
import io
import lzma
from pathlib import Path
import re
import subprocess
import tarfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]
# Python packages use /home/user/ and /home/u/ in the examples of their documentation.
HOME = re.compile(rb"/(?:Users|home|Volumes)/(?!u(?:ser)?/)[A-Za-z0-9_.-]+/")
SECRET = re.compile(
    rb"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----"
    rb"|\b(?:gh[pousr]_[a-zA-Z0-9_]{30,}|github_pat_[a-zA-Z0-9_]{40,}|AKIA[A-Z0-9]{16})"
)
UID = re.compile(rb'(?i)\buid[` ":=\t]+([0-9a-f]{16})\b')
SYNTHETIC = re.compile(rb"(?i)a1b2c3d40000000[1-4]")
LOCAL = re.compile(r"(^|/)(?:\.wrangler/|\.env|\.dev\.vars)")


def inspect(name, data, depth=0):
    if depth > 6:
        raise ValueError(f"Too many nested archives in {name}")
    # The IDE splits large compiler files after compression. Scan complete packs separately.
    if not name.endswith(".part") and data.startswith((b"\x1f\x8b", b"\xfd7zXZ\x00")):
        decompress = gzip.decompress if data.startswith(b"\x1f\x8b") else lzma.decompress
        yield from inspect(name, decompress(data), depth + 1)
        return
    if data[257:262] == b"ustar":
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as tar:
            for entry in tar:
                # BSD tar names the system group (gid 0) wheel on macOS.
                system_group = entry.gname == "wheel" and entry.gid == 0
                if entry.uname not in ("", "root") or (entry.gname not in ("", "root") and not system_group):
                    yield name, "archive owner"
                if entry.isfile():
                    yield from inspect(f"{name}!{entry.name}", tar.extractfile(entry).read(), depth + 1)
        return
    if data.startswith(b"PK\x03\x04"):
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            for entry in archive.infolist():
                if not entry.is_dir():
                    yield from inspect(f"{name}!{entry.filename}", archive.read(entry), depth + 1)
        return
    if HOME.search(data):
        yield name, "local filesystem path"
    if SECRET.search(data):
        yield name, "credential signature"
    if "validation/" in name and any(not SYNTHETIC.fullmatch(m[1]) for m in UID.finditer(data)):
        yield name, "replace board UID with a synthetic identifier"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path, help="inspect built files instead of the checkout")
    directory = parser.parse_args().directory
    if directory:
        if not directory.is_dir():
            parser.error("missing build directory")
        files = ((p.relative_to(directory).as_posix(), p) for p in directory.rglob("*") if p.is_file())
    else:
        paths = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode().split("\0")
        files = ((path, ROOT / path) for path in paths if path)
    problems = set()
    count = 0
    for name, path in files:
        count += 1
        if LOCAL.search(name) and not name.endswith(".example"):
            problems.add((name, "local configuration"))
        if path.is_symlink():
            problems.add((name, "review symbolic link before publishing"))
            continue
        problems.update(inspect(name, path.read_bytes()))
    for name, issue in sorted(problems):
        print(f"{name}: {issue}")
    print(f"Checked {count} files and their archives. Found {len(problems)} publication issues.")
    return int(bool(problems) or not count)


if __name__ == "__main__":
    raise SystemExit(main())
