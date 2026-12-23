#!/usr/bin/env python3
"""Check the Embassy panel demo, UART echo, and concurrent task progress.

Optional SRAM upload requires manual BOOT/RESET. No flash writes or resets.
"""
import argparse
import hashlib
from pathlib import Path
import re
import time

from d121_image import validate
from d121_smoke import Console
from d121_uart import Rom, Serial

REPORT = re.compile(
    rb"PANEL (TEST|PASS|FAIL) frames=([0-9a-f]{8}) heartbeat=([0-9a-f]{8}) "
    rb"cancelled=([0-9a-f]{8}) error=([0-9a-f]{8})\r\n"
)


def reports(data):
    if any(message in data for message in (b"FAIL", b"RX ERROR", b"RX error")):
        raise ValueError("firmware reported a failure; inspect the serial log")
    return [(match[1], *(int(match[n], 16) for n in range(2, 6)))
            for match in REPORT.finditer(data)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port")
    parser.add_argument("--image", type=Path, help="upload an SRAM image first")
    parser.add_argument("--log", type=Path, help="save received serial bytes")
    args = parser.parse_args()
    serial = None
    console = None
    try:
        image = args.image.read_bytes() if args.image else None
        if image is not None:
            validate(image)
            print(f"Image SHA256: {hashlib.sha256(image).hexdigest()}", flush=True)
        serial = Serial(args.port)
        if image is not None:
            rom = Rom(serial)
            rom.connect(initiate=True)
            info = rom.hwinfo()
            print(f"ROM stage: {info[40]}", flush=True)
            rom.run(image, info)
        console = Console(serial)
        # Do not transmit test data until this specific firmware reports PASS.
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline:
            console.poll(0.1)
            samples = reports(console.data)
            if samples and samples[-1][0] == b"PASS":
                break
        else:
            raise TimeoutError("no completed Embassy panel acceptance test within 45 seconds")
        baseline = samples[-1]
        latencies = []
        for trial in range(20):
            # '^' never occurs in telemetry. Single-byte transfers remain
            # unambiguous even when a periodic status line interrupts echo.
            latencies.append(console.echo(b"^"))
            console.collect(1.1 if trial % 5 == 4 else 0.05)
            reports(console.data)
        console.collect(2.2)
        samples = reports(console.data)
        latest = samples[-1]
        if latest[0] != b"PASS" or latest[1] - baseline[1] < 20:
            raise ValueError("display did not keep presenting during UART traffic")
        if latest[2] - baseline[2] < 100:
            raise ValueError("heartbeat did not keep running during UART traffic")
        for status, frames, _, cancelled, error in samples:
            # The report loads fields across awaits; another presentation can
            # begin before its cancellation counter is sampled.
            if error or cancelled < frames or (status == b"PASS" and frames < 12):
                raise ValueError("invalid acceptance counters")
        if max(latencies) > 0.25:
            raise ValueError(f"UART echo took {max(latencies):.3f}s")
        print(f"PASS: 20 UART echoes; worst latency {max(latencies) * 1000:.1f} ms", flush=True)
        print(f"PASS: {latest[1] - baseline[1]} further frames; "
              f"{latest[2] - baseline[2]} heartbeat ticks; "
              f"{latest[3]} canceled/resumed waits total", flush=True)
        print("Visual check: yellow square moving horizontally over blue.", flush=True)
    except (OSError, ValueError, TimeoutError) as error:
        parser.exit(1, f"FAIL: {error}\n")
    finally:
        if serial is not None:
            serial.close()
        if args.log is not None and console is not None:
            args.log.write_bytes(console.data)


if __name__ == "__main__":
    main()
