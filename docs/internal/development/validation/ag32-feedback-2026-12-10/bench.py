#!/usr/bin/env python3
"""Build paired frozen requests sequentially; each engine runs its own seed pool."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time
import threading


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("corpus", "baseline", "candidate", "data", "yosys", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--design", action="append", default=[])
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    results = args.output / "results.jsonl"
    done = {}
    if results.exists():
        for line in results.read_text().splitlines():
            record = json.loads(line)
            done[record["engine"], record["design"]] = record
    names = args.design or sorted(p.name for p in args.corpus.iterdir() if p.is_dir())
    env = dict(os.environ, AG32_FABRIC_YOSYS=str(args.yosys.resolve()))
    for index, name in enumerate(names):
        engines = [("baseline", args.baseline), ("candidate", args.candidate)]
        if index % 2:
            engines.reverse()
        source = args.corpus / name
        hashes = {f: digest(source / f) for f in ("top.v", "board.pcf", "request.json")}
        for tag, engine in engines:
            engine = engine.resolve()
            key = tag, name
            if key in done:
                assert done[key]["engine_sha256"] == digest(engine), key
                assert done[key]["inputs_sha256"] == hashes, key
                continue
            if shutil.disk_usage(args.output).free < 1024**3:
                raise RuntimeError("less than 1 GiB free; stopped before the next build")
            work = args.output.resolve() / tag / name
            work.mkdir(parents=True, exist_ok=False)
            for f in ("top.v", "board.pcf"):
                shutil.copyfile(source / f, work / f)
            request = json.loads((source / "request.json").read_text())
            request["directory"] = str(work)
            (work / "request.json").write_text(json.dumps(request, indent=2) + "\n")
            # The CLI clears its scratch on completion. Archive feedback while
            # it exists; full attempt logs/netlists go to the replay directory.
            finished = threading.Event()
            seen = {}
            def archive_feedback():
                while not finished.is_set():
                    for source_heat in work.glob("seed-*/tmp/**/route-heat.json"):
                        try:
                            stamp = source_heat.stat().st_mtime_ns
                            if seen.get(source_heat) == stamp:
                                continue
                            payload = source_heat.read_bytes()
                            json.loads(payload)
                            if source_heat.stat().st_mtime_ns != stamp:
                                continue
                            target = work / "feedback" / source_heat.relative_to(work).parts[0]
                            target.mkdir(parents=True, exist_ok=True)
                            (target / (str(stamp) + ".json")).write_bytes(payload)
                            seen[source_heat] = stamp
                        except FileNotFoundError:
                            pass
                    finished.wait(0.1)
            watcher = threading.Thread(target=archive_feedback, daemon=True)
            watcher.start()
            case_env = dict(env, AG32_FABRIC_REPLAY_DIR=str(work / "replay"))
            started = time.monotonic()
            with (work / "out.txt").open("w") as log:
                result = subprocess.run(
                    [str(engine), "build", str(work / "request.json"), "--data", str(args.data.resolve())],
                    env=case_env, stdout=log, stderr=subprocess.STDOUT,
                )
            seconds = time.monotonic() - started
            finished.set()
            watcher.join()
            output = (work / "out.txt").read_text()
            log = (work / "build.log").read_text() if (work / "build.log").exists() else output
            clocks = {}
            for clock, mhz, status, target in re.findall(
                r"Max frequency for clock '([^']+)': ([0-9.]+) MHz \((PASS|FAIL) at ([0-9.]+) MHz\)", log
            ):
                clocks[clock] = {"mhz": float(mhz), "target": float(target), "status": status}
            seed = re.search(r"Fabric built with placement seed (\d+)", output)
            image = work / "fabric.bin"
            record = {
                "engine": tag, "design": name, "returncode": result.returncode,
                "seconds": round(seconds, 3), "engine_sha256": digest(engine),
                "inputs_sha256": hashes, "image_sha256": digest(image) if image.exists() else None,
                "seed": int(seed[1]) if seed else None, "clocks": clocks,
                "cone_fallback": "narrowing them to depth" in log,
            }
            with results.open("a") as f:
                f.write(json.dumps(record, sort_keys=True) + "\n")
            print(tag, name, result.returncode, f"{seconds:.1f}s", record["seed"], flush=True)
            # Retain the feedback and per-attempt logs before clearing scratch.
            for seed_dir in work.glob("seed-*"):
                for heat in seed_dir.rglob("route-heat.json"):
                    shutil.copyfile(heat, work / (seed_dir.name + "-route-heat.json"))
                for attempt_log in seed_dir.rglob("attempts/*.log"):
                    logs = work / "attempt-logs" / seed_dir.name
                    logs.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(attempt_log, logs / attempt_log.name)
            # Keep the images and logs; the seed intermediates can be rebuilt.
            for seed_dir in work.glob("seed-*"):
                for child in seed_dir.iterdir():
                    if child.is_dir():
                        shutil.rmtree(child)
                    elif child.name != "build.log":
                        child.unlink()


if __name__ == "__main__":
    main()
