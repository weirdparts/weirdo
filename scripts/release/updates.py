"""Sign final release files and assemble a static Tauri v2 update feed."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "app"
VERSION = json.loads((APP / "src-tauri/tauri.conf.json").read_text())["version"]
PRODUCTS = {
    "darwin-aarch64": "aarch64-apple-darwin.app.tar.gz",
    "darwin-x86_64": "x86_64-apple-darwin.app.tar.gz",
    "linux-aarch64": "aarch64-unknown-linux-gnu.deb",
    "linux-x86_64": "x86_64-unknown-linux-gnu.deb",
    "windows-x86_64": "x86_64-pc-windows-msvc.exe",
}


def sign(directory):
    prefix = f"https://github.com/weirdparts/weirdo/releases/download/v{VERSION}/"
    files = {target: directory / f"Weirdware-{VERSION}-{suffix}" for target, suffix in PRODUCTS.items()}
    for package in files.values():
        if not package.is_file() or package.is_symlink() or not package.stat().st_size:
            raise SystemExit(f"Missing package: {package.name}")
    platforms = {}
    for target, package in files.items():
        subprocess.run(["node", APP / "node_modules/@tauri-apps/cli/tauri.js", "signer", "sign",
                        "--app-version", VERSION, package], cwd=APP, check=True,
                       env={**os.environ, "TAURI_SIGNING_PRIVATE_KEY_PASSWORD": ""},
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        signature = package.with_suffix(package.suffix + ".sig").read_text().strip()
        platforms[target] = {"url": prefix + package.name, "signature": signature}
    manifest = {"version": VERSION, "platforms": platforms}
    (directory / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    with (directory / "SHA256SUMS").open("w") as sums:
        for package in sorted(directory.iterdir()):
            if package.name == "SHA256SUMS" or package.name.endswith(".sha256"):
                continue
            with package.open("rb") as f:
                digest = hashlib.file_digest(f, "sha256").hexdigest()
            sums.write(f"{digest}  {package.name}\n")


if __name__ == "__main__":
    sign(Path(sys.argv[1]).resolve())
