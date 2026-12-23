#!/usr/bin/env python3
"""Experimental D12x ROM UART probe / SRAM loader for macOS and Linux.

Only GET_HWINFO, SRAM WRITE/READ and EXEC are implemented. No flash commands.
Protocol reference: Luban-Lite 77fbe30d, bootloader/lib/aicupg.
Enter ROM download mode manually before running. No automatic reset is attempted.
"""
import argparse
import array
import binascii
import fcntl
import os
from pathlib import Path
import select
import struct
import termios
import time
import tty

import d121_image

ACK, NAK, CAN = b"\x06", b"\x15", b"\x18"


def frame(block, data):
    if len(data) == 1024:
        prefix = bytes([2, block, 255 - block])
    elif 0 < len(data) <= 176:
        prefix = bytes([1, block, 255 - block, len(data)])
    else:
        raise ValueError("frame payload must be 1..176 or 1024 bytes")
    return prefix + data + struct.pack(">H", binascii.crc_hqx(data, 0))


def command_header(command, length):
    header = struct.pack("<4sBBBBI", b"UPGC", 1, 1, command, 0, length)
    return header + struct.pack("<I", sum(struct.unpack("<3I", header)) & 0xFFFFFFFF)


def response_length(header, command):
    if len(header) != 16:
        raise ValueError("truncated UPG response")
    magic, protocol, version, cmd, status, length, checksum = struct.unpack("<4sBBBBII", header)
    if (magic != b"UPGR" or protocol != 1 or version != 1 or cmd != command
            or checksum != sum(struct.unpack("<3I", header[:12])) & 0xFFFFFFFF):
        raise ValueError("invalid UPG response header")
    if status:
        raise ValueError(f"ROM command {command:#x} failed, status {status}")
    if length > 32768:
        raise ValueError("unexpected response size")
    return length


class Serial:
    def __init__(self, port):
        self.fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        self.saved = None
        try:
            self.saved = termios.tcgetattr(self.fd)
            tty.setraw(self.fd, termios.TCSANOW)
            config = termios.tcgetattr(self.fd)
            config[2] |= termios.CLOCAL | termios.CREAD
            config[2] &= ~getattr(termios, "CRTSCTS", 0)
            config[2] &= ~termios.HUPCL
            config[4] = config[5] = termios.B115200
            termios.tcsetattr(self.fd, termios.TCSANOW, config)
            # JC4827Q343 does not answer while the bridge asserts these lines.
            # macOS asserts both on open, even with hardware flow control off.
            fcntl.ioctl(self.fd, termios.TIOCMBIC,
                        array.array("i", [termios.TIOCM_DTR | termios.TIOCM_RTS]))
        except BaseException:
            self.close()
            raise

    def close(self):
        try:
            if self.saved is not None:
                termios.tcsetattr(self.fd, termios.TCSANOW, self.saved)
        finally:
            os.close(self.fd)

    def read(self, size, timeout=2):
        data = bytearray()
        deadline = time.monotonic() + timeout
        while len(data) < size:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([self.fd], [], [], remaining)[0]:
                raise TimeoutError(f"serial timeout: received {len(data)}/{size} bytes")
            chunk = os.read(self.fd, size - len(data))
            if not chunk:
                raise OSError("serial device disconnected")
            data.extend(chunk)
        return bytes(data)

    def write(self, data):
        deadline = time.monotonic() + 2
        while data:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([], [self.fd], [], remaining)[1]:
                raise TimeoutError("serial write timeout")
            count = os.write(self.fd, data)
            if count == 0:
                raise OSError("serial device disconnected")
            data = data[count:]


