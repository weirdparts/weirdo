#!/usr/bin/env python3
"""Pack a linked ELF32 into an unsigned D12x SRAM AIC image. Standard library only.

Format reference: ArtInChip Luban-Lite tools/scripts/mk_image.py, commit 77fbe30d.
This tool never opens a device or writes flash. Secure-boot images are unsupported.
"""
import argparse
import hashlib
import struct
from pathlib import Path

LOAD = 0x30043000
ENTRY = LOAD + 256
STACK_BOTTOM = 0x30047000


def checksum(data):
    if len(data) % 4:
        raise ValueError("image must be word aligned")
    return (~sum(word[0] for word in struct.iter_unpack("<I", data))) & 0xFFFFFFFF


def elf_payload(elf):
    if len(elf) < 52 or elf[:7] != b"\x7fELF\x01\x01\x01":
        raise ValueError("expected a little-endian ELF32 executable")
    kind, machine, version, entry, phoff, _, _, _, phsize, phnum = struct.unpack_from("<HHIIIIIHHH", elf, 16)
    if kind != 2 or machine != 243 or version != 1 or entry != ENTRY or phsize != 32:
        raise ValueError("expected a RISC-V executable linked at 0x30043100")
    if phoff + phnum * phsize > len(elf):
        raise ValueError("truncated program headers")
    segments = []
    executable_entry = False
    for i in range(phnum):
        typ, offset, virtual, physical, size, memory, flags, _ = struct.unpack_from("<8I", elf, phoff + i * phsize)
        if typ != 1 or memory == 0:
            continue
        if physical != virtual or physical < ENTRY or physical + memory > STACK_BOTTOM:
            raise ValueError("load segment outside SRAM budget or requires relocation")
        if size > memory or offset + size > len(elf):
            raise ValueError("invalid or truncated load segment")
        if flags & 1 and physical <= entry < physical + size:
            executable_entry = True
        if size:
            segments.append((physical, elf[offset:offset + size]))
    if not executable_entry:
        raise ValueError("entry point has no executable bytes")
    segments.sort()
    payload = bytearray()
    for address, data in segments:
        relative = address - ENTRY
        if relative < len(payload):
            raise ValueError("overlapping load segments")
        payload.extend(bytes(relative - len(payload)))
        payload.extend(data)
    return bytes(payload)


def pack(payload):
    if not payload:
        raise ValueError("empty firmware")
    padded = payload + bytes((-len(payload)) % 256)
    length = 256 + len(padded) + 16
    if LOAD + length > STACK_BOTTOM:
        raise ValueError("AIC image overlaps the reserved 4 KiB stack")
    fields = [0, 0x10001, length, 0, len(payload), LOAD, ENTRY,
              0, 0, length - 16, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    header = b"AIC " + struct.pack("<20I", *fields) + bytes(172)
    image = bytearray(header + padded)
    image.extend(hashlib.md5(image[8:]).digest())
    struct.pack_into("<I", image, 4, checksum(image))
    validate(image)
    return bytes(image)


def validate(image):
    if len(image) < 528 or len(image) % 256 != 16 or image[:4] != b"AIC ":
        raise ValueError("invalid AIC length or magic")
    words = struct.unpack_from("<20I", image, 4)
    _, version, size, _, payload_size, load, entry, sign, enc, sig_offset, sig_size, *resources = words
    if (version != 0x10001 or size != len(image) or load != LOAD or entry != ENTRY
            or load + size > STACK_BOTTOM or sign or enc or any(resources)
            or sig_offset != size - 16 or sig_size != 16 or not 0 < payload_size <= size - 272
            or any(image[84:256])):
        raise ValueError("unsupported or inconsistent AIC header")
    if checksum(image) != 0:
        raise ValueError("AIC checksum mismatch")
    if hashlib.md5(image[8:-16]).digest() != image[-16:]:
        raise ValueError("AIC MD5 mismatch")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        payload = elf_payload(args.elf.read_bytes())
        image = pack(payload)
        args.output.write_bytes(image)
    except (ValueError, OSError, struct.error) as error:
        parser.exit(1, f"{error}\n")
    print(f"{args.output}: {len(payload)} payload bytes, {len(image)} AIC bytes; "
          f"load {LOAD:#x}, entry {ENTRY:#x}; checksum and MD5 valid")


if __name__ == "__main__":
    main()
