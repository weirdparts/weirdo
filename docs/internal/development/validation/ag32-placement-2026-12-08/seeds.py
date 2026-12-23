#!/usr/bin/env python3
"""Check every seed independently, with at most four single-seed builds at once."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("design", "engine", "data", "yosys", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--seeds", nargs="+", type=int, default=list(range(1, 9)))
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    engine_hash = hashlib.sha256(args.engine.read_bytes()).hexdigest()
    hashes = {
        name: hashlib.sha256((args.design / name).read_bytes()).hexdigest()
        for name in ("top.v", "board.pcf", "request.json")
    }
    env = dict(os.environ, AG32_FABRIC_YOSYS=str(args.yosys.resolve()))

    def build(seed):
        work = args.output.resolve() / str(seed)
        result_path = work / "result.json"
        if result_path.exists():
            result = json.loads(result_path.read_text())
            assert result["engine_sha256"] == engine_hash
            assert result["inputs_sha256"] == hashes
            return result
        if shutil.disk_usage(args.output).free < 2 * 1024**3:
            raise RuntimeError("less than 2 GiB free")
        work.mkdir(exist_ok=False)
        for name in ("top.v", "board.pcf"):
            shutil.copyfile(args.design / name, work / name)
        request = json.loads((args.design / "request.json").read_text())
        request.update(directory=str(work), seed_waves=[[seed]])
        (work / "request.json").write_text(json.dumps(request, indent=2) + "\n")
        start = time.monotonic()
        with (work / "out.txt").open("w") as log:
            done = subprocess.run(
                [str(args.engine.resolve()), "build", str(work / "request.json"), "--data", str(args.data.resolve())],
                env=env, stdout=log, stderr=subprocess.STDOUT,
            )
        image = work / "fabric.bin"
        result = {
            "seed": seed, "returncode": done.returncode,
            "seconds": round(time.monotonic() - start, 3),
            "engine_sha256": engine_hash, "inputs_sha256": hashes,
            "image_sha256": hashlib.sha256(image.read_bytes()).hexdigest() if image.exists() else None,
        }
        result_path.write_text(json.dumps(result, sort_keys=True) + "\n")
        for child in (work / f"seed-{seed}").iterdir():
            if child.is_dir():
                shutil.rmtree(child)
            elif child.name != "build.log":
                child.unlink()
        return result

    with ThreadPoolExecutor(max_workers=4) as pool:
        for future in as_completed([pool.submit(build, seed) for seed in args.seeds]):
            print(json.dumps(future.result(), sort_keys=True), flush=True)


if __name__ == "__main__":
    main()
