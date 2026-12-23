#!/usr/bin/env python3
"""Read factory NOR through the SRAM-only Q343 flash inspector.

No flash writes, erases, arbitrary SPI opcodes, or arbitrary memory access.
Optionally upload the inspector after manually entering ROM download mode.
Each block has a CRC and is read twice. Output is created exclusively; a failed
capture keeps a .partial file instead of publishing a completed binary.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import time
import zlib

from d121_uart import Rom, Serial
import d121_image

CAPACITY = 0x1000000
MAX_BLOCK = 1024
JEDEC_ID = bytes.fromhex("852018")


def request(address, length, operation=0):
    if operation == 0:
        if not 0 <= address < CAPACITY or not 1 <= length <= MAX_BLOCK or address + length > CAPACITY:
            raise ValueError("read outside flash or block bounds")
    elif operation != 1 or address != 0 or length != 3:
        raise ValueError("only flash reads and JEDEC identification are supported")
    header = struct.pack("<4sIHBB", b"WRD1", address, length, operation, 0)
    return header + struct.pack("<I", zlib.crc32(header))


def decode_response(packet, address, length):
    if len(packet) < 16:
        raise ValueError("truncated flash response")
    magic, received_address, received_length, status, reserved = struct.unpack("<4sIHBB", packet[:12])
    if magic != b"WRF1" or received_address != address or reserved != 0:
        raise ValueError("wrong flash response header/address")
    if received_length > MAX_BLOCK or len(packet) != 16 + received_length:
        raise ValueError("wrong flash response length")
    if zlib.crc32(packet[:-4]) != struct.unpack("<I", packet[-4:])[0]:
        raise ValueError("flash response CRC mismatch")
    if status:
        raise ValueError(f"flash inspector returned error {status}; reset is needed after a hardware fault")
    if received_length != length:
        raise ValueError("unexpected flash payload length")
    return packet[12:-4]


class Reader:
    def __init__(self, serial):
        self.serial = serial

    def read(self, address, length, operation=0):
        self.serial.write(request(address, length, operation))
        # Consume a startup banner if opening an already-running inspector.
        prefix = bytearray()
        for _ in range(4096):
            prefix.extend(self.serial.read(1, timeout=3))
            prefix[:] = prefix[-4:]
            if prefix == b"WRF1":
                break
        else:
            raise ValueError("no flash response framing")
        header = bytes(prefix) + self.serial.read(8)
        received_length = struct.unpack_from("<H", header, 8)[0]
        if received_length > MAX_BLOCK:
            raise ValueError("oversized flash response")
        return decode_response(header + self.serial.read(received_length + 4), address, length)

    def identify(self):
        observed = self.read(0, 3, 1)
        if observed != JEDEC_ID:
            raise ValueError(f"unexpected flash JEDEC ID {observed.hex()}")
        return observed

    def read_verified(self, address, length):
        first = self.read(address, length)
        if self.read(address, length) != first:
            raise ValueError(f"flash repeat-read mismatch at {address:#x}")
        return first


def wait_ready(serial):
    line = bytearray()
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        line.extend(serial.read(1, timeout=max(0.01, deadline - time.monotonic())))
        if len(line) > 2048:
            raise ValueError("oversized inspector startup line")
        if line.endswith(b"\n"):
            print(line.decode("utf-8", errors="replace"), end="", flush=True)
            if b"FLASH INIT FAIL" in line:
                raise ValueError("flash inspector initialization failed")
            if line.startswith(b"WEIRD_FLASH_READ_V1 ID=852018 CAP=01000000"):
                return
            line.clear()
    raise TimeoutError("inspector did not become ready")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port")
    parser.add_argument("output", type=Path)
    parser.add_argument("--offset", type=lambda s: int(s, 0), default=0)
    parser.add_argument("--length", type=lambda s: int(s, 0), default=65536)
    parser.add_argument("--image", type=Path, help="upload this SRAM AIC first; requires BOOT + RESET")
    args = parser.parse_args()
    if args.offset < 0 or args.length <= 0 or args.offset + args.length > CAPACITY:
        parser.error("requested range must fit the 16 MiB flash")
    partial = args.output.with_suffix(args.output.suffix + ".partial")
    manifest = args.output.with_suffix(args.output.suffix + ".json")
    if any(p.exists() for p in [args.output, partial, manifest]):
        parser.error("output, partial, or manifest already exists; choose a new output path")
    image = args.image.read_bytes() if args.image else None
    if image is not None:
        d121_image.validate(image)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    serial = Serial(args.port)
    try:
        if image is not None:
            rom = Rom(serial)
            rom.connect(initiate=True)
            info = rom.hwinfo()
            print(f"Boot stage {info[40]} (0 = ROM)", flush=True)
            rom.run(image, info)
            wait_ready(serial)
        reader = Reader(serial)
        identity = reader.identify()
        digest = hashlib.sha256()
        started = time.monotonic()
        with partial.open("xb") as output:
            for done in range(0, args.length, MAX_BLOCK):
                block = reader.read_verified(args.offset + done, min(MAX_BLOCK, args.length - done))
                output.write(block)
                digest.update(block)
                completed = done + len(block)
                if completed % 65536 == 0 or completed == args.length:
                    output.flush()
                    print(f"Verified {completed}/{args.length} flash bytes ({time.monotonic()-started:.1f}s)", flush=True)
            output.flush()
            os.fsync(output.fileno())
        # Hard-link publication is atomic and refuses an existing destination.
        os.link(partial, args.output)
        partial.unlink()
        record = {"offset": args.offset, "length": args.length, "jedec_id": identity.hex(),
                  "sha256": digest.hexdigest(), "verification": "CRC32 and two identical reads per block",
                  "inspector_sha256": hashlib.sha256(image).hexdigest() if image else None}
        with manifest.open("x") as output:
            json.dump(record, output, indent=2)
            output.write("\n")
        print(f"Saved {args.output}; SHA-256 {digest.hexdigest()}")
    finally:
        serial.close()


if __name__ == "__main__":
    main()