class Rom:
    def __init__(self, serial):
        self.serial = serial
        self.tx_block = 1
        self.rx_block = None
        self.tag = 0

    def expect_ack(self):
        value = self.serial.read(1)
        if value != ACK:
            raise ValueError(f"expected ACK, got {value.hex()}")

    def connect(self, initiate=False):
        if initiate:
            # Explicit host-initiated handshake also reconnects an already active
            # ROM session. Use only after entering download mode manually.
            self.serial.write(b"C")
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline:
                byte = self.serial.read(1, max(0.01, deadline - time.monotonic()))
                if byte == ACK:
                    return
            raise TimeoutError("ROM did not acknowledge the host handshake")
        # Passive detection avoids sending a download command to a running app.
        # ROM periodically emits 'A'; require two to distinguish ordinary text.
        seen = 0
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            try:
                byte = self.serial.read(1, min(1, deadline - time.monotonic()))
            except TimeoutError:
                continue
            seen = seen + 1 if byte == b"A" else 0
            if seen == 2:
                self.serial.write(ACK)
                return
        raise TimeoutError("no ROM download beacon; enter BOOT/RESET download mode first")

    def send(self, data):
        self.serial.write(b"\x11")
        self.expect_ack()
        while data:
            size = 1024 if len(data) >= 1024 else min(176, len(data))
            packet = frame(self.tx_block, data[:size])
            for attempt in range(3):
                self.serial.write(packet)
                reply = self.serial.read(1)
                if reply == ACK:
                    break
                if reply != NAK or attempt == 2:
                    raise ValueError(f"frame rejected: {reply.hex()}")
            self.tx_block = (self.tx_block + 1) & 255
            data = data[size:]

    def receive(self, size):
        self.serial.write(b"\x12")
        self.expect_ack()
        result = bytearray()
        retries = 0
        while len(result) < size:
            head, block, inverse = self.serial.read(3)
            if head not in (1, 2):
                raise ValueError("invalid frame marker")
            length = self.serial.read(1)[0] if head == 1 else 1024
            if not 0 < length <= (176 if head == 1 else 1024):
                raise ValueError("invalid frame size")
            payload = self.serial.read(length)
            crc = struct.unpack(">H", self.serial.read(2))[0]
            if block + inverse != 255 or crc != binascii.crc_hqx(payload, 0):
                retries += 1
                if retries > 3:
                    raise ValueError("repeated frame corruption")
                self.serial.write(NAK)
                continue
            if self.rx_block is not None and block == self.rx_block:
                retries += 1
                if retries > 3:
                    raise ValueError("repeated duplicate frame")
                self.serial.write(ACK)
                continue
            if self.rx_block is not None and block != (self.rx_block + 1) & 255:
                raise ValueError("frame sequence mismatch")
            if len(result) + length > size:
                raise ValueError("device sent more data than requested")
            self.rx_block = block
            result.extend(payload)
            self.serial.write(ACK)
        return bytes(result)

    def transfer(self, data=None, read_size=0, expect_status=True):
        self.tag += 1
        reading = data is None
        size = read_size if reading else len(data)
        cbw = struct.pack("<4sIIBBBB15x", b"USBC", self.tag, size,
                          0x80 if reading else 0, 0, 1, 2 if reading else 1)
        self.send(cbw)
        if reading:
            result = self.receive(size)
        else:
            self.send(data)
            result = b""
        if not expect_status:
            return result
        magic, tag, residue, status = struct.unpack("<4sIIB", self.receive(13))
        if magic != b"USBS" or tag != self.tag or residue or status:
            raise ValueError("transport status failed or mismatched tag")
        return result

    def command(self, command, data=b""):
        # The vendor parser requires the header and arguments in separate writes.
        self.transfer(command_header(command, len(data)))
        if data:
            self.transfer(data)
        size = response_length(self.transfer(read_size=16), command)
        return self.transfer(read_size=size) if size else b""

    def hwinfo(self):
        info = self.command(0)
        if len(info) < 41 or info[:6] != b"HWINFO":
            raise ValueError("unexpected hardware information format")
        return info

    def run(self, image, info):
        d121_image.validate(image)
        if len(info) < 41 or info[:6] != b"HWINFO" or info[40] != 0:
            raise ValueError("SRAM execution requires ROM boot stage 0, not the flash bootloader")
        for offset in range(0, len(image), 1024):
            block = image[offset:offset + 1024]
            address = d121_image.LOAD + offset
            self.command(2, struct.pack("<II", address, len(block)) + block)
            readback = self.command(3, struct.pack("<II", address, len(block)))
            if readback != block:
                raise ValueError(f"SRAM read-back mismatch at {address:#x}; EXEC not sent")
        print(f"Verified {len(image)} SRAM bytes; requesting ROM EXEC at {d121_image.LOAD:#x}", flush=True)
        # Confirmed on JC4827Q343: ROM ACKs the argument frame, then jumps;
        # there is no CSW. Sending DC2 here would go to the running firmware.
        self.transfer(command_header(4, 4))
        self.transfer(struct.pack("<I", d121_image.LOAD), expect_status=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port")
    parser.add_argument("action", choices=["probe", "run"])
    parser.add_argument("image", type=Path, nargs="?")
    parser.add_argument("--initiate", action="store_true", help="send the ROM C handshake instead of waiting for beacons")
    parser.add_argument("--monitor", type=float, default=5, help="seconds of console output after run (default: 5)")
    args = parser.parse_args()
    serial = None
    try:
        image = None
        if args.action == "run":
            if args.image is None:
                parser.error("run requires an AIC image")
            image = args.image.read_bytes()
            d121_image.validate(image)
        serial = Serial(args.port)
        rom = Rom(serial)
        rom.connect(args.initiate)
        info = rom.hwinfo()
        print(f"HWINFO: {info.hex()}\nBoot stage: {info[40]} (0 = ROM)", flush=True)
        if image is not None:
            rom.run(image, info)
            deadline = time.monotonic() + max(0, args.monitor)
            while time.monotonic() < deadline:
                remaining = deadline - time.monotonic()
                if select.select([serial.fd], [], [], max(0, remaining))[0]:
                    data = os.read(serial.fd, 4096)
                    if not data:
                        raise OSError("serial device disconnected")
                    print(data.decode("utf-8", errors="replace"), end="", flush=True)
    except (OSError, ValueError, TimeoutError, struct.error) as error:
        parser.exit(1, f"{error}\n")
    finally:
        if serial is not None:
            serial.close()


if __name__ == "__main__":
    main()
