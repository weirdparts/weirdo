"""Expose only complete, public desktop releases to the two static site builds."""
import json
import re
import sys

from updates import PRODUCTS


def downloads(releases):
    for release in releases:
        tag = release["tag_name"]
        if release["draft"] or release["prerelease"] or not re.fullmatch(r"v\d+\.\d+\.\d+", tag):
            continue
        version = tag[1:]
        assets = {a["name"] for a in release["assets"] if a["state"] == "uploaded" and a["size"] > 0}
        updates = {key: f"Weirdware-{version}-{suffix}" for key, suffix in PRODUCTS.items()}
        installers = {k: name.replace(".app.tar.gz", ".zip") for k, name in updates.items()}
        required = {"latest.json", "SHA256SUMS", *installers.values(), *updates.values()}
        required.update(name + ".sig" for name in updates.values())
        if required <= assets:
            base = f"https://github.com/weirdparts/weirdo/releases/download/{tag}/"
            return {"version": version, **{k: base + name for k, name in installers.items()}}


if __name__ == "__main__":
    links = downloads(json.load(sys.stdin))
    print("desktop=" + (json.dumps(links, separators=(",", ":")) if links else ""))
