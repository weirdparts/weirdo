#!/usr/bin/env python3
"""Verify original AG32 campaign files, optionally restoring an isolated replay tree."""
import argparse
import hashlib
from pathlib import Path
import stat
import subprocess
import tarfile

ROOT = Path(__file__).resolve().parents[1]
VALIDATION = Path("docs/internal/development/validation")
ARCHIVES = ROOT / VALIDATION / "ag32-evidence"


def check(index, output):
    expected = {}
    for line in index.read_text().splitlines():
        digest, name = line.split("  ", 1)
        if name in expected or ".." in Path(name).parts or Path(name).is_absolute():
            raise ValueError(f"bad path in {index}: {name}")
        expected[name] = digest
    count = len(expected)
    with tarfile.open(index.with_suffix(".tar.xz"), "r:xz") as archive:
        for member in archive:
            if not member.isfile() or member.mode != 0o644 or member.name not in expected:
                raise ValueError(f"unexpected entry in {index}: {member.name}")
            data = archive.extractfile(member).read()
            if hashlib.sha256(data).hexdigest() != expected.pop(member.name):
                raise ValueError(f"digest mismatch in {index}: {member.name}")
            if output:
                target = output / VALIDATION / index.stem / member.name
                target.parent.mkdir(parents=True, exist_ok=True)
                with target.open("xb") as f:
                    f.write(data)
                target.chmod(member.mode)
    if expected:
        raise ValueError(f"missing from {index}: {list(expected)}")
    return count


def campaign_path(root, name):
    path = Path(name)
    if (path.is_absolute() or ".." in path.parts or len(path.parts) < 2
            or not path.parts[0].startswith("ag32-") or path.parts[0] == "ag32-evidence"
            or str(path) != name or (root / path).resolve() != root / path):
        raise ValueError(f"bad campaign path: {name}")
    return root / path


def duplicates(output):
    # A restored tree follows the index even if the working copy has local edits.
    root = (output.resolve() if output else ROOT) / VALIDATION
    rows = (root / "ag32-evidence/duplicates.tsv").read_text().splitlines()
    targets = set()
    copies = []
    for row in rows:
        name, original, digest = row.split("\t")
        target = campaign_path(root, name)
        source = campaign_path(root, original)
        if target in targets or target.exists():
            raise ValueError(f"duplicate target: {name}")
        targets.add(target)
        copies.append((target, source, digest))
    for target, source, digest in copies:
        if source in targets or not stat.S_ISREG(source.stat().st_mode) or source.stat().st_mode & 0o111:
            raise ValueError(f"expected a regular, non-executable original: {source}")
        data = source.read_bytes()
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"digest mismatch for {target} from {source}")
        if output:
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as f:
                f.write(data)
            target.chmod(0o644)
    return len(copies)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--restore", type=Path, metavar="NEW_DIRECTORY",
                        help="copy the Git index and restore verified campaign outputs here")
    output = parser.parse_args().restore
    if output:
        output.mkdir(parents=True, exist_ok=False)
        # Campaigns use sibling results, compiler fixtures, firmware and
        # device data via relative paths. Preserve the whole tracked layout.
        subprocess.run(["git", "checkout-index", "--all", f"--prefix={output.resolve()}/"],
                       cwd=ROOT, check=True)
    directory = (output.resolve() / VALIDATION / "ag32-evidence") if output else ARCHIVES
    indexes = sorted(directory.glob("ag32-*.sha256"))
    archives = set(directory.glob("*.tar.xz"))
    if not indexes or {i.with_suffix(".tar.xz") for i in indexes} != archives:
        parser.error("each campaign needs an archive and a SHA-256 index")
    files = sum(check(index, output) for index in indexes)
    print(f"Verified {duplicates(output)} shared historical inputs")
    print(f"Verified {files} original files in {len(indexes)} AG32 campaigns")


if __name__ == "__main__":
    main()
