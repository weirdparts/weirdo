#!/usr/bin/env python3
"""Hardware smoke test for the D121 SRAM console firmware, macOS/Linux.

Optionally upload an AIC image after manual BOOT/RESET. Otherwise test the
already-running firmware. No flash operations or automatic resets are performed.
"""
import argparse
import hashlib
import os
from pathlib import Path
import select
import statistics
import time

from d121_image import validate
from d121_uart import Rom, Serial


class Console:
    def __init__(self, serial):
        self.serial = serial
        self.data = bytearray()
        self.lines = bytearray()
        self.ticks = []

    def poll(self, timeout):
        if select.select([self.serial.fd], [], [], max(0, timeout))[0]:
            chunk = os.read(self.serial.fd, 4096)
            if not chunk:
                raise OSError("serial device disconnected")
            self.data.extend(chunk)
            self.lines.extend(chunk)
            while b"\n" in self.lines:
                line, _, remainder = self.lines.partition(b"\n")
                self.lines = bytearray(remainder)
                if line == b"tick\r":
                    self.ticks.append(time.monotonic())

    def collect(self, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            self.poll(min(0.1, deadline - time.monotonic()))

    def echo(self, payload):
        start_offset = len(self.data)
        started = time.monotonic()
        self.serial.write(payload)
        while time.monotonic() - started < 1:
            self.poll(0.01)
            received = self.data[start_offset:]
            if b"RX error" in received:
                raise ValueError("firmware reported a receive error")
            if payload in received:
                return time.monotonic() - started
        raise TimeoutError(f"echo failed for {payload!r}; received {bytes(self.data[start_offset:])!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port")
    parser.add_argument("--image", type=Path, help="upload this SRAM image before testing")
    parser.add_argument("--log", type=Path, help="save the received console bytes")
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
        # Opening/reconfiguring the USB bridge can deliver previously buffered
        # output. Drain it before timestamping newly received timer lines.
        console.collect(1.5)
        console.ticks.clear()
        console.collect(6)
        if len(console.ticks) < 4:
            raise ValueError(f"expected recurring timer ticks, saw {len(console.ticks)}")
        intervals = [b - a for a, b in zip(console.ticks, console.ticks[1:])]
        if not all(0.85 <= period <= 1.15 for period in intervals):
            raise ValueError(f"unexpected tick intervals: {intervals}")
        print(f"Idle timer: {len(console.ticks)} ticks; mean {statistics.mean(intervals):.4f}s", flush=True)
        latencies = []
        count = 0
        for round_number in range(20):
            # Bounded 59-byte transfers exercise receive wake-up and rearming.
            # Sustained throughput and FIFO overflow are separate tests.
            payload = f"ECHO{round_number:04d}:".encode() + bytes(range(33, 81)) + b"\r\n"
            latencies.append(console.echo(payload))
            count += len(payload)
            # Cross the console timeout periodically to exercise canceled reads
            # and the next interrupt-driven receive after rearming.
            console.collect(1.1 if round_number % 5 == 4 else 0.025)
        if max(latencies) > 0.25:
            raise ValueError(f"receive wake-up too slow: {max(latencies):.4f}s")
        before = len(console.ticks)
        console.collect(2.2)
        if len(console.ticks) - before < 2:
            raise ValueError("timer did not resume after serial transfers")
        print(f"Echo PASS: {count} bytes / 20 transfers; worst latency {max(latencies)*1000:.1f}ms", flush=True)
        print("Timer recovery and receive rearming PASS", flush=True)
    except (OSError, ValueError, TimeoutError) as error:
        parser.exit(1, f"FAIL: {error}\n")
    finally:
        if serial is not None:
            serial.close()
        if args.log is not None and console is not None:
            args.log.write_bytes(console.data)


if __name__ == "__main__":
    main()
