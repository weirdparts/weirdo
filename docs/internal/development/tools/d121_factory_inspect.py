#!/usr/bin/env python3
"""Read D121 display configuration through the factory RT-Thread shell.

Start this tool, then tap RESET without BOOT. It sends only the vendor `p`
memory-display command after seeing the shell prompt. No writes or flash
commands are sent. Requires the factory console to accept RX on this port.
Reference: Luban-Lite kernel/common/cmd/aic_debug_cmd.c at 77fbe30d.
"""
import argparse
import math
import os
from pathlib import Path
import re
import select
import time

from d121_uart import Serial

# Register blocks only: no FIFOs, unique IDs, or arbitrary application memory.
BLOCKS = (
    ("de-timing", 0x18A001D0, 10),
    ("rgb", 0x18800000, 13),
    ("de-ui", 0x18A000A0, 28),
    ("de-global", 0x18A00000, 5),
    ("pll", 0x18020000, 36),
    ("display-clock", 0x18020220, 1),
    ("rgb-clock", 0x18020880, 1),
    ("de-clock", 0x180208C0, 1),
    ("pd-mux", 0x18700380, 28),
    ("pe-mux", 0x18700480, 20),
    ("pa-mux", 0x18700080, 12),
    ("pb-mux", 0x18700180, 12),
    ("pc-mux", 0x18700280, 8),
    ("pa-output", 0x18700004, 1),
    ("pb-output", 0x18700104, 1),
    ("pc-output", 0x18700204, 1),
    ("pd-output", 0x18700304, 1),
    ("pe-output", 0x18700404, 1),
)


def display_enabled(reply):
    """Only accept an actual register row, never the echoed read command."""
    match = re.search(rb"18a001d0: *([0-9a-f]{8})(?:\s|$)", reply.lower())
    return match is not None and bool(int(match[1], 16) & 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port")
    parser.add_argument("output", type=Path)
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--wait-for-reset", action="store_true",
                        help="wait without a deadline for the first shell prompt; then start timeout")
    parser.add_argument("--wait-display", action="store_true",
                        help="repeat timing reads until the factory enables scanout")
    args = parser.parse_args()
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("--timeout must be a finite, positive number of seconds")
    serial = Serial(args.port)
    pending = bytearray()
    index = 0
    sent_at = None
    waiting_display = args.wait_display
    deadline = math.inf if args.wait_for_reset else time.monotonic() + args.timeout
    print("Waiting for factory boot prompt; tap RESET without BOOT.", flush=True)
    try:
        with args.output.open("wb") as log:
            while time.monotonic() < deadline:
                if sent_at is not None and time.monotonic() - sent_at > 3:
                    raise TimeoutError("factory shell did not answer the register-read command")
                if not select.select([serial.fd], [], [], 0.1)[0]:
                    continue
                chunk = os.read(serial.fd, 4096)
                if not chunk:
                    raise OSError("serial device disconnected")
                log.write(chunk)
                log.flush()
                print(chunk.decode("utf-8", errors="replace"), end="", flush=True)
                pending.extend(chunk)
                if b"aic />" not in pending:
                    pending[:] = pending[-8192:]
                    continue
                if sent_at is None and args.wait_for_reset:
                    deadline = time.monotonic() + args.timeout
                if sent_at is not None:
                    previous = BLOCKS[index - 1]
                    # Do not treat a prompt alone or a rejected command as success.
                    expected = f"{previous[1]:08x}:".encode()
                    if expected not in pending.lower():
                        raise ValueError(f"missing register readback for {previous[0]}")
                    if waiting_display:
                        if display_enabled(pending):
                            print("\nFactory scanout enabled; capturing remaining blocks.", flush=True)
                            waiting_display = False
                        else:
                            index = 0
                pending.clear()
                if index == len(BLOCKS):
                    print("\nAll register blocks captured.", flush=True)
                    return
                name, address, count = BLOCKS[index]
                command = f"p 0x{address:08x} {count}\n".encode()
                print(f"\nReading {name}...", flush=True)
                serial.write(command)
                index += 1
                sent_at = time.monotonic()
            raise TimeoutError("no complete factory register capture before timeout")
    finally:
        serial.close()


if __name__ == "__main__":
    main()
