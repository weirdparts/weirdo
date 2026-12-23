"""Stage pinned tools with alternate mirrors for unreliable downloads on CI runners."""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

# https://ziglang.org/download/community-mirrors/
ZIG_MIRRORS = ("https://zig.squirl.dev", "https://pkg.earth/zig", "https://zigmirror.com")


def stage(package, downloads, mirrors):
    digest = package["sha256"]
    target = downloads / digest
    if target.is_file():
        return
    filename = package["url"].rsplit("/", 1)[1]
    for mirror in (*mirrors, package["url"].rsplit("/", 1)[0]):
        with tempfile.NamedTemporaryFile(dir=downloads, delete=False) as tmp:
            path = Path(tmp.name)
        try:
            result = subprocess.run([
                "curl", "-fsSL", "--proto", "=https", "--connect-timeout", "10",
                "--max-time", "100", "--max-filesize", "150000000",
                f"{mirror}/{filename}?source=weirdparts-weirdo", "-o", path,
            ])
            if result.returncode:
                continue
            with path.open("rb") as archive:
                if hashlib.file_digest(archive, "sha256").hexdigest() != digest:
                    print(f"Rejected incorrect digest from {mirror}")
                    continue
            path.replace(target)
            print(f"Verified {filename} from {mirror}")
            return
        finally:
            path.unlink(missing_ok=True)
    raise SystemExit(f"No verified mirror download for {filename}")


bundle = Path(os.environ["RUNNER_TEMP"]) / "weirdo-bundle"
downloads = bundle / "downloads"
downloads.mkdir(parents=True, exist_ok=True)
for manifest in sorted(Path("crates/weirdo/src/toolchain").glob("*.toml")):
    release = tomllib.loads(manifest.read_text())
    host = release["hosts"]["x86_64-unknown-linux-gnu"]
    stage(host["zig"], downloads, ZIG_MIRRORS)
    stage(release["sources"]["make"], downloads, ("https://mirrors.kernel.org/gnu/make",))
with open(os.environ["GITHUB_ENV"], "a") as env:
    print(f"WEIRDO_BUNDLE={bundle}", file=env)
